//! Reasoning effort, named as Claude Code names it. Each provider spells it its own way (Gemini
//! thinkingLevel/thinkingBudget, Anthropic effort, OpenAI and Groq reasoningEffort, OpenRouter
//! reasoning.effort); [`effort_options`] translates. A level a model lacks steps down to the highest one
//! it has. `off` turns reasoning off where the model allows it; elsewhere it runs as the lowest level.

use crate::Target;
use crate::catalog::CatalogModel;
use crate::message::Options;
use crate::providers::{
    ANTHROPIC, GOOGLE, GROQ, OPENAI, OPENROUTER, is_claude_on_openrouter, is_gemini_3_up, is_openrouter,
    sdk_of,
};
use ot_base::re;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Off,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

use Effort::{High, Low, Max, Medium, Off, Xhigh};

const ALL: [Effort; 5] = [Low, Medium, High, Xhigh, Max];
const UP_TO_HIGH: [Effort; 3] = [Low, Medium, High];

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Off => "off",
            Low => "low",
            Medium => "medium",
            High => "high",
            Xhigh => "xhigh",
            Max => "max",
        }
    }

    pub const ALL: [Self; 6] = [Off, Low, Medium, High, Xhigh, Max];

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == name)
    }

    /// Claude Code's glyphs, shown next to the level.
    pub fn symbol(self) -> &'static str {
        match self {
            Off => "⊘",
            Low => "○",
            Medium => "◐",
            High => "●",
            Xhigh | Max => "◉",
        }
    }

    /// Gemini 2.5 thinking budgets (tokens); Pro allows up to 32k, Flash up to 24k; 0 turns Flash's off.
    fn gemini_budget(self) -> u32 {
        match self {
            Off => 0,
            Low => 1024,
            Medium => 4096,
            High => 8192,
            Xhigh => 16384,
            Max => 32768,
        }
    }
}

/// How a model takes effort.
struct Scheme {
    /// Lowest first; `off` only where the model can stop reasoning.
    levels: Vec<Effort>,
    how: How,
}

enum How {
    GeminiLevel,
    GeminiBudget,
    /// `off_disables`: send thinking disabled for off; otherwise off sends nothing (thinking is off
    /// unless a request turns it on, which we never do).
    Anthropic {
        off_disables: bool,
    },
    OpenAi,
    Groq,
    OpenRouter {
        /// The setting that stops reasoning.
        off: Option<Value>,
    },
}

impl Scheme {
    fn options(&self, level: Effort) -> Option<Options> {
        let name = level.as_str();
        let value = match &self.how {
            How::GeminiLevel => json!({ "google": { "thinkingConfig": { "thinkingLevel": name } } }),
            How::GeminiBudget => {
                json!({ "google": { "thinkingConfig": { "thinkingBudget": level.gemini_budget() } } })
            }
            How::Anthropic { off_disables: true } if level == Off => json!({ "anthropic": thinking_off() }),
            How::Anthropic { .. } if level == Off => return None,
            How::Anthropic { .. } => json!({ "anthropic": { "effort": name } }),
            How::OpenAi => {
                json!({ "openai": { "reasoningEffort": if level == Off { "none" } else { name } } })
            }
            How::Groq => json!({ "groq": { "reasoningEffort": name } }),
            How::OpenRouter { off } if level == Off => json!({ "openrouter": { "reasoning": off } }),
            How::OpenRouter { .. } => json!({ "openrouter": { "reasoning": { "effort": name } } }),
        };
        object(value)
    }

    /// What the provider receives for `level`, for the effort step of /model.
    fn detail(&self, level: Effort) -> String {
        let name = level.as_str();
        match &self.how {
            How::GeminiLevel => format!("thinkingLevel {name}"),
            How::GeminiBudget => format!("thinkingBudget {}", level.gemini_budget()),
            How::Anthropic { off_disables: true } if level == Off => "thinking disabled".into(),
            How::Anthropic { .. } if level == Off => "không bật thinking".into(),
            How::Anthropic { .. } => format!("effort {name}"),
            How::OpenAi if level == Off => "reasoningEffort none".into(),
            How::OpenAi | How::Groq => format!("reasoningEffort {name}"),
            How::OpenRouter { off } if level == Off => {
                let by_effort = off.as_ref().is_some_and(|o| o.get("effort").is_some());
                if by_effort {
                    "reasoning.effort none"
                } else {
                    "reasoning.enabled false"
                }
                .into()
            }
            How::OpenRouter { .. } => format!("reasoning.effort {name}"),
        }
    }
}

