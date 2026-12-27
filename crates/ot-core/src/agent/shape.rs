//! The messages of a request, and what a turn leaves in history.

use crate::ablation::Ablations;
use crate::memory::cards;
use crate::mentions::is_attachment;
use crate::messages::{calls, parts};
use crate::reminder::{REMINDER_TAG, remind};
use crate::tools::def::Image;
use crate::tools::todos::{TODO_WRITE, TodoStatus, current_todos};
use crate::turn::markup::strip_markup;
use crate::turn::stop_gate::strip_echoes;
use indexmap::IndexSet;
use ot_llm::message::{Content, FilePart, Message, Options, Part, Role};
use serde_json::{Map, Value, json};

/// Sent after each round of tool results, never stored: weak models drift to one call per step and lose the
/// formatting rules once tool output piles up. It sits at the very end of the request, so the cached prefix
/// is unchanged.
const TOOL_NUDGE: &str = "If you still need data, call every independent tool at once. When answering: absolute dates, one unit per column, row counts matching the text, a source for every figure.";

/// Model steps since the last todo_write call: past this, the list is likely behind.
const TODO_BEHIND_STEPS: usize = 2;

/// The nudge, plus the open todo items when there are any. The status update rides on the next round of tool
/// calls, and the answering step closes the list itself.
fn tool_nudge(messages: &[Message]) -> String {
    let mut open = current_todos(messages);
    open.retain(|t| t.status.is_open());
    if open.is_empty() {
        return remind(TOOL_NUDGE);
    }
    let items: Vec<String> = open
        .iter()
        .map(|t| format!("{} {}", t.status.mark(), t.content))
        .collect();
    let since = messages
        .iter()
        .rev()
        .take_while(|m| m.role != Role::User)
        .filter(|m| m.role == Role::Assistant)
        .take_while(|m| !calls(m).any(|c| c.tool_name == TODO_WRITE))
        .count();
    let running = open.iter().find(|t| t.status == TodoStatus::InProgress);
    let behind = running.filter(|_| since >= TODO_BEHIND_STEPS).map(|t| {
        format!("\nThe list has not been updated for {since} steps: if the data for \"{}\" is already above, mark it completed now.", t.content)
    });
    remind(&format!(
        "{TOOL_NUDGE}\nOpen tasks:\n{}{}\nUpdate their status with todo_write in the SAME round as the next tools. When writing the final answer, call todo_write to close the list in that same step.",
        items.join("\n"),
        behind.unwrap_or_default()
    ))
}

/// What follows a round of tool results, less what an eval switched off.
pub fn step_nudge(messages: &[Message], off: &Ablations) -> Option<String> {
    if off.has("tool-nudge") {
        return None;
    }
    Some(if off.has("todo-nudge") {
        remind(TOOL_NUDGE)
    } else {
        tool_nudge(messages)
    })
}

/// The nudge as the request's last user words: joined onto the user message it ends with (two user messages
/// in a row are rejected or mishandled by some providers), else a new message.
pub fn with_nudge(mut messages: Vec<Message>, text: &str) -> Vec<Message> {
    match messages.last_mut().filter(|m| m.role == Role::User) {
        Some(last) => {
            let mut parts = last.as_parts();
            parts.push(Part::text(text));
            last.content = Content::Parts(parts);
        }
        None => messages.push(Message::user(text)),
    }
    messages
}

/// The per-request context in front of the first user message, not a message of its own.
pub fn with_context(mut messages: Vec<Message>, context: Option<&str>) -> Vec<Message> {
    let first = messages.iter_mut().find(|m| m.role == Role::User);
    if let (Some(context), Some(first)) = (context.filter(|c| !c.is_empty()), first) {
        let mut parts = first.as_parts();
        parts.insert(0, Part::text(context));
        first.content = Content::Parts(parts);
    }
    messages
}

