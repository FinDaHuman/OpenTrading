//! OpenAI Responses, and the two APIs shaped after it: xAI's and Perplexity's agent API.

use super::gemini::media_of;
use super::{Endpoint, Parser, PendingCall, arguments, finish, number, str_at, u64_at};
use crate::error::ModelError;
use crate::message::{Media, Message, Options, Part, Role, ToolOutput, ToolResult, option};
use crate::providers::Responses;
use crate::request::{Event, FinishReason, Request, ToolChoice, Usage, meta, put};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

fn namespace(vendor: Responses) -> &'static str {
    match vendor {
        Responses::OpenAi => "openai",
        Responses::XAi => "xai",
        Responses::Perplexity => "perplexity",
    }
}

fn is_reasoning_model(model: &str) -> bool {
    ot_base::re!(r"^(o[0-9]|gpt-([5-9]|[0-9]{2}))").is_match(model) && !model.starts_with("gpt-5-chat")
}

pub(super) fn body(at: &Endpoint, vendor: Responses, request: &Request) -> Value {
    let reasoning_model = vendor == Responses::OpenAi && is_reasoning_model(at.model);
    let own = request.options.get(namespace(vendor));
    let mut body = Map::new();
    body.insert("model".into(), at.model.into());
    put(&mut body, "max_output_tokens", request.max_output_tokens);
    if !reasoning_model {
        put(&mut body, "temperature", request.temperature.map(number));
    }
    let effort = own
        .and_then(|o| o.get("reasoningEffort"))
        .filter(|e| !e.is_null());
    put(
        &mut body,
        "reasoning",
        effort.map(|effort| json!({ "effort": effort })),
    );
    let input: Vec<Value> = request
        .messages
        .iter()
        .flat_map(|m| message(vendor, reasoning_model, m))
        .collect();
    body.insert("input".into(), input.into());
    // Perplexity has no tool choice: "none" means sending no tools.
    if vendor == Responses::Perplexity && request.tool_choice == Some(ToolChoice::None) {
        body.insert("max_tool_calls".into(), 0.into());
        body.insert("stream".into(), true.into());
        return body.into();
    }
    let mut tools: Vec<Value> = request
        .tools
        .iter()
        .map(|t| {
            let mut out = json!({
                "type": "function", "name": t.name, "description": t.description, "parameters": t.input_schema
            });
            if vendor == Responses::OpenAi {
                out["strict"] = false.into();
            }
            out
        })
        .collect();
    tools.extend(request.provider_tools.iter().cloned());
    if !tools.is_empty() {
        body.insert("tools".into(), tools.into());
        if vendor != Responses::Perplexity {
            let choice = request.tool_choice.as_ref().map(|choice| match choice {
                ToolChoice::Tool(name) => json!({ "type": "function", "name": name }),
                other => super::chat::tool_choice(other),
            });
            put(&mut body, "tool_choice", choice);
        }
    }
    body.insert("stream".into(), true.into());
    body.into()
}

fn message(vendor: Responses, reasoning_model: bool, m: &Message) -> Vec<Value> {
    let said = |role: &str, content: Value| {
        let mut out = json!({ "role": role, "content": content });
        if vendor == Responses::Perplexity {
            out["type"] = "message".into();
        }
        out
    };
    match m.role {
        Role::System => vec![said(
            if reasoning_model { "developer" } else { "system" },
            m.text().into(),
        )],
        Role::User => {
            let parts = m.as_parts();
            if vendor == Responses::Perplexity && parts.iter().all(|p| matches!(p, Part::Text(_))) {
                return vec![said("user", m.text().into())];
            }
            let content: Vec<Value> = parts
                .iter()
                .filter_map(|part| match part {
                    Part::Text(t) => Some(json!({ "type": "input_text", "text": t.text })),
                    _ => part.media().map(|m| media(&m)),
                })
                .collect();
            vec![said("user", content.into())]
        }
        Role::Assistant => assistant(vendor, reasoning_model, m, said),
        Role::Tool => m
            .as_parts()
            .iter()
            .filter_map(|part| {
                if let Part::ToolResult(r) = part {
                    Some(tool_result(vendor, r))
                } else {
                    None
                }
            })
            .collect(),
    }
}

fn media(media: &Media) -> Value {
    if media.is_image() {
        return json!({ "type": "input_image", "image_url": media.url() });
    }
    let name = media.filename.as_deref().unwrap_or("document.pdf");
    json!({ "type": "input_file", "filename": name, "file_data": media.url() })
}

