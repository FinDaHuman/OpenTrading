//! Gemini `streamGenerateContent`.

use super::{Blocks, Endpoint, Parser, finish, new_id, number, str_at, u64_at};
use crate::error::ModelError;
use crate::message::{DENIED, Media, Message, Options, Part, Role, Source, ToolOutput, ToolResult, option};
use crate::request::{Event, FinishReason, Request, ToolChoice, Usage, meta, put};
use serde_json::{Map, Value, json};

/// Gemini 3 refuses a replayed call without the signature it gave it; this value tells it not to check.
const SKIP_SIGNATURE: &str = "skip_thought_signature_validator";

pub(super) fn body(at: &Endpoint, request: &Request) -> Value {
    let gemini3 = crate::providers::is_gemini_3_up(at.model);
    let own = request.options.get("google");
    let mut config = Map::new();
    put(&mut config, "maxOutputTokens", request.max_output_tokens);
    put(&mut config, "temperature", request.temperature.map(number));
    put(
        &mut config,
        "thinkingConfig",
        own.and_then(|o| o.get("thinkingConfig")).cloned(),
    );
    let mut body = Map::new();
    body.insert("generationConfig".into(), config.into());

    let (system, rest): (Vec<_>, Vec<_>) = request.messages.iter().partition(|m| m.role == Role::System);
    let contents = rest.iter().map(|m| content(m, gemini3)).collect();
    body.insert("contents".into(), merge_turns(contents).into());
    if !system.is_empty() {
        let parts: Vec<Value> = system.iter().map(|m| json!({ "text": m.text() })).collect();
        body.insert("systemInstruction".into(), json!({ "parts": parts }));
    }

    let mut tools = request.provider_tools.clone();
    if !request.tools.is_empty() {
        let declared: Vec<Value> = request
            .tools
            .iter()
            .map(|t| {
                json!({ "name": t.name, "description": t.description, "parametersJsonSchema": t.input_schema })
            })
            .collect();
        tools.push(json!({ "functionDeclarations": declared }));
        if let Some(choice) = &request.tool_choice {
            let calling = match choice {
                ToolChoice::Auto => json!({ "mode": "AUTO" }),
                ToolChoice::None => json!({ "mode": "NONE" }),
                ToolChoice::Required => json!({ "mode": "ANY" }),
                ToolChoice::Tool(name) => json!({ "mode": "ANY", "allowedFunctionNames": [name] }),
            };
            body.insert("toolConfig".into(), json!({ "functionCallingConfig": calling }));
        }
    }
    if !tools.is_empty() {
        body.insert("tools".into(), tools.into());
    }
    body.into()
}

fn inline(media: &Media) -> Value {
    match &media.source {
        Source::Data(data) => json!({ "inlineData": { "mimeType": media.media_type, "data": data } }),
        Source::Url(url) => json!({ "fileData": { "mimeType": media.media_type, "fileUri": url } }),
    }
}

fn content(m: &Message, gemini3: bool) -> Value {
    let parts = m.as_parts();
    match m.role {
        Role::Assistant => json!({ "role": "model", "parts": model_parts(&parts, gemini3) }),
        Role::Tool => {
            let results: Vec<Value> = parts
                .iter()
                .filter_map(|p| {
                    if let Part::ToolResult(r) = p {
                        Some(function_response(r))
                    } else {
                        None
                    }
                })
                .collect();
            json!({ "role": "user", "parts": results })
        }
        _ => {
            let parts: Vec<Value> = parts
                .iter()
                .filter_map(|p| match p {
                    Part::Text(t) => Some(json!({ "text": t.text })),
                    _ => p.media().as_ref().map(inline),
                })
                .collect();
            json!({ "role": "user", "parts": parts })
        }
    }
}

