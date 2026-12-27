//! Native tool deferral (Anthropic `defer_loading` + `tool_reference`), where the model takes it.
//!
//! Loading a deferred tool used to add it to the request's tool list. Claude caches tools first, so every
//! load re-wrote the whole prompt to the cache, and dropped the thinking bound to the tool list above it.
//!
//! Here every deferred tool is declared from the first request with `defer_loading: true` and stays so;
//! tool_search loads one by returning a `tool_reference` to it. The tool list never changes, and neither does
//! anything before the result.
//!
//! History keeps the text result (`Tools loaded: a, b` + descriptions): resume, compaction, the transcript
//! and the non-native path read it. The references are rebuilt from that line on every request, the same
//! bytes each time, so the cached prefix holds.

use super::errors::tool_error_text;
use super::loaded::{LOADED_PREFIX, loaded_names, loaded_prefix_of};
use crate::messages::{first_line, results};
use ot_llm::message::{Content, Message, Part, Role, ToolOutput};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Tools whose result announces loads on its first line.
const SEARCH: &str = "tool_search";
const SKILL: &str = "load_skill";

fn reference(name: &str) -> Value {
    json!({ "type": "custom", "providerOptions": { "anthropic": { "type": "tool-reference", "toolName": name } } })
}

fn reference_name(item: &Value) -> Option<&str> {
    let own = item
        .pointer("/providerOptions/anthropic")
        .filter(|_| item["type"] == "custom")?;
    own["toolName"]
        .as_str()
        .filter(|_| own["type"] == "tool-reference")
}

/// What the model reads in place of a skill's `Tools loaded:` line: here load_skill loads nothing.
fn skill_tools_note(names: &[String]) -> String {
    format!(
        "Deferred tools this skill uses: {}. Load them with tool_search \"select:{}\" before calling them.",
        names.join(", "),
        names.join(",")
    )
}

/// The error a deferred tool answers when the model calls it before anything loaded it (it saw the name, not
/// the schema): it does not run, and the request turns this result into a `tool_reference` to it, so the call
/// itself loads the tool and the model calls again knowing its parameters.
pub fn not_loaded_yet(name: &str) -> String {
    format!(
        "{LOADED_PREFIX}{name}\nIt was not loaded, so it did not run; it is loaded now: make the same call again."
    )
}

/// Deferred tools some result in the conversation has loaded.
pub fn referenced_tools(messages: &[Message]) -> HashSet<String> {
    let mut names = HashSet::new();
    for result in messages.iter().filter(|m| m.role == Role::Tool).flat_map(results) {
        match &result.output {
            Some(ToolOutput::Content { value }) => {
                names.extend(value.iter().filter_map(reference_name).map(str::to_owned));
            }
            Some(ToolOutput::Text { value }) if result.tool_name == SEARCH => {
                names.extend(loaded_names(first_line(value)).map(str::to_owned));
            }
            Some(ToolOutput::ErrorText { value }) => {
                names.extend(loaded_names(first_line(&tool_error_text(value))).map(str::to_owned));
            }
            _ => {}
        }
    }
    names
}

/// The request's messages with tool_search results as `tool_reference` blocks, and load_skill's loaded line
/// as a note to load them: a tool_result holding references must hold nothing else. `deferred`: the tools
/// declared with `defer_loading`; the model already has any other.
pub fn native_tool_results(messages: &mut [Message], deferred: &HashSet<String>) {
    let named = |line: &str| -> Vec<String> {
        loaded_names(line)
            .filter(|n| deferred.contains(*n))
            .map(str::to_owned)
            .collect()
    };
    let references = |names: Vec<String>| {
        let value = names.iter().map(|n| reference(n)).collect();
        (!names.is_empty()).then_some(ToolOutput::Content { value })
    };
    for message in messages.iter_mut().filter(|m| m.role == Role::Tool) {
        let Content::Parts(parts) = &mut message.content else {
            continue;
        };
        for part in parts {
            let Part::ToolResult(result) = part else { continue };
            let new = match &result.output {
                // A not-loaded-yet error (any tool, or an older session's repair error).
                Some(ToolOutput::ErrorText { value }) => {
                    references(named(first_line(&tool_error_text(value))))
                }
                Some(ToolOutput::Text { value }) if result.tool_name == SEARCH => {
                    references(named(first_line(value)))
                }
                Some(ToolOutput::Text { value }) if result.tool_name == SKILL => {
                    let (line, rest) = value.split_once('\n').unwrap_or((value, ""));
                    loaded_prefix_of(line).map(|_| {
                        let names = named(line);
                        if names.is_empty() {
                            ToolOutput::text(rest)
                        } else {
                            ToolOutput::text(format!("{}\n{rest}", skill_tools_note(&names)))
                        }
                    })
                }
                _ => None,
            };
            if let Some(new) = new {
                result.output = Some(new);
            }
        }
    }
}

