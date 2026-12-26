//! config.json's `desk`, with defaults sized for free tiers. Nonsense falls back to the default.

use super::Size;
use crate::chat::Override;
use ot_base::config::Config;
use ot_llm::Target;
use ot_llm::catalog::Catalog;
use ot_llm::effort::{Effort, supported_efforts};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub size: Size,
    /// The most agents a run may start.
    pub max_agents: u32,
    /// Agents of one run at once, inside `subagents.maxConcurrent`; no more than a data server takes calls.
    pub max_concurrent: usize,
    pub max_requests: Option<u32>,
    /// The approval card warns above this many projected requests.
    pub warn_requests: u32,
    pub effort: Option<Effort>,
    pub model: Option<Override>,
    /// The word "ultradesk" in a message allows a run.
    pub keyword: bool,
    pub always_on: bool,
    /// Siblings with the same start of a prompt wait this long for the first one, to read its cache.
    pub stagger: Duration,
}

impl Settings {
    pub fn of(config: &Config) -> Self {
        let whole = |key: &str| {
            config
                .number(key)
                .filter(|n| *n >= 1.0 && n.fract() == 0.0)
                .map(|n| n as u32)
        };
        let text = |key: &str| config.str(key).filter(|t| !t.is_empty()).map(str::to_owned);
        let stagger = config
            .number("desk.staggerMs")
            .filter(|n| n.is_finite() && *n >= 0.0)
            .unwrap_or(3000.0);
        Self {
            size: config.str("desk.size").and_then(Size::parse).unwrap_or_default(),
            max_agents: whole("desk.maxAgents").unwrap_or(100),
            max_concurrent: whole("desk.maxConcurrent").unwrap_or(3) as usize,
            max_requests: whole("desk.maxRequests"),
            warn_requests: whole("desk.warnRequests").unwrap_or(150),
            effort: config.str("desk.effort").and_then(Effort::parse),
            model: text("desk.model").map(|model| Override {
                provider: text("desk.provider"),
                model: Some(model),
            }),
            keyword: config.flag("desk.keyword") != Some(false),
            always_on: config.flag("desk.alwaysOn") == Some(true),
            stagger: Duration::from_millis(stagger.min(10_000.0) as u64),
        }
    }
}

/// The effort levels of the model desk agents run on, for the approval card. None when that model is only
/// picked when they start, or is not in the catalog.
pub fn effort_levels(config: &Config, catalog: &Catalog) -> Option<Vec<Effort>> {
    let named = |key: &str| {
        let model = config.str(&format!("{key}.model")).filter(|m| !m.is_empty())?;
        Some((config.str(&format!("{key}.provider")), model))
    };
    let (provider, model) = named("desk")
        .or_else(|| named("subagents"))
        .or_else(|| Some((config.provider(), config.model()?)))?;
    let provider = catalog
        .get(provider.or(config.provider())?)
        .filter(|_| model != "auto")?;
    Some(supported_efforts(&Target {
        provider: provider.clone(),
        model: model.to_owned(),
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{check_plain, plain};
    use ot_llm::catalog::CatalogProvider;
    use serde_json::{Value, json};
    use std::sync::Arc;

    #[test]
    fn as_before() {
        let module = "core/desk/settings";
        check_plain(module, "deskSettings", |a| {
            let s = Settings::of(&Config::from(plain(&a[0])));
            let mut v = json!({
                "size": s.size.as_str(), "maxAgents": s.max_agents, "maxConcurrent": s.max_concurrent, "maxRequests": s.max_requests,
                "warnRequests": s.warn_requests, "effort": s.effort.map(Effort::as_str),
                "model": s.model.map(|m| { let mut v = json!({ "provider": m.provider, "model": m.model }); v.as_object_mut().unwrap().retain(|_, v| !v.is_null()); v }),
                "keyword": s.keyword, "alwaysOn": s.always_on, "staggerMs": s.stagger.as_millis() as u64,
            });
            v.as_object_mut().unwrap().retain(|_, v| !v.is_null());
            v
        });
        check_plain(module, "deskEffortLevels", |a| {
            let catalog: indexmap::IndexMap<String, CatalogProvider> =
                serde_json::from_value(plain(&a[1])).unwrap();
            let catalog = catalog.into_iter().map(|(k, v)| (k, Arc::new(v))).collect();
            effort_levels(&Config::from(plain(&a[0])), &catalog)
                .map_or(Value::Null, |l| l.into_iter().map(Effort::as_str).collect())
        });
    }
}