fn model_parts(parts: &[Part], gemini3: bool) -> Vec<Value> {
    // Of parallel calls only the first is signed; the others need nothing once one was.
    let mut signed_call = false;
    parts
        .iter()
        .filter_map(|part| {
            let mut signature = option(part.options(), "google", "thoughtSignature").cloned();
            let mut out = match part {
                Part::Text(t) if !t.text.is_empty() || signature.is_some() => json!({ "text": t.text }),
                Part::Reasoning(t) if !t.text.is_empty() || signature.is_some() => {
                    json!({ "text": t.text, "thought": true })
                }
                Part::ToolCall(c) => {
                    signed_call |= signature.is_some();
                    if gemini3 && !signed_call {
                        signature = Some(SKIP_SIGNATURE.into());
                    }
                    let args = match &c.input {
                        Value::String(text) => ot_base::js::parse(text).unwrap_or_else(|_| json!({})),
                        Value::Null => json!({}),
                        input => input.clone(),
                    };
                    json!({ "functionCall": { "id": c.tool_call_id, "name": c.tool_name, "args": args } })
                }
                _ => return None,
            };
            if let Some(signature) = signature {
                out["thoughtSignature"] = signature;
            }
            Some(out)
        })
        .collect()
}

fn function_response(r: &ToolResult) -> Value {
    let mut images = Vec::new();
    let mut response = json!({ "name": r.tool_name });
    match &r.output {
        Some(ToolOutput::Content { value }) => {
            let mut texts = Vec::new();
            for item in value {
                if let Some(text) = item["text"].as_str().filter(|_| item["type"] == "text") {
                    texts.push(text.to_owned());
                } else if let Some(media) = media_of(item) {
                    images.push(inline(&media));
                } else {
                    texts.push(ot_base::js::stringify(item));
                }
            }
            response["content"] = if texts.is_empty() {
                "Tool executed successfully.".into()
            } else {
                texts.join("\n").into()
            };
        }
        Some(ToolOutput::ErrorText { value }) => response["error"] = value.as_str().into(),
        Some(ToolOutput::ErrorJson { value }) => response["error"] = value.clone(),
        Some(ToolOutput::ExecutionDenied { reason }) => {
            response["error"] = reason.as_deref().unwrap_or(DENIED).into();
        }
        Some(ToolOutput::Json { value }) => response["content"] = value.clone(),
        output => response["content"] = output.as_ref().map(ToolOutput::flat).unwrap_or_default().into(),
    }
    let mut out = json!({ "id": r.tool_call_id, "name": r.tool_name, "response": response });
    if !images.is_empty() {
        out["parts"] = images.into();
    }
    json!({ "functionResponse": out })
}

/// A picture or file inside a tool result.
pub(super) fn media_of(item: &Value) -> Option<Media> {
    let data = item.get("data").or_else(|| item.get("image"))?;
    Media::read(data, item["mediaType"].as_str().unwrap_or("image/*"))
}

