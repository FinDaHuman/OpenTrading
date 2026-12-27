//! OpenAI Chat Completions, and how each vendor departs from it.

use super::{Blocks, Endpoint, Parser, PendingCall, arguments, finish, new_id, number, str_at, u64_at};
use crate::error::ModelError;
use crate::message::{Media, Message, Options, Part, Role, ToolOutput, option};
use crate::providers::Chat;
use crate::request::{Event, FinishReason, Request, ToolChoice, Usage, meta, put};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub(super) fn body(at: &Endpoint, vendor: Chat, request: &Request) -> Value {
    let reasoning_model = vendor == Chat::OpenAi && is_openai_reasoning(at.model);
    let mut body = Map::new();
    body.insert("model".into(), at.model.into());
    let max_key = match vendor {
        Chat::Cerebras => "max_completion_tokens",
        _ if reasoning_model => "max_completion_tokens",
        _ => "max_tokens",
    };
    put(&mut body, max_key, request.max_output_tokens);
    if !reasoning_model {
        put(&mut body, "temperature", request.temperature.map(number));
    }
    vendor_options(at, vendor, &request.options, &mut body);
    let messages: Vec<Value> = request
        .messages
        .iter()
        .flat_map(|m| message(at, vendor, reasoning_model, m))
        .collect();
    body.insert("messages".into(), messages.into());
    let mut tools: Vec<Value> = request
        .tools
        .iter()
        .map(|t| {
            json!({ "type": "function", "function": {
                "name": t.name, "description": t.description, "parameters": t.input_schema
            } })
        })
        .collect();
    tools.extend(request.provider_tools.iter().cloned());
    if !tools.is_empty() {
        body.insert("tools".into(), tools.into());
        put(
            &mut body,
            "tool_choice",
            request.tool_choice.as_ref().map(tool_choice),
        );
    }
    body.insert("stream".into(), true.into());
    if matches!(
        vendor,
        Chat::Compatible | Chat::OpenAi | Chat::Alibaba | Chat::TogetherAi
    ) {
        body.insert("stream_options".into(), json!({ "include_usage": true }));
    }
    body.into()
}

fn vendor_options(at: &Endpoint, vendor: Chat, options: &Options, body: &mut Map<String, Value>) {
    let key = match vendor {
        Chat::OpenRouter => "openrouter",
        Chat::Groq => "groq",
        Chat::OpenAi => "openai",
        _ => at.provider,
    };
    for (name, value) in options.get(key).and_then(Value::as_object).into_iter().flatten() {
        let name = if name == "reasoningEffort" {
            "reasoning_effort"
        } else {
            name
        };
        body.insert(name.into(), value.clone());
    }
    if vendor == Chat::OpenRouter
        && at.openrouter
        && let Some(routing) = at.routing
    {
        body.insert("provider".into(), routing.clone().into());
    }
}

/// The models OpenAI's own SDK treats as reasoning: `developer` role, no temperature.
fn is_openai_reasoning(model: &str) -> bool {
    ot_base::re!(r"^(o[0-9]|gpt-([6-9]|[0-9]{2})|gpt-5)").is_match(model) && !model.starts_with("gpt-5-chat")
}

pub(super) fn tool_choice(choice: &ToolChoice) -> Value {
    match choice {
        ToolChoice::Auto => "auto".into(),
        ToolChoice::None => "none".into(),
        ToolChoice::Required => "required".into(),
        ToolChoice::Tool(name) => json!({ "type": "function", "function": { "name": name } }),
    }
}

/// The cache mark OpenRouter passes on to Claude and Gemini.
fn cache_control(options: Option<&Options>) -> Option<&Value> {
    ["openrouter", "anthropic"].iter().find_map(|vendor| {
        option(options, vendor, "cacheControl").or_else(|| option(options, vendor, "cache_control"))
    })
}

