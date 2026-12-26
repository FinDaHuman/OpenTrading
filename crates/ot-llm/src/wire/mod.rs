//! The request bodies and reply streams of each API. Every format turns a [`Request`] into JSON and its
//! stream into [`Event`]s; nothing here touches the network.

mod anthropic;
mod chat;
mod cohere;
mod gemini;
mod responses;

pub use gemini::merge_turns;

use crate::error::ModelError;
use crate::message::Options;
use crate::providers::Wire;
use crate::request::{Event, Finish, FinishReason, Request, Usage};
use crate::routing::Routing;
use serde_json::{Map, Value, json};

/// What a request goes to, as far as its body depends on it.
#[derive(Clone, Copy, Debug)]
pub struct Endpoint<'a> {
    pub wire: Wire,
    /// Catalog provider id: the options key of an OpenAI-compatible provider.
    pub provider: &'a str,
    pub model: &'a str,
    /// The request goes to openrouter.ai.
    pub openrouter: bool,
    pub routing: Option<&'a Routing>,
    /// The model's output limit (catalog).
    pub max_output: Option<u64>,
}

impl Endpoint<'_> {
    /// Path after the base URL.
    pub fn path(&self) -> String {
        match self.wire {
            Wire::Chat(_) => "/chat/completions".into(),
            Wire::Responses(crate::providers::Responses::Perplexity) => "/v1/agent".into(),
            Wire::Responses(_) => "/responses".into(),
            Wire::Anthropic => "/messages".into(),
            Wire::Cohere => "/chat".into(),
            Wire::Gemini => {
                let model = self.model;
                let path = if model.contains('/') {
                    model.to_owned()
                } else {
                    format!("models/{model}")
                };
                format!("/{path}:streamGenerateContent?alt=sse")
            }
        }
    }

    pub fn body(&self, request: &Request) -> Value {
        match self.wire {
            Wire::Chat(vendor) => chat::body(self, vendor, request),
            Wire::Responses(vendor) => responses::body(self, vendor, request),
            Wire::Anthropic => anthropic::body(self, request),
            Wire::Gemini => gemini::body(self, request),
            Wire::Cohere => cohere::body(self, request),
        }
    }

    /// Beta features the body uses (`anthropic-beta`).
    pub fn betas(&self, request: &Request) -> Vec<&'static str> {
        if self.wire == Wire::Anthropic {
            anthropic::betas(self, request)
        } else {
            Vec::new()
        }
    }

    pub fn parser(&self) -> Box<dyn Parser> {
        match self.wire {
            Wire::Chat(vendor) => Box::new(chat::Stream::new(vendor, self.provider)),
            Wire::Responses(vendor) => Box::new(responses::Stream::new(vendor)),
            Wire::Anthropic => Box::new(anthropic::Stream::default()),
            Wire::Gemini => Box::new(gemini::Stream::default()),
            Wire::Cohere => Box::new(cohere::Stream::default()),
        }
    }
}

/// Reads one reply. An error ends it.
pub trait Parser: Send {
    fn event(&mut self, value: &Value, out: &mut Vec<Event>) -> Result<(), ModelError>;
    /// The stream ended normally: close what is open and report the finish.
    fn finish(&mut self, out: &mut Vec<Event>) -> Result<(), ModelError>;
}

/// The open text and reasoning blocks, for formats that do not mark where one ends.
#[derive(Default)]
struct Blocks {
    open: Option<Open>,
    count: usize,
}

struct Open {
    id: String,
    reasoning: bool,
    meta: Options,
}

impl Blocks {
    fn text(&mut self, text: &str, out: &mut Vec<Event>) {
        if !text.is_empty() {
            let id = self.start(false, out);
            out.push(Event::TextDelta {
                id,
                text: text.into(),
            });
        }
    }

    fn reasoning(&mut self, text: &str, out: &mut Vec<Event>) {
        if !text.is_empty() {
            let id = self.start(true, out);
            out.push(Event::ReasoningDelta {
                id,
                text: text.into(),
            });
        }
    }

    /// Metadata the block carries when it ends; the last one given wins.
    fn mark(&mut self, meta: Options) {
        if let Some(open) = &mut self.open
            && !meta.is_empty()
        {
            open.meta = meta;
        }
    }

    fn is_reasoning(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.reasoning)
    }

    fn start(&mut self, reasoning: bool, out: &mut Vec<Event>) -> String {
        if let Some(open) = &self.open
            && open.reasoning == reasoning
        {
            return open.id.clone();
        }
        self.end(out);
        let id = self.count.to_string();
        self.count += 1;
        out.push(if reasoning {
            Event::ReasoningStart { id: id.clone() }
        } else {
            Event::TextStart { id: id.clone() }
        });
        self.open = Some(Open {
            id: id.clone(),
            reasoning,
            meta: Map::new(),
        });
        id
    }

    fn end(&mut self, out: &mut Vec<Event>) {
        if let Some(Open { id, reasoning, meta }) = self.open.take() {
            out.push(if reasoning {
                Event::ReasoningEnd { id, meta }
            } else {
                Event::TextEnd { id, meta }
            });
        }
    }
}

/// A tool call being streamed.
#[derive(Default)]
struct PendingCall {
    id: String,
    name: String,
    input: String,
    meta: Options,
}

impl PendingCall {
    fn new(id: &str, name: &str) -> Self {
        let id = if id.is_empty() { new_id() } else { id.to_owned() };
        Self {
            id,
            name: name.into(),
            ..Self::default()
        }
    }

    fn announce(&self, out: &mut Vec<Event>) {
        out.push(Event::ToolInputStart {
            id: self.id.clone(),
            name: self.name.clone(),
        });
    }

    fn input(&mut self, delta: &str, out: &mut Vec<Event>) {
        if !delta.is_empty() {
            self.input.push_str(delta);
            out.push(Event::ToolInputDelta {
                id: self.id.clone(),
                delta: delta.into(),
            });
        }
    }

    fn done(self, out: &mut Vec<Event>) {
        out.push(Event::ToolInputEnd { id: self.id.clone() });
        let input = if self.input.trim().is_empty() {
            "{}".into()
        } else {
            self.input
        };
        out.push(Event::ToolCall {
            id: self.id,
            name: self.name,
            input,
            meta: self.meta,
        });
    }
}

/// An id for a call the provider gave none: 16 characters, like the ids sessions already hold.
fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_owned()
}

fn finish(reason: FinishReason, raw_reason: Option<String>, usage: Usage, meta: Options) -> Event {
    Event::Finish(Box::new(Finish {
        reason,
        raw_reason,
        usage,
        meta,
    }))
}

/// `value[a][b]…` as a string.
fn str_at<'a>(value: &'a Value, pointer: &str) -> Option<&'a str> {
    value.pointer(pointer).and_then(Value::as_str)
}

fn u64_at(value: &Value, pointer: &str) -> Option<u64> {
    let n = value.pointer(pointer)?;
    n.as_u64()
        .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
}

/// A tool call's arguments as sent back: the JSON text of its input.
fn arguments(input: &Value) -> String {
    match input {
        // The model's own text, when it was not valid JSON.
        Value::String(text) => text.clone(),
        _ => ot_base::js::stringify(input),
    }
}

fn number(n: f64) -> Value {
    if n.fract() == 0.0 {
        json!(n as i64)
    } else {
        json!(n)
    }
}