fn object(value: Value) -> Option<Options> {
    if let Value::Object(o) = value {
        Some(o)
    } else {
        None
    }
}

/// Claude's "no thinking".
fn thinking_off() -> Value {
    json!({ "thinking": { "type": "disabled" } })
}

/// None when the model has no knob (or is not a reasoning model).
fn scheme_for(target: &Target) -> Option<Scheme> {
    let info = target.info();
    if info.is_some_and(|m| m.reasoning == Some(false)) {
        return None;
    }
    let sdk = sdk_of(&target.provider, &target.model);
    let id = target.model.to_lowercase();
    let scheme = |levels: &[Effort], how| {
        Some(Scheme {
            levels: levels.to_vec(),
            how,
        })
    };
    // The levels a model on OpenRouter lists in the catalog. One id there is many vendors, so no id
    // pattern could know them; a model that lists none gets no knob, as OpenRouter's own API says.
    let listed = |off: bool, how| {
        let names = catalog_efforts(info);
        let reasoning = names.iter().filter_map(|n| Effort::parse(n));
        let levels: Vec<Effort> = off.then_some(Off).into_iter().chain(reasoning).collect();
        (!levels.is_empty()).then_some(Scheme { levels, how })
    };
    let own: Vec<Effort> = catalog_efforts(info)
        .into_iter()
        .filter_map(|n| if n == "none" { Some(Off) } else { Effort::parse(n) })
        .collect();
    match sdk.npm.as_deref()? {
        // What the catalog lists for this very model comes first; the patterns below are for models it says nothing
        // about.
        // Gemini 2 takes a budget, whatever is listed, and no Gemini takes a level that means off.
        GOOGLE if own.iter().any(|l| *l != Off) && !id.contains("gemini-2") => {
            let levels: Vec<Effort> = own.iter().copied().filter(|l| *l != Off).collect();
            scheme(&levels, How::GeminiLevel)
        }
        GOOGLE if is_gemini_3_up(&id) => {
            // Gemini 3 Pro takes low/high; Flash and Flash-Lite also take medium.
            scheme(
                if id.contains("pro") {
                    &[Low, High]
                } else {
                    &UP_TO_HIGH
                },
                How::GeminiLevel,
            )
        }
        GOOGLE if id.contains("gemini-2.5") => {
            // Flash and Flash-Lite turn thinking off with a zero budget; Pro cannot (128 at least).
            let flash = [Off, Low, Medium, High, Xhigh];
            scheme(if id.contains("pro") { &ALL } else { &flash }, How::GeminiBudget)
        }
        ANTHROPIC if sdk.is_openrouter_messages() => {
            listed(can_stop(info), How::Anthropic { off_disables: true })
        }
        // Neither a toggle nor "none": the model always thinks, and takes every level it lists.
        ANTHROPIC if !own.is_empty() && !can_stop(info) => {
            scheme(&own, How::Anthropic { off_disables: false })
        }
        // Above high only where thinking is always on: we never turn thinking on, and other models
        // reject the combination.
        ANTHROPIC if re!(r"claude-(opus-5-[56]|sonnet-5-[56]|haiku-5-5|fable)").is_match(&id) => {
            scheme(&ALL, How::Anthropic { off_disables: false })
        }
        ANTHROPIC if re!(r"claude-(opus-4-[5-8]|sonnet-4-6|opus-5|sonnet-5)").is_match(&id) => {
            scheme(&[Off, Low, Medium, High], How::Anthropic { off_disables: false })
        }
        // The official endpoint only: a third party behind @ai-sdk/openai may reject the field.
        OPENAI if sdk.base_url.as_deref().is_none_or(str::is_empty) => {
            if !own.is_empty() {
                return scheme(&own, How::OpenAi);
            }
            // "none" turns reasoning off from gpt-5.1 on; the -pro models must reason.
            if re!(r"^gpt-5\.([2-9]|[0-9]{2,})|^gpt-([6-9]|[0-9]{2,})").is_match(&id) {
                let levels = [Off, Low, Medium, High, Xhigh];
                let pro = re!(r"-pro(?-u:\b)").is_match(&id);
                scheme(&levels[usize::from(pro)..], How::OpenAi)
            } else if re!(r"^(gpt-5|o[0-9])").is_match(&id) {
                scheme(&UP_TO_HIGH, How::OpenAi)
            } else {
                None
            }
        }
        GROQ if id.contains("gpt-oss") => scheme(&UP_TO_HIGH, How::Groq),
        // OpenRouter itself, not a gateway that reuses its SDK.
        OPENROUTER if is_openrouter(sdk.base_url.as_deref()) => {
            let off = off_on_openrouter(target);
            listed(off.is_some(), How::OpenRouter { off })
        }
        _ => None,
    }
}