fn message(at: &Endpoint, vendor: Chat, reasoning_model: bool, m: &Message) -> Vec<Value> {
    let openrouter = vendor == Chat::OpenRouter;
    let own = m.provider_options.as_ref();
    let mark = if openrouter { cache_control(own) } else { None };
    let text_part = |text: &str, mark: Option<&Value>| {
        let mut part = json!({ "type": "text", "text": text });
        if let Some(mark) = mark {
            part["cache_control"] = mark.clone();
        }
        part
    };
    match m.role {
        Role::System => {
            let content = if openrouter {
                json!([text_part(&m.text(), mark)])
            } else {
                m.text().into()
            };
            vec![json!({ "role": if reasoning_model { "developer" } else { "system" }, "content": content })]
        }
        Role::User => {
            let parts = m.as_parts();
            fn own_mark(on: bool, part: &Part) -> Option<&Value> {
                cache_control(part.options()).filter(|_| on)
            }
            if let [part @ Part::Text(only)] = parts.as_slice()
                && !matches!(vendor, Chat::Alibaba | Chat::Mistral)
                && mark.or(own_mark(openrouter, part)).is_none()
            {
                return vec![json!({ "role": "user", "content": only.text })];
            }
            let last_text = parts.iter().rposition(|p| matches!(p, Part::Text(_)));
            let content: Vec<Value> = parts
                .iter()
                .enumerate()
                .filter_map(|(i, part)| match part {
                    Part::Text(t) => {
                        let mark = own_mark(openrouter, part).or(mark.filter(|_| Some(i) == last_text));
                        Some(text_part(&t.text, mark))
                    }
                    _ => part.media().map(|m| media(vendor, &m)),
                })
                .collect();
            vec![json!({ "role": "user", "content": content })]
        }
        Role::Assistant => vec![assistant(at, vendor, m)],
        Role::Tool => m
            .as_parts()
            .iter()
            .filter_map(|part| {
                if let Part::ToolResult(r) = part {
                    Some(r)
                } else {
                    None
                }
            })
            .map(|result| {
                let content = match &result.output {
                    // The OpenAI SDK's own way to say a tool failed.
                    Some(ToolOutput::ErrorText { value }) if vendor == Chat::OpenAi => {
                        ot_base::js::stringify(&json!({ "error": value }))
                    }
                    output => output.as_ref().map(ToolOutput::flat).unwrap_or_default(),
                };
                let mut out =
                    json!({ "role": "tool", "tool_call_id": result.tool_call_id, "content": content });
                if matches!(vendor, Chat::OpenRouter | Chat::Mistral) {
                    out["name"] = result.tool_name.as_str().into();
                }
                if openrouter && let Some(mark) = mark.or(cache_control(result.provider_options.as_ref())) {
                    out["cache_control"] = mark.clone();
                }
                out
            })
            .collect(),
    }
}

fn media(vendor: Chat, media: &Media) -> Value {
    if media.is_image() {
        return match vendor {
            Chat::Mistral => json!({ "type": "image_url", "image_url": media.url() }),
            _ => json!({ "type": "image_url", "image_url": { "url": media.url() } }),
        };
    }
    let name = media.filename.as_deref().unwrap_or("document.pdf");
    match vendor {
        Chat::Mistral => json!({ "type": "document_url", "document_url": media.url() }),
        _ => json!({ "type": "file", "file": { "filename": name, "file_data": media.url() } }),
    }
}

