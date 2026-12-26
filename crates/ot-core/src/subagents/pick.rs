//! The model a subagent runs on: its type's, else config `subagents`, else the session's. `auto` picks a small,
//! cheap one.

use super::types::AgentType;
use crate::agent::Harness;
use crate::chat::{Override, Resolved, connected_providers, describe_error, resolve_target};
use ot_base::Regex;
use ot_base::config::Config;
use ot_llm::ModelError;
use ot_llm::catalog::{Catalog, CatalogProvider};
use ot_llm::effort::{Effort, saved_effort};
use ot_llm::providers::{chat_models, is_supported};

pub const AUTO: &str = "auto";
/// A subagent carries real research: a small model below this is not worth it.
const MIN_CONTEXT: f64 = 64_000.0;

/// Preferred small models, in order: a provider, then the patterns tried one after the other. The first with a
/// match wins, and among its matches the newest release. docs/subagents.md mirrors this.
const SHORTLIST: [(&str, &[&str]); 9] = [
    (
        "google",
        &[
            r"^gemini-3\.5-flash-lite$",
            r"^gemini-3\.1-flash-lite$",
            "flash-lite$",
        ],
    ),
    (
        "opencode-go",
        &["^claude-haiku-5-5$", r"^glm-5\.3-flash$", "flash$"],
    ),
    ("alibaba", &[r"^qwen3\.7-flash$", "^qwen-flash$", "flash$"]),
    ("anthropic", &["^claude-haiku-5-5$", "haiku"]),
    ("openai", &[r"^gpt-5\.4-mini$", "^gpt-.*-mini$"]),
    ("groq", &[r"^llama-3\.1-8b-instant$", "^qwen/"]),
    (
        "openrouter",
        &[
            r"^anthropic/claude-haiku-5\.5$",
            "haiku",
            r"gemini-3\.5-flash-lite$",
        ],
    ),
    ("nvidia", &[r"^deepseek-ai/deepseek-v4\.1-flash$", "flash$"]),
    ("ollama-cloud", &["^deepseek-v4-flash$", "flash$"]),
];

fn first_match(provider: &CatalogProvider, patterns: &[&str]) -> Option<String> {
    patterns
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .find_map(|pattern| {
            let fits = chat_models(provider, &[]).into_iter().filter(|m| {
                let context = m.limit.as_ref().and_then(|l| l.context).unwrap_or(0.0);
                pattern.is_match(&m.id) && context >= MIN_CONTEXT
            });
            // The first of the newest, in the catalog's order of names.
            fits.reduce(|best, m| {
                if m.release_date > best.release_date {
                    m
                } else {
                    best
                }
            })
            .map(|m| m.id.clone())
        })
}

/// The first match among the connected providers, or only `within` one.
pub fn pick_auto(catalog: &Catalog, connected: &[String], within: Option<&str>) -> Option<Override> {
    let providers = SHORTLIST
        .iter()
        .filter(|(id, _)| within.is_none_or(|w| w == *id) && connected.iter().any(|c| c == id));
    let mut found = providers.filter_map(|(id, patterns)| {
        let provider = catalog.get(*id).filter(|p| is_supported(p))?;
        let model = first_match(provider, patterns)?;
        Some(Override {
            provider: Some((*id).to_owned()),
            model: Some(model),
        })
    });
    found.next()
}

/// The call's or the type's effort, else config `subagents.effort`, else the level saved for the run's own
/// model.
pub fn effort_of(wanted: Option<Effort>, config: &Config, target: &ot_llm::Target) -> Option<Effort> {
    let configured = || config.str("subagents.effort").and_then(Effort::parse);
    wanted
        .or_else(configured)
        .or_else(|| saved_effort(config.raw(), target))
}

fn named(o: &Override) -> bool {
    o.provider.is_some() || o.model.is_some()
}

/// The model, and what the user should know about the choice. One that cannot be used (its key removed) falls
/// back to the session's: that one still works, so the child should too.
pub async fn target_for(
    harness: &Harness,
    own: &Override,
    agent: Option<&AgentType>,
) -> Result<(Resolved, Option<String>), ModelError> {
    let config = Config::load(&harness.home);
    let text = |key: &str| config.str(key).filter(|v| !v.is_empty()).map(str::to_owned);
    let of_type = agent
        .map(|a| Override {
            provider: a.provider.clone(),
            model: a.model.clone(),
        })
        .unwrap_or_default();
    let configured = Override {
        provider: text("subagents.provider"),
        model: text("subagents.model"),
    };
    let chosen = [own.clone(), of_type, configured].into_iter().find(named);
    let session = Override::default();
    let resolve = async |wanted: &Override| resolve_target(&harness.home, &harness.catalog, wanted).await;
    let Some(chosen) = chosen else {
        return Ok((resolve(&session).await?, None));
    };
    if chosen.model.as_deref() == Some(AUTO) {
        let connected = connected_providers(&harness.home, &harness.catalog).await;
        let picked = pick_auto(
            &*harness.catalog.load().await,
            &connected,
            chosen.provider.as_deref(),
        );
        if let Some(picked) = picked
            && let Ok(target) = resolve(&picked).await
        {
            let note = format!(
                "Subagent tự chọn model: {} · {} (đổi trong /config).",
                target.target.provider.name, target.target.model
            );
            return Ok((target, Some(note)));
        }
        let note = "Không tìm thấy model lite phù hợp cho subagent; dùng model của phiên.";
        return Ok((resolve(&session).await?, Some(note.into())));
    }
    match resolve(&chosen).await {
        Ok(target) => Ok((target, None)),
        Err(e) => {
            let note = format!(
                "Không dùng được model cho subagent ({}); dùng model của phiên.",
                describe_error(&e)
            );
            Ok((resolve(&session).await?, Some(note)))
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{check_plain, plain};
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn as_before() {
        check_plain("core/subagents/model-pick", "pickAutoModel", |a| {
            let catalog: Catalog =
                serde_json::from_value::<indexmap::IndexMap<String, CatalogProvider>>(plain(&a[0]))
                    .unwrap()
                    .into_iter()
                    .map(|(k, v)| (k, Arc::new(v)))
                    .collect();
            let connected: Vec<String> = serde_json::from_value(a[1].clone()).unwrap();
            let picked = pick_auto(&catalog, &connected, a.get(2).and_then(|v| v.as_str()));
            picked.map_or(
                serde_json::Value::Null,
                |p| json!({ "provider": p.provider, "model": p.model }),
            )
        });
        check_plain("core/subagents/manager", "subagentEffort", |a| {
            let effort = |v: &serde_json::Value| v["effort"].as_str().and_then(Effort::parse);
            let config = Config::from(plain(&a[1]));
            let Some(target) = a.get(2).filter(|t| t["model"].is_string()) else {
                return json!(effort(&a[0]).map(Effort::as_str));
            };
            let target: serde_json::Value = plain(target);
            let target = ot_llm::Target {
                provider: Arc::new(serde_json::from_value(target["provider"].clone()).unwrap()),
                model: target["model"].as_str().unwrap().into(),
            };
            json!(effort_of(effort(&a[0]), &config, &target).map(Effort::as_str))
        });
    }
}
