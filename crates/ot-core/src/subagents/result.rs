//! What a subagent's run came to, and how the main agent reads it: the report, then a block with its id and
//! cost. The block sits at the end, so cutting the middle of a long result keeps it.

use super::{Status, Tokens};
use ot_base::re;
use ot_llm::retry::{FailureKind, group_digits};
use ot_llm::{Message, Role};
use serde_json::Value;

/// Why a run failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Model(FailureKind),
    /// It reported nothing for too long.
    Stall,
    /// No valid structured result.
    InvalidOutput,
}

impl Failure {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Model(kind) => kind.as_str(),
            Self::Stall => "stall",
            Self::InvalidOutput => "invalid-output",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentResult {
    pub status: Status,
    pub text: String,
    pub error: Option<String>,
    pub failure: Option<Failure>,
    /// The structured result, for a run started with a schema.
    pub data: Option<Value>,
    /// Tools whose data the run did not get. A run without a schema also says so in `text`.
    pub data_gaps: Vec<String>,
    pub tool_count: u32,
    pub tokens: Tokens,
    pub requests: u32,
    pub millis: i64,
}

/// The last thing the agent wrote.
pub fn last_text(messages: &[Message]) -> String {
    let texts = messages
        .iter()
        .rev()
        .filter(|m| m.role == Role::Assistant)
        .map(|m| m.text().trim().to_owned());
    texts.into_iter().find(|t| !t.is_empty()).unwrap_or_default()
}

/// 850, 12,3k, 123k, 1,2M.
pub fn short_tokens(n: u64) -> String {
    let short = |n: f64| {
        format!("{:.1}", (n * 10.0).round() / 10.0)
            .trim_end_matches(".0")
            .replace('.', ",")
    };
    match n {
        0..1000 => n.to_string(),
        1000..100_000 => format!("{}k", short(n as f64 / 1000.0)),
        100_000..999_500 => format!("{}k", (n as f64 / 1000.0).round()),
        _ => format!("{}M", short(n as f64 / 1e6)),
    }
}

pub fn short_time(millis: i64) -> String {
    let seconds = (millis.max(0) as f64 / 1000.0).round();
    if millis < 60_000 {
        return format!("{seconds}s");
    }
    format!(
        "{}m{}s",
        millis / 60_000,
        ((millis % 60_000) as f64 / 1000.0).round()
    )
}

impl AgentResult {
    pub fn format(&self, id: &str, kind: &str) -> String {
        let (text, error) = (&self.text, self.error.as_deref());
        let body = match self.status {
            Status::Failed => format!(
                "⚠ The subagent failed partway: {}. The result below may be incomplete.\n\n{text}",
                error.unwrap_or("unknown")
            ),
            Status::Stopped => {
                let why = error.map(|e| format!(": {e}")).unwrap_or_default();
                format!("(The subagent was stopped{why}; the result below may be incomplete.)\n\n{text}")
            }
            _ if text.is_empty() => "(The subagent gave no answer. Summarise from the data you have.)".into(),
            _ => text.clone(),
        };
        format!(
            "{body}\n\n<subagent_meta>\nagent_id: {id} · type: {kind} · status: {}\n{} tool · {} token · {}s\nThe user does not see this result: present the points that matter (keeping sources).\n</subagent_meta>",
            self.status.as_str(),
            self.tool_count,
            group_digits(self.tokens.total() as f64),
            (self.millis as f64 / 1000.0).round(),
        )
    }
}

/// The block of a stored result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trailer {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub tools: u32,
    pub tokens: u64,
    pub seconds: u64,
}

pub fn parse_trailer(output: &str) -> Option<Trailer> {
    let m = re!(r"<subagent_meta>\nagent_id: (\S+) · (?:type|loại): (\S+) · (?:status|trạng thái): ([^\n]+)\n([0-9]+) tool · ([0-9.]+) token · ([0-9]+)s").captures(output)?;
    Some(Trailer {
        id: m[1].into(),
        kind: m[2].into(),
        status: m[3].into(),
        tools: m[4].parse().ok()?,
        tokens: m[5].replace('.', "").parse().ok()?,
        seconds: m[6].parse().ok()?,
    })
}

/// The report without the block.
pub fn strip_trailer(output: &str) -> String {
    re!(r"(?s)\n*<subagent_meta>.*</subagent_meta>\s*$")
        .replace(output, "")
        .into_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/subagents/result";
        check_plain(module, "fmtTokens", |a| {
            short_tokens(a[0].as_u64().unwrap()).into()
        });
        check_plain(module, "lastAssistantText", |a| {
            last_text(&serde_json::from_value::<Vec<Message>>(a[0].clone()).unwrap()).into()
        });
        check_plain(module, "stripTrailer", |a| {
            strip_trailer(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "parseTrailer", |a| {
            let t = a[0].as_str().and_then(parse_trailer);
            t.map_or(Value::Null, |t| json!({ "agentId": t.id, "type": t.kind, "status": t.status, "tools": t.tools, "tokens": t.tokens, "seconds": t.seconds }))
        });
        check_plain(module, "formatResult", |a| {
            let r = &a[1];
            let result = AgentResult {
                status: Status::parse(r["status"].as_str().unwrap()).unwrap(),
                text: r["text"].as_str().unwrap().into(),
                error: r["error"].as_str().map(Into::into),
                tool_count: r["toolCount"].as_u64().unwrap() as u32,
                tokens: Tokens {
                    input: r["usage"]["input"].as_u64().unwrap(),
                    output: r["usage"]["output"].as_u64().unwrap(),
                },
                millis: r["durationMs"].as_i64().unwrap(),
                ..AgentResult::default()
            };
            result
                .format(a[0]["id"].as_str().unwrap(), a[0]["type"].as_str().unwrap())
                .into()
        });
        assert_eq!([short_time(4_400), short_time(125_000)], ["4s", "2m5s"]);
    }
}