/// Claude's thinking saved by OpenRouter's Chat Completions format, sent again through the Messages API: until
/// 0.6.0 a reasoning part was stored with `openrouter.reasoning_details`; the Messages API reads
/// `anthropic.signature` / `redactedData` and drops a part without them. The signature is copied over on every
/// request, the same bytes each time. Only Claude's: after a switch of model the history also holds what Gemini or
/// GPT signed.
pub fn carry_reasoning_signatures(messages: &mut [Message]) {
    use ot_llm::message::option;
    let signature = |options: Option<&ot_llm::Options>| -> Option<(&'static str, Value)> {
        let details = option(options, "openrouter", "reasoning_details")?.as_array()?;
        let find = |kind: &str, key: &str| {
            let claude = |d: &Value| d["format"].as_str().is_none_or(|f| f.starts_with("anthropic"));
            let of =
                |d: &&Value| claude(d) && d["type"] == kind && d[key].as_str().is_some_and(|s| !s.is_empty());
            details.iter().find(of).map(|d| d[key].clone())
        };
        let text = find("reasoning.text", "signature").map(|s| ("signature", s));
        text.or_else(|| Some(("redactedData", find("reasoning.encrypted", "data")?)))
    };
    for message in messages.iter_mut().filter(|m| m.role == Role::Assistant) {
        let level = signature(message.provider_options.as_ref());
        let Content::Parts(parts) = &mut message.content else {
            continue;
        };
        for part in parts {
            let Part::Reasoning(part) = part else { continue };
            let own = part.provider_options.as_ref();
            let has = |key: &str| option(own, "anthropic", key).is_some_and(|v| v != "");
            if has("signature") || has("redactedData") {
                continue;
            }
            if let Some((key, value)) = signature(own).or_else(|| level.clone()) {
                let options = part.provider_options.get_or_insert_default();
                let anthropic = options.entry("anthropic").or_insert_with(|| json!({}));
                anthropic[key] = value;
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn only_claudes_own_signature() {
        let carried = |format: Value| {
            let detail =
                json!({ "type": "reasoning.text", "text": "Nghĩ", "signature": "S", "format": format });
            let mut messages: Vec<Message> = serde_json::from_value(json!([{ "role": "assistant", "content": [
                { "type": "reasoning", "text": "Nghĩ", "providerOptions": { "openrouter": { "reasoning_details": [detail] } } },
            ] }]))
            .unwrap();
            carry_reasoning_signatures(&mut messages);
            json!(messages)[0]["content"][0]["providerOptions"]["anthropic"]["signature"] == "S"
        };
        assert!(carried(json!("anthropic-claude-v1")) && carried(Value::Null));
        assert!(!carried(json!("google-gemini-v1")) && !carried(json!("openai-responses-v1")));
    }

    #[test]
    fn as_before() {
        let module = "core/tools/native-deferral";
        let messages = |v: &Value| serde_json::from_value::<Vec<Message>>(v.clone()).unwrap();
        check_plain(module, "nativeToolResults", |a| {
            let mut messages = messages(&a[0]);
            native_tool_results(&mut messages, &serde_json::from_value(a[1].clone()).unwrap());
            json!(messages)
        });
        check_plain(module, "notLoadedYet", |a| {
            not_loaded_yet(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "skillToolsNote", |a| {
            skill_tools_note(&serde_json::from_value::<Vec<String>>(a[0].clone()).unwrap()).into()
        });
        for case in ot_golden::calls(module, "referencedTools") {
            let want: HashSet<String> =
                serde_json::from_value(ot_golden::plain(&case.outcome.unwrap())).unwrap();
            assert_eq!(
                referenced_tools(&messages(&ot_golden::plain(&case.args[0]))),
                want
            );
        }
        check_plain("core/reasoning-carry", "carryReasoningSignatures", |a| {
            let mut messages = messages(&a[0]);
            carry_reasoning_signatures(&mut messages);
            json!(messages)
        });
    }
}