fn options_of(info: Option<&CatalogModel>) -> &[Value] {
    info.and_then(|m| m.reasoning_options.as_deref())
        .unwrap_or_default()
}

fn has_toggle(info: Option<&CatalogModel>) -> bool {
    options_of(info).iter().any(|o| o["type"] == "toggle")
}

/// Whether a model can stop reasoning: "none" listed, or an on/off toggle.
fn can_stop(info: Option<&CatalogModel>) -> bool {
    catalog_efforts(info).contains(&"none") || has_toggle(info)
}

/// How an OpenRouter model stops reasoning: effort "none" where its catalog entry lists it (enabled:false
/// for Claude, which rejects "none"), else enabled:false where it has a toggle.
fn off_on_openrouter(target: &Target) -> Option<Value> {
    let info = target.info();
    if catalog_efforts(info).contains(&"none") && !is_claude_on_openrouter(&target.model) {
        return Some(json!({ "effort": "none" }));
    }
    can_stop(info).then(|| json!({ "enabled": false }))
}

/// Effort names from lowest to highest, as models.dev and OpenRouter spell them.
const ORDER: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The effort names a model lists in the catalog, lowest first, without repeats or unknown names.
fn catalog_efforts(info: Option<&CatalogModel>) -> Vec<&'static str> {
    let listed: Vec<&str> = options_of(info)
        .iter()
        .filter(|o| o["type"] == "effort")
        .filter_map(|o| o["values"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    ORDER.into_iter().filter(|name| listed.contains(name)).collect()
}

/// Levels the model accepts, lowest first; empty when it has no effort knob.
pub fn supported_efforts(target: &Target) -> Vec<Effort> {
    scheme_for(target).map(|s| s.levels).unwrap_or_default()
}

/// The provider's own setting for `level` ("thinkingLevel high", "thinkingBudget 8192"…).
pub fn effort_detail(target: &Target, level: Effort) -> Option<String> {
    scheme_for(target)
        .filter(|s| s.levels.contains(&level))
        .map(|s| s.detail(level))
}

/// The level actually sent. `off` is only ever an exact match: wanted off on a model that cannot stop
/// reasoning runs as its lowest level, and no reasoning level steps down to off.
pub fn effective_effort(target: &Target, wanted: Option<Effort>) -> Option<Effort> {
    let wanted = wanted?;
    let levels = supported_efforts(target);
    if wanted == Off && levels.contains(&Off) {
        return Some(Off);
    }
    let reasoning = || levels.iter().copied().filter(|l| *l != Off);
    reasoning().rfind(|l| *l <= wanted).or_else(|| reasoning().next())
}

pub fn effort_options(target: &Target, wanted: Option<Effort>) -> Option<Options> {
    let level = effective_effort(target, wanted)?;
    scheme_for(target)?.options(level)
}

/// One step through `choices` (None = the provider's default, "auto"), wrapping around. A value not in
/// `choices` moves to its neighbour.
pub fn step_effort(current: Option<Effort>, choices: &[Option<Effort>], forward: bool) -> Option<Effort> {
    if choices.is_empty() {
        return current;
    }
    let count = choices.len() as i64;
    let at = choices.iter().position(|c| *c == current).map_or_else(
        || {
            // A level the model lacks: start from where it would sit among the choices.
            let below = choices
                .iter()
                .rposition(|c| *c <= current)
                .map_or(-1, |i| i as i64);
            if forward { below } else { below + 1 }
        },
        |i| i as i64,
    );
    choices[(at + if forward { 1 } else { -1 }).rem_euclid(count) as usize]
}

/// The choices of a picker for `target`: auto, then the levels it takes.
pub fn effort_choices(target: &Target) -> Vec<Option<Effort>> {
    std::iter::once(None)
        .chain(supported_efforts(target).into_iter().map(Some))
        .collect()
}

/// The level remembered for this model, never one it lacks: its own entry in `efforts` ("auto" = none),
/// else the older single `effort` setting when the model has exactly that level. A model never inherits
/// another model's level by stepping it down. `config`: config.json.
pub fn saved_effort(config: &Map<String, Value>, target: &Target) -> Option<Effort> {
    let own = config
        .get("efforts")
        .and_then(|e| e.get(&target.provider.id)?.get(&target.model)?.as_str())
        .filter(|name| *name == "auto" || Effort::parse(name).is_some());
    let name = own.or_else(|| config.get("effort")?.as_str())?;
    Effort::parse(name).filter(|level| supported_efforts(target).contains(level))
}

/// Remembers `level` (None = auto) for this model in config.json's `efforts`, keeping every other
/// entry. The error names the levels the model does take.
pub fn remember_effort(
    config: &mut Map<String, Value>,
    target: &Target,
    level: Option<Effort>,
) -> Result<(), String> {
    let levels = supported_efforts(target);
    if level.is_some_and(|l| !levels.contains(&l)) {
        let model = &target.model;
        if levels.is_empty() {
            return Err(format!("{model} không có mức effort."));
        }
        let names: Vec<&str> = levels.iter().map(|l| l.as_str()).collect();
        return Err(format!("{model} nhận: {} (hoặc auto).", names.join(", ")));
    }
    fn child<'a>(map: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
        let slot = map.entry(key).or_insert_with(|| json!({}));
        if !slot.is_object() {
            *slot = json!({});
        }
        slot.as_object_mut().expect("just made an object")
    }
    child(child(config, "efforts"), &target.provider.id)
        .insert(target.model.clone(), level.map_or("auto", Effort::as_str).into());
    Ok(())
}

