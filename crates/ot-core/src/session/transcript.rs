//! Stored messages as what a person reads: a resumed session looks the same as when it was written.

use crate::compact_marker::is_compact_marker;
use crate::mentions::{AttachedFile, attached_from_tag, attachments_of, is_attachment};
use crate::messages::{parts, results};
use crate::notices::{Notice, split_notices};
use crate::tools::errors::tool_error_text;
use crate::tools::todos::{Todo, harness_marks, retired_note};
use indexmap::IndexMap;
use ot_base::js;
use ot_llm::message::{Content, Message, Part, Role, ToolOutput};
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    User {
        text: String,
        files: Vec<AttachedFile>,
    },
    Assistant(String),
    /// The model's reasoning before what it wrote or called; blocks side by side are one item.
    Reasoning(String),
    Tool {
        call_id: String,
        name: String,
        input: Value,
        ok: bool,
        output: String,
    },
    /// The history was compacted here: the summary that replaced what came before.
    Compact(String),
    /// A background subagent's result was delivered here.
    AgentNotice(Notice),
    /// What the harness did to the turn.
    Note(String),
}

fn result_text(output: Option<&ToolOutput>) -> (bool, String) {
    let Some(output) = output else {
        return (true, String::new());
    };
    let text = match output {
        ToolOutput::Text { value } | ToolOutput::ErrorText { value } => value.clone(),
        ToolOutput::Content { value } => {
            let line = |p: &Value| {
                if p["type"] == "text" {
                    p["text"].as_str().unwrap_or_default().to_owned()
                } else {
                    "[ảnh]".into()
                }
            };
            value.iter().map(line).collect::<Vec<_>>().join("\n")
        }
        ToolOutput::Json { value } | ToolOutput::ErrorJson { value } => match value {
            Value::String(text) => text.clone(),
            value => js::stringify_pretty(value),
        },
        other => js::stringify_pretty(&serde_json::to_value(other).unwrap_or_default()),
    };
    // Sessions saved before errors were cleaned carry the SDK's prefixes.
    if output.is_error() {
        (false, tool_error_text(&text))
    } else {
        (true, text)
    }
}

/// The user's own text of a message, without reminder blocks and attached files.
fn typed(message: &Message) -> String {
    let own = |text: &&str| !text.trim_start().starts_with("<nhac_nho>") && !is_attachment(text);
    match &message.content {
        Content::Text(text) => Some(text.as_str())
            .filter(|t| !t.trim_start().starts_with("<nhac_nho>"))
            .unwrap_or_default()
            .into(),
        Content::Parts(parts) => {
            let texts = parts.iter().filter_map(|p| {
                if let Part::Text(t) = p {
                    Some(t.text.as_str())
                } else {
                    None
                }
            });
            texts.filter(own).collect::<Vec<_>>().join("\n")
        }
    }
}

pub fn transcript(messages: &[Message]) -> Vec<Item> {
    let answers: IndexMap<&str, (bool, String)> = messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .flat_map(results)
        .map(|r| (r.tool_call_id.as_str(), result_text(r.output.as_ref())))
        .collect();
    let mut items = Vec::new();
    let mut summary_next = false;
    for message in messages {
        if is_compact_marker(message) {
            summary_next = true;
            continue;
        }
        let is_summary = std::mem::take(&mut summary_next);
        match message.role {
            Role::User => {
                let (notices, rest) = split_notices(&typed(message));
                items.extend(notices.into_iter().map(Item::AgentNotice));
                if !rest.trim().is_empty() {
                    let files = attachments_of(message).filter_map(attached_from_tag).collect();
                    items.push(Item::User { text: rest, files });
                }
            }
            Role::Assistant if is_summary => items.push(Item::Compact(message.text())),
            Role::Assistant => {
                assistant(message, &answers, &mut items);
                let retired = Vec::<Todo>::deserialize(
                    harness_marks(message).get("retiredTodos").unwrap_or(&Value::Null),
                )
                .unwrap_or_default();
                if !retired.is_empty() {
                    items.push(Item::Note(retired_note(&retired)));
                }
            }
            _ => {}
        }
    }
    items
}

fn assistant(message: &Message, answers: &IndexMap<&str, (bool, String)>, items: &mut Vec<Item>) {
    let mut text = if let Content::Text(text) = &message.content {
        text.clone()
    } else {
        String::new()
    };
    let flush = |text: &mut String, items: &mut Vec<Item>| {
        let text = std::mem::take(text);
        if !text.trim().is_empty() {
            items.push(Item::Assistant(text));
        }
    };
    for part in parts(message) {
        match part {
            Part::Text(p) => text.push_str(&p.text),
            // Without words (left out or encrypted by the provider) there is nothing to show.
            Part::Reasoning(p) if !p.text.trim().is_empty() => {
                flush(&mut text, items);
                if let Some(Item::Reasoning(before)) = items.last_mut() {
                    *before += &format!("\n\n{}", p.text);
                } else {
                    items.push(Item::Reasoning(p.text.clone()));
                }
            }
            Part::ToolCall(call) => {
                flush(&mut text, items);
                let answer = answers.get(call.tool_call_id.as_str()).cloned();
                let (ok, output) = answer.unwrap_or_else(|| (false, "(không có kết quả)".into()));
                items.push(Item::Tool {
                    call_id: call.tool_call_id.clone(),
                    name: call.tool_name.clone(),
                    input: call.input.clone(),
                    ok,
                    output,
                });
            }
            _ => {}
        }
    }
    flush(&mut text, items);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/session/transcript", "transcriptFromMessages", |a| {
            let item = |item: Item| match item {
                Item::User { text, files } => {
                    let mut out = json!({ "kind": "user", "text": text });
                    if !files.is_empty() {
                        out["files"] = json!(files);
                    }
                    out
                }
                Item::Assistant(text) => json!({ "kind": "assistant", "text": text }),
                Item::Reasoning(text) => json!({ "kind": "reasoning", "text": text }),
                Item::Tool {
                    call_id,
                    name,
                    input,
                    ok,
                    output,
                } => {
                    json!({ "kind": "tool", "callId": call_id, "name": name, "input": input, "ok": ok, "output": output })
                }
                Item::Compact(text) => json!({ "kind": "compact", "text": text }),
                Item::Note(text) => json!({ "kind": "note", "text": text }),
                Item::AgentNotice(n) => {
                    json!({ "kind": "agent-notice", "agentId": n.agent_id, "type": n.kind, "description": n.description, "status": n.status, "stats": n.stats })
                }
            };
            transcript(&serde_json::from_value::<Vec<Message>>(a[0].clone()).unwrap())
                .into_iter()
                .map(item)
                .collect()
        });
    }
}
