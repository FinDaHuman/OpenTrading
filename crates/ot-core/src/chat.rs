//! Which model a request goes to, and how its errors read.

use ot_base::auth;
use ot_base::config::Config;
use ot_base::paths::Home;
use ot_base::{js, re};
use ot_llm::catalog::CatalogStore;
use ot_llm::error::{ABORTED, ModelError, SETUP, TIMEOUT};
use ot_llm::retry::{self, FailureKind};
use ot_llm::routing::{self, Routing};
use ot_llm::{Model, Target, providers};
use serde_json::Value;

/// A provider, one of its models, the key and OpenRouter pinning (config `openrouter.routing`).
#[derive(Clone, Debug)]
pub struct Resolved {
    pub target: Target,
    pub key: String,
    pub routing: Option<Routing>,
}

impl Resolved {
    pub fn model(&self, conversation: Option<String>) -> Result<Model, ModelError> {
        let mut model = Model::new(self.target.clone(), &self.key)?;
        model.routing = self.routing.clone();
        model.conversation = conversation;
        Ok(model)
    }
}

/// A model asked for over the configured one (a subagent's, `--model`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Override {
    pub provider: Option<String>,
    pub model: Option<String>,
}

/// The provider, model and key a request goes to. An override naming only a model keeps the configured
/// provider.
pub async fn resolve_target(
    home: &Home,
    catalog: &CatalogStore,
    wanted: &Override,
) -> Result<Resolved, ModelError> {
    let setup = |message: String| ModelError::named(SETUP, message);
    let config = Config::load(home);
    providers::set_openrouter_messages(config.flag("openrouter.messagesApi") != Some(false));
    let named = wanted
        .provider
        .clone()
        .or_else(|| config.provider().map(str::to_owned));
    let id = match named {
        Some(id) => Some(id),
        // A key in a variable counts as much as a saved one.
        None => connected_providers(home, catalog).await.into_iter().next(),
    };
    let id = id.ok_or_else(|| setup("Chưa kết nối provider. Gõ /connect để nhập API key.".into()))?;
    let provider = catalog.load().await.get(&id).cloned().ok_or_else(|| {
        setup(format!(
            "Không tìm thấy provider \"{id}\" trong danh mục. Gõ /connect."
        ))
    })?;
    let key = auth::key(home, &id, &provider.env)
        .ok_or_else(|| setup(format!("Chưa có API key cho {}. Gõ /connect.", provider.name)))?;
    let configured = || {
        config
            .model()
            .map(str::to_owned)
            .filter(|_| wanted.provider.is_none())
    };
    let model = wanted
        .model
        .clone()
        .or_else(configured)
        .filter(|m| !m.is_empty())
        .ok_or_else(|| setup("Chưa chọn model. Gõ /model.".into()))?;
    let routing = (id == "openrouter").then(|| routing::for_model(config.get("openrouter.routing"), &model));
    Ok(Resolved {
        target: Target { provider, model },
        key,
        routing: routing.flatten(),
    })
}

/// The providers with a key: saved ones first, then those whose key is in the environment.
pub async fn connected_providers(home: &Home, catalog: &CatalogStore) -> Vec<String> {
    let catalog = catalog.load().await;
    let mut out = auth::stored_providers(home);
    out.retain(|id| catalog.contains_key(id));
    for provider in catalog.values() {
        if !out.contains(&provider.id) && auth::key(home, &provider.id, &provider.env).is_some() {
            out.push(provider.id.clone());
        }
    }
    out
}

