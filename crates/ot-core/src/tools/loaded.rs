//! Deferred tools the conversation has made callable. Derived from history alone, so resumed sessions
//! recover it and the set only grows: a tool that appears in history is always declared again.

use super::errors::tool_error_text;
use crate::compact_marker::{compact_carry, is_compact_marker};
use crate::messages::{calls, first_line, output_text, results};
use indexmap::IndexSet;
use ot_llm::message::{Content, Message, ToolOutput};

/// First words of the line that announces loaded tools, on the first line of a loader's result.
pub const LOADED_PREFIX: &str = "Tools loaded: ";
/// The same line before 20/11/2026: saved sessions and compact markers still hold it.
const LEGACY_LOADED_PREFIX: &str = "Đã nạp tool: ";

/// The loaded-tools prefix `line` starts with, in either language.
pub fn loaded_prefix_of(line: &str) -> Option<&'static str> {
    [LOADED_PREFIX, LEGACY_LOADED_PREFIX]
        .into_iter()
        .find(|p| line.starts_with(p))
}

/// The tools a `Tools loaded:` line names.
pub fn loaded_names(line: &str) -> impl Iterator<Item = &str> {
    let list = loaded_prefix_of(line).map_or("", |prefix| &line[prefix.len()..]);
    list.split(',').map(str::trim).filter(|n| !n.is_empty())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Activation<'a> {
    /// Tools that become callable once any message names them.
    pub on_mention: &'a [String],
    /// Tools this turn makes callable up front, counted from message `preload_at`: the turn's user message.
    pub preload: &'a [String],
    pub preload_at: Option<usize>,
}

pub fn loaded_tools(messages: &[Message]) -> Vec<String> {
    activation_order(messages, Activation::default())
}

/// Every tool the conversation has made callable, in the order it first became so. A function of the
/// messages alone: a later step or turn only adds messages, so it only appends — the order the tools are
/// sent in, and with it the provider's prompt cache, never moves.
pub fn activation_order(messages: &[Message], opts: Activation) -> Vec<String> {
    let mut seen: IndexSet<String> = IndexSet::new();
    for (index, message) in messages.iter().enumerate() {
        if opts.preload_at == Some(index) {
            seen.extend(opts.preload.iter().cloned());
        }
        // A compacted history starts with a marker listing what the summarized head had loaded.
        if is_compact_marker(message) {
            seen.extend(compact_carry(message).tools);
        }
        read_parts(message, &mut seen);
        let missing: Vec<&String> = opts.on_mention.iter().filter(|n| !seen.contains(*n)).collect();
        if !missing.is_empty() {
            let text = match &message.content {
                Content::Text(text) => text.clone(),
                Content::Parts(parts) => serde_json::to_string(parts).unwrap_or_default(),
            };
            seen.extend(missing.into_iter().filter(|n| text.contains(n.as_str())).cloned());
        }
    }
    if opts.preload_at.is_some_and(|at| at >= messages.len()) {
        seen.extend(opts.preload.iter().cloned());
    }
    seen.into_iter().collect()
}

fn read_parts(message: &Message, seen: &mut IndexSet<String>) {
    for call in calls(message).filter(|c| !c.tool_name.is_empty()) {
        seen.insert(call.tool_name.clone());
        // A spawned subagent can be messaged or stopped.
        if call.tool_name == "spawn_subagent" {
            seen.extend(["send_message", "stop_agent"].map(str::to_owned));
        }
    }
    for result in results(message).filter(|r| !r.tool_name.is_empty()) {
        // A loader's result, or the error for a deferred tool called before it was loaded, which loads it.
        let text = match &result.output {
            Some(ToolOutput::ErrorText { value }) => tool_error_text(value),
            output if matches!(result.tool_name.as_str(), "tool_search" | "load_skill") => {
                output_text(output.as_ref()).to_owned()
            }
            _ => continue,
        };
        seen.extend(loaded_names(first_line(&text)).map(str::to_owned));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        let messages = |v: &Value| serde_json::from_value::<Vec<Message>>(v.clone()).unwrap();
        check_plain("core/tools/loaded", "loadedTools", |a| {
            json!(loaded_tools(&messages(&a[0])))
        });
        check_plain("core/tools/loaded", "activationOrder", |a| {
            let opts = a.get(1).cloned().unwrap_or_default();
            let list =
                |key: &str| serde_json::from_value::<Vec<String>>(opts[key].clone()).unwrap_or_default();
            let (on_mention, preload) = (list("onMention"), list("preload"));
            let preload_at = opts["preloadAt"].as_u64().map(|n| n as usize);
            json!(activation_order(
                &messages(&a[0]),
                Activation {
                    on_mention: &on_mention,
                    preload: &preload,
                    preload_at
                }
            ))
        });
    }
}