fn assistant(at: &Endpoint, vendor: Chat, m: &Message) -> Value {
    let (mut text, mut reasoning) = (String::new(), String::new());
    let mut thinking_parts = Vec::new();
    let mut calls = Vec::new();
    let parts = m.as_parts();
    for part in &parts {
        match part {
            Part::Text(t) => {
                text.push_str(&t.text);
                thinking_parts.push(json!({ "type": "text", "text": t.text }));
            }
            Part::Reasoning(t) => {
                reasoning.push_str(&t.text);
                let thinking = json!([{ "type": "text", "text": t.text }]);
                thinking_parts.push(json!({ "type": "thinking", "thinking": thinking, "closed": true }));
            }
            Part::ToolCall(c) => {
                let mut call = json!({
                    "id": c.tool_call_id,
                    "type": "function",
                    "function": { "name": c.tool_name, "arguments": arguments(&c.input) },
                });
                // Gemini behind an OpenAI-compatible gateway signs its calls.
                let options = c.provider_options.as_ref();
                if !matches!(
                    vendor,
                    Chat::OpenRouter | Chat::OpenAi | Chat::Groq | Chat::Mistral
                ) && let Some(signature) = option(options, at.provider, "thoughtSignature")
                    .or_else(|| option(options, "google", "thoughtSignature"))
                {
                    call["extra_content"] = json!({ "google": { "thought_signature": signature } });
                }
                calls.push(call);
            }
            _ => {}
        }
    }
    let mut out = Map::new();
    out.insert("role".into(), "assistant".into());
    let content = match vendor {
        Chat::Mistral if !reasoning.is_empty() => thinking_parts.into(),
        Chat::Groq | Chat::Mistral => Value::from(text),
        _ if text.is_empty() && (!calls.is_empty() || vendor == Chat::OpenRouter) => Value::Null,
        _ => text.into(),
    };
    out.insert("content".into(), content);
    match vendor {
        Chat::Mistral | Chat::OpenAi => {}
        Chat::OpenRouter => {
            openrouter_reasoning(at.openrouter.then_some(at.model), m, &parts, reasoning, &mut out)
        }
        _ if reasoning.is_empty() => {}
        Chat::Groq | Chat::Cerebras => _ = out.insert("reasoning".into(), reasoning.into()),
        _ => _ = out.insert("reasoning_content".into(), reasoning.into()),
    }
    if !calls.is_empty() {
        out.insert("tool_calls".into(), calls.into());
    }
    if vendor == Chat::OpenRouter
        && let Some(mark) = cache_control(m.provider_options.as_ref())
    {
        out.insert("cache_control".into(), mark.clone());
    }
    out.into()
}

/// OpenRouter takes a model's thinking back as the `reasoning_details` it sent, whole or not at all:
/// Claude's and Gemini's need their signature. What another vendor signed before a switch of model stays behind.
fn openrouter_reasoning(
    model: Option<&str>,
    m: &Message,
    parts: &[Part],
    reasoning: String,
    out: &mut Map<String, Value>,
) {
    let details = |options| option(options, "openrouter", "reasoning_details").and_then(Value::as_array);
    let found = details(m.provider_options.as_ref()).or_else(|| {
        let of = |call: bool| {
            parts
                .iter()
                .filter(move |p| {
                    if call {
                        matches!(p, Part::ToolCall(_))
                    } else {
                        matches!(p, Part::Reasoning(_))
                    }
                })
                .find_map(|p| details(p.options()).filter(|d| !d.is_empty()))
        };
        of(true).or_else(|| of(false))
    });
    let Some(found) = found else { return };
    // Only OpenRouter's own ids name the vendor as below. A router, or a gateway with names of its own, does not say
    // whose model it is: all goes back.
    let own = model
        .and_then(|m| m.trim_start_matches('~').split_once('/'))
        .map(|m| m.0)
        .filter(|v| *v != "openrouter");
    let kept: Vec<Value> = found
        .iter()
        .filter(|d| {
            let format = d["format"].as_str().unwrap_or("anthropic-claude-v1");
            let signed = d["signature"].as_str().is_some_and(|s| !s.is_empty());
            // Some models name no vendor, or "unknown": those are kept.
            let vendors = [
                ("anthropic", "anthropic"),
                ("google", "google"),
                ("openai", "openai"),
                ("azure-openai", "openai"),
                ("xai", "x-ai"),
            ];
            let signer = d["format"]
                .as_str()
                .and_then(|f| vendors.iter().find(|(v, _)| f.starts_with(v)));
            if own.is_some_and(|own| signer.is_some_and(|(_, owner)| own != *owner)) {
                return false;
            }
            d["type"] != "reasoning.text"
                || !matches!(format, "anthropic-claude-v1" | "google-gemini-v1")
                || signed
        })
        .cloned()
        .collect();
    if !reasoning.is_empty() && !kept.is_empty() {
        out.insert("reasoning".into(), reasoning.into());
    }
    out.insert("reasoning_details".into(), kept.into());
}

