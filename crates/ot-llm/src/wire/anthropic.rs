//! Anthropic Messages, also as OpenRouter serves it.

use super::gemini::media_of;
use super::{Endpoint, Parser, PendingCall, finish, number, str_at, u64_at};
use crate::error::ModelError;
use crate::message::{Media, Message, Options, Part, Role, Source, ToolOutput, ToolResult, option};
use crate::providers::supports_native_deferral;
use crate::request::{Event, FinishReason, Request, ToolChoice, Usage, meta, put};
use ot_base::re;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// max_tokens for OpenRouter when neither the caller nor the catalog gives one (the field is required).
const OPENROUTER_MAX_TOKENS: u64 = 32_000;
/// The API refuses a fifth.
const MAX_CACHE_MARKS: usize = 4;

/// Output limit of a Claude model by its id, and whether we know the id.
fn output_limit(model: &str) -> (u64, bool) {
    if re!(
        r"claude-(opus|sonnet)-4-6|claude-opus-4-[78]|claude-(opus|sonnet)-5|claude-haiku-5-5|claude-fable-5"
    )
    .is_match(model)
    {
        (128_000, true)
    } else if re!(r"claude-(opus|sonnet|haiku)-4-5|claude-sonnet-4").is_match(model) {
        (64_000, true)
    } else if model.contains("claude-opus-4") {
        (32_000, true)
    } else if model.contains("claude-3-haiku") {
        (4_096, true)
    } else {
        (if model.contains("claude-") { 128_000 } else { 4_096 }, false)
    }
}

/// Newer models answer 400 to a temperature.
fn rejects_sampling(model: &str) -> bool {
    model.contains("claude-")
        && !re!(r"claude-3|claude-(opus|sonnet|haiku)-4-[0-6](?-u:\b)|claude-(opus|sonnet|haiku)-4-20")
            .is_match(model)
}

/// Newer models take strict tools and native structured output.
fn structured(model: &str) -> bool {
    supports_native_deferral(model) || re!(r"claude-(opus-4-1|haiku-4-5)").is_match(model)
}

pub(super) fn betas(at: &Endpoint, request: &Request) -> Vec<&'static str> {
    let mut betas = Vec::new();
    if !request.tools.is_empty() && structured(at.model) {
        betas.push("structured-outputs-2025-11-13");
    }
    let pdf = |m: &Message| {
        m.as_parts()
            .iter()
            .filter_map(Part::media)
            .any(|m| m.media_type == "application/pdf")
    };
    if request.messages.iter().any(pdf) {
        betas.push("pdfs-2024-09-25");
    }
    betas
}

pub(super) fn body(at: &Endpoint, request: &Request) -> Value {
    let mut marks = Marks(0);
    let own = request.options.get("anthropic");
    let setting = |key: &str| own.and_then(|o| o.get(key)).filter(|v| !v.is_null()).cloned();
    let mut body = Map::new();
    body.insert("model".into(), at.model.into());
    body.insert(
        "max_tokens".into(),
        max_tokens(at, request.max_output_tokens).into(),
    );
    if !rejects_sampling(at.model) {
        put(&mut body, "temperature", request.temperature.map(number));
    }
    put(&mut body, "thinking", setting("thinking"));
    put(
        &mut body,
        "output_config",
        setting("effort").map(|effort| json!({ "effort": effort })),
    );

    // Tools first: the API caches in the order tools, system, messages.
    let mut tools: Vec<Value> = request
        .tools
        .iter()
        .map(|t| {
            let mut out = json!({
                "name": t.name,
                "description": t.description,
                "input_schema": t.input_schema,
                "eager_input_streaming": true,
            });
            if let Some(defer) = option(Some(&t.options), "anthropic", "deferLoading") {
                out["defer_loading"] = defer.clone();
            }
            marks.put(&mut out, Some(&t.options));
            out
        })
        .collect();
    tools.extend(request.provider_tools.iter().cloned());

    let leading = request
        .messages
        .iter()
        .take_while(|m| m.role == Role::System)
        .count();
    let (system, rest) = request.messages.split_at(leading);
    if !system.is_empty() {
        let blocks: Vec<Value> = system
            .iter()
            .map(|m| {
                let mut block = json!({ "type": "text", "text": m.text() });
                marks.put(&mut block, m.provider_options.as_ref());
                block
            })
            .collect();
        body.insert("system".into(), blocks.into());
    }
    body.insert("messages".into(), messages(rest, &mut marks).into());
    if !tools.is_empty() {
        body.insert("tools".into(), tools.into());
        let choice = request.tool_choice.as_ref().map(|choice| match choice {
            ToolChoice::Auto => json!({ "type": "auto" }),
            ToolChoice::None => json!({ "type": "none" }),
            ToolChoice::Required => json!({ "type": "any" }),
            ToolChoice::Tool(name) => json!({ "type": "tool", "name": name }),
        });
        put(&mut body, "tool_choice", choice);
    }
    if at.openrouter {
        put(&mut body, "provider", at.routing.cloned());
    }
    body.insert("stream".into(), true.into());
    body.into()
}

