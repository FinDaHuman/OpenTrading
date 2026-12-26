//! `@path` in a message: the file is read for the model before the turn, so it never has to be asked to. The
//! content goes as text, not as a fake tool call: Gemini 3 checks the signatures of calls in history.
//!
//! Every later request resends the history, so a file attached again unchanged sends one line instead of the
//! content, and old attachments are cleared in batches (compaction).

mod attach;

pub use attach::{Attachments, attach};

use crate::messages::parts;
use ot_base::{look, re};
use ot_llm::message::{Content, Message, Part, Role};
use std::collections::{HashMap, HashSet};

pub const MENTION_TAG: &str = "tep_dinh_kem";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mention {
    pub path: String,
    /// `#L10-20` (or `#10-20`): 1-based lines; `to` absent = to the end.
    pub from: Option<u64>,
    pub to: Option<u64>,
}

fn with_range(raw: &str) -> Mention {
    let Some(m) = re!(r"#L?([0-9]+)(?:-([0-9]+))?$").captures(raw) else {
        return Mention {
            path: raw.into(),
            ..Mention::default()
        };
    };
    let from: u64 = m[1].parse().unwrap_or(1);
    let to = m
        .get(2)
        .and_then(|to| to.as_str().parse().ok())
        .filter(|to| *to >= from);
    let path = raw[..m.get(0).map_or(0, |m| m.start())].into();
    Mention {
        path,
        from: Some(from.max(1)),
        to,
    }
}

/// The `@` mentions of a message, each with the readings to try in order: a bare word may end in the
/// sentence's punctuation ("xem @ghi-chu.md, rồi…").
pub fn parse_mentions(text: &str) -> Vec<Vec<Mention>> {
    // `@` at the start or after a space (never inside an e-mail address), then `"a path"` (its line range may
    // follow the closing quote) or a word.
    look!(r#"(?:^|(?<=\s))@(?:"([^"\n]+)"(#L?[0-9]+(?:-[0-9]+)?)?|([^\s"]+))"#)
        .captures_iter(text)
        .map(|m| {
            if let Some(quoted) = m.get(1) {
                return vec![with_range(&format!(
                    "{}{}",
                    quoted.as_str(),
                    m.get(2).map_or("", |r| r.as_str())
                ))];
            }
            let raw = m.get(3).map_or("", |m| m.as_str());
            let bare = raw.trim_end_matches([',', '.', ';', ':', '!', '?', ')', ']', '}', '\'', '»']);
            let mut tries = vec![with_range(raw)];
            if !bare.is_empty() && bare != raw {
                tries.push(with_range(bare));
            }
            tries
        })
        .collect()
}

/// How the prompt writes a picked path: quoted when it has a space.
pub fn mention_text(path: &str) -> String {
    if path.contains(char::is_whitespace) {
        format!("@\"{path}\"")
    } else {
        format!("@{path}")
    }
}

/// What an attachment tag says about its file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    pub path: String,
    pub mtime: Option<String>,
    /// The lines asked for.
    pub lines: Option<String>,
    /// Why it holds no content: `da_gui` (sent before), `da_don` (cleared), `loi` (failed), `bo_qua` (not
    /// read), `tham_chieu` (over the limit).
    pub state: Option<String>,
}

const STATES: [&str; 5] = ["da_gui", "da_don", "loi", "bo_qua", "tham_chieu"];