pub(super) struct Stream {
    vendor: Chat,
    provider: String,
    blocks: Blocks,
    calls: BTreeMap<u64, PendingCall>,
    /// Calls the reply numbered badly or not at all still need distinct keys.
    announced: BTreeMap<u64, bool>,
    finish: Option<String>,
    refused: bool,
    usage: Option<Value>,
    /// OpenRouter: the provider it chose, and the reasoning as it must be sent back.
    served_by: Option<String>,
    details: Vec<Value>,
}

impl Stream {
    pub(super) fn new(vendor: Chat, provider: &str) -> Self {
        Self {
            vendor,
            provider: provider.into(),
            blocks: Blocks::default(),
            calls: BTreeMap::new(),
            announced: BTreeMap::new(),
            finish: None,
            refused: false,
            usage: None,
            served_by: None,
            details: Vec::new(),
        }
    }

    fn details_meta(&self) -> Options {
        if self.vendor == Chat::OpenRouter {
            meta("openrouter", [("reasoning_details", self.details.clone().into())])
        } else {
            Map::new()
        }
    }

    /// Consecutive pieces of one kind are one detail: its signature arrives with the last.
    fn add_detail(&mut self, detail: &Value) {
        let field = match detail["type"].as_str() {
            Some("reasoning.text") => "text",
            Some("reasoning.summary") => "summary",
            _ => return self.details.push(detail.clone()),
        };
        match self
            .details
            .last_mut()
            .filter(|last| last["type"] == detail["type"])
        {
            Some(last) => {
                let joined = [&last[field], &detail[field]]
                    .map(|v| v.as_str().unwrap_or_default())
                    .concat();
                last[field] = joined.into();
                for key in ["signature", "format"] {
                    if last[key].as_str().is_none_or(str::is_empty) && !detail[key].is_null() {
                        last[key] = detail[key].clone();
                    }
                }
            }
            None => self.details.push(detail.clone()),
        }
    }

    fn reasoning(&mut self, delta: &Value, out: &mut Vec<Event>) {
        if let Some(details) = delta["reasoning_details"].as_array().filter(|d| !d.is_empty())
            && self.vendor == Chat::OpenRouter
        {
            for detail in details {
                self.add_detail(detail);
                let text = detail["text"].as_str().or(detail["summary"].as_str());
                self.blocks.reasoning(text.unwrap_or_default(), out);
            }
        } else if let Some(text) = delta["reasoning_content"]
            .as_str()
            .or(delta["reasoning"].as_str())
        {
            self.blocks.reasoning(text, out);
        }
    }

