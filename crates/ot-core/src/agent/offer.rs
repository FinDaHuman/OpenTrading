//! Which tools a request offers, in what order, and what the model it goes to can take.

use crate::compact_marker::{compact_carry, is_compact_marker};
use crate::prompt::assemble::ToolGroup;
use crate::tools::ToolRegistry;
use crate::tools::builtin::TOOL_SEARCH;
use crate::tools::loaded::{Activation, activation_order};
use crate::tools::patterns::sanitize;
use crate::tools::registry::{BuiltToolSet, Defer, MAX_TOOLS_PER_REQUEST};
use crate::tools::sanitize::Flavor;
use crate::tools::search::{resolve_tool_name, server_prefix};
use indexmap::{IndexMap, IndexSet};
use ot_base::config::Config;
use ot_llm::effort::Effort;
use ot_llm::providers::{self, ANTHROPIC, GOOGLE, GROQ, OPENAI, OPENROUTER};
use ot_llm::{Message, Options, Target};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Deferred tools are worth it once their definitions would take this share of the context.
const DEFER_CONTEXT_SHARE: f64 = 0.1;
const DEFAULT_DEFER_MIN_TOOLS: f64 = 40.0;

/// Tools offered only once a message names them. `read_result` reads back a result the conversation no longer
/// holds, and every way to need it names it: a pruned result's line, the compaction summary, a capped table's
/// note.
const ON_MENTION: &str = "read_result";

/// The package and address the catalog gives the model, before any switch of ours.
fn catalog_sdk(target: &Target) -> (&str, Option<&str>) {
    let own = target.info().and_then(|m| m.provider.as_ref());
    let npm = own
        .and_then(|o| o.npm.as_deref())
        .or(target.provider.npm.as_deref());
    let api = own
        .and_then(|o| o.api.as_deref())
        .or(target.provider.api.as_deref());
    (npm.unwrap_or_default(), api)
}

/// Whether the request may end in a user message right after tool results. Others (Mistral rejects it,
/// OpenAI-compatible gateways vary) get no nudge.
pub fn nudge_after_tools(target: &Target) -> bool {
    let (npm, api) = catalog_sdk(target);
    if npm == OPENROUTER {
        return providers::is_openrouter(api);
    }
    // OpenAI's package with its own base URL is some third party speaking Chat Completions.
    [ANTHROPIC, GOOGLE, GROQ].contains(&npm) || (npm == OPENAI && api.is_none())
}

/// Gemini through OpenRouter or a gateway still has Gemini's schema rules.
pub fn flavor(target: Option<&Target>) -> Flavor {
    let gemini = target.is_some_and(|t| {
        catalog_sdk(t).0.starts_with(GOOGLE) || t.model.to_ascii_lowercase().contains("gemini")
    });
    if gemini { Flavor::Gemini } else { Flavor::Default }
}

/// Whether the model takes images the user pasted.
pub fn accepts_images(target: &Target) -> bool {
    let inputs = target.info().and_then(|m| m.modalities.as_ref()?.input.as_ref());
    inputs.is_some_and(|inputs| inputs.iter().any(|i| i == "image"))
}

/// Whether images in tool results reach the model as real image parts: an image block in Anthropic's
/// tool_result, input_image in OpenAI's Responses API, inlineData in a Gemini 3 functionResponse. Chat
/// Completions would put the base64 into the tool message as text.
pub fn images_in_results(target: &Target) -> bool {
    let (npm, api) = catalog_sdk(target);
    let shape = match npm {
        ANTHROPIC => true,
        OPENAI => api.is_none(),
        GOOGLE => providers::is_gemini_3_up(&target.model),
        _ => false,
    };
    shape && accepts_images(target)
}

/// Whether deferrable tools go out by name only this request. "auto" defers all of them once they are many
/// (tool choice degrades past ~30–50) or heavy for the context; below that, only the local tools turns rarely
/// use. A subagent's tools are already narrowed by its type, so it keeps them visible.
pub fn defer(config: &Config, registry: &ToolRegistry, context: Option<f64>, flavor: Flavor) -> Defer {
    let mode = config.str("toolSearch").unwrap_or("auto");
    let mut deferrable = registry.list();
    deferrable.retain(|d| d.deferrable);
    if mode == "off" || registry.get(TOOL_SEARCH).is_none() || deferrable.is_empty() {
        return Defer::Off;
    }
    let min = config
        .number("toolSearchMinTools")
        .unwrap_or(DEFAULT_DEFER_MIN_TOOLS);
    let heavy =
        |context: f64| registry.estimate_tokens(&deferrable, flavor) as f64 > context * DEFER_CONTEXT_SHARE;
    if mode == "on" || deferrable.len() as f64 > min || context.filter(|c| *c > 0.0).is_some_and(heavy) {
        return Defer::All;
    }
    let rare = registry.origin.is_none() && deferrable.iter().any(|d| d.defer_by_default);
    if rare { Defer::Default } else { Defer::Off }
}