fn assistant(
    vendor: Responses,
    reasoning_model: bool,
    m: &Message,
    said: impl Fn(&str, Value) -> Value,
) -> Vec<Value> {
    let space = namespace(vendor);
    let mut out: Vec<Value> = Vec::new();
    let mut after_reasoning = false;
    // OpenAI keeps its own output for a while: what has an id is sent back as a reference to it.
    let reference = |id: &Value, out: &mut Vec<Value>| {
        let item = json!({ "type": "item_reference", "id": id });
        if !out.contains(&item) {
            out.push(item);
        }
    };
    for part in &m.as_parts() {
        let options = part.options();
        let id = option(options, space, "itemId");
        match part {
            Part::Text(t) => match id {
                Some(id) if vendor == Responses::OpenAi && (!reasoning_model || after_reasoning) => {
                    reference(id, &mut out);
                }
                _ => out.push(said("assistant", t.text.as_str().into())),
            },
            Part::Reasoning(t) => {
                after_reasoning = true;
                let encrypted = option(options, space, "reasoningEncryptedContent");
                if let (Responses::OpenAi, Some(id)) = (vendor, id) {
                    reference(id, &mut out);
                } else if encrypted.is_some() || (vendor == Responses::XAi && id.is_some()) {
                    let mut summary = Vec::new();
                    if !t.text.is_empty() {
                        summary.push(json!({ "type": "summary_text", "text": t.text }));
                    }
                    let mut item = json!({ "type": "reasoning", "summary": summary });
                    if let Some(encrypted) = encrypted {
                        item["encrypted_content"] = encrypted.clone();
                    }
                    if vendor == Responses::XAi {
                        item["id"] = id.cloned().unwrap_or_else(|| "".into());
                        item["status"] = "completed".into();
                    }
                    out.push(item);
                }
            }
            Part::ToolCall(c) => {
                let mut call = json!({
                    "type": "function_call",
                    "call_id": c.tool_call_id,
                    "name": c.tool_name,
                    "arguments": arguments(&c.input),
                });
                if vendor == Responses::XAi {
                    call["id"] = id.cloned().unwrap_or_else(|| c.tool_call_id.as_str().into());
                    call["status"] = "completed".into();
                }
                out.push(call);
            }
            _ => {}
        }
    }
    out
}

fn tool_result(vendor: Responses, r: &ToolResult) -> Value {
    let output: Value = match &r.output {
        Some(ToolOutput::ErrorText { value }) if vendor == Responses::OpenAi => {
            ot_base::js::stringify(&json!({ "error": value })).into()
        }
        Some(ToolOutput::Content { value }) if vendor != Responses::Perplexity => value
            .iter()
            .filter_map(|item| {
                if item["type"] == "text" {
                    return Some(json!({ "type": "input_text", "text": item["text"] }));
                }
                media_of(item).as_ref().map(media)
            })
            .collect(),
        output => output.as_ref().map(ToolOutput::flat).unwrap_or_default().into(),
    };
    let mut out = json!({ "type": "function_call_output", "call_id": r.tool_call_id, "output": output });
    if vendor == Responses::Perplexity {
        out["name"] = r.tool_name.as_str().into();
    }
    out
}

#[derive(Default)]
struct Items {
    text: BTreeMap<String, ()>,
    /// Item id → the open part of its summary.
    reasoning: BTreeMap<String, u64>,
}

pub(super) struct Stream {
    vendor: Responses,
    open: Items,
    /// By output index.
    calls: BTreeMap<u64, PendingCall>,
    called: bool,
    refused: bool,
    /// Why it was cut short, or the final status.
    ending: Option<(FinishReason, Option<String>)>,
    usage: Value,
    response_id: Option<Value>,
}

impl Stream {
    pub(super) fn new(vendor: Responses) -> Self {
        Self {
            vendor,
            open: Items::default(),
            calls: BTreeMap::new(),
            called: false,
            refused: false,
            ending: None,
            usage: Value::Null,
            response_id: None,
        }
    }

    fn openai(&self) -> bool {
        self.vendor == Responses::OpenAi
    }

    fn item_meta(&self, item: &Value) -> Options {
        meta(namespace(self.vendor), [("itemId", item["id"].clone())])
    }