    fn content(&mut self, content: &Value, out: &mut Vec<Event>) {
        if let Some(text) = content.as_str() {
            if !text.is_empty() {
                self.end_reasoning();
            }
            return self.blocks.text(text, out);
        }
        for part in content.as_array().into_iter().flatten() {
            match part["type"].as_str() {
                Some("text") => self.blocks.text(part["text"].as_str().unwrap_or_default(), out),
                Some("thinking") => {
                    let thinking = &part["thinking"];
                    let pieces = thinking
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|t| t["text"].as_str());
                    let text: String = thinking.as_str().into_iter().chain(pieces).collect();
                    self.blocks.reasoning(&text, out);
                }
                _ => {}
            }
        }
    }

    fn end_reasoning(&mut self) {
        if self.blocks.is_reasoning() {
            self.blocks.mark(self.details_meta());
        }
    }

    fn call(&mut self, position: usize, delta: &Value, out: &mut Vec<Event>) {
        let index = u64_at(delta, "/index").unwrap_or(position as u64);
        let call = self.calls.entry(index).or_default();
        let announced = self.announced.entry(index).or_default();
        if let Some(id) = delta["id"]
            .as_str()
            .filter(|id| !id.is_empty() && call.id.is_empty())
        {
            call.id = id.into();
        }
        let signature = str_at(delta, "/extra_content/google/thought_signature");
        if let Some(signature) = signature {
            call.meta = meta(&self.provider, [("thoughtSignature", signature.into())]);
        }
        if let Some(name) = str_at(delta, "/function/name").filter(|n| !n.is_empty() && call.name.is_empty())
        {
            call.name = name.into();
        }
        let input = str_at(delta, "/function/arguments").unwrap_or_default();
        if *announced {
            return call.input(input, out);
        }
        call.input.push_str(input);
        // Some servers send the arguments before the name.
        if !call.name.is_empty() {
            *announced = true;
            if call.id.is_empty() {
                call.id = new_id();
            }
            call.announce(out);
            let early = std::mem::take(&mut call.input);
            call.input(&early, out);
        }
    }

    fn reason(&self) -> FinishReason {
        match self.finish.as_deref() {
            Some("stop") if self.refused => FinishReason::ContentFilter,
            Some("stop") => FinishReason::Stop,
            Some("length" | "model_length") => FinishReason::Length,
            Some("content_filter") => FinishReason::ContentFilter,
            Some("function_call" | "tool_calls") => FinishReason::ToolCalls,
            Some("error") => FinishReason::Error,
            _ => FinishReason::Other,
        }
    }

    fn usage(&self) -> Usage {
        let Some(raw) = &self.usage else {
            return Usage::default();
        };
        let input = u64_at(raw, "/prompt_tokens").unwrap_or(0);
        let mut output = u64_at(raw, "/completion_tokens").unwrap_or(0);
        let mut read = u64_at(raw, "/prompt_tokens_details/cached_tokens");
        let mut write = u64_at(raw, "/prompt_tokens_details/cache_write_tokens");
        let mut reasoning = u64_at(raw, "/completion_tokens_details/reasoning_tokens");
        match self.vendor {
            Chat::Groq => {}
            Chat::Mistral => {
                read = u64_at(raw, "/num_cached_tokens")
                    .or(read)
                    .or(u64_at(raw, "/prompt_token_details/cached_tokens"))
                    .filter(|n| *n > 0);
            }
            Chat::Alibaba => {
                write = Some(u64_at(raw, "/prompt_tokens_details/cache_creation_input_tokens").unwrap_or(0));
                read = read.or(Some(0));
                reasoning = reasoning.or(Some(0));
            }
            _ => {
                read = read.or(Some(0));
                reasoning = reasoning.or(Some(0));
            }
        }
        // DeepInfra leaves reasoning out of its completion count.
        if self.vendor == Chat::DeepInfra && reasoning.unwrap_or(0) > output {
            output += reasoning.unwrap_or(0);
        }
        Usage {
            input: Some(input),
            no_cache: Some(input.saturating_sub(read.unwrap_or(0) + write.unwrap_or(0))),
            cache_read: read,
            cache_write: write,
            output: Some(output),
            text: Some(output.saturating_sub(reasoning.unwrap_or(0))),
            reasoning,
            raw: Some(raw.clone()),
        }
    }
}

impl Parser for Stream {
    fn event(&mut self, value: &Value, out: &mut Vec<Event>) -> Result<(), ModelError> {
        if !value["error"].is_null() {
            return Err(ModelError::from_event(value));
        }
        for usage in [&value["usage"], &value["x_groq"]["usage"]] {
            if usage.is_object() {
                self.usage = Some(usage.clone());
            }
        }
        if let Some(provider) = value["provider"].as_str() {
            self.served_by = Some(provider.into());
        }
        let choice = &value["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish = Some(reason.into());
        }
        let delta = &choice["delta"];
        self.reasoning(delta, out);
        self.content(&delta["content"], out);
        if let Some(refusal) = delta["refusal"].as_str().filter(|r| !r.is_empty()) {
            self.refused = true;
            self.blocks.text(refusal, out);
        }
        for annotation in delta["annotations"].as_array().into_iter().flatten() {
            if let Some(url) = str_at(annotation, "/url_citation/url") {
                let title = str_at(annotation, "/url_citation/title").map(str::to_owned);
                out.push(Event::Source {
                    url: url.into(),
                    title,
                });
            }
        }
        if let Some(calls) = delta["tool_calls"].as_array().filter(|c| !c.is_empty()) {
            if self.blocks.is_reasoning() {
                self.end_reasoning();
                self.blocks.end(out);
            }
            for (i, call) in calls.iter().enumerate() {
                self.call(i, call, out);
            }
        }
        Ok(())
    }