/// A model or network error as one readable line.
pub fn describe_error(e: &ModelError) -> String {
    if e.is(SETUP) {
        return e.text().into();
    }
    // When retries run out the older sessions' SDK wrapped the real error.
    if let Some(last) = e.last_error.as_ref().filter(|_| e.is("AI_RetryError")) {
        return describe_error(last);
    }
    if e.is(ABORTED) {
        return "Đã huỷ.".into();
    }
    if e.is(TIMEOUT) {
        return "Hết thời gian chờ phản hồi.".into();
    }
    let message = e.text();
    let status = e.status_code;
    // OpenRouter: a model offered only to apps it recognises, not a key problem.
    if status == Some(403) && re!("(?i)agentic harness").is_match(message) {
        return format!(
            "Model này chỉ dùng được qua các app OpenRouter công nhận, OpenTrading chưa nằm trong danh sách đó (403): {}. Gõ /model để chọn model khác.",
            provider_text(message)
        );
    }
    // A gateway that refuses the model for where the request came from: the key is fine, and another would be
    // refused as well.
    if status == Some(403) && re!(r"(?i)\b(region|country|territory|location)\b").is_match(message) {
        return format!(
            "Provider từ chối model này cho khu vực của kết nối mạng hiện tại (403): {}. API key không sai. Đổi mạng (hoặc tắt/bật VPN), hoặc chọn model khác bằng /model.",
            provider_text(message)
        );
    }
    // OpenRouter found no provider for the request: often a pin nobody serves. Matched on the text, not
    // the status: a pinned provider that is down can come back as 502/503.
    if re!("(?i)no (allowed )?(endpoints|providers) (found|are available)").is_match(message) {
        let funnel = routing_funnel(message);
        let account = funnel.as_ref().is_some_and(|f| f.account);
        let said = funnel.map_or_else(|| provider_text(message), |f| f.text);
        let account = if account {
            " Provider bị loại theo cài đặt tài khoản OpenRouter: xem openrouter.ai/settings/privacy."
        } else {
            ""
        };
        let status = status.map(|s| format!(" ({s})")).unwrap_or_default();
        return format!(
            "OpenRouter không có provider nào phục vụ được request này{status}: {said}.{account} Nếu đang ghim provider (openrouter.routing trong config.json), kiểm tra lại ghim hoặc cho phép fallback."
        );
    }
    match status {
        Some(status @ (401 | 403)) => {
            format!("API key không hợp lệ hoặc không có quyền ({status}). Gõ /connect để nhập lại.")
        }
        Some(404) => {
            // The provider says why ("no longer available to new users… use models/gemini-3.8-flash").
            let said = provider_text(message);
            let said = if said.is_empty() { said } else { format!(": {said}") };
            format!("Model không dùng được với provider này (404){said}. Gõ /model để chọn model khác.")
        }
        Some(429) => retry::describe(e).unwrap_or_else(|| {
            "Hết quota hoặc bị giới hạn tốc độ (429). Thử lại sau hoặc đổi model.".into()
        }),
        Some(400) if re!("(?i)tool").is_match(message) && re!("(?i)support").is_match(message) => {
            "Model này không hỗ trợ gọi tool (400). Gõ /model để chọn model khác.".into()
        }
        // A stream that broke after a 200, still broken after the resends.
        Some(200..300) if retry::classify(e).kind == FailureKind::Network => {
            "Kết nối tới model bị ngắt giữa chừng, gửi lại vẫn không được. Thử lại sau hoặc đổi model (/model)."
                .into()
        }
        Some(status) => format!("Lỗi {status}: {message}"),
        None => e.to_string(),
    }
}

/// Most of a provider's error text an error line keeps.
const PROVIDER_TEXT_MAX: usize = 300;
/// A removal list longer than this is counted, not named (the fallback filter can name ~50).
const FUNNEL_NAMES_MAX: usize = 3;

struct Funnel {
    text: String,
    /// A filter cites the account's own settings.
    account: bool,
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// OpenRouter's "Every candidate endpoint was removed during routing: Filter by X removed a, b (why); …"
/// in short, so the reason a pinned provider was dropped survives the length cap.
fn routing_funnel(message: &str) -> Option<Funnel> {
    const MARK: &str = "removed during routing:";
    let flat = one_line(message);
    let (head, filters) = flat.split_once(MARK)?;
    let head = re!(r"(?i)\s*Every candidate endpoint was\s*$").replace(head, "");
    let head = head.strip_suffix('.').unwrap_or(&head);
    let mut account = false;
    let mut steps = Vec::new();
    for segment in filters.strip_suffix('.').unwrap_or(filters).split(';') {
        let filter = re!(r"^\s*Filter by (.+?) removed (.+?)(?: \((.+)\))?\s*$");
        let Some(m) = filter.captures(segment) else {
            continue;
        };
        let names: Vec<&str> = m[2].split(',').map(str::trim).filter(|n| !n.is_empty()).collect();
        let list = if names.len() > FUNNEL_NAMES_MAX {
            format!("{} provider", names.len())
        } else {
            names.join(", ")
        };
        let why = m.get(3).map(|m| m.as_str());
        account |= why.is_some_and(|w| re!("(?i)account settings").is_match(w));
        steps.push(format!(
            "{} loại {list}{}",
            &m[1],
            why.map(|w| format!(" ({w})")).unwrap_or_default()
        ));
    }
    (!steps.is_empty()).then(|| Funnel {
        text: format!("{head}. {}", steps.join("; ")),
        account,
    })
}

/// The provider's own words, one line and capped; nothing for an HTML error page.
fn provider_text(message: &str) -> String {
    let text = one_line(message);
    // The caller ends the sentence itself.
    let text = text.trim_end_matches('.');
    if re!(r"(?i)^<(!doctype|html|head|body)(?-u:\b)").is_match(text) {
        return String::new();
    }
    if js::len(text) > PROVIDER_TEXT_MAX {
        format!("{}…", js::head(text, PROVIDER_TEXT_MAX))
    } else {
        text.into()
    }
}

/// A recorded or thrown error value: a string, or an object with the fields of [`ModelError`].
pub fn error_from(value: &Value) -> ModelError {
    match value {
        Value::String(text) => ModelError::new(text.as_str()),
        _ => serde_json::from_value(value.clone()).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_as_before() {
        ot_golden::check_plain("core/chat", "describeError", |a| {
            describe_error(&error_from(&a[0])).into()
        });
    }

    #[test]
    fn a_region_refusal_is_not_a_bad_key() {
        let mut error = ModelError::named("AI_APICallError", "This model is not available in your region.");
        error.status_code = Some(403);
        let said = describe_error(&error);
        assert!(
            said.contains("API key không sai") && !said.contains("/connect"),
            "{said}"
        );
    }
}