    fn reasoning_meta(&self, id: &str, item: &Value) -> Options {
        let encrypted = &item["encrypted_content"];
        let mut fields = vec![("itemId", Value::from(id))];
        if self.openai() || !encrypted.is_null() {
            fields.push(("reasoningEncryptedContent", encrypted.clone()));
        }
        meta(namespace(self.vendor), fields)
    }

    fn start_text(&mut self, id: &str, out: &mut Vec<Event>) {
        if self.open.text.insert(id.into(), ()).is_none() {
            out.push(Event::TextStart { id: id.into() });
        }
    }

    fn start_reasoning(&mut self, id: &str, part: u64, out: &mut Vec<Event>) {
        match self.open.reasoning.get(id) {
            Some(open) if *open == part => return,
            Some(open) => {
                let meta = self.reasoning_meta(id, &Value::Null);
                out.push(Event::ReasoningEnd {
                    id: format!("{id}:{open}"),
                    meta,
                });
            }
            None => {}
        }
        self.open.reasoning.insert(id.into(), part);
        out.push(Event::ReasoningStart {
            id: format!("{id}:{part}"),
        });
    }

    fn end_reasoning(&mut self, id: &str, item: &Value, out: &mut Vec<Event>) {
        if let Some(part) = self.open.reasoning.remove(id) {
            out.push(Event::ReasoningEnd {
                id: format!("{id}:{part}"),
                meta: self.reasoning_meta(id, item),
            });
        }
    }

    fn item_added(&mut self, index: u64, item: &Value, out: &mut Vec<Event>) {
        let id = item["id"].as_str().unwrap_or_default();
        match item["type"].as_str() {
            Some("message") if self.openai() => self.start_text(id, out),
            Some("reasoning") if self.openai() => self.start_reasoning(id, 0, out),
            Some("function_call") => {
                let name = item["name"].as_str().unwrap_or_default();
                let mut call = PendingCall::new(item["call_id"].as_str().unwrap_or_default(), name);
                call.announce(out);
                call.input(item["arguments"].as_str().unwrap_or_default(), out);
                self.calls.insert(index, call);
            }
            _ => {}
        }
    }

    fn item_done(&mut self, index: u64, item: &Value, out: &mut Vec<Event>) {
        let id = item["id"].as_str().unwrap_or_default();
        match item["type"].as_str() {
            Some("message") => {
                if self.open.text.remove(id).is_some() {
                    let meta = if self.openai() {
                        self.item_meta(item)
                    } else {
                        Map::new()
                    };
                    out.push(Event::TextEnd { id: id.into(), meta });
                }
            }
            Some("reasoning") => {
                // Encrypted reasoning has no text, but must be sent back all the same.
                if self.vendor == Responses::XAi && !item["encrypted_content"].is_null() {
                    let part = self.open.reasoning.get(id).copied().unwrap_or(0);
                    self.start_reasoning(id, part, out);
                }
                self.end_reasoning(id, item, out);
            }
            Some("function_call") => {
                self.called = true;
                let mut call = self.calls.remove(&index).unwrap_or_else(|| {
                    let name = item["name"].as_str().unwrap_or_default();
                    let call = PendingCall::new(item["call_id"].as_str().unwrap_or_default(), name);
                    call.announce(out);
                    call
                });
                let whole = item["arguments"].as_str().unwrap_or_default();
                if let Some(rest) = whole.strip_prefix(call.input.as_str()).map(str::to_owned) {
                    call.input(&rest, out);
                } else {
                    call.input = whole.into();
                }
                if self.vendor != Responses::XAi {
                    call.meta = self.item_meta(item);
                }
                call.done(out);
            }
            _ => {}
        }
    }

    fn completed(&mut self, kind: &str, response: &Value) {
        if response["usage"].is_object() {
            self.usage = response["usage"].clone();
        }
        let cut = str_at(response, "/incomplete_details/reason");
        self.ending = Some(match (cut, self.openai()) {
            (Some("max_output_tokens" | "length"), _) => (FinishReason::Length, cut.map(str::to_owned)),
            (Some("content_filter"), _) => (FinishReason::ContentFilter, cut.map(str::to_owned)),
            (Some(_), _) => (FinishReason::Other, cut.map(str::to_owned)),
            (None, true) => (FinishReason::Stop, None),
            (None, false) if kind == "response.incomplete" => {
                (FinishReason::Other, Some("incomplete".into()))
            }
            (None, false) => (
                FinishReason::Stop,
                Some(response["status"].as_str().unwrap_or("completed").to_owned()),
            ),
        });
    }

