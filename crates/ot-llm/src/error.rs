//! What a failed model request says, in the shape retry and the error line read.

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelError {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_headers: Option<IndexMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_retryable: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<Box<ModelError>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<Box<ModelError>>,
}

pub const ABORTED: &str = "AbortError";
pub const TIMEOUT: &str = "TimeoutError";
pub const REQUEST_OVER_QUOTA: &str = "RequestOverQuota";
pub const BUDGET: &str = "RequestBudgetExceeded";
/// Something the user must set up first (provider, key, model); its message is shown as it is.
pub const SETUP: &str = "ChatSetupError";

impl ModelError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: Some(message.into()),
            ..Self::default()
        }
    }

    pub fn named(name: &str, message: impl Into<String>) -> Self {
        Self {
            name: Some(name.into()),
            ..Self::new(message)
        }
    }

    pub fn aborted() -> Self {
        Self::named(ABORTED, "Aborted")
    }

    pub fn is(&self, name: &str) -> bool {
        self.name.as_deref() == Some(name)
    }

    pub fn text(&self) -> &str {
        self.message.as_deref().unwrap_or_default()
    }

    /// The network failed before or while a reply arrived. `status`: the reply had already begun.
    pub(crate) fn network(error: &reqwest::Error, status: Option<u16>) -> Self {
        // reqwest's own text hides the reason one or two levels down.
        let mut reason = error.to_string();
        let mut source = std::error::Error::source(error);
        while let Some(inner) = source {
            reason = format!("{reason}: {inner}");
            source = inner.source();
        }
        // The message must not repeat the URL: Gemini-style keys and proxies can put secrets there.
        if let Some(url) = error.url() {
            reason = reason.replace(url.as_str(), url.host_str().unwrap_or("?"));
        }
        let cause = Box::new(Self::new(format!("network error: {reason}")));
        match status {
            Some(status) => Self {
                status_code: Some(status),
                cause: Some(cause),
                ..Self::new("Failed to process successful response")
            },
            None => Self {
                is_retryable: Some(true),
                cause: Some(cause),
                ..Self::new(format!("Cannot connect to API: {reason}"))
            },
        }
    }

    pub(crate) fn from_response(status: u16, headers: &reqwest::header::HeaderMap, body: String) -> Self {
        let message = serde_json::from_str::<Value>(&body)
            .ok()
            .and_then(|v| message_of(&v));
        let fallback = || {
            reqwest::StatusCode::from_u16(status)
                .ok()
                .and_then(|s| s.canonical_reason())
                .map_or_else(|| format!("HTTP {status}"), str::to_owned)
        };
        Self {
            message: Some(message.unwrap_or_else(fallback)),
            status_code: Some(status),
            response_body: Some(body),
            response_headers: Some(
                headers
                    .iter()
                    .filter(|(k, _)| *k != "set-cookie")
                    .filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_owned())))
                    .collect(),
            ),
            is_retryable: Some(matches!(status, 408 | 409 | 429) || status >= 500),
            ..Self::default()
        }
    }

    /// An error sent inside a stream whose HTTP status was 200.
    pub(crate) fn from_event(value: &Value) -> Self {
        let code = value.pointer("/error/code").or_else(|| value.get("code"));
        let status = code
            .and_then(Value::as_u64)
            .and_then(|c| u16::try_from(c).ok())
            .filter(|c| (400..600).contains(c))
            .or_else(|| {
                let kind = value
                    .pointer("/error/type")
                    .or_else(|| value.pointer("/error/status"))
                    .and_then(Value::as_str)?;
                match kind {
                    "overloaded_error" | "UNAVAILABLE" => Some(529),
                    "rate_limit_error" | "RESOURCE_EXHAUSTED" => Some(429),
                    "api_error" | "INTERNAL" => Some(500),
                    _ => None,
                }
            });
        Self {
            message: Some(message_of(value).unwrap_or_else(|| ot_base::js::stringify(value))),
            status_code: status,
            response_body: Some(ot_base::js::stringify(value)),
            ..Self::default()
        }
    }
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            self.message
                .as_deref()
                .or(self.name.as_deref())
                .unwrap_or("lỗi không rõ"),
        )
    }
}

impl std::error::Error for ModelError {}

/// The sentence an error body carries, across the shapes the providers use.
fn message_of(body: &Value) -> Option<String> {
    // Google's streaming endpoint wraps an error in an array.
    let body = body.as_array().and_then(|a| a.first()).unwrap_or(body);
    let error = body.get("error").unwrap_or(body);
    if let Some(text) = error.as_str() {
        return Some(text.to_owned());
    }
    let own = ["message", "detail", "type"]
        .iter()
        .find_map(|k| error.get(*k).and_then(Value::as_str));
    // OpenRouter passes on what the provider behind it said.
    let Some(metadata) = error.get("metadata").filter(|m| m.is_object()) else {
        return own
            .or_else(|| body.get("message").and_then(Value::as_str))
            .map(str::to_owned);
    };
    let raw = metadata.get("raw").and_then(raw_message);
    let said = raw.or_else(|| own.map(str::to_owned)).unwrap_or_default();
    match metadata
        .get("provider_name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
    {
        Some(provider) => Some(format!("[{provider}] {said}")),
        None => Some(said),
    }
}

fn raw_message(raw: &Value) -> Option<String> {
    if let Some(text) = raw.as_str() {
        return match serde_json::from_str::<Value>(text) {
            Ok(inner) if inner.is_object() => raw_message(&inner),
            _ => Some(text.to_owned()),
        };
    }
    let object = raw.as_object()?;
    ["message", "error", "detail", "details", "msg"]
        .iter()
        .find_map(|field| match object.get(*field)? {
            Value::String(text) if !text.is_empty() => Some(text.clone()),
            nested @ (Value::Object(_) | Value::Array(_)) => raw_message(nested),
            _ => None,
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_every_error_shape() {
        for (body, want) in [
            (json!({"error":{"message":"a"}}), "a"),
            (json!([{"error":{"message":"gg","status":"X"}}]), "gg"),
            (json!({"message":"cohere"}), "cohere"),
            (json!({"error":"plain"}), "plain"),
            (
                json!({"error":{"message":"up","metadata":{"provider_name":"P","raw":"{\"error\":{\"message\":\"deep\"}}"}}}),
                "[P] deep",
            ),
            (
                json!({"error":{"message":"up","metadata":{"raw":"text"}}}),
                "text",
            ),
        ] {
            assert_eq!(message_of(&body).unwrap(), want, "{body}");
        }
    }
}
