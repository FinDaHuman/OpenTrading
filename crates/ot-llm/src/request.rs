//! One request to a model and the events of its reply, the same for every provider.

use crate::message::{Message, Options};
use serde_json::{Map, Value};

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub messages: Vec<Message>,
    pub tools: Vec<ToolDef>,
    /// Tools the provider runs itself (web search), exactly as they go into its `tools`.
    pub provider_tools: Vec<Value>,
    pub tool_choice: Option<ToolChoice>,
    pub max_output_tokens: Option<u64>,
    pub temperature: Option<f64>,
    /// Vendor → settings (effort, thinking…).
    pub options: Options,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolDef {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub options: Options,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Tool(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishReason {
    Stop,
    Length,
    ContentFilter,
    ToolCalls,
    Error,
    Other,
}

impl FinishReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Length => "length",
            Self::ContentFilter => "content-filter",
            Self::ToolCalls => "tool-calls",
            Self::Error => "error",
            Self::Other => "other",
        }
    }
}

/// Tokens of one request. A number the provider did not report is `None`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// All input, cached or not.
    pub input: Option<u64>,
    pub no_cache: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    pub output: Option<u64>,
    pub text: Option<u64>,
    pub reasoning: Option<u64>,
    /// The provider's own object.
    pub raw: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    ReasoningStart {
        id: String,
    },
    ReasoningDelta {
        id: String,
        text: String,
    },
    /// `meta`: the part's `providerOptions` (signature, item id), to send back with it later.
    ReasoningEnd {
        id: String,
        meta: Options,
    },
    TextStart {
        id: String,
    },
    TextDelta {
        id: String,
        text: String,
    },
    TextEnd {
        id: String,
        meta: Options,
    },
    ToolInputStart {
        id: String,
        name: String,
    },
    ToolInputDelta {
        id: String,
        delta: String,
    },
    ToolInputEnd {
        id: String,
    },
    /// A complete call. `input` is the model's JSON text, not yet parsed or checked.
    ToolCall {
        id: String,
        name: String,
        input: String,
        meta: Options,
    },
    /// A page a provider-run search read.
    Source {
        url: String,
        title: Option<String>,
    },
    Finish(Box<Finish>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finish {
    pub reason: FinishReason,
    pub raw_reason: Option<String>,
    pub usage: Usage,
    pub meta: Options,
}

/// `{vendor: {key: value}}`.
pub(crate) fn meta(vendor: &str, fields: impl IntoIterator<Item = (&'static str, Value)>) -> Options {
    let fields: Map<String, Value> = fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
    if fields.is_empty() {
        Map::new()
    } else {
        Map::from_iter([(vendor.to_owned(), Value::Object(fields))])
    }
}

/// Copies onto `body` the keys whose value is there: JSON has no `undefined`.
pub(crate) fn put(body: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        body.insert(key.to_owned(), value.into());
    }
}