impl Attrs {
    /// Same file, same lines, same version: what dedup and pruning compare.
    pub fn key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.path,
            self.mtime.as_deref().unwrap_or("undefined"),
            self.lines.as_deref().unwrap_or_default()
        )
    }

    fn is(&self, state: &str) -> bool {
        self.state.as_deref() == Some(state)
    }

    pub fn with(&self, state: &str) -> Self {
        Self {
            state: Some(state.into()),
            ..self.clone()
        }
    }

    /// `<tep_dinh_kem k="v" …>body</tep_dinh_kem>`; the body cannot close the tag early.
    pub fn tag(&self, body: &str) -> String {
        let escape = |v: &str| {
            v.replace('&', "&amp;")
                .replace('"', "&quot;")
                .replace('<', "&lt;")
        };
        let mut head = format!(" path=\"{}\"", escape(&self.path));
        for (key, value) in [("mtime", &self.mtime), ("dong", &self.lines)] {
            if let Some(value) = value {
                head.push_str(&format!(" {key}=\"{}\"", escape(value)));
            }
        }
        if let Some(state) = &self.state {
            head.push_str(&format!(" {state}=\"1\""));
        }
        let body = body.replace(&format!("</{MENTION_TAG}"), &format!("<\\/{MENTION_TAG}"));
        format!("<{MENTION_TAG}{head}>\n{body}\n</{MENTION_TAG}>")
    }

    /// The attributes of an attachment part; none for any other text.
    pub fn read(text: &str) -> Option<Self> {
        if !is_attachment(text) {
            return None;
        }
        let unescape = |v: &str| {
            v.replace("&lt;", "<")
                .replace("&quot;", "\"")
                .replace("&amp;", "&")
        };
        // Up to the end of the tag: a quoted path may hold a ">".
        let head = re!(r#"^<\S+(?: [0-9A-Za-z_]+="[^"]*")*"#).find(text)?.as_str();
        let mut out = Self::default();
        for m in re!(r#"([0-9A-Za-z_]+)="([^"]*)""#).captures_iter(head) {
            let value = unescape(&m[2]);
            match &m[1] {
                "path" => out.path = value,
                "mtime" => out.mtime = Some(value),
                "dong" => out.lines = Some(value),
                state if STATES.contains(&state) && !value.is_empty() => out.state = Some(state.into()),
                _ => {}
            }
        }
        Some(out)
    }
}

pub fn is_attachment(text: &str) -> bool {
    text.strip_prefix('<')
        .and_then(|t| t.strip_prefix(MENTION_TAG))
        .is_some_and(|t| t.starts_with(' '))
}

/// The text parts of a user message that are attachments.
pub fn attachments_of(message: &Message) -> impl Iterator<Item = &str> {
    let user = message.role == Role::User;
    parts(message)
        .iter()
        .filter(move |_| user)
        .filter_map(|p| match p {
            Part::Text(t) if is_attachment(&t.text) => Some(t.text.as_str()),
            _ => None,
        })
}

/// Keys of attachments whose content is still in `messages`.
pub fn sent_before(messages: &[Message]) -> HashSet<String> {
    let attrs = messages.iter().flat_map(attachments_of).filter_map(Attrs::read);
    attrs.filter(|a| a.state.is_none()).map(|a| a.key()).collect()
}

/// One line under the user's message in the transcript.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct AttachedFile {
    pub path: String,
    pub ok: bool,
    pub note: String,
}

/// The transcript line of an attachment rebuilt from its tag (resumed sessions).
pub fn attached_from_tag(text: &str) -> Option<AttachedFile> {
    let attrs = Attrs::read(text).filter(|a| !a.path.is_empty())?;
    let path = attrs.path.clone();
    let (ok, note) = match attrs.state.as_deref() {
        Some("loi" | "bo_qua") => (false, format!("Không đọc {path}")),
        Some("da_gui") => (true, format!("{path} (không đổi, đã gửi trước)")),
        _ => (true, format!("Đã gắn {path}")),
    };
    Some(AttachedFile { path, ok, note })
}

/// Replaces attachment texts of a user message; `change` gives the new text, or none to keep it.
fn edit_attachments(message: &mut Message, mut change: impl FnMut(&str, &Attrs) -> Option<String>) {
    let Content::Parts(parts) = &mut message.content else {
        return;
    };
    if message.role != Role::User {
        return;
    }
    for part in parts {
        if let Part::Text(t) = part
            && let Some(attrs) = Attrs::read(&t.text)
            && let Some(text) = change(&t.text, &attrs)
        {
            t.text = text;
        }
    }
}