    fn finish(&mut self, out: &mut Vec<Event>) -> Result<(), ModelError> {
        self.end_reasoning();
        self.blocks.end(out);
        let mut details = Some(self.details_meta());
        let any_call = !self.calls.is_empty();
        for (index, mut call) in std::mem::take(&mut self.calls) {
            if !self.announced.get(&index).copied().unwrap_or(false) {
                return Err(ModelError::new("Expected 'function.name' to be a string."));
            }
            // The first call carries the reasoning, for a step that had no reasoning part.
            if let Some(details) = details.take()
                && !details.is_empty()
            {
                call.meta = details;
            }
            call.done(out);
        }
        let strict = !matches!(
            self.vendor,
            Chat::OpenRouter | Chat::OpenAi | Chat::Groq | Chat::Mistral | Chat::Alibaba
        );
        if strict && self.finish.is_none() {
            return Err(ModelError::new("Response stream ended without a finish reason."));
        }
        let mut reason = self.reason();
        // A gateway may say "stop" for a step that called tools.
        if self.vendor == Chat::OpenRouter
            && any_call
            && matches!(reason, FinishReason::Stop | FinishReason::Other)
        {
            reason = FinishReason::ToolCalls;
        }
        let mut own = self.details_meta();
        if let (Some(served), Some(fields)) = (
            &self.served_by,
            own.get_mut("openrouter").and_then(Value::as_object_mut),
        ) {
            fields.insert("provider".into(), served.as_str().into());
        }
        out.push(finish(reason, self.finish.clone(), self.usage(), own));
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// After a switch of model the history holds what another vendor signed.
    #[test]
    fn only_the_own_vendors_reasoning_goes_back() {
        let sent = |model: Option<&str>, format: Value| {
            let detail =
                json!({ "type": "reasoning.text", "text": "Nghĩ", "signature": "S", "format": format });
            let message: Message = serde_json::from_value(json!({ "role": "assistant", "content": [
                { "type": "reasoning", "text": "Nghĩ", "providerOptions": { "openrouter": { "reasoning_details": [detail] } } },
            ] }))
            .unwrap();
            let mut out = Map::new();
            openrouter_reasoning(model, &message, &message.as_parts(), "Nghĩ".into(), &mut out);
            let sent = out["reasoning_details"].as_array().unwrap().len();
            // The plain text goes along with the details or not at all.
            assert_eq!(out.contains_key("reasoning"), sent == 1);
            sent == 1
        };
        let kept = |model: &str, format: Value| sent(Some(model), format);
        // A gateway may write "xai/…" or "vertex/…".
        assert!(sent(None, json!("google-gemini-v1")));
        let (gemini, gpt) = (json!("google-gemini-v1"), json!("openai-responses-v1"));
        assert!(kept("google/gemini-3.8-flash", gemini.clone()) && kept("openai/gpt-6-luna", gpt.clone()));
        assert!(!kept("openai/gpt-6-luna", gemini) && !kept("google/gemini-3.8-flash", gpt));
        // Review R15-1: an id that names no vendor.
        for id in ["openrouter/auto", "claude-sonnet-5-6", "gemini-3.8-flash"] {
            assert!(
                kept(id, json!("google-gemini-v1")) && kept(id, json!("anthropic-claude-v1")),
                "{id}"
            );
        }
        assert!(
            kept("deepseek/deepseek-v4.1-flash", json!("unknown"))
                && kept("deepseek/deepseek-v4.1-flash", Value::Null)
        );
    }
}