/// The user message as stored in history: the reminder block, what the user typed, the @-attached files, then
/// the images (the `[Image #N]` labels refer to them).
pub fn user_message(input: &str, reminders: &[String], images: &[Image], attachments: &[String]) -> Message {
    if reminders.is_empty() && images.is_empty() && attachments.is_empty() {
        return Message::user(input);
    }
    let reminder = (!reminders.is_empty()).then(|| Part::text(remind(&reminders.join("\n\n"))));
    let file = |i: &Image| {
        Part::File(FilePart {
            data: i.data.clone().into(),
            media_type: i.media_type.clone(),
            filename: None,
            provider_options: None,
            extra: Map::new(),
        })
    };
    let parts = reminder
        .into_iter()
        .chain([Part::text(input)])
        .chain(attachments.iter().map(Part::text))
        .chain(images.iter().map(file));
    Message::parts(Role::User, parts.collect())
}

fn is_reminder(text: &str) -> bool {
    text.strip_prefix('<')
        .and_then(|t| t.strip_prefix(REMINDER_TAG))
        .is_some_and(|t| t.starts_with('>'))
}

/// What the user typed, without reminder blocks or attached files: a file's content is not the user's.
pub fn visible_user_text(message: &Message) -> String {
    if message.role != Role::User {
        return String::new();
    }
    match &message.content {
        Content::Text(text) if is_reminder(text) => String::new(),
        Content::Text(text) => text.clone(),
        Content::Parts(parts) => {
            let typed = parts.iter().filter_map(|p| match p {
                Part::Text(t) if !is_reminder(&t.text) && !is_attachment(&t.text) => Some(t.text.as_str()),
                _ => None,
            });
            typed.collect::<Vec<_>>().join("\n")
        }
    }
}

/// Body of the last `<id>` block sent inside a reminder. Reminders that only go out when they change compare
/// against it.
pub fn last_reminder<'a>(history: &'a [Message], id: &str) -> Option<&'a str> {
    let (open, close) = (format!("<{id}>\n"), format!("\n</{id}>"));
    let users = history.iter().rev().filter(|m| m.role == Role::User);
    users.flat_map(parts).find_map(|part| {
        let Part::Text(t) = part else { return None };
        let start = t.text.find(&open).filter(|_| is_reminder(&t.text))? + open.len();
        // The body may be empty: its closing line then starts with the opening one's line break.
        let end = t.text[start - 1..].find(&close)? + start - 1;
        Some(t.text.get(start..end).unwrap_or_default())
    })
}

fn role_at(messages: &[Message], role: Role) -> Option<usize> {
    messages.iter().rposition(|m| m.role == role)
}

/// A recovered run's broken final step leaves history: its text (empty, only echoed todo lines, a draft,
/// invented figures) is dropped, and the message with it unless it carries tool calls. The step may end on
/// its own tool results (a closing todo_write): they stay. The answer that follows takes its place.
pub fn drop_final_text(mut messages: Vec<Message>) -> Vec<Message> {
    let Some(at) = role_at(&messages, Role::Assistant) else {
        return messages;
    };
    if messages[at + 1..].iter().any(|m| m.role != Role::Tool) {
        return messages;
    }
    let mut rest = messages[at].as_parts();
    rest.retain(|p| !matches!(p, Part::Text(_)));
    if rest.iter().any(|p| matches!(p, Part::ToolCall(_))) {
        messages[at].content = Content::Parts(rest);
    } else {
        messages.remove(at);
    }
    messages
}

/// How many of a run's last model requests lose their text in [`drop_final_text`], so a UI takes as many off
/// the screen: 2 when the last request wrote no message at all, so the text dropped is the one written
/// beside the tool calls of the request before it.
pub fn dropped_requests(response: &[Message], requests: usize) -> u8 {
    let Some(at) = role_at(response, Role::Assistant) else {
        return 1;
    };
    let answers = response.iter().filter(|m| m.role == Role::Assistant).count();
    let tail = &response[at + 1..];
    if requests > answers && !tail.is_empty() && tail.iter().all(|m| m.role == Role::Tool) {
        2
    } else {
        1
    }
}

