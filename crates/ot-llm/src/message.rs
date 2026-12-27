//! Conversation messages. The JSON shape is the AI SDK's `ModelMessage`, because session files of
//! 0.7.0 and earlier hold it. Fields this build does not know survive a round trip.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// `providerOptions`: vendor → that vendor's own settings for a message or a part.
pub type Options = Map<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub role: Role,
    pub content: Content,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<Options>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Content {
    Text(String),
    Parts(Vec<Part>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Part {
    Text(TextPart),
    Reasoning(TextPart),
    Image(ImagePart),
    File(FilePart),
    ToolCall(ToolCall),
    ToolResult(ToolResult),
    /// A part this build has no use for; kept as it is.
    #[serde(untagged)]
    Other(Value),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextPart {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<Options>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The older way to hold a picture (`image`), still read from sessions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagePart {
    pub image: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<Options>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePart {
    pub data: Value,
    #[serde(default)]
    pub media_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<Options>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_call_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_name: String,
    #[serde(default)]
    pub input: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<Options>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResult {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_call_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<ToolOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<Options>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ToolOutput {
    Text {
        value: String,
    },
    ErrorText {
        value: String,
    },
    Json {
        value: Value,
    },
    ErrorJson {
        value: Value,
    },
    /// Text, files and vendor parts (`tool-reference`) in one result.
    Content {
        value: Vec<Value>,
    },
    ExecutionDenied {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(untagged)]
    Other(Value),
}

impl ToolOutput {
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text { value: value.into() }
    }

    pub fn error(value: impl Into<String>) -> Self {
        Self::ErrorText { value: value.into() }
    }

    pub fn is_error(&self) -> bool {
        matches!(
            self,
            Self::ErrorText { .. } | Self::ErrorJson { .. } | Self::ExecutionDenied { .. }
        )
    }

    /// The result as one string, for APIs whose tool messages hold only text.
    pub fn flat(&self) -> String {
        match self {
            Self::Text { value } | Self::ErrorText { value } => value.clone(),
            Self::Json { value } | Self::ErrorJson { value } => ot_base::js::stringify(value),
            Self::Content { value } => ot_base::js::stringify(&Value::Array(value.clone())),
            Self::ExecutionDenied { reason } => reason.clone().unwrap_or_else(|| DENIED.into()),
            Self::Other(value) => ot_base::js::stringify(value.get("value").unwrap_or(value)),
        }
    }
}

pub(crate) const DENIED: &str = "Tool call execution denied.";

impl Message {
    pub fn new(role: Role, content: Content) -> Self {
        Self {
            role,
            content,
            provider_options: None,
            extra: Map::new(),
        }
    }

    pub fn system(text: impl Into<String>) -> Self {
        Self::new(Role::System, Content::Text(text.into()))
    }

    pub fn user(text: impl Into<String>) -> Self {
        Self::new(Role::User, Content::Text(text.into()))
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(Role::Assistant, Content::Text(text.into()))
    }

    pub fn parts(role: Role, parts: Vec<Part>) -> Self {
        Self::new(role, Content::Parts(parts))
    }

    /// The parts, a plain string counting as one text part.
    pub fn as_parts(&self) -> Vec<Part> {
        match &self.content {
            Content::Text(text) => vec![Part::text(text.clone())],
            Content::Parts(parts) => parts.clone(),
        }
    }

    /// Every text in the message, joined.
    pub fn text(&self) -> String {
        match &self.content {
            Content::Text(text) => text.clone(),
            Content::Parts(parts) => parts
                .iter()
                .filter_map(|p| {
                    if let Part::Text(t) = p {
                        Some(t.text.as_str())
                    } else {
                        None
                    }
                })
                .collect(),
        }
    }
}

impl Part {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(TextPart {
            text: text.into(),
            ..TextPart::default()
        })
    }

    pub fn options(&self) -> Option<&Options> {
        match self {
            Self::Text(p) | Self::Reasoning(p) => p.provider_options.as_ref(),
            Self::Image(p) => p.provider_options.as_ref(),
            Self::File(p) => p.provider_options.as_ref(),
            Self::ToolCall(p) => p.provider_options.as_ref(),
            Self::ToolResult(p) => p.provider_options.as_ref(),
            Self::Other(v) => v.get("providerOptions").and_then(Value::as_object),
        }
    }

    /// The picture or document this part holds.
    pub fn media(&self) -> Option<Media> {
        match self {
            Self::Image(p) => Media::read(&p.image, p.media_type.as_deref().unwrap_or("image/*")),
            Self::File(p) => Media::read(&p.data, &p.media_type).map(|m| Media {
                filename: p.filename.clone(),
                ..m
            }),
            _ => None,
        }
    }
}

/// `options[vendor][key]`.
pub fn option<'a>(options: Option<&'a Options>, vendor: &str, key: &str) -> Option<&'a Value> {
    options?.get(vendor)?.get(key).filter(|v| !v.is_null())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub media_type: String,
    pub source: Source,
    pub filename: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Base64, without a `data:` prefix.
    Data(String),
    Url(String),
}

impl Media {
    /// Reads base64, a `data:` URL, a web URL, or the tagged object (`{type:"data",data}`) of newer SDKs.
    pub fn read(data: &Value, media_type: &str) -> Option<Self> {
        let text = match data {
            Value::String(text) => text.as_str(),
            Value::Object(o) => o.get("data").or_else(|| o.get("url"))?.as_str()?,
            _ => return None,
        };
        let done = |media_type: &str, source| {
            Some(Self {
                media_type: media_type.into(),
                source,
                filename: None,
            })
        };
        if text.starts_with("http://") || text.starts_with("https://") {
            return done(media_type, Source::Url(text.into()));
        }
        if let Some((head, body)) = text.strip_prefix("data:").and_then(|rest| rest.split_once(',')) {
            let own = head.split(';').next().unwrap_or_default();
            return done(
                if own.is_empty() { media_type } else { own },
                Source::Data(body.into()),
            );
        }
        // `image` or `image/*`: the bytes say which.
        let full = if media_type.contains('/') && !media_type.ends_with("/*") {
            media_type
        } else {
            sniff(text)
        };
        done(full, Source::Data(text.into()))
    }

    pub fn is_image(&self) -> bool {
        self.media_type.starts_with("image/")
    }

    /// As a URL: itself, or a `data:` URL.
    pub fn url(&self) -> String {
        match &self.source {
            Source::Url(url) => url.clone(),
            Source::Data(data) => format!("data:{};base64,{data}", self.media_type),
        }
    }
}

fn sniff(base64: &str) -> &'static str {
    match base64 {
        b if b.starts_with("iVBOR") => "image/png",
        b if b.starts_with("/9j/") => "image/jpeg",
        b if b.starts_with("R0lG") => "image/gif",
        b if b.starts_with("UklG") => "image/webp",
        b if b.starts_with("JVBER") => "application/pdf",
        _ => "image/jpeg",
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_what_it_does_not_know() {
        let raw = json!([
            {"role":"user","content":"hi","harness":{"kind":"nudge"}},
            {"role":"assistant","content":[
                {"type":"reasoning","text":"a","providerOptions":{"anthropic":{"signature":"s"}}},
                {"type":"tool-call","toolCallId":"1","toolName":"t","input":{"b":1,"a":2},"providerExecuted":false},
                {"type":"reasoning-file","data":"x"}]},
            {"role":"tool","content":[
                {"type":"tool-result","toolCallId":"1","toolName":"t","output":{"type":"content","value":[{"type":"text","text":"x"}]}},
                {"type":"tool-result","toolCallId":"2","toolName":"t","output":{"type":"later","x":1}}]}
        ]);
        let messages: Vec<Message> = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(serde_json::to_value(&messages).unwrap(), raw);
    }

    #[test]
    fn media_forms() {
        let png = Media::read(&json!("iVBORw0"), "image/*").unwrap();
        assert_eq!(png.url(), "data:image/png;base64,iVBORw0");
        assert_eq!(
            Media::read(&json!({"type":"data","data":"iVBORw0"}), "image/png").unwrap(),
            png
        );
        assert_eq!(
            Media::read(&json!("data:image/png;base64,iVBORw0"), "image").unwrap(),
            png
        );
        assert_eq!(
            Media::read(&json!("https://a/b.png"), "image/png").unwrap().url(),
            "https://a/b.png"
        );
    }
}
