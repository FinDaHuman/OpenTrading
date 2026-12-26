//! The lines of a session file. Format 1 has not changed since 0.1: a build that does not know a line's type
//! skips it.

use crate::turn::stop_gate::RecoveryKind;
use ot_llm::Message;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

pub const SESSION_FORMAT: u32 = 1;

/// A line of `index.jsonl`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: String,
    /// Relative to the sessions folder, with forward slashes.
    pub file: String,
    #[serde(default, deserialize_with = "lenient")]
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Folder OpenTrading was opened in. Lines written before it existed lack it (read from the meta line).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub turns: u32,
}

/// A field of the wrong type reads as its default: one bad line never takes the whole list down.
fn lenient<'de, D: serde::Deserializer<'de>, T: Default + serde::de::DeserializeOwned>(
    d: D,
) -> Result<T, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(d)?).unwrap_or_default())
}

/// What a session's meta line says besides its id.
#[derive(Clone, Debug, Default)]
pub struct SessionInfo {
    pub cwd: String,
    /// Which prompt version produced the session.
    pub prompt_version: Option<String>,
    /// Name and version.
    pub skills: Vec<(String, Option<String>)>,
}

/// What one turn's `turn_end` line records.
#[derive(Clone, Debug, Default)]
pub struct TurnInfo {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub context_tokens: Option<u64>,
    pub recoveries: Vec<RecoveryKind>,
    pub unanswered: bool,
    pub retired_todos: usize,
    pub data_gaps: Vec<String>,
    pub ungrounded: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactTrigger {
    Auto,
    Manual,
}

impl CompactTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
        }
    }
}

/// A line under construction: fields without a value are left out.
pub struct Line(Map<String, Value>);

impl Line {
    pub fn new(kind: &str, ts: Option<&str>) -> Self {
        let mut fields = Map::from_iter([("type".to_owned(), kind.into())]);
        fields.extend(ts.map(|ts| ("ts".to_owned(), ts.into())));
        Self(fields)
    }

    pub fn with(mut self, key: &str, value: impl Serialize) -> Self {
        let value = json!(value);
        if !value.is_null() {
            self.0.insert(key.into(), value);
        }
        self
    }

    /// Leaves an empty list, `false` and 0 out.
    pub fn some(self, key: &str, value: impl Serialize) -> Self {
        let value = json!(value);
        if value == json!([]) || value == false || value == 0 {
            self
        } else {
            self.with(key, value)
        }
    }

    pub fn end(self) -> Value {
        self.0.into()
    }
}

/// A stored message the loader can hand on: a known role, and content that is text or a list of typed parts
/// (tool results always a list). A structural check only: older but valid shapes must load.
pub fn read_message(value: &Value) -> Option<Message> {
    let typed = |parts: &Vec<Value>| parts.iter().all(|p| p["type"].is_string());
    let fits = match &value["content"] {
        Value::String(_) => value["role"] != "tool",
        Value::Array(parts) => typed(parts),
        _ => false,
    };
    serde_json::from_value(value.clone()).ok().filter(|_| fits)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/session/store", "isStoredMessage", |a| {
            a.first().and_then(super::read_message).is_some().into()
        });
    }
}