fn max_tokens(at: &Endpoint, asked: Option<u64>) -> u64 {
    let (limit, known) = output_limit(at.model);
    if at.openrouter {
        // OpenRouter's dotted ids match no known id; the catalog has the model's own limit.
        return match at.max_output {
            Some(limit) => asked.unwrap_or(limit).min(limit),
            None => asked.unwrap_or(if known { limit } else { OPENROUTER_MAX_TOKENS }),
        };
    }
    let wanted = asked.unwrap_or(limit);
    if known { wanted.min(limit) } else { wanted }
}

/// Counts the cache marks placed; those past the limit are left out rather than refused.
struct Marks(usize);

impl Marks {
    fn put(&mut self, block: &mut Value, options: Option<&Options>) {
        self.put_first(block, [options]);
    }

    fn put_first<'a>(&mut self, block: &mut Value, options: impl IntoIterator<Item = Option<&'a Options>>) {
        let mark = options.into_iter().find_map(|o| {
            option(o, "anthropic", "cacheControl").or_else(|| option(o, "anthropic", "cache_control"))
        });
        if let Some(mark) = mark
            && self.0 < MAX_CACHE_MARKS
        {
            self.0 += 1;
            block["cache_control"] = mark.clone();
        }
    }
}

fn messages(list: &[Message], marks: &mut Marks) -> Vec<Value> {
    let mut out: Vec<(&str, Vec<Value>)> = Vec::new();
    for (i, m) in list.iter().enumerate() {
        // Tool results are the user's turn, in one message with what the user says next.
        let role = if m.role == Role::Assistant {
            "assistant"
        } else {
            "user"
        };
        let ends_request = i + 1 == list.len();
        let blocks = blocks(m, ends_request, marks);
        match out.last_mut() {
            Some((last, into)) if *last == role => into.extend(blocks),
            _ => out.push((role, blocks)),
        }
    }
    out.into_iter()
        .filter(|(_, content)| !content.is_empty())
        .map(|(role, content)| json!({ "role": role, "content": content }))
        .collect()
}

fn blocks(m: &Message, ends_request: bool, marks: &mut Marks) -> Vec<Value> {
    let mut parts = m.as_parts();
    if m.role == Role::Assistant {
        parts.retain(|p| !matches!(p, Part::Text(t) if t.text.is_empty()));
    }
    let count = parts.len();
    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == count;
        let block = match part {
            // The API refuses a request that ends in assistant text with trailing space.
            Part::Text(t) if m.role == Role::Assistant && last && ends_request => {
                Some(json!({ "type": "text", "text": t.text.trim() }))
            }
            Part::Text(t) => Some(json!({ "type": "text", "text": t.text })),
            Part::Reasoning(t) => {
                // Sent back only with its signature, and never marked for the cache.
                let options = part.options();
                if let Some(signature) = option(options, "anthropic", "signature") {
                    out.push(json!({ "type": "thinking", "thinking": t.text, "signature": signature }));
                } else if let Some(data) = option(options, "anthropic", "redactedData") {
                    out.push(json!({ "type": "redacted_thinking", "data": data }));
                }
                continue;
            }
            Part::ToolCall(c) => {
                let input = match &c.input {
                    Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| json!({})),
                    Value::Null => json!({}),
                    input => input.clone(),
                };
                Some(json!({ "type": "tool_use", "id": c.tool_call_id, "name": c.tool_name, "input": input }))
            }
            Part::ToolResult(r) => Some(tool_result(r)),
            _ => part.media().map(|m| media(&m)),
        };
        if let Some(mut block) = block {
            marks.put_first(
                &mut block,
                [part.options(), m.provider_options.as_ref().filter(|_| last)],
            );
            out.push(block);
        }
    }
    out
}