/// "Unchanged, see above" stubs whose content is no longer above (compaction summarized it away) become a
/// cleared attachment, which tells the model to read the file again.
pub fn without_orphan_stubs(mut messages: Vec<Message>) -> Vec<Message> {
    let mut present = HashSet::new();
    for message in &mut messages {
        edit_attachments(message, |_, attrs| {
            if attrs.state.is_none() {
                present.insert(attrs.key());
            }
            (attrs.is("da_gui") && !present.contains(&attrs.key())).then(|| {
                let body = format!(
                    "(the content of @{} is no longer in the conversation; call read_file if needed)",
                    attrs.path
                );
                attrs.with("da_don").tag(&body)
            })
        });
    }
    messages
}

/// Clears the content of attachments in the first `old` messages (path, lines and mtime stay). Returns how
/// many, and the tokens saved. One that a later stub still points at stays.
pub fn clear_attachments(messages: &mut [Message], old: usize) -> (usize, u64) {
    let mut stubbed_at: HashMap<String, usize> = HashMap::new();
    for (index, message) in messages.iter().enumerate() {
        let stubs = attachments_of(message)
            .filter_map(Attrs::read)
            .filter(|a| a.is("da_gui"));
        stubbed_at.extend(stubs.map(|a| (a.key(), index)));
    }
    let (mut cleared, mut saved) = (0, 0);
    for (index, message) in messages.iter_mut().enumerate().take(old) {
        edit_attachments(message, |text, attrs| {
            if attrs.state.is_some() || stubbed_at.get(&attrs.key()).is_some_and(|at| *at > index) {
                return None;
            }
            let body = format!(
                "(the content of @{} was pruned to save context; call read_file if needed)",
                attrs.path
            );
            let short = attrs.with("da_don").tag(&body);
            cleared += 1;
            saved += ot_llm::tokens::estimate(text) as i64 - ot_llm::tokens::estimate(&short) as i64;
            Some(short)
        });
    }
    (cleared, saved.max(0) as u64)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        let module = "core/mentions";
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let messages = |v: &Value| serde_json::from_value::<Vec<Message>>(v.clone()).unwrap();
        let to_json = |m: &Mention| {
            let mut out = json!({ "path": m.path });
            for (key, value) in [("from", m.from), ("to", m.to)] {
                if let Some(value) = value {
                    out[key] = value.into();
                }
            }
            out
        };
        check_plain(module, "parseMentions", |a| {
            parse_mentions(&text(&a[0]))
                .iter()
                .map(|t| t.iter().map(to_json).collect::<Value>())
                .collect()
        });
        check_plain(module, "isAttachmentText", |a| is_attachment(&text(&a[0])).into());
        check_plain(module, "mentionText", |a| mention_text(&text(&a[0])).into());
        check_plain(module, "attachmentsOf", |a| {
            attachments_of(&serde_json::from_value(a[0].clone()).unwrap())
                .map(Value::from)
                .collect()
        });
        check_plain(module, "withoutOrphanStubs", |a| {
            json!(without_orphan_stubs(messages(&a[0])))
        });
    }

    #[test]
    fn tags_round_trip_and_cannot_be_closed_early() {
        let attrs = Attrs {
            path: "a \"b\" & <c>.md".into(),
            mtime: Some("1".into()),
            lines: Some("3-4".into()),
            state: None,
        };
        let text = attrs.tag("x </tep_dinh_kem> y");
        assert_eq!(text.matches("</tep_dinh_kem>").count(), 1);
        assert_eq!(Attrs::read(&text).unwrap(), attrs);
        let line = |state: &str| attached_from_tag(&attrs.with(state).tag("")).unwrap();
        assert!(!line("loi").ok && !line("bo_qua").ok && line("tham_chieu").ok);
        assert!(line("da_gui").note.ends_with("(không đổi, đã gửi trước)"));
    }
}
