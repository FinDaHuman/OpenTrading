//! A session's title: one small request after the first turn. A failure keeps the fallback title.

use crate::agent::Harness;
use crate::chat::{Override, Resolved, resolve_target};
use ot_base::config::Config;
use ot_base::{js, re};
use ot_llm::effort::side_request;
use ot_llm::retry::RetryOptions;
use ot_llm::{Message, Request};
use tokio_util::sync::CancellationToken;

/// The model of side calls: `webModel` in the config, the cheap one the user picked, else the session's.
pub async fn side_target(harness: &Harness) -> Option<Resolved> {
    let config = Config::load(&harness.home);
    let own = |key: &str| {
        config
            .str(&format!("webModel.{key}"))
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let wanted = Override {
        model: own("model"),
        provider: own("provider"),
    };
    let wanted = if wanted.model.is_some() {
        wanted
    } else {
        Override::default()
    };
    resolve_target(&harness.home, &harness.catalog, &wanted)
        .await
        .ok()
}

/// One line without quotes or punctuation, at most 50 characters.
fn clean(text: &str) -> String {
    let plain = re!("[\"'“”‘’.!?…\n]").replace_all(text, " ");
    js::head(&plain.split_whitespace().collect::<Vec<_>>().join(" "), 50).to_owned()
}

pub async fn generate(harness: &Harness, first_text: &str) -> Option<String> {
    let text = first_text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = js::head(&text, 500);
    if text.is_empty() {
        return None;
    }
    let resolved = side_target(harness).await?;
    // Room for the title's few words, plus the least reasoning of a model that thinks.
    let (options, max_output_tokens) = side_request(&resolved.target, 256);
    let prompt = harness.prompts.file("title");
    let prompt = prompt.as_deref().unwrap_or(
        "Write a short Vietnamese title for the conversation below. Return one line only, no explanation.",
    );
    let request = Request {
        messages: vec![Message::system(prompt), Message::user(text)],
        max_output_tokens: Some(max_output_tokens),
        options: options.unwrap_or_default(),
        ..Request::default()
    };
    // A side request: a failure never spends more quota.
    let once = RetryOptions {
        max_retries: Some(0),
        ..RetryOptions::default()
    };
    let model = resolved.model(None).ok()?;
    let reply = model
        .generate(&request, &CancellationToken::new(), &once, None)
        .await
        .ok()?;
    Some(clean(&reply.text)).filter(|title| !title.is_empty())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/session/title", "cleanTitle", |a| {
            super::clean(a[0].as_str().unwrap()).into()
        });
    }
}
