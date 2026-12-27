//! Which API a provider's model speaks, at what address, and which models the pickers offer.

use crate::catalog::{Catalog, CatalogModel, CatalogProvider};
use ot_base::{js, re};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use url::Url;

pub const OPENAI: &str = "@ai-sdk/openai";
pub const ANTHROPIC: &str = "@ai-sdk/anthropic";
pub const GOOGLE: &str = "@ai-sdk/google";
pub const GROQ: &str = "@ai-sdk/groq";
pub const OPENROUTER: &str = "@openrouter/ai-sdk-provider";
const OPENROUTER_MESSAGES_URL: &str = "https://openrouter.ai/api/v1";

/// Request and reply format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wire {
    /// OpenAI Chat Completions, as each vendor varies it.
    Chat(Chat),
    /// OpenAI Responses, as each vendor varies it.
    Responses(Responses),
    /// Anthropic Messages.
    Anthropic,
    Gemini,
    Cohere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chat {
    /// Any endpoint that says it is OpenAI-compatible.
    Compatible,
    /// A third party behind the OpenAI SDK.
    OpenAi,
    Groq,
    Mistral,
    DeepInfra,
    Cerebras,
    TogetherAi,
    Vercel,
    Alibaba,
    OpenRouter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Responses {
    OpenAi,
    XAi,
    Perplexity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Route {
    pub wire: Wire,
    /// Without a trailing slash.
    pub base_url: String,
}

/// The SDK package (how models.dev names an API) and the address the catalog gives, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sdk {
    pub npm: Option<String>,
    pub base_url: Option<String>,
}

impl Sdk {
    pub fn is(&self, npm: &str) -> bool {
        self.npm.as_deref() == Some(npm)
    }

    /// Claude spoken to through OpenRouter's Anthropic Messages API.
    pub fn is_openrouter_messages(&self) -> bool {
        self.is(ANTHROPIC) && is_openrouter_host(self.base_url.as_deref())
    }
}

/// Claude on OpenRouter goes through OpenRouter's Anthropic Messages API instead of Chat Completions:
/// only that format carries `defer_loading` and `tool_reference`, so loading a tool keeps the prompt
/// cache and the thinking already in the conversation. Config `openrouter.messagesApi: false` goes back.
static OPENROUTER_MESSAGES: AtomicBool = AtomicBool::new(true);

pub fn set_openrouter_messages(on: bool) {
    OPENROUTER_MESSAGES.store(on, Ordering::Relaxed);
}

/// The SDK and base URL a model is spoken to with: the catalog's, except Claude on OpenRouter itself.
pub fn sdk_of(provider: &CatalogProvider, model: &str) -> Sdk {
    resolve(provider, Some(model), OPENROUTER_MESSAGES.load(Ordering::Relaxed))
}

fn resolve(provider: &CatalogProvider, model: Option<&str>, messages: bool) -> Sdk {
    let own = model
        .and_then(|m| provider.models.get(m))
        .and_then(|m| m.provider.as_ref());
    let sdk = Sdk {
        npm: own.and_then(|o| o.npm.clone()).or_else(|| provider.npm.clone()),
        base_url: own.and_then(|o| o.api.clone()).or_else(|| provider.api.clone()),
    };
    // Only where native deferral applies: an older Claude gains nothing from the switch.
    let claude = model.is_some_and(|m| is_claude_on_openrouter(m) && supports_native_deferral(m));
    if messages && claude && sdk.is(OPENROUTER) && is_openrouter(sdk.base_url.as_deref()) {
        return Sdk {
            npm: Some(ANTHROPIC.into()),
            base_url: Some(OPENROUTER_MESSAGES_URL.into()),
        };
    }
    sdk
}

/// None when this build cannot speak to it.
pub fn route(provider: &CatalogProvider, model: Option<&str>) -> Option<Route> {
    let sdk = resolve(provider, model, OPENROUTER_MESSAGES.load(Ordering::Relaxed));
    let api = sdk.base_url.as_deref();
    // `${ACCOUNT_ID}`-style URLs need extra settings we do not collect.
    if api.is_some_and(|a| a.contains("${")) {
        return None;
    }
    let (wire, default) = match sdk.npm.as_deref().unwrap_or_default() {
        // Third parties that reuse the OpenAI SDK usually implement Chat Completions, not Responses.
        OPENAI if api.is_some_and(|a| !a.is_empty()) => (Wire::Chat(Chat::OpenAi), ""),
        OPENAI => (Wire::Responses(Responses::OpenAi), "https://api.openai.com/v1"),
        ANTHROPIC => (Wire::Anthropic, "https://api.anthropic.com/v1"),
        GOOGLE => (Wire::Gemini, "https://generativelanguage.googleapis.com/v1beta"),
        GROQ => (Wire::Chat(Chat::Groq), "https://api.groq.com/openai/v1"),
        "@ai-sdk/mistral" => (Wire::Chat(Chat::Mistral), "https://api.mistral.ai/v1"),
        "@ai-sdk/xai" => (Wire::Responses(Responses::XAi), "https://api.x.ai/v1"),
        "@ai-sdk/deepinfra" => (Wire::Chat(Chat::DeepInfra), "https://api.deepinfra.com/v1/openai"),
        "@ai-sdk/cerebras" => (Wire::Chat(Chat::Cerebras), "https://api.cerebras.ai/v1"),
        "@ai-sdk/cohere" => (Wire::Cohere, "https://api.cohere.com/v2"),
        "@ai-sdk/togetherai" => (Wire::Chat(Chat::TogetherAi), "https://api.together.xyz/v1"),
        "@ai-sdk/perplexity" => (
            Wire::Responses(Responses::Perplexity),
            "https://api.perplexity.ai",
        ),
        "@ai-sdk/vercel" => (Wire::Chat(Chat::Vercel), "https://api.v0.dev/v1"),
        "@ai-sdk/alibaba" => (
            Wire::Chat(Chat::Alibaba),
            "https://dashscope-intl.aliyuncs.com/compatible-mode/v1",
        ),
        OPENROUTER => (Wire::Chat(Chat::OpenRouter), OPENROUTER_MESSAGES_URL),
        // Anything else that exposes a base URL is spoken to as OpenAI-compatible.
        _ => (Wire::Chat(Chat::Compatible), ""),
    };
    let base = api
        .filter(|a| !a.is_empty())
        .unwrap_or(default)
        .trim_end_matches('/');
    (!base.is_empty()).then(|| Route {
        wire,
        base_url: base.into(),
    })
}

pub fn is_supported(provider: &CatalogProvider) -> bool {
    route(provider, None).is_some()
}

fn host_is(url: &str, domain: &str) -> bool {
    Url::parse(url)
        .ok()
        .and_then(|u| Some(u.host_str()? == domain || u.host_str()?.ends_with(&format!(".{domain}"))))
        == Some(true)
}

/// OpenRouter itself; other gateways reuse its SDK (models.dev: standardcompute). No URL means its default.
pub fn is_openrouter(base_url: Option<&str>) -> bool {
    base_url.is_none_or(|url| url.is_empty() || host_is(url, "openrouter.ai"))
}

/// A base URL on openrouter.ai itself (unlike [`is_openrouter`], no URL is not OpenRouter).
pub fn is_openrouter_host(base_url: Option<&str>) -> bool {
    base_url.is_some_and(|url| host_is(url, "openrouter.ai"))
}

pub(crate) fn is_opencode(url: &str) -> bool {
    host_is(url, "opencode.ai")
}

/// Gemini 3 or later: it takes named thinking levels and signs its tool calls.
pub fn is_gemini_3_up(id: &str) -> bool {
    ot_base::re!(r"gemini-(?:[3-9]|[1-9][0-9])(?:[^0-9]|$)").is_match(id)
}

/// `anthropic/…`, or a `~anthropic/…-latest` alias.
pub fn is_claude_on_openrouter(model: &str) -> bool {
    model.strip_prefix('~').unwrap_or(model).starts_with("anthropic/")
}

/// A model id as Anthropic names it: `anthropic/claude-haiku-5.5` (OpenRouter) → `claude-haiku-5-5`.
pub fn anthropic_id(model: &str) -> String {
    let id = model.to_lowercase();
    let bare = id
        .strip_prefix('~')
        .unwrap_or(&id)
        .strip_prefix("anthropic/")
        .unwrap_or(&id);
    bare.replace('.', "-")
}

/// Models whose API takes `defer_loading` and `tool_reference` (Anthropic's tool search table).
pub fn supports_native_deferral(model: &str) -> bool {
    re!(r"claude-(opus|sonnet)-4-[5-9]|claude-(opus|sonnet|haiku)-5|claude-(fable|mythos)")
        .is_match(&anthropic_id(model))
}

/// Shown first in /connect; everything else is alphabetical.
const PRIORITY: [&str; 9] = [
    "groq",
    "google",
    "nvidia",
    "openai",
    "anthropic",
    "openrouter",
    "deepseek",
    "xai",
    "mistral",
];

pub fn sorted_providers(catalog: &Catalog) -> Vec<Arc<CatalogProvider>> {
    let rank = |id: &str| PRIORITY.iter().position(|p| *p == id).unwrap_or(PRIORITY.len());
    let mut list: Vec<_> = catalog.values().cloned().collect();
    list.sort_by(|a, b| {
        rank(&a.id)
            .cmp(&rank(&b.id))
            .then_with(|| js::locale_compare(&a.name, &b.name))
    });
    list
}

/// Models offered by /model and /config: chat models that can call tools — the agent loop is
/// tool-driven, so a model without tools answers with no data. `keep` (the configured models) are always
/// listed, whatever the filters say.
pub fn chat_models<'a>(provider: &'a CatalogProvider, keep: &[&str]) -> Vec<&'a CatalogModel> {
    let mut list: Vec<_> = provider
        .models
        .values()
        .filter(|m| keep.contains(&m.id.as_str()) || is_chat_model(m))
        .collect();
    list.sort_by(|a, b| js::locale_compare(&a.name, &b.name));
    list
}