/// Deep-merges provider options: vendor, then its keys, then the fields of a plain object.
pub fn merge_options(parts: impl IntoIterator<Item = Option<Options>>) -> Option<Options> {
    let mut out: Option<Options> = None;
    for part in parts.into_iter().flatten() {
        let out = out.get_or_insert_default();
        for (vendor, settings) in part {
            let (Some(Value::Object(before)), Value::Object(settings)) = (out.get_mut(&vendor), &settings)
            else {
                out.insert(vendor, settings);
                continue;
            };
            for (key, value) in settings {
                match (before.get_mut(key), value) {
                    (Some(Value::Object(old)), Value::Object(new)) => old.extend(new.clone()),
                    _ => {
                        before.insert(key.clone(), value.clone());
                    }
                }
            }
        }
    }
    out
}

/// Settings that keep a thinking model from spending the whole budget before answering.
pub fn low_thinking(target: &Target) -> Option<Options> {
    let sdk = sdk_of(&target.provider, &target.model);
    let id = target.model.to_lowercase();
    let google = |key: &str, value: Value| {
        object(json!({ "google": { "thinkingConfig": { key: value, "includeThoughts": false } } }))
    };
    match sdk.npm.as_deref()? {
        GOOGLE if id.contains("gemini-2.5-pro") => google("thinkingBudget", 128.into()),
        GOOGLE if id.contains("gemini-2.5") => google("thinkingBudget", 0.into()),
        GOOGLE if is_gemini_3_up(&id) => google("thinkingLevel", "low".into()),
        OPENAI if re!(r"^(gpt-5|o[0-9])").is_match(&id) => {
            object(json!({ "openai": { "reasoningEffort": "low" } }))
        }
        GROQ if id.contains("gpt-oss") => object(json!({ "groq": { "reasoningEffort": "low" } })),
        _ => None,
    }
}

