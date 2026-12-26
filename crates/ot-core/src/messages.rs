//! Reading the parts of a conversation.

use ot_llm::message::{Content, Message, Part, Role, TextPart, ToolCall, ToolOutput, ToolResult};
use serde_json::Value;
use std::collections::HashSet;

pub fn parts(message: &Message) -> &[Part] {
    match &message.content {
        Content::Text(_) => &[],
        Content::Parts(parts) => parts,
    }
}

pub fn calls(message: &Message) -> impl Iterator<Item = &ToolCall> {
    let assistant = message.role == Role::Assistant;
    parts(message)
        .iter()
        .filter_map(move |p| if let Part::ToolCall(c) = p { Some(c) } else { None })
        .filter(move |_| assistant)
}

pub fn results(message: &Message) -> impl Iterator<Item = &ToolResult> {
    parts(message).iter().filter_map(|p| {
        if let Part::ToolResult(r) = p {
            Some(r)
        } else {
            None
        }
    })
}

/// The first text a result holds: its whole text, or the first text part of a mixed one.
pub fn output_text(output: Option<&ToolOutput>) -> &str {
    match output {
        Some(ToolOutput::Text { value } | ToolOutput::ErrorText { value }) => value,
        Some(ToolOutput::Json { value } | ToolOutput::ErrorJson { value }) => {
            value.as_str().unwrap_or_default()
        }
        Some(ToolOutput::Content { value }) => value
            .iter()
            .find(|p| p["type"] == "text")
            .and_then(|p| p["text"].as_str())
            .unwrap_or_default(),
        _ => "",
    }
}

/// `output.value` as text: itself, or its JSON.
pub fn output_json(output: Option<&ToolOutput>) -> String {
    match output {
        Some(ToolOutput::Text { value } | ToolOutput::ErrorText { value }) => value.clone(),
        Some(
            ToolOutput::Json {
                value: Value::String(value),
            }
            | ToolOutput::ErrorJson {
                value: Value::String(value),
            },
        ) => value.clone(),
        Some(ToolOutput::Json { value } | ToolOutput::ErrorJson { value }) => ot_base::js::stringify(value),
        Some(ToolOutput::Content { value }) => ot_base::js::stringify(&Value::Array(value.clone())),
        _ => String::new(),
    }
}

/// Changes the text parts of a message; a part left empty by `change` goes.
pub fn edit_text(message: &Message, change: impl Fn(&str) -> String) -> Message {
    let mut out = message.clone();
    match &mut out.content {
        Content::Text(text) => *text = change(text),
        Content::Parts(parts) => {
            let edited = std::mem::take(parts).into_iter().filter_map(|part| match part {
                Part::Text(p) => {
                    let text = change(&p.text);
                    (text == p.text || !text.is_empty()).then(|| Part::Text(TextPart { text, ..p }))
                }
                part => Some(part),
            });
            *parts = edited.collect();
        }
    }
    out
}

pub fn first_line(text: &str) -> &str {
    text.split('\n').next().unwrap_or_default()
}

/// Every call must have exactly one result or providers reject the next request: an error result goes right
/// after a call left without one, and results whose call is missing are dropped. Returns how many calls were
/// closed. `reason` is what the model reads.
pub fn close_dangling_calls(messages: Vec<Message>, reason: &str) -> (Vec<Message>, usize) {
    let of = |role: Role| messages.iter().filter(move |m| m.role == role);
    let answered: HashSet<String> = of(Role::Tool)
        .flat_map(results)
        .map(|r| r.tool_call_id.clone())
        .collect();
    let called: HashSet<String> = of(Role::Assistant)
        .flat_map(calls)
        .map(|c| c.tool_call_id.clone())
        .collect();
    let mut closed = 0;
    let mut out = Vec::with_capacity(messages.len());
    for mut message in messages {
        if message.role == Role::Tool {
            if let Content::Parts(parts) = &mut message.content {
                parts.retain(|p| !matches!(p, Part::ToolResult(r) if !called.contains(&r.tool_call_id)));
                if parts.is_empty() {
                    continue;
                }
            }
            out.push(message);
            continue;
        }
        let left: Vec<Part> = calls(&message)
            .filter(|c| message.role == Role::Assistant && !answered.contains(&c.tool_call_id))
            .map(|c| {
                Part::ToolResult(ToolResult {
                    tool_call_id: c.tool_call_id.clone(),
                    tool_name: c.tool_name.clone(),
                    output: Some(ToolOutput::error(reason)),
                    ..ToolResult::default()
                })
            })
            .collect();
        out.push(message);
        if !left.is_empty() {
            closed += left.len();
            out.push(Message::parts(Role::Tool, left));
        }
    }
    (out, closed)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/session/store", "closeDanglingToolCalls", |a| {
            let reason = a.get(1).and_then(|r| r.as_str());
            let reason = reason.unwrap_or("Tool interrupted because the previous session ended midway.");
            let (messages, patched) =
                super::close_dangling_calls(serde_json::from_value(a[0].clone()).unwrap(), reason);
            serde_json::json!({ "messages": messages, "patched": patched })
        });
    }
}