pub fn is_chat_model(m: &CatalogModel) -> bool {
    if matches!(m.status.as_deref(), Some("deprecated" | "alpha")) || m.tool_call == Some(false) {
        return false;
    }
    if let Some(modalities) = &m.modalities {
        let text = |list: &Option<Vec<String>>| list.iter().flatten().any(|v| v == "text");
        if !text(&modalities.input) || !text(&modalities.output) {
            return false;
        }
    }
    // Embeddings, speech, media generation, live, rerankers, guards, deep research… Matched on whole id
    // segments, so a name merely containing the letters is kept. A backstop; `tool_call` does most.
    !re!(concat!(
        r"(?i)(^|[-/_.:])(embed(?-u:\w)*|embedding|tts|whisper|transcribe|image|imagen|veo|lyria|live|realtime",
        r"|audio|rerank(?-u:\w)*|guard|safety|moderation|deep-research|computer-use|ocr)([-/_.:]|$)"
    ))
    .is_match(&m.id)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain, plain};
    use serde::Deserialize;
    use serde_json::{Value, json};

    const MODULE: &str = "core/providers";

    fn provider(value: &Value) -> CatalogProvider {
        CatalogProvider::deserialize(value).unwrap()
    }

    #[test]
    fn as_before() {
        check_plain(MODULE, "isChatModel", |a| {
            json!(is_chat_model(&serde_json::from_value(a[0].clone()).unwrap()))
        });
        check_plain(MODULE, "isOpenRouter", |a| json!(is_openrouter(a[0].as_str())));
        check_plain(MODULE, "isOpenRouterHost", |a| {
            json!(is_openrouter_host(a[0].as_str()))
        });
        check_plain(MODULE, "isSupported", |a| json!(is_supported(&provider(&a[0]))));
        for case in calls(MODULE, "chatModels") {
            let args: Vec<Value> = case.args.iter().map(plain).collect();
            let keep: Vec<&str> = args
                .get(1)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let provider = provider(&args[0]);
            let got: Vec<&str> = chat_models(&provider, &keep)
                .iter()
                .map(|m| m.id.as_str())
                .collect();
            let want = case.outcome.unwrap();
            assert_eq!(
                got,
                want.as_array()
                    .unwrap()
                    .iter()
                    .map(|m| m["id"].as_str().unwrap())
                    .collect::<Vec<_>>()
            );
        }
        let deferral = "core/tools/native-deferral";
        check_plain(deferral, "anthropicId", |a| {
            anthropic_id(a[0].as_str().unwrap()).into()
        });
        check_plain(deferral, "supportsNativeDeferral", |a| {
            supports_native_deferral(a[0].as_str().unwrap()).into()
        });
    }

    #[test]
    fn sdk_as_before() {
        for case in calls(MODULE, "sdkOf") {
            let args: Vec<Value> = case.args.iter().map(plain).collect();
            let want = plain(&case.outcome.unwrap());
            // Some were recorded with `openrouter.messagesApi: false`.
            let fits = [true, false].iter().any(|messages| {
                let sdk = resolve(&provider(&args[0]), args[1].as_str(), *messages);
                want["npm"].as_str() == sdk.npm.as_deref()
                    && want["baseURL"].as_str() == sdk.base_url.as_deref()
            });
            assert!(fits, "{args:?} {want}");
        }
    }
}