/// Output room added for a reasoning model that cannot be told to think less.
pub const THINKING_HEADROOM: u64 = 2_048;

/// The model thinks before answering (catalog flag, else its id).
fn is_reasoning(target: &Target) -> bool {
    target.info().and_then(|m| m.reasoning).unwrap_or_else(|| {
        re!(r"(?i)gpt-oss|deepseek-r1|(?-u:\b)r1(?-u:\b)|qwq|qwen3|nemotron|thinking|reason")
            .is_match(&target.model)
    })
}

/// The model thinks before answering and [`low_thinking`] has no setting for it.
pub fn needs_headroom(target: &Target) -> bool {
    low_thinking(target).is_none() && is_reasoning(target)
}

/// Least reasoning a model takes, from its catalog `reasoning_options`: off when it can be turned off,
/// else its lowest effort. None: no setting known (send nothing).
fn least_reasoning(target: &Target) -> Option<Options> {
    let info = target.info();
    let lowest = catalog_efforts(info).first().copied();
    let sdk = sdk_of(&target.provider, &target.model);
    match sdk.npm.as_deref() {
        // Effort levels mean thinkingLevel (Gemini 3 and later). Gemini 2.5 lists a token budget.
        Some(GOOGLE) if lowest.is_some() => object(
            json!({ "google": { "thinkingConfig": { "thinkingLevel": lowest, "includeThoughts": false } } }),
        ),
        Some(ANTHROPIC) if sdk.is_openrouter_messages() => {
            if can_stop(info) {
                return object(json!({ "anthropic": thinking_off() }));
            }
            object(json!({ "anthropic": { "effort": lowest? } }))
        }
        Some(OPENROUTER) => {
            let reasoning = match off_on_openrouter(target) {
                Some(off) => off,
                None => json!({ "effort": lowest? }),
            };
            object(json!({ "openrouter": { "reasoning": reasoning } }))
        }
        _ => low_thinking(target),
    }
}

/// The auto-mode classifier's settings: thinking as little as the model allows, and whether to add
/// [`THINKING_HEADROOM`]. On OpenRouter a reasoning model always gets it: some ignore the off switch.
/// Every other provider keeps [`low_thinking`], which the classifier's recall was measured with.
pub fn classifier_thinking(target: &Target) -> (Option<Options>, bool) {
    let sdk = sdk_of(&target.provider, &target.model);
    if sdk.is(OPENROUTER) || sdk.is_openrouter_messages() {
        let reasoning = is_reasoning(target);
        return (reasoning.then(|| least_reasoning(target)).flatten(), reasoning);
    }
    (low_thinking(target), needs_headroom(target))
}