/// Gemini expects turns to alternate, and Gemini CLI itself sends extra text parts inside the
/// function-response turn, so adjacent contents of one role are merged: a tool message and our nudge
/// after it are both `user`.
pub fn merge_turns(contents: Vec<Value>) -> Vec<Value> {
    let mut merged: Vec<Value> = Vec::new();
    for mut content in contents {
        let mut parts = content["parts"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        match merged.last_mut() {
            Some(last) if last["role"].is_string() && last["role"] == content["role"] => {
                if let Some(into) = last["parts"].as_array_mut() {
                    into.append(&mut parts);
                }
            }
            _ => {
                content["parts"] = parts.into();
                merged.push(content);
            }
        }
    }
    merged
}

#[derive(Default)]
pub(super) struct Stream {
    blocks: Blocks,
    called: bool,
    finish: Option<String>,
    finish_message: Option<String>,
    blocked: Option<String>,
    usage: Value,
    sources: Vec<String>,
}

impl Stream {
    fn part(&mut self, part: &Value, out: &mut Vec<Event>) {
        let signed = part["thoughtSignature"]
            .as_str()
            .map(|s| meta("google", [("thoughtSignature", s.into())]))
            .unwrap_or_default();
        if let Some(call) = part.get("functionCall") {
            self.blocks.end(out);
            self.called = true;
            let id = call["id"].as_str().map_or_else(new_id, str::to_owned);
            let name = call["name"].as_str().unwrap_or_default().to_owned();
            let input = call
                .get("args")
                .map_or_else(|| "{}".into(), ot_base::js::stringify);
            out.push(Event::ToolInputStart {
                id: id.clone(),
                name: name.clone(),
            });
            out.push(Event::ToolInputDelta {
                id: id.clone(),
                delta: input.clone(),
            });
            out.push(Event::ToolInputEnd { id: id.clone() });
            out.push(Event::ToolCall {
                id,
                name,
                input,
                meta: signed,
            });
        } else if let Some(text) = part["text"].as_str() {
            // An empty text can carry the signature of the block before it.
            if part["thought"] == true {
                self.blocks.reasoning(text, out);
            } else {
                self.blocks.text(text, out);
            }
            self.blocks.mark(signed);
        }
    }
}

impl Parser for Stream {
    fn event(&mut self, value: &Value, out: &mut Vec<Event>) -> Result<(), ModelError> {
        if !value["error"].is_null() {
            return Err(ModelError::from_event(value));
        }
        if value["usageMetadata"].is_object() {
            self.usage = value["usageMetadata"].clone();
        }
        if let Some(reason) = str_at(value, "/promptFeedback/blockReason") {
            self.blocked = Some(reason.into());
        }
        let candidate = &value["candidates"][0];
        for part in candidate["content"]["parts"].as_array().into_iter().flatten() {
            self.part(part, out);
        }
        for chunk in candidate["groundingMetadata"]["groundingChunks"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(url) = str_at(chunk, "/web/uri").filter(|u| !self.sources.iter().any(|s| s == u)) {
                self.sources.push(url.into());
                out.push(Event::Source {
                    url: url.into(),
                    title: str_at(chunk, "/web/title").map(str::to_owned),
                });
            }
        }
        if let Some(reason) = candidate["finishReason"].as_str() {
            self.finish = Some(reason.into());
        }
        if let Some(message) = candidate["finishMessage"].as_str() {
            self.finish_message = Some(message.into());
        }
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<Event>) -> Result<(), ModelError> {
        self.blocks.end(out);
        let reason = match self.finish.as_deref() {
            Some("STOP") if self.called => FinishReason::ToolCalls,
            Some("STOP") => FinishReason::Stop,
            Some("MAX_TOKENS" | "CONTINUATION") => FinishReason::Length,
            Some("IMAGE_SAFETY" | "RECITATION" | "SAFETY" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII") => {
                FinishReason::ContentFilter
            }
            Some("MALFORMED_FUNCTION_CALL") => FinishReason::Error,
            None if self.blocked.is_some() => FinishReason::ContentFilter,
            _ => FinishReason::Other,
        };
        let raw = &self.usage;
        let usage = if raw.is_object() {
            let count = |key: &str| u64_at(raw, key).unwrap_or(0);
            let input = count("/promptTokenCount") + count("/toolUsePromptTokenCount");
            let (read, text) = (count("/cachedContentTokenCount"), count("/candidatesTokenCount"));
            let reasoning = count("/thoughtsTokenCount");
            Usage {
                input: Some(input),
                no_cache: Some(input.saturating_sub(read)),
                cache_read: Some(read),
                cache_write: None,
                output: Some(text + reasoning),
                text: Some(text),
                reasoning: Some(reasoning),
                raw: Some(raw.clone()),
            }
        } else {
            Usage::default()
        };
        let own: Options = self
            .finish_message
            .as_deref()
            .map(|m| meta("google", [("finishMessage", m.into())]))
            .unwrap_or_default();
        out.push(finish(
            reason,
            self.finish.clone().or(self.blocked.clone()),
            usage,
            own,
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn merges_as_before() {
        ot_golden::check_plain("core/providers", "mergeGeminiTurns", |a| {
            super::merge_turns(a[0].as_array().cloned().unwrap_or_default()).into()
        });
    }
}
