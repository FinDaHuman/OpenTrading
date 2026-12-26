//! Past turns never end on a tool result in what is sent. A turn may stop right after a step that answered
//! and called a tool (answer + closing `todo_write`), so history holds assistant [answer, call] → tool →
//! next user message. Gemini gets the tool result and the new question in one user content and reads it as
//! "after the tool": it answered a new question with a fragment continuing its previous closing line.
//!
//! So the answer text of such a step moves after its tool results, unchanged. Only for the request: the
//! session file keeps the streamed order. Callers pass past turns only, never the running turn.

use crate::messages::parts;
use ot_llm::message::{Content, Message, Part, Role, TextPart};

pub fn answer_after_tools(messages: &[Message]) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::with_capacity(messages.len() + 1);
    for (i, message) in messages.iter().enumerate() {
        out.push(message.clone());
        let ends_turn =
            message.role == Role::Tool && messages.get(i + 1).is_none_or(|m| m.role == Role::User);
        let at = out.len().wrapping_sub(2);
        let Some(prev) = out.get_mut(at).filter(|m| ends_turn && m.role == Role::Assistant) else {
            continue;
        };
        let (text, rest): (Vec<Part>, Vec<Part>) = parts(prev)
            .iter()
            .cloned()
            .partition(|p| matches!(p, Part::Text(_)));
        let written = text
            .iter()
            .any(|p| matches!(p, Part::Text(t) if !t.text.trim().is_empty()));
        if !written || !rest.iter().any(|p| matches!(p, Part::ToolCall(_))) {
            continue;
        }
        prev.content = Content::Parts(rest);
        let moved = text.into_iter().map(|p| {
            if let Part::Text(t) = p {
                Part::Text(without_item(t))
            } else {
                p
            }
        });
        out.push(Message::parts(Role::Assistant, moved.collect()));
    }
    out
}

/// OpenAI's Responses API sends a text part with a stored item id as a reference to that item; moved away
/// from the items it came with, the reference may be refused. Without the id it is a plain message.
fn without_item(mut part: TextPart) -> TextPart {
    if let Some(options) = &mut part.provider_options
        && let Some(openai) = options.get_mut("openai").and_then(|o| o.as_object_mut())
        && openai.shift_remove("itemId").is_some()
    {
        if openai.is_empty() {
            options.shift_remove("openai");
        }
        if options.is_empty() {
            part.provider_options = None;
        }
    }
    part
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/loop/history-shape", "answerAfterTools", |a| {
            let messages: Vec<Message> = serde_json::from_value(a[0].clone()).unwrap();
            serde_json::to_value(answer_after_tools(&messages)).unwrap()
        });
    }
}
