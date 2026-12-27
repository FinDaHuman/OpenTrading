//! The user message that opens a compacted history. Besides telling the model what happened, it carries
//! what the harness derives from history — loaded deferred tools, loaded skills, the open todo list — since
//! the messages they came from were summarized away.

use crate::reminder::REMINDER_TAG;
use crate::tools::loaded::{LOADED_PREFIX, loaded_prefix_of};
use crate::tools::todos::Todo;
use ot_base::js;
use ot_llm::message::{Content, Message, Part, Role};
use serde_json::Value;

pub const COMPACT_TAG: &str = "tom_tat_hoi_thoai";
const TODOS_TAG: &str = "viec_can_lam_luu";
const SKILLS_PREFIX: &str = "Skills loaded: ";
/// The line before 16/11/2026, still in saved sessions.
const VI_SKILLS_PREFIX: &str = "Skill đã nạp: ";
const HEADER: &str = "The start of the conversation was compressed into the summary in the next message; the messages after it came later. For the first question or earlier answers, consult the summary before the later messages. Figures in the summary keep their source and time. Omitted details: read them with read_result if the summary has an id; call the tool again for newer figures.";

fn marker_text(m: &Message) -> String {
    match &m.content {
        _ if m.role != Role::User => String::new(),
        Content::Text(text) => text.clone(),
        Content::Parts(parts) => {
            let texts: Vec<&str> = parts
                .iter()
                .map(|p| if let Part::Text(t) = p { &t.text } else { "" })
                .collect();
            texts.join("\n")
        }
    }
}

pub fn is_compact_marker(m: &Message) -> bool {
    m.role == Role::User && marker_text(m).contains(&format!("<{COMPACT_TAG}>"))
}

/// What the harness wrote into a compact marker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Carry {
    pub tools: Vec<String>,
    pub skills: Vec<String>,
    /// The todo list's JSON, when the marker holds one.
    pub todos: Option<Value>,
}

fn names(list: &str) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn compact_carry(m: &Message) -> Carry {
    let text = marker_text(m);
    let skills = text.lines().find_map(|l| {
        l.strip_prefix(SKILLS_PREFIX)
            .or_else(|| l.strip_prefix(VI_SKILLS_PREFIX))
    });
    let tools = text.lines().find_map(|l| l.strip_prefix(loaded_prefix_of(l)?));
    let todos = text
        .split_once(&format!("<{TODOS_TAG}>"))
        .and_then(|(_, rest)| rest.split_once(&format!("</{TODOS_TAG}>")))
        .and_then(|(json, _)| serde_json::from_str(json).ok());
    Carry {
        tools: tools.map(names).unwrap_or_default(),
        skills: skills
            .map(|l| names(l.split(" — ").next().unwrap_or_default()))
            .unwrap_or_default(),
        todos,
    }
}

pub fn compact_pair(summary: &str, tools: &[String], skills: &[String], todos: &[Todo]) -> [Message; 2] {
    let mut lines = vec![
        format!("<{REMINDER_TAG}>"),
        format!("<{COMPACT_TAG}>"),
        HEADER.into(),
    ];
    if !tools.is_empty() {
        lines.push(format!("{LOADED_PREFIX}{}", tools.join(", ")));
    }
    if !skills.is_empty() {
        let skills = skills.join(", ");
        lines.push(format!(
            "{SKILLS_PREFIX}{skills} — call load_skill again if you need the detailed guide."
        ));
    }
    if !todos.is_empty() {
        let json = js::stringify(&serde_json::to_value(todos).unwrap_or_default());
        lines.push(format!("<{TODOS_TAG}>{json}</{TODOS_TAG}>"));
    }
    lines.push(format!("</{COMPACT_TAG}>"));
    lines.push(format!("</{REMINDER_TAG}>"));
    [
        Message::user(lines.join("\n")),
        Message::assistant(summary.trim()),
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/compact-marker";
        let message = |v: &Value| serde_json::from_value::<Message>(v.clone()).unwrap();
        check_plain(module, "isCompactMarker", |a| {
            is_compact_marker(&message(&a[0])).into()
        });
        check_plain(module, "compactCarry", |a| {
            let carry = compact_carry(&message(&a[0]));
            let mut out = json!({ "tools": carry.tools, "skills": carry.skills });
            if let Some(todos) = carry.todos {
                out["todos"] = todos;
            }
            out
        });
        check_plain(module, "compactPair", |a| {
            let list = |key: &str| serde_json::from_value::<Vec<String>>(a[1][key].clone()).unwrap();
            let todos: Vec<Todo> = serde_json::from_value(a[1]["todos"].clone()).unwrap();
            json!(compact_pair(
                a[0].as_str().unwrap(),
                &list("tools"),
                &list("skills"),
                &todos
            ))
        });
    }
}
