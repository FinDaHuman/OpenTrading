//! How much of each request the provider had cached: for /context, and a note once the cache has likely
//! expired. Each part is set only when the provider reports it.

use crate::ui::bar::short;
use ot_llm::Usage;
use ot_llm::providers::{ANTHROPIC, GOOGLE, OPENROUTER};
use std::collections::HashSet;

/// A request's tools against the last one's: any change makes the provider cache the whole prompt again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolChange {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub moved: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub at: i64,
    pub input: u64,
    pub read: Option<u64>,
    pub written: Option<u64>,
    pub uncached: Option<u64>,
    pub tools: Vec<String>,
    pub change: Option<ToolChange>,
}

/// All requests of a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turn {
    pub requests: u32,
    pub input: u64,
    /// None once one of them did not say.
    pub uncached: Option<u64>,
}

pub fn tool_change(before: &[String], now: &[String]) -> Option<ToolChange> {
    if before.is_empty() || now.is_empty() {
        return None;
    }
    let (was, is): (HashSet<&String>, HashSet<&String>) = (before.iter().collect(), now.iter().collect());
    let not_in = |list: &[String], other: &HashSet<&String>| {
        list.iter()
            .filter(|n| !other.contains(n))
            .cloned()
            .collect::<Vec<_>>()
    };
    let change = ToolChange {
        added: not_in(now, &was),
        removed: not_in(before, &is),
        moved: before
            .iter()
            .filter(|n| is.contains(n))
            .ne(now.iter().filter(|n| was.contains(n))),
    };
    (change.moved || !change.added.is_empty() || !change.removed.is_empty()).then_some(change)
}

impl ToolChange {
    pub fn text(&self) -> String {
        let names = |list: &[String]| {
            if list.len() > 3 {
                format!("{} +{}", list[..3].join(", "), list.len() - 3)
            } else {
                list.join(", ")
            }
        };
        let mut what = Vec::new();
        if !self.added.is_empty() {
            what.push(format!("thêm {}", names(&self.added)));
        }
        if !self.removed.is_empty() {
            what.push(format!("bớt {}", names(&self.removed)));
        }
        if self.moved {
            what.push("đổi thứ tự tool".into());
        }
        format!(
            "Request này đổi danh sách tool so với request trước ({}): tool đứng đầu prompt nên provider ghi cache lại từ đầu.",
            what.join("; ")
        )
    }
}

impl Request {
    pub fn new(usage: &Usage, tools: Vec<String>, at: i64, before: Option<&Self>) -> Self {
        Self {
            at,
            input: usage.input.unwrap_or(0),
            read: usage.cache_read,
            written: usage.cache_write,
            uncached: usage.no_cache,
            change: before.and_then(|b| tool_change(&b.tools, &tools)),
            tools,
        }
    }

    /// The provider does cache this conversation.
    fn is_cached(&self) -> bool {
        self.read.unwrap_or(0) + self.written.unwrap_or(0) > 0
    }
}

impl Turn {
    pub fn with(turn: Option<Self>, request: &Request) -> Self {
        let before = turn.unwrap_or(Self {
            requests: 0,
            input: 0,
            uncached: Some(0),
        });
        Self {
            requests: before.requests + 1,
            input: before.input + request.input,
            uncached: before.uncached.zip(request.uncached).map(|(a, b)| a + b),
        }
    }
}

/// How long a provider keeps a prompt nobody sends, where that is known. A guess would only cry wolf.
pub fn lifetime(npm: Option<&str>, model: &str) -> Option<i64> {
    let known = match npm? {
        ANTHROPIC | GOOGLE => true,
        OPENROUTER => matches!(
            model.split('/').next().map(str::to_lowercase).as_deref(),
            Some("anthropic" | "google")
        ),
        _ => false,
    };
    known.then_some(5 * 60_000)
}

pub fn expiry(
    now: i64,
    last: Option<&Request>,
    lifetime: Option<i64>,
    context: Option<f64>,
) -> Option<String> {
    let (last, lifetime) = (last.filter(|r| r.is_cached())?, lifetime?);
    let idle = now - last.at;
    (idle >= lifetime).then(|| {
        format!(
            "Cache có thể đã hết hạn ({} phút không gửi, TTL {} phút): lượt tới gửi ~{} token uncached · /compact để giảm",
            idle / 60_000,
            lifetime / 60_000,
            short(context.unwrap_or(last.input as f64))
        )
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn as_before() {
        let list =
            |v: &serde_json::Value| -> Vec<String> { serde_json::from_value(v.clone()).unwrap_or_default() };
        ot_golden::check_plain("tui/cache-usage", "toolChange", |a| {
            tool_change(&list(&a[0]), &list(a.get(1).unwrap_or(&json!(null)))).map_or(
                json!(null),
                |c| json!({ "added": c.added, "removed": c.removed, "moved": c.moved }),
            )
        });
        ot_golden::check_plain("tui/cache-usage", "toolChangeText", |a| {
            ToolChange {
                added: list(&a[0]["added"]),
                removed: list(&a[0]["removed"]),
                moved: a[0]["moved"] == true,
            }
            .text()
            .into()
        });
    }

    #[test]
    fn expires_only_where_it_is_known() {
        let request = |read| Request {
            at: 0,
            input: 41_000,
            read,
            uncached: Some(10),
            ..Request::default()
        };
        let known = lifetime(Some(ANTHROPIC), "claude");
        let note = expiry(6 * 60_000, Some(&request(Some(5))), known, None).unwrap();
        assert!(
            note.starts_with("Cache có thể đã hết hạn (6 phút không gửi, TTL 5 phút): lượt tới gửi ~41k"),
            "{note}"
        );
        assert_eq!(expiry(4 * 60_000, Some(&request(Some(5))), known, None), None);
        assert_eq!(expiry(6 * 60_000, Some(&request(None)), known, None), None);
        assert_eq!(lifetime(Some(OPENROUTER), "google/gemini"), known);
        assert_eq!(
            (lifetime(Some(OPENROUTER), "openai/gpt"), lifetime(None, "x")),
            (None, None)
        );
        let turn = Turn::with(Some(Turn::with(None, &request(None))), &request(None));
        assert_eq!((turn.requests, turn.input, turn.uncached), (2, 82_000, Some(20)));
        assert_eq!(Turn::with(Some(turn), &Request::default()).uncached, None);
    }
}