/// Deferred tool names grouped by server, short where that is unambiguous.
pub fn deferred_by_server(registry: &ToolRegistry, names: &[String]) -> Vec<ToolGroup> {
    let mut groups: IndexMap<String, Vec<String>> = IndexMap::new();
    for name in names {
        let source = registry
            .get(name)
            .and_then(|d| d.source.clone())
            .unwrap_or_else(|| "?".into());
        let server = source.strip_prefix("mcp:");
        let short = server.and_then(|s| name.strip_prefix(&server_prefix(s)));
        let shown = match (server, short) {
            (Some(_), Some(short)) if resolve_tool_name(registry, short).len() == 1 => short.to_owned(),
            (Some(server), Some(short)) => format!("{}/{short}", sanitize(server)),
            _ => name.clone(),
        };
        groups
            .entry(server.unwrap_or(&source).to_owned())
            .or_default()
            .push(shown);
    }
    groups
        .into_iter()
        .map(|(server, tools)| ToolGroup { server, tools })
        .collect()
}

/// Whether deferred tools go out the native way: the Anthropic Messages format, on a model that takes
/// `defer_loading` and `tool_reference`.
pub fn native_deferral(target: &Target) -> bool {
    providers::sdk_of(&target.provider, &target.model).is(ANTHROPIC)
        && providers::supports_native_deferral(&target.model)
}

/// Tools a compaction carried over: declared in full, as nothing references them any more.
pub fn carried_tools(history: &[Message]) -> Vec<String> {
    history
        .first()
        .filter(|m| is_compact_marker(m))
        .map(|m| compact_carry(m).tools)
        .unwrap_or_default()
}

/// What decides the tools a request sends, fixed for a turn.
#[derive(Clone, Debug, Default)]
pub struct ToolPlan {
    /// Always sent, in the registry's (priority, name) order.
    base: Vec<String>,
    /// The mode's own tools (▸ and ▸▸ declare write_file and edit_file in full), by name.
    mode: Vec<String>,
    /// Tools this turn makes callable up front.
    preload: Vec<String>,
}

impl ToolPlan {
    pub fn new(built: &BuiltToolSet, registry: &ToolRegistry, mode: &[String], preload: &[String]) -> Self {
        let deferrable: HashSet<&String> = built.deferrable.iter().collect();
        let later = |n: &String| {
            deferrable.contains(n)
                || n == ON_MENTION
                || preload.contains(n)
                || registry.get(n).is_some_and(|d| d.on_demand)
        };
        let mut mode: Vec<String> = mode.iter().filter(|n| deferrable.contains(n)).cloned().collect();
        mode.sort();
        Self {
            base: built.names.iter().filter(|n| !later(n)).cloned().collect(),
            mode,
            preload: preload.to_vec(),
        }
    }

    /// The tools a request sends, in the order it sends them: the base tools, the mode's, then every tool the
    /// conversation has made callable since, in the order it first did. A function of the plan and the
    /// messages, so a later step or turn only appends to it.
    ///
    /// The order is the prompt cache's: Anthropic caches tools, then system, then messages, and a tool added,
    /// removed or moved invalidates all three. `preload_at`: the turn's user message in `messages`.
    pub fn send_order(
        &self,
        built: &BuiltToolSet,
        messages: &[Message],
        preload_at: Option<usize>,
    ) -> Vec<String> {
        let mut order: IndexSet<String> = self.base.iter().chain(&self.mode).cloned().collect();
        let on_mention = [ON_MENTION.to_owned()];
        // Native deferral: every deferred tool, from the first request on; a later load adds nothing. The
        // on-mention tools too: named only inside another tool's text, no tool_reference can load them.
        if built.native {
            order.extend(built.deferred.iter().chain(&on_mention).cloned());
        }
        let preload_at = preload_at.or((!self.preload.is_empty()).then_some(messages.len()));
        order.extend(activation_order(
            messages,
            Activation {
                on_mention: &on_mention,
                preload: &self.preload,
                preload_at,
            },
        ));
        order.retain(|name| built.tools.contains_key(name));
        // The cap cuts the tail of a list that only grows at its end. Tools declared with defer_loading take
        // no context, so it is only for the others.
        if !built.native {
            order.truncate(MAX_TOOLS_PER_REQUEST);
        }
        order.into_iter().collect()
    }
}

