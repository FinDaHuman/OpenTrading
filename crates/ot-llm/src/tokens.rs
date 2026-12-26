//! Rough token counts, for budgets the provider's own count comes too late for.

use ot_base::{js, re};
use serde_json::Value;

pub const IMAGE_TOKENS: u64 = 1600;

/// Four characters a token.
pub fn estimate(text: &str) -> u64 {
    js::len(text).div_ceil(4) as u64
}

/// Estimated size of messages (any JSON); an image counts as [`IMAGE_TOKENS`], not as its base64 text.
pub fn tokens_of(messages: &Value) -> u64 {
    let mut images = 0;
    let text = js::stringify(&without_images(messages, &mut images));
    estimate(&text) + images * IMAGE_TOKENS
}

fn without_images(value: &Value, images: &mut u64) -> Value {
    match value {
        Value::Array(items) => items.iter().map(|v| without_images(v, images)).collect(),
        Value::Object(o) => {
            // Only the base64 of an image part, not any long "data".
            let part = o.contains_key("mediaType")
                || matches!(
                    o.get("type").and_then(Value::as_str),
                    Some("image" | "image-data" | "media" | "file" | "data")
                );
            o.iter()
                .map(|(k, v)| match v.as_str() {
                    Some(text) if part && matches!(k.as_str(), "image" | "data") && js::len(text) > 1000 => {
                        *images += 1;
                        (k.clone(), Value::from(""))
                    }
                    _ => (k.clone(), without_images(v, images)),
                })
                .collect()
        }
        _ => value.clone(),
    }
}

/// Whether an error says the request does not fit the context window, in any provider's words.
/// Quota and auth errors may mention tokens too; they are never a reason to compact.
pub fn is_context_overflow(message: &str) -> bool {
    re!(concat!(
        r"(?i)context (length|window)|too long|maximum context|token limit|too many tokens",
        r"|request_too_large|request entity too large",
        r"|input token count.*exceeds the maximum",
        r"|tokens in request more than max tokens allowed",
        r"|maximum prompt length is [0-9]+",
        r"|reduce the length of the messages",
        r"|exceeds (the )?maximum allowed input length of [0-9,]+ tokens?",
        r"|input \([0-9]+ tokens\) is longer than the model'?s context length",
        r"|exceeds the limit of [0-9]+",
        r"|exceeds the available context size",
        r"|greater than the context length",
        r"|exceeded model token limit",
        r"|prompt has [0-9,]+ tokens?, but the configured context size is",
    ))
    .is_match(message)
        && !re!(r"(?i)(?-u:\b)(429|401|403)(?-u:\b)|quota|rate.?limit|resource.?exhausted|too many requests")
            .is_match(message)
}

#[cfg(test)]
mod tests {
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        check_plain("core/compact", "isContextOverflow", |a| {
            json!(super::is_context_overflow(a[0].as_str().unwrap_or_default()))
        });
        check_plain("core/compact", "tokensOf", |a| json!(super::tokens_of(&a[0])));
    }
}