/// A side request's settings (session title, web_fetch's page reader): the least reasoning the model
/// takes, and room for reasoning on top of the answer's own budget. The budget is a cap, not a charge.
pub fn side_request(target: &Target, max_output_tokens: u64) -> (Option<Options>, u64) {
    if !is_reasoning(target) {
        return (None, max_output_tokens);
    }
    (least_reasoning(target), max_output_tokens + THINKING_HEADROOM)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use std::sync::Arc;

    const MODULE: &str = "core/effort";

    fn target(value: &Value) -> Target {
        let provider = serde_json::from_value(value["provider"].clone()).unwrap();
        Target {
            provider: Arc::new(provider),
            model: value["model"].as_str().unwrap().into(),
        }
    }

    fn effort(value: Option<&Value>) -> Option<Effort> {
        Effort::parse(value?.as_str()?)
    }

    #[test]
    fn what_the_catalog_lists_comes_first() {
        let of = |npm: &str, id: &str, options: Value| {
            let model = json!({ "id": id, "name": id, "reasoning": true, "reasoning_options": options });
            let provider = json!({ "id": "p", "name": "p", "env": [], "npm": npm, "models": { id: model } });
            let levels = supported_efforts(&target(&json!({ "provider": provider, "model": id })));
            levels.iter().map(|e| e.as_str()).collect::<Vec<_>>().join(" ")
        };
        let listed = |names: &[&str]| json!([{ "type": "effort", "values": names }]);
        let all = ["low", "medium", "high", "xhigh", "max"];
        assert_eq!(
            of(GOOGLE, "gemini-4-neon", listed(&all[..4])),
            "low medium high xhigh"
        );
        assert_eq!(of(GOOGLE, "gemini-4-neon", json!([])), "low medium high");
        assert_eq!(
            of(OPENAI, "gpt-6.2-astra", listed(&all)),
            "low medium high xhigh max"
        );
        assert_eq!(of(OPENAI, "gpt-6-luna", listed(&["none", "low"])), "off low");
        assert_eq!(
            of(ANTHROPIC, "claude-opus-5-6", listed(&all)),
            "low medium high xhigh max"
        );
        assert_eq!(
            of(ANTHROPIC, "claude-sonnet-5-6", json!([])),
            "low medium high xhigh max"
        );
        let with_none = listed(&["none", "low", "medium", "high", "max"]);
        assert_eq!(
            of(ANTHROPIC, "claude-sonnet-4-6", with_none.clone()),
            "off low medium high"
        );
        assert_eq!(of(GOOGLE, "gemini-4-neon", with_none), "low medium high max");
        assert_eq!(
            of(GOOGLE, "gemini-2.5-flash", listed(&["low", "high"])),
            "off low medium high xhigh"
        );
        // Thinking can be off here, and then the levels above high are refused.
        let toggled = json!([{ "type": "toggle" }, { "type": "effort", "values": all }]);
        assert_eq!(of(ANTHROPIC, "claude-opus-5", toggled), "off low medium high");
    }

    #[test]
    fn as_before() {
        check_plain(MODULE, "isEffort", |a| {
            json!(a[0].as_str().and_then(Effort::parse).is_some())
        });
        check_plain(MODULE, "supportedEfforts", |a| {
            json!(supported_efforts(&target(&a[0])))
        });
        check_plain(MODULE, "effortChoices", |a| json!(effort_choices(&target(&a[0]))));
        check_plain(MODULE, "effectiveEffort", |a| {
            json!(effective_effort(&target(&a[0]), effort(a.get(1))))
        });
        check_plain(MODULE, "effortDetail", |a| {
            json!(effort_detail(&target(&a[0]), effort(a.get(1)).unwrap()))
        });
        check_plain(MODULE, "effortOptions", |a| {
            json!(effort_options(&target(&a[0]), effort(a.get(1))))
        });
        check_plain(MODULE, "lowThinking", |a| json!(low_thinking(&target(&a[0]))));
        check_plain(MODULE, "needsHeadroom", |a| json!(needs_headroom(&target(&a[0]))));
        check_plain(MODULE, "mergeProviderOptions", |a| {
            json!(merge_options(a.iter().map(|p| p.as_object().cloned())))
        });
        check_plain(MODULE, "savedEffort", |a| {
            json!(saved_effort(a[0].as_object().unwrap(), &target(&a[1])))
        });
        check_plain(MODULE, "stepEffort", |a| {
            let choices: Vec<_> = a[1].as_array().unwrap().iter().map(|c| effort(Some(c))).collect();
            json!(step_effort(effort(Some(&a[0])), &choices, a[2] == 1))
        });
        check_plain(MODULE, "withEffort", |a| {
            let mut config = a[0].as_object().unwrap().clone();
            match remember_effort(&mut config, &target(&a[1]), effort(a.get(2))) {
                Ok(()) => json!({ "efforts": config["efforts"] }),
                Err(message) => json!({ "throws": message }),
            }
        });
        let with = |options: Option<Options>, key: &str, value: Value| {
            let mut out = json!({ key: value });
            if let Some(options) = options {
                out["providerOptions"] = options.into();
            }
            out
        };
        check_plain(MODULE, "classifierThinking", |a| {
            let (options, headroom) = classifier_thinking(&target(&a[0]));
            with(options, "headroom", headroom.into())
        });
        check_plain(MODULE, "sideRequest", |a| {
            let (options, max) = side_request(&target(&a[0]), a[1].as_u64().unwrap());
            with(options, "maxOutputTokens", max.into())
        });
    }
}