fn media(media: &Media) -> Value {
    let kind = if media.is_image() { "image" } else { "document" };
    let source = match &media.source {
        Source::Data(data) => json!({ "type": "base64", "media_type": media.media_type, "data": data }),
        Source::Url(url) => json!({ "type": "url", "url": url }),
    };
    let mut out = json!({ "type": kind, "source": source });
    if let Some(name) = media.filename.as_ref().filter(|_| kind == "document") {
        out["title"] = name.as_str().into();
    }
    out
}

fn tool_result(r: &ToolResult) -> Value {
    let content: Value = match &r.output {
        Some(ToolOutput::Content { value }) => value
            .iter()
            .filter_map(|item| {
                if item["type"] == "text" {
                    return Some(json!({ "type": "text", "text": item["text"] }));
                }
                let own = item.pointer("/providerOptions/anthropic");
                if let Some(own) = own.filter(|o| o["type"] == "tool-reference") {
                    return Some(json!({ "type": "tool_reference", "tool_name": own["toolName"] }));
                }
                media_of(item).as_ref().map(media)
            })
            .collect(),
        output => output.as_ref().map(ToolOutput::flat).unwrap_or_default().into(),
    };
    let mut out = json!({ "type": "tool_result", "tool_use_id": r.tool_call_id, "content": content });
    if r.output.as_ref().is_some_and(ToolOutput::is_error) {
        out["is_error"] = true.into();
    }
    out
}

enum Block {
    Text,
    Reasoning(Options),
    Call(PendingCall),
}

#[derive(Default)]
pub(super) struct Stream {
    blocks: BTreeMap<u64, Block>,
    usage: Map<String, Value>,
    finish: Option<String>,
    /// `message_stop` came.
    ended: bool,
}

impl Stream {
    fn start(&mut self, index: u64, block: &Value, out: &mut Vec<Event>) {
        let id = index.to_string();
        let text = |key: &str| block[key].as_str().unwrap_or_default().to_owned();
        let opened = match block["type"].as_str() {
            Some("text") => {
                out.push(Event::TextStart { id: id.clone() });
                if !text("text").is_empty() {
                    out.push(Event::TextDelta {
                        id,
                        text: text("text"),
                    });
                }
                Block::Text
            }
            Some("thinking") => {
                out.push(Event::ReasoningStart { id: id.clone() });
                if !text("thinking").is_empty() {
                    out.push(Event::ReasoningDelta {
                        id,
                        text: text("thinking"),
                    });
                }
                Block::Reasoning(Map::new())
            }
            Some("redacted_thinking") => {
                out.push(Event::ReasoningStart { id });
                Block::Reasoning(meta("anthropic", [("redactedData", block["data"].clone())]))
            }
            Some("tool_use") => {
                let mut call = PendingCall::new(&text("id"), &text("name"));
                call.announce(out);
                if block["input"].as_object().is_some_and(|o| !o.is_empty()) {
                    call.input(&ot_base::js::stringify(&block["input"]), out);
                }
                Block::Call(call)
            }
            Some("web_search_tool_result") => {
                for page in block["content"].as_array().into_iter().flatten() {
                    if let Some(url) = page["url"].as_str() {
                        out.push(Event::Source {
                            url: url.into(),
                            title: page["title"].as_str().map(str::to_owned),
                        });
                    }
                }
                return;
            }
            _ => return,
        };
        self.blocks.insert(index, opened);
    }

    fn delta(&mut self, index: u64, delta: &Value, out: &mut Vec<Event>) {
        let id = index.to_string();
        let text = |key: &str| delta[key].as_str().unwrap_or_default().to_owned();
        match (delta["type"].as_str(), self.blocks.get_mut(&index)) {
            (Some("text_delta"), Some(Block::Text)) => out.push(Event::TextDelta {
                id,
                text: text("text"),
            }),
            (Some("thinking_delta"), Some(Block::Reasoning(_))) => {
                out.push(Event::ReasoningDelta {
                    id,
                    text: text("thinking"),
                });
            }
            (Some("signature_delta"), Some(Block::Reasoning(own))) => {
                *own = meta("anthropic", [("signature", delta["signature"].clone())]);
            }
            (Some("input_json_delta"), Some(Block::Call(call))) => call.input(&text("partial_json"), out),
            _ => {}
        }
    }

