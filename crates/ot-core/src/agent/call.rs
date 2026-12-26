//! From what the model wrote as a call to the tool that runs.

use crate::tools::builtin::TOOL_SEARCH;
use crate::tools::errors::tool_error_text;
use crate::tools::input::read_input;
use crate::tools::loaded::LOADED_PREFIX;
use crate::tools::native_deferral::{not_loaded_yet, referenced_tools};
use crate::tools::registry::{BuiltToolSet, Defer, MAX_TOOLS_PER_REQUEST};
use crate::tools::renamed::renamed;
use crate::tools::search::{describe_tool, resolve_tool_name};
use crate::tools::{ToolDef, ToolRegistry};
use ot_llm::Message;
use serde_json::{Map, Value};
use std::sync::Arc;

/// What a step offers.
pub struct Offer<'a> {
    pub registry: &'a ToolRegistry,
    /// None: this model or turn takes no tools.
    pub built: Option<&'a BuiltToolSet>,
    /// The tools the request sent, in order.
    pub active: &'a [String],
    /// Deferred tools the conversation has loaded.
    pub loaded: &'a [String],
    pub messages: &'a [Message],
}

/// A call as it goes on: its tool and arguments, or why it does not run.
pub struct Resolved {
    pub name: String,
    pub input: Value,
    pub run: Result<Arc<ToolDef>, String>,
}

/// Finds the tool a call means. A short name from `<tool_hoan>` that matches one active tool becomes its full
/// name; a tool folded into another runs as the new one. A deferred tool called before it was loaded cannot
/// run at this step, but the call itself loads it: the error says so, with its parameters, and the model calls
/// again instead of spending a tool_search step.
pub fn resolve(offer: &Offer, name: &str, input: &str) -> Resolved {
    let raw = || serde_json::from_str(input).unwrap_or_else(|_| input.into());
    let fail = |error: String| Resolved {
        name: name.into(),
        input: raw(),
        run: Err(tool_error_text(&error)),
    };
    let unknown = || fail(format!("No tool \"{name}\"."));
    let Some(built) = offer.built else {
        return unknown();
    };
    let active = |n: &str| offer.active.iter().any(|a| a == n);
    if let Some((def, _)) = built.tools.get(name).filter(|_| active(name)) {
        return checked(offer, built, def, input);
    }
    let folded = renamed(name).filter(|r| built.tools.contains_key(r.tool));
    if let Some(folded) = folded.filter(|r| active(r.tool)) {
        let fields: Map<String, Value> = serde_json::from_str(input).unwrap_or_default();
        let input = Value::Object(folded.input(fields)).to_string();
        return checked(offer, built, &built.tools[folded.tool].0, &input);
    }
    let names = match folded {
        Some(folded) => vec![folded.tool.to_owned()],
        None => {
            let mut names = resolve_tool_name(offer.registry, name);
            names.retain(|n| built.tools.contains_key(n));
            names
        }
    };
    let deferring = built.deferring != Defer::Off;
    match names.as_slice() {
        [one] if active(one) => checked(offer, built, &built.tools[one].0, input),
        // Loaded already yet not sent: cut by the per-request cap. "Loaded, call again" would loop.
        [one] if deferring && offer.loaded.contains(one) => fail(format!(
            "Tool {one} is loaded but could not be sent with this step: the cap of {MAX_TOOLS_PER_REQUEST} tools per model call is reached. Answer with the tools you have."
        )),
        [one] if deferring => {
            let how = folded.map_or_else(String::new, |r| {
                format!(" and {}=\"{}\" ({name} was merged into {one})", r.field, r.value)
            });
            let about = describe_tool(offer.registry, &built.tools[one].0);
            // The first line loads it, also when the model used a short name.
            fail(format!(
                "{LOADED_PREFIX}{one}\nTool {one} was not in this step, so it did not run; it is loaded now — make the same call again with the name {one}{how}.\n\n{about}"
            ))
        }
        many if deferring => {
            let many = if many.len() > 1 {
                format!(" This name matches several tools: {}.", many.join(", "))
            } else {
                String::new()
            };
            fail(format!(
                "No tool \"{name}\".{many} Call {TOOL_SEARCH} (query \"select:<name>\" or keywords) to load the tool, then call again."
            ))
        }
        _ => unknown(),
    }
}

fn checked(offer: &Offer, built: &BuiltToolSet, def: &Arc<ToolDef>, input: &str) -> Resolved {
    // Called before anything loaded it (the model knew the name, not the schema): its error goes out as a
    // tool_reference that loads it. Before the arguments: they were a guess.
    let unseen = built.native
        && built.deferred.contains(&def.name)
        && !referenced_tools(offer.messages).contains(&def.name);
    let parsed = if unseen {
        Err(not_loaded_yet(&def.name))
    } else {
        read_input(&def.name, input, def.checked.then_some(&def.schema))
    };
    let (input, run) = match parsed {
        Ok(input) => (input, Ok(def.clone())),
        Err(error) => (
            serde_json::from_str(input).unwrap_or_else(|_| input.into()),
            Err(error),
        ),
    };
    Resolved {
        name: def.name.clone(),
        input,
        run,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::registry::ToolSetOptions;
    use crate::tools::registry::golden::def;
    use serde_json::json;

    #[test]
    fn a_call_loads_the_deferred_tool_it_names() {
        let registry = ToolRegistry::default();
        let mcp = |name: &str| ToolDef {
            source: Some("mcp:ot".into()),
            deferrable: true,
            ..def(name)
        };
        for d in [
            def("a"),
            mcp("mcp__ot__quote"),
            mcp("mcp__ot__news"),
            mcp("mcp__vn__news"),
            mcp("chart_render"),
        ] {
            registry.register(d);
        }
        let built = |options| {
            registry.tool_set(&ToolSetOptions {
                defer: Defer::All,
                ..options
            })
        };
        let set = built(ToolSetOptions::default());
        let offer = |built, active, loaded| Offer {
            registry: &registry,
            built: Some(built),
            active,
            loaded,
            messages: &[],
        };
        let quote = ["mcp__ot__quote".to_owned()];
        let error = |offer: &Offer, name: &str| resolve(offer, name, "{}").run.err().unwrap();
        let first = offer(&set, &set.names, &[]);
        assert!(
            error(&first, "quote")
                .starts_with("Tools loaded: mcp__ot__quote\nTool mcp__ot__quote was not in this step")
        );
        assert!(error(&first, "ot::quote").contains("No parameters."));
        assert!(
            error(&first, "news")
                .contains("matches several tools: mcp__ot__news, mcp__vn__news. Call tool_search")
        );
        assert!(
            error(&first, "chart_depth")
                .contains("and kind=\"depth\" (chart_depth was merged into chart_render)")
        );
        assert!(error(&offer(&set, &set.names, &quote), "quote").contains("the cap of 128 tools"));
        let found = resolve(&offer(&set, &quote, &quote), "quote", "{\"a\":1}");
        assert_eq!(
            (found.name.as_str(), found.input, found.run.is_ok()),
            ("mcp__ot__quote", json!({"a":1}), true)
        );

        let native = built(ToolSetOptions {
            native: true,
            ..ToolSetOptions::default()
        });
        assert!(error(&offer(&native, &quote, &[]), "mcp__ot__quote").contains("make the same call again"));
        let off = registry.tool_set(&ToolSetOptions::default());
        assert_eq!(error(&offer(&off, &off.names, &[]), "zzz"), "No tool \"zzz\".");
    }
}
