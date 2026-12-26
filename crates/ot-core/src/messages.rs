//! Reading the parts of a conversation.

use ot_llm::message::{Content, Message, Part, Role, TextPart, ToolCall, ToolOutput, ToolResult};
use serde_json::Value;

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
