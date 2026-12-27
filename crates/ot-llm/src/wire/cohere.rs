//! Cohere v2 chat.

use super::{Blocks, Endpoint, Parser, PendingCall, arguments, finish, number, str_at, u64_at};
use crate::error::ModelError;
use crate::message::{Message, Part, Role, ToolOutput};
use crate::request::{Event, FinishReason, Request, ToolChoice, Usage, meta, put};
use serde_json::{Map, Value, json};

pub(super) fn body(at: &Endpoint, request: &Request) -> Value {
    let mut body = Map::new();
    body.insert("model".into(), at.model.into());
    put(&mut body, "max_tokens", request.max_output_tokens);
    put(&mut body, "temperature", request.temperature.map(number));
    body.insert(
        "messages".into(),
        request
            .messages
            .iter()
            .flat_map(message)
            .collect::<Vec<_>>()
            .into(),
    );
    let one = if let Some(ToolChoice::Tool(name)) = &request.tool_choice {
        Some(name)
    } else {
        None
    };
    let tools: Vec<Value> = request
        .tools
        .iter()
        .filter(|t| one.is_none_or(|name| *name == t.name))
        .map(|t| {
            json!({ "type": "function", "function": {
                "name": t.name, "description": t.description, "parameters": t.input_schema
            } })
        })
        .collect();
    if !tools.is_empty() {
        body.insert("tools".into(), tools.into());
        let choice = match request.tool_choice {
            Some(ToolChoice::None) => Some("NONE"),
            Some(ToolChoice::Required | ToolChoice::Tool(_)) => Some("REQUIRED"),
            Some(ToolChoice::Auto) | None => None,
        };
        put(&mut body, "tool_choice", choice);
    }
    body.insert("stream".into(), true.into());
    body.into()
}

fn message(m: &Message) -> Vec<Value> {
    let parts = m.as_parts();
    match m.role {
        Role::System => vec![json!({ "role": "system", "content": m.text() })],
        Role::User => {
            if parts.iter().all(|p| matches!(p, Part::Text(_))) {
                return vec![json!({ "role": "user", "content": m.text() })];
            }
            let content: Vec<Value> = parts
                .iter()
                .filter_map(|part| match part {
                    Part::Text(t) => Some(json!({ "type": "text", "text": t.text })),
                    _ => part
                        .media()
                        .map(|m| json!({ "type": "image_url", "image_url": { "url": m.url() } })),
                })
                .collect();
            vec![json!({ "role": "user", "content": content })]
        }
        Role::Assistant => {
            let calls: Vec<Value> = parts
                .iter()
                .filter_map(|part| {
                    if let Part::ToolCall(c) = part {
                        Some(c)
                    } else {
                        None
                    }
                })
                .map(|c| {
                    json!({ "id": c.tool_call_id, "type": "function",
                        "function": { "name": c.tool_name, "arguments": arguments(&c.input) } })
                })
                .collect();
            // Text beside tool calls has no place in this API.
            vec![if calls.is_empty() {
                json!({ "role": "assistant", "content": m.text() })
            } else {
                json!({ "role": "assistant", "tool_calls": calls })
            }]
        }
        Role::Tool => parts
            .iter()
            .filter_map(|part| {
                if let Part::ToolResult(r) = part {
                    Some(r)
                } else {
                    None
                }
            })
            .map(|r| {
                let content = r.output.as_ref().map(ToolOutput::flat).unwrap_or_default();
                json!({ "role": "tool", "content": content, "tool_call_id": r.tool_call_id })
            })
            .collect(),
    }
}

#[derive(Default)]
pub(super) struct Stream {
    blocks: Blocks,
    call: Option<PendingCall>,
    finish: Option<String>,
    usage: Value,
}

impl Parser for Stream {
    fn event(&mut self, value: &Value, out: &mut Vec<Event>) -> Result<(), ModelError> {
        match value["type"].as_str() {
            Some("content-start" | "content-delta") => {
                let content = &value["delta"]["message"]["content"];
                self.blocks
                    .reasoning(content["thinking"].as_str().unwrap_or_default(), out);
                self.blocks
                    .text(content["text"].as_str().unwrap_or_default(), out);
            }
            Some("content-end") => self.blocks.end(out),
            Some("tool-call-start") => {
                let call = &value["delta"]["message"]["tool_calls"];
                let id = call["id"].as_str().unwrap_or_default();
                let mut pending = PendingCall::new(id, str_at(call, "/function/name").unwrap_or_default());
                pending.announce(out);
                pending.input(str_at(call, "/function/arguments").unwrap_or_default(), out);
                self.call = Some(pending);
            }
            Some("tool-call-delta") => {
                if let Some(call) = &mut self.call {
                    let delta = str_at(value, "/delta/message/tool_calls/function/arguments");
                    call.input(delta.unwrap_or_default(), out);
                }
            }
            Some("tool-call-end") => {
                if let Some(call) = self.call.take() {
                    call.done(out);
                }
            }
            Some("message-end") => {
                self.finish = str_at(value, "/delta/finish_reason").map(str::to_owned);
                self.usage = value["delta"]["usage"].clone();
                if let Some(error) = value["delta"]["error"].as_str() {
                    return Err(ModelError::new(error));
                }
            }
            _ if !value["error"].is_null() => return Err(ModelError::from_event(value)),
            _ => {}
        }
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<Event>) -> Result<(), ModelError> {
        self.blocks.end(out);
        let reason = match self.finish.as_deref() {
            Some("COMPLETE" | "STOP_SEQUENCE") => FinishReason::Stop,
            Some("MAX_TOKENS") => FinishReason::Length,
            Some("ERROR") => FinishReason::Error,
            Some("TOOL_CALL") => FinishReason::ToolCalls,
            _ => FinishReason::Other,
        };
        let raw = &self.usage;
        let (input, output) = (
            u64_at(raw, "/tokens/input_tokens"),
            u64_at(raw, "/tokens/output_tokens"),
        );
        let (read, reasoning) = (
            u64_at(raw, "/cached_tokens"),
            u64_at(raw, "/tokens/reasoning_tokens"),
        );
        let usage = Usage {
            input,
            no_cache: input.map(|n| n.saturating_sub(read.unwrap_or(0))),
            cache_read: read,
            cache_write: None,
            output,
            text: output.map(|n| n.saturating_sub(reasoning.unwrap_or(0))),
            reasoning,
            raw: raw.is_object().then(|| raw.clone()),
        };
        let billed = raw.get("billed_units").filter(|b| b.is_object()).map(|b| {
            let units = json!({ "inputTokens": b["input_tokens"], "outputTokens": b["output_tokens"] });
            meta("cohere", [("billedUnits", units)])
        });
        out.push(finish(
            reason,
            self.finish.clone(),
            usage,
            billed.unwrap_or_default(),
        ));
        Ok(())
    }
}