/// A cut answer and its continuation become one assistant message.
pub fn continue_answer(mut kept: Vec<Message>, more: &[Message]) -> Vec<Message> {
    let both = kept
        .last_mut()
        .filter(|m| m.role == Role::Assistant)
        .zip(more.first());
    let Some((prev, next)) = both.filter(|(_, next)| next.role == Role::Assistant) else {
        kept.extend_from_slice(more);
        return kept;
    };
    let mut joined: Vec<Part> = Vec::new();
    for part in prev.as_parts().into_iter().chain(next.as_parts()) {
        match (joined.last_mut(), part) {
            (Some(Part::Text(tail)), Part::Text(part)) => tail.text.push_str(&part.text),
            (_, part) => joined.push(part),
        }
    }
    prev.content = Content::Parts(joined);
    kept.extend_from_slice(&more[1..]);
    kept
}

/// Echoed todo status lines and harness markup out of every assistant text. A message left with nothing but
/// thoughts goes. `tags` collects the markup removed; none keeps the markup.
pub fn strip_echo_messages(
    messages: Vec<Message>,
    echoes: bool,
    mut tags: Option<&mut IndexSet<String>>,
) -> Vec<Message> {
    let mut clean = |text: &str| {
        let mut out = text.to_owned();
        if let Some(tags) = tags.as_deref_mut() {
            let (stripped, found) = strip_markup(&out);
            tags.extend(found);
            out = stripped;
        }
        if echoes { strip_echoes(&out, false) } else { out }
    };
    let mut out = Vec::with_capacity(messages.len());
    for mut message in messages {
        let keep = match &mut message.content {
            _ if message.role != Role::Assistant => true,
            Content::Text(text) => {
                let new = clean(text);
                let keep = new == *text || !new.is_empty();
                *text = new;
                keep
            }
            Content::Parts(parts) => {
                let mut changed = false;
                parts.retain_mut(|part| {
                    let Part::Text(t) = part else { return true };
                    let new = clean(&t.text);
                    if new == t.text {
                        return true;
                    }
                    changed = true;
                    t.text = new;
                    !t.text.is_empty()
                });
                !changed || parts.iter().any(|p| !matches!(p, Part::Reasoning(_)))
            }
        };
        if keep {
            out.push(message);
        }
    }
    out
}

/// Text of an unfinished turn, as it may stay.
pub fn cut_messages(messages: Vec<Message>, tags: Option<&mut IndexSet<String>>) -> Vec<Message> {
    let messages = if tags.is_some() {
        strip_echo_messages(messages, false, tags)
    } else {
        messages
    };
    cards::strip_card_messages(messages).0
}

/// Messages that carry an Anthropic cache breakpoint: the last two. With the system prompt that is 3 of the 4
/// allowed.
const CACHED_TAIL_MESSAGES: usize = 2;

fn unmark(options: &mut Option<Options>) {
    if let Some(Value::Object(anthropic)) = options.as_mut().and_then(|o| o.get_mut("anthropic")) {
        anthropic.shift_remove("cacheControl");
    }
}

fn mark(options: &mut Option<Options>) {
    let anthropic = options
        .get_or_insert_default()
        .entry("anthropic")
        .or_insert_with(|| json!({}));
    if !anthropic.is_object() {
        *anthropic = json!({});
    }
    anthropic["cacheControl"] = json!({ "type": "ephemeral" });
}

fn options_of(part: &mut Part) -> Option<&mut Option<Options>> {
    Some(match part {
        Part::Text(p) | Part::Reasoning(p) => &mut p.provider_options,
        Part::Image(p) => &mut p.provider_options,
        Part::File(p) => &mut p.provider_options,
        Part::ToolCall(p) => &mut p.provider_options,
        Part::ToolResult(p) => &mut p.provider_options,
        Part::Other(_) => return None,
    })
}