    fn stop(&mut self, index: u64, out: &mut Vec<Event>) {
        let id = index.to_string();
        match self.blocks.remove(&index) {
            Some(Block::Text) => out.push(Event::TextEnd { id, meta: Map::new() }),
            Some(Block::Reasoning(meta)) => out.push(Event::ReasoningEnd { id, meta }),
            Some(Block::Call(call)) => call.done(out),
            None => {}
        }
    }

    fn add_usage(&mut self, usage: &Value) {
        for (key, value) in usage.as_object().into_iter().flatten() {
            if !value.is_null() {
                self.usage.insert(key.clone(), value.clone());
            }
        }
    }
}

impl Parser for Stream {
    fn event(&mut self, value: &Value, out: &mut Vec<Event>) -> Result<(), ModelError> {
        let index = u64_at(value, "/index").unwrap_or(0);
        match value["type"].as_str() {
            Some("message_start") => self.add_usage(&value["message"]["usage"]),
            Some("content_block_start") => self.start(index, &value["content_block"], out),
            Some("content_block_delta") => self.delta(index, &value["delta"], out),
            Some("content_block_stop") => self.stop(index, out),
            Some("message_delta") => {
                self.add_usage(&value["usage"]);
                if let Some(reason) = str_at(value, "/delta/stop_reason") {
                    self.finish = Some(reason.into());
                }
            }
            Some("message_stop") => self.ended = true,
            Some("error") => return Err(ModelError::from_event(value)),
            _ => {}
        }
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<Event>) -> Result<(), ModelError> {
        if self.finish.is_none() && !self.ended {
            return Err(ModelError::new(
                "network error: the reply ended before it was complete",
            ));
        }
        for index in self.blocks.keys().copied().collect::<Vec<_>>() {
            self.stop(index, out);
        }
        let reason = match self.finish.as_deref() {
            Some("end_turn" | "stop_sequence" | "pause_turn") => FinishReason::Stop,
            Some("tool_use") => FinishReason::ToolCalls,
            Some("max_tokens" | "model_context_window_exceeded") => FinishReason::Length,
            Some("refusal") => FinishReason::ContentFilter,
            _ => FinishReason::Other,
        };
        let raw = Value::Object(std::mem::take(&mut self.usage));
        let count = |key: &str| u64_at(&raw, key).unwrap_or(0);
        let (plain, output) = (count("/input_tokens"), count("/output_tokens"));
        let (read, write) = (
            count("/cache_read_input_tokens"),
            count("/cache_creation_input_tokens"),
        );
        let reasoning = u64_at(&raw, "/output_tokens_details/thinking_tokens");
        let usage = Usage {
            input: Some(plain + read + write),
            no_cache: Some(plain),
            cache_read: Some(read),
            cache_write: Some(write),
            output: Some(output),
            text: reasoning.map(|r| output.saturating_sub(r)),
            reasoning,
            raw: Some(raw),
        };
        out.push(finish(reason, self.finish.clone(), usage, Map::new()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limits and rules of @ai-sdk/anthropic 0.7.0 shipped with.
    #[test]
    fn model_rules() {
        for (model, limit, rejects, known) in [
            ("claude-opus-5-5", 128_000, true, true),
            ("claude-sonnet-5", 128_000, true, true),
            ("claude-haiku-5-5", 128_000, true, true),
            ("claude-fable-5-2", 128_000, true, true),
            ("claude-opus-4-8", 128_000, true, true),
            ("claude-opus-4-7", 128_000, true, true),
            ("claude-opus-4-6", 128_000, false, true),
            ("claude-sonnet-4-6", 128_000, false, true),
            ("claude-opus-4-5-20251101", 64_000, false, true),
            ("claude-haiku-4-5", 64_000, false, true),
            ("claude-sonnet-4-5-20250929", 64_000, false, true),
            ("claude-opus-4-1-20250805", 32_000, false, true),
            ("claude-opus-4-0", 32_000, false, true),
            ("claude-opus-4-20250514", 32_000, false, true),
            ("claude-sonnet-4-0", 64_000, false, true),
            ("claude-sonnet-4-20250514", 64_000, false, true),
            ("claude-3-haiku-20240307", 4_096, false, true),
            ("claude-haiku-6", 128_000, true, false),
            ("foo", 4_096, false, false),
        ] {
            assert_eq!(
                (output_limit(model), rejects_sampling(model)),
                ((limit, known), rejects),
                "{model}"
            );
        }
    }
}