/// Whether requests carry Anthropic cache breakpoints: Claude caches only where a request marks it, called
/// directly or through OpenRouter.
pub fn marks_cache(target: &Target) -> bool {
    let sdk = providers::sdk_of(&target.provider, &target.model);
    sdk.is(ANTHROPIC) || (sdk.is(OPENROUTER) && target.model.to_ascii_lowercase().starts_with("anthropic/"))
}

fn vendor(name: &str, settings: Value) -> Options {
    Options::from_iter([(name.to_owned(), settings)])
}

/// Gemini streams its thoughts only when asked; otherwise a thinking model sends nothing until it answers,
/// which the stall timer cannot tell from a hung request.
pub fn thought_options(target: &Target) -> Option<Options> {
    let asks = catalog_sdk(target).0 == GOOGLE && target.info()?.reasoning == Some(true);
    asks.then(|| vendor("google", json!({ "thinkingConfig": { "includeThoughts": true } })))
}

/// Claude 5 returns its thinking blocks empty unless asked for the summary. The request must then name the
/// thinking type too, and adaptive is what these models already do. Not for Claude 4.x, where naming adaptive
/// would turn thinking on; not with effort off; and only to Anthropic itself and OpenRouter, since another
/// gateway may reject the field.
pub fn claude_summary_options(target: &Target, effort: Option<Effort>) -> Option<Options> {
    let sdk = providers::sdk_of(&target.provider, &target.model);
    let url = sdk.base_url.as_deref();
    let own = |url: &str| {
        providers::is_openrouter_host(Some(url))
            || url
                .strip_prefix("https://api.anthropic.com")
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let thinks = ot_base::look!(r"claude-(fable|mythos|opus|sonnet|haiku)-5(?![0-9])");
    if !sdk.is(ANTHROPIC)
        || effort == Some(Effort::Off)
        || url.filter(|u| !u.is_empty()).is_some_and(|u| !own(u))
        || !thinks.is_match(&target.model.replace('.', "-"))
    {
        return None;
    }
    Some(vendor(
        "anthropic",
        json!({ "thinking": { "type": "adaptive", "display": "summarized" } }),
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::ToolDef;
    use crate::tools::registry::ToolSetOptions;
    use crate::tools::registry::golden::def;
    use ot_golden::check_plain;
    use std::sync::Arc;

    fn target(v: &Value) -> Option<Target> {
        let provider = serde_json::from_value(v.get("provider")?.clone()).unwrap();
        Some(Target {
            provider: Arc::new(provider),
            model: v["model"].as_str().unwrap().into(),
        })
    }

    #[test]
    fn models_as_before() {
        let module = "core/agent";
        let of = |f: fn(&Target) -> bool| move |a: &[Value]| target(&a[0]).as_ref().is_some_and(f).into();
        check_plain(module, "acceptsImageInput", of(accepts_images));
        check_plain(module, "marksCache", of(marks_cache));
        check_plain(module, "nativeDeferral", of(native_deferral));
        check_plain(module, "nudgeAfterTools", of(nudge_after_tools));
        check_plain(module, "thoughtOptions", |a| {
            json!(target(&a[0]).as_ref().and_then(thought_options))
        });
        check_plain(module, "claudeSummaryOptions", |a| {
            let effort = a.get(1).and_then(Value::as_str).and_then(Effort::parse);
            json!(claude_summary_options(&target(&a[0]).unwrap(), effort))
        });
        check_plain(module, "toolSetOptions", |a| {
            match target(a.first().unwrap_or(&Value::Null)) {
                None => json!({}),
                Some(t) => {
                    let name = if flavor(Some(&t)) == Flavor::Gemini {
                        "gemini"
                    } else {
                        "default"
                    };
                    json!({ "flavor": name, "images": images_in_results(&t) })
                }
            }
        });
    }

    fn mcp(name: &str) -> ToolDef {
        ToolDef {
            source: Some("mcp:ot".into()),
            deferrable: true,
            ..def(name)
        }
    }

    fn config(text: Value) -> Config {
        let dir = tempfile::tempdir().unwrap();
        let home = ot_base::paths::Home::new(dir.path());
        std::fs::write(home.config_file(), text.to_string()).unwrap();
        Config::load(&home)
    }

    #[test]
    fn many_or_heavy_tools_are_deferred() {
        let registry = ToolRegistry::default();
        let how = |config: &Config, context| defer(config, &registry, context, Flavor::Default);
        let auto = config(json!({}));
        (0..5).for_each(|i| registry.register(mcp(&format!("mcp__ot__{i}"))));
        assert_eq!(how(&config(json!({ "toolSearch": "on" })), None), Defer::Off);
        registry.register(def(TOOL_SEARCH));
        assert_eq!(how(&config(json!({ "toolSearch": "on" })), None), Defer::All);
        assert_eq!(how(&config(json!({ "toolSearchMinTools": 4 })), None), Defer::All);
        assert_eq!(
            (how(&auto, None), how(&auto, Some(500.0))),
            (Defer::Off, Defer::All)
        );
        registry.register(ToolDef {
            defer_by_default: true,
            ..mcp("grep_files")
        });
        assert_eq!(how(&auto, None), Defer::Default);
        assert_eq!(
            how(&config(json!({ "toolSearch": "off" })), Some(1000.0)),
            Defer::Off
        );
    }

    #[test]
    fn names_are_short_where_they_are_unique() {
        let registry = ToolRegistry::default();
        registry.register(mcp("mcp__ot__quote"));
        registry.register(mcp("mcp__ot__news"));
        registry.register(ToolDef {
            source: Some("mcp:vn".into()),
            ..mcp("mcp__vn__news")
        });
        registry.register(ToolDef {
            source: Some("local".into()),
            ..mcp("web_fetch")
        });
        let names = ["mcp__ot__quote", "mcp__ot__news", "web_fetch"].map(str::to_owned);
        let groups = deferred_by_server(&registry, &names);
        assert_eq!(groups[0].tools, ["quote", "ot/news"]);
        assert_eq!(
            (groups[1].server.as_str(), groups[1].tools.as_slice()),
            ("local", &["web_fetch".to_owned()][..])
        );
    }

    #[test]
    fn a_later_turn_only_appends_tools() {
        let registry = ToolRegistry::default();
        for d in [
            def("b"),
            def("a"),
            def(ON_MENTION),
            mcp("mcp__ot__x"),
            mcp("mcp__ot__y"),
            mcp("write_file"),
        ] {
            registry.register(d);
        }
        let mode = ["write_file".to_owned()];
        let order = |messages: &[Message], native| {
            let loaded = activation_order(messages, Activation::default())
                .into_iter()
                .chain(mode.clone())
                .collect();
            let options = ToolSetOptions {
                defer: Defer::All,
                loaded,
                native,
                ..ToolSetOptions::default()
            };
            let built = registry.tool_set(&options);
            ToolPlan::new(&built, &registry, &mode, &[]).send_order(&built, messages, None)
        };
        let ask = Message::user("hỏi");
        let load = |id: &str, names: &str| {
            let call = json!({ "role": "tool", "content": [{ "type": "tool-result", "toolCallId": id, "toolName": TOOL_SEARCH, "output": { "type": "text", "value": format!("Tools loaded: {names}") } }] });
            serde_json::from_value::<Message>(call).unwrap()
        };
        let one = [ask.clone(), load("1", "mcp__ot__y")];
        let two = [
            ask.clone(),
            load("1", "mcp__ot__y"),
            Message::user("đọc bằng read_result"),
            load("2", "mcp__ot__x"),
        ];
        assert_eq!(order(&[ask], false), ["a", "b", "write_file"]);
        assert_eq!(order(&one, false), ["a", "b", "write_file", "mcp__ot__y"]);
        assert_eq!(
            order(&two, false),
            ["a", "b", "write_file", "mcp__ot__y", ON_MENTION, "mcp__ot__x"]
        );
        assert_eq!(
            order(&two[2..3], true),
            ["a", "b", "write_file", "mcp__ot__x", "mcp__ot__y", ON_MENTION]
        );
    }
}