/// Anthropic cache breakpoints on the last messages of a request; marks an earlier step left on older ones
/// come off, so a request never holds more than Anthropic allows. A tool message is marked on its last
/// result: a message-level mark is copied onto every result by OpenRouter, and 7 parallel calls then made 9
/// breakpoints.
pub fn mark_cache(messages: &mut [Message]) {
    mark_last(messages, CACHED_TAIL_MESSAGES);
}

fn mark_last(messages: &mut [Message], count: usize) {
    let from = messages.len().saturating_sub(count);
    for (i, message) in messages
        .iter_mut()
        .enumerate()
        .filter(|(_, m)| m.role != Role::System)
    {
        unmark(&mut message.provider_options);
        let tool = message.role == Role::Tool;
        let Content::Parts(parts) = &mut message.content else {
            if i >= from {
                mark(&mut message.provider_options);
            }
            continue;
        };
        parts.iter_mut().filter_map(options_of).for_each(unmark);
        if i >= from {
            match parts.last_mut().filter(|_| tool).and_then(options_of) {
                Some(options) => mark(options),
                None => mark(&mut message.provider_options),
            }
        }
    }
}

/// The system prompt as the request's first message.
pub fn system_message(text: &str, cached: bool) -> Message {
    let mut message = Message::system(text);
    if cached {
        mark(&mut message.provider_options);
    }
    message
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    const MODULE: &str = "core/agent";

    fn messages(v: &Value) -> Vec<Message> {
        serde_json::from_value(v.clone()).unwrap()
    }

    fn strings(v: Option<&Value>) -> Vec<String> {
        v.and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }

    #[test]
    fn requests_as_before() {
        check_plain(MODULE, "toolNudge", |a| tool_nudge(&messages(&a[0])).into());
        check_plain(MODULE, "withNudge", |a| {
            json!(with_nudge(messages(&a[0]), a[1].as_str().unwrap()))
        });
        check_plain(MODULE, "withContext", |a| {
            json!(with_context(messages(&a[0]), a.get(1).and_then(Value::as_str)))
        });
        check_plain(MODULE, "userMessage", |a| {
            let images = a.get(2).and_then(Value::as_array).cloned().unwrap_or_default();
            let text = |v: &Value| v.as_str().unwrap().to_owned();
            let images: Vec<Image> = images
                .iter()
                .map(|i| Image {
                    data: text(&i["data"]),
                    media_type: text(&i["mediaType"]),
                })
                .collect();
            json!(user_message(
                a[0].as_str().unwrap(),
                &strings(a.get(1)),
                &images,
                &strings(a.get(3))
            ))
        });
        check_plain(MODULE, "visibleUserText", |a| {
            visible_user_text(&serde_json::from_value(a[0].clone()).unwrap()).into()
        });
        check_plain(MODULE, "lastReminder", |a| {
            last_reminder(&messages(&a[0]), a[1].as_str().unwrap()).into()
        });
        check_plain(MODULE, "withCacheMarks", |a| {
            let mut messages = messages(&a[0]);
            mark_last(
                &mut messages,
                a.get(1)
                    .and_then(Value::as_u64)
                    .map_or(CACHED_TAIL_MESSAGES, |n| n as usize),
            );
            json!(messages)
        });
    }

    #[test]
    fn answers_as_before() {
        check_plain(MODULE, "dropFinalText", |a| {
            json!(drop_final_text(messages(&a[0])))
        });
        check_plain(MODULE, "droppedRequests", |a| {
            dropped_requests(&messages(&a[0]), a[1].as_u64().unwrap() as usize).into()
        });
        check_plain(MODULE, "continueAnswer", |a| {
            json!(continue_answer(messages(&a[0]), &messages(&a[1])))
        });
        check_plain(MODULE, "stripEchoMessages", |a| {
            let on = |key: &str| a.get(1).is_none_or(|o| o[key] != false);
            let mut tags = IndexSet::new();
            json!(strip_echo_messages(
                messages(&a[0]),
                on("echoes"),
                on("markup").then_some(&mut tags)
            ))
        });
    }
}