    fn usage(&self) -> Usage {
        let raw = &self.usage;
        if !raw.is_object() {
            return Usage::default();
        }
        let count = |key: &str| u64_at(raw, key);
        let (mut input, output) = (
            count("/input_tokens").unwrap_or(0),
            count("/output_tokens").unwrap_or(0),
        );
        let read = count("/input_tokens_details/cache_read_input_tokens")
            .or(count("/input_tokens_details/cached_tokens"))
            .unwrap_or(0);
        let write = match self.vendor {
            Responses::OpenAi => count("/input_tokens_details/cache_write_tokens"),
            Responses::XAi => None,
            Responses::Perplexity => {
                Some(count("/input_tokens_details/cache_creation_input_tokens").unwrap_or(0))
            }
        };
        // xAI sometimes counts cached tokens apart from the input.
        if self.vendor == Responses::XAi && read > input {
            input += read;
        }
        let reasoning = count("/output_tokens_details/reasoning_tokens").unwrap_or(0);
        Usage {
            input: Some(input),
            no_cache: Some(input.saturating_sub(read + write.unwrap_or(0))),
            cache_read: Some(read),
            cache_write: write,
            output: Some(output),
            text: Some(output.saturating_sub(reasoning)),
            reasoning: Some(reasoning),
            raw: Some(raw.clone()),
        }
    }
}

impl Parser for Stream {
    fn event(&mut self, value: &Value, out: &mut Vec<Event>) -> Result<(), ModelError> {
        let index = u64_at(value, "/output_index").unwrap_or(0);
        let item_id = value["item_id"].as_str().unwrap_or_default();
        let delta = value["delta"].as_str().unwrap_or_default();
        match value["type"].as_str().unwrap_or_default() {
            "response.created" => self.response_id = value.pointer("/response/id").cloned(),
            "response.output_item.added" => self.item_added(index, &value["item"], out),
            "response.output_item.done" => self.item_done(index, &value["item"], out),
            "response.output_text.delta" => {
                self.start_text(item_id, out);
                out.push(Event::TextDelta {
                    id: item_id.into(),
                    text: delta.into(),
                });
            }
            "response.refusal.delta" => {
                self.refused = true;
                self.start_text(item_id, out);
                out.push(Event::TextDelta {
                    id: item_id.into(),
                    text: delta.into(),
                });
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                let part = u64_at(value, "/summary_index").unwrap_or(0);
                self.start_reasoning(item_id, part, out);
                out.push(Event::ReasoningDelta {
                    id: format!("{item_id}:{part}"),
                    text: delta.into(),
                });
            }
            "response.function_call_arguments.delta" => {
                if let Some(call) = self.calls.get_mut(&index) {
                    call.input(delta, out);
                }
            }
            "response.output_text.annotation.added" => {
                let annotation = &value["annotation"];
                if let Some(url) = annotation["url"]
                    .as_str()
                    .filter(|_| annotation["type"] == "url_citation")
                {
                    let title = annotation["title"].as_str().map(str::to_owned);
                    out.push(Event::Source {
                        url: url.into(),
                        title,
                    });
                }
            }
            kind @ ("response.completed" | "response.incomplete" | "response.done") => {
                self.completed(kind, &value["response"]);
            }
            "response.failed" => return Err(ModelError::from_event(&value["response"])),
            "error" => return Err(ModelError::from_event(value)),
            _ => {}
        }
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<Event>) -> Result<(), ModelError> {
        let Some((mut reason, raw)) = self.ending.take() else {
            return Err(ModelError::new(
                "network error: the reply ended before it was complete",
            ));
        };
        for id in std::mem::take(&mut self.open.text).into_keys() {
            out.push(Event::TextEnd { id, meta: Map::new() });
        }
        for id in self.open.reasoning.keys().cloned().collect::<Vec<_>>() {
            self.end_reasoning(&id, &Value::Null, out);
        }
        if reason == FinishReason::Stop && self.called {
            reason = FinishReason::ToolCalls;
        } else if reason == FinishReason::Stop && self.refused {
            reason = FinishReason::ContentFilter;
        }
        let own = self.response_id.take().filter(|_| self.openai());
        let own = own
            .map(|id| meta("openai", [("responseId", id)]))
            .unwrap_or_default();
        out.push(finish(reason, raw, self.usage(), own));
        Ok(())
    }
}
