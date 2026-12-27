//! Every tool the model can call: native ones plus whatever MCP servers expose.

use super::def::{AgentOrigin, Effect, Reply, ToolDef};
use super::results::Results;
use super::run::Gate;
use super::sanitize::{Flavor, close_objects, sanitize_schema};
use crate::fs::workspace::Workspace;
use crate::permission::mode::Mode;
use indexmap::{IndexMap, IndexSet};
use ot_base::js::{self, locale_compare};
use ot_llm::message::{Content, Message, Part, Role, ToolOutput};
use ot_llm::request::ToolDef as Declared;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

/// OpenAI, Gemini and Anthropic all reject requests with more tool definitions. Tool choice degrades long
/// before that, so this is a hard ceiling, not a target.
pub const MAX_TOOLS_PER_REQUEST: usize = 128;
/// Images bigger than this (base64), or beyond this many per result, are replaced by a placeholder.
const MAX_IMAGE_BASE64: usize = 5 * 1024 * 1024 * 4 / 3;
const MAX_IMAGES_PER_RESULT: usize = 4;

type Listener = Arc<dyn Fn() + Send + Sync>;

/// A tool that ran, and what it returned before any cut.
pub struct Ran<'a> {
    pub call_id: &'a str,
    pub tool: &'a str,
    pub input: &'a Value,
    /// The type of the subagent that made the call.
    pub agent: Option<&'a str>,
    pub result: Result<&'a str, &'a str>,
}

type Observer = Box<dyn Fn(&Ran) + Send + Sync>;

#[derive(Default)]
pub struct ToolRegistry {
    tools: RwLock<HashMap<String, Arc<ToolDef>>>,
    listeners: Mutex<Vec<Listener>>,
    /// A subagent shares its parent's lock, so its writes exclude the parent's and siblings'.
    pub lock: Arc<tokio::sync::RwLock<()>>,
    /// Results by ref; a subagent shares its parent's.
    pub results: Results,
    /// Where the file tools work; a subagent shares its parent's.
    pub workspace: Option<Arc<Workspace>>,
    /// Hears every tool that ran, the subagents' too (an eval).
    pub observer: Arc<OnceLock<Observer>>,
    /// The subagent this registry belongs to; its tool calls carry it.
    pub origin: Option<AgentOrigin>,
    /// Asks the user before tools with side effects run; unset = run everything (tests).
    gate: RwLock<Option<Arc<dyn Gate>>>,
    /// What the user was last told about hidden and deferred tools.
    pub last_hidden_notice: Mutex<String>,
}

/// How tools go out in one request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Defer {
    /// Every tool is declared in full.
    #[default]
    Off,
    /// Only the local tools turns rarely use go out by name.
    Default,
    /// Every deferrable tool does.
    All,
}

#[derive(Clone, Debug, Default)]
pub struct ToolSetOptions {
    /// Schema dialect of the target provider.
    pub flavor: Flavor,
    pub defer: Defer,
    /// Deferred tools the model already loaded, in the order they were: they follow the visible tools in
    /// that order, so loading one appends to the request's tool list instead of shifting it.
    pub loaded: IndexSet<String>,
    /// The deferred tools are declared with `defer_loading` and sent on every request, loaded or not.
    pub native: bool,
}

#[derive(Clone, Default)]
pub struct BuiltToolSet {
    /// Declared tools. With deferral, every tool; otherwise only the visible ones.
    pub tools: IndexMap<String, (Arc<ToolDef>, Declared)>,
    /// Model-visible names, in priority order.
    pub names: Vec<String>,
    /// Deferred tools not loaded yet: declared, not shown to the model.
    pub deferred: Vec<String>,
    /// Every tool this request's policy defers, loaded or not: what `<tool_hoan>` lists, so the system prompt
    /// does not change when the model loads one.
    pub deferrable: Vec<String>,
    pub deferring: Defer,
    /// Tools left out by the limit, per source.
    pub hidden: Vec<(String, usize)>,
    /// Rough token cost of the visible definitions.
    pub tokens: u64,
    /// `deferred` is declared with `defer_loading` and sent on every request.
    pub native: bool,
}

impl ToolRegistry {
    /// The registry of a subagent of this one.
    pub fn child(&self, origin: AgentOrigin) -> Self {
        Self {
            lock: self.lock.clone(),
            results: self.results.clone(),
            workspace: self.workspace.clone(),
            observer: self.observer.clone(),
            origin: Some(origin),
            gate: RwLock::new(self.gate()),
            ..Self::default()
        }
    }

    pub fn gate(&self) -> Option<Arc<dyn Gate>> {
        self.gate.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn set_gate(&self, gate: Arc<dyn Gate>) {
        *self.gate.write().unwrap_or_else(PoisonError::into_inner) = Some(gate);
    }

    pub fn mode(&self) -> Mode {
        self.gate().map_or(Mode::ReadOnly, |g| g.mode())
    }

    /// The `<quyen_tep>` reminder for the tools a request offers, when one of them reaches files. A read-only
    /// agent's arithmetic-only shell reaches none.
    pub fn file_access_note(&self, offered: &[String], machine: bool) -> Option<String> {
        let reaches = |name: &String| match name.as_str() {
            "read_file" | "write_file" => true,
            "shell" => self.get(name).is_some_and(|d| d.effect == Some(Effect::Shell)),
            _ => false,
        };
        let workspace = self.workspace.as_ref().filter(|_| offered.iter().any(reaches))?;
        let present = self.names();
        let mut lines = vec![workspace.describe(&present)];
        // Data results are also files a script can read, so the model never types numbers again.
        if let Some(dir) = self.results.export_dir() {
            let dir = dir.to_string_lossy();
            let at_root = dir == workspace.primary.as_str();
            let shown = if at_root {
                ".".into()
            } else {
                workspace.display(&dir)
            };
            lines.push(format!("Data results labelled [ref rN] have the full JSON at {shown}/rN.json: for calculations on a series, have a script read that file; do not copy numbers by hand."));
        }
        lines.push(self.mode().note(Some(&present), machine));
        Some(lines.join("\n"))
    }

    fn change(&self, change: impl FnOnce(&mut HashMap<String, Arc<ToolDef>>) -> bool) {
        let changed = change(&mut self.tools.write().unwrap_or_else(PoisonError::into_inner));
        if changed {
            let listeners = self
                .listeners
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            listeners.iter().for_each(|listener| listener());
        }
    }

    pub fn register(&self, def: ToolDef) {
        self.register_shared(Arc::new(def));
    }

    pub fn register_shared(&self, def: Arc<ToolDef>) {
        self.change(|tools| {
            tools.insert(def.name.clone(), def);
            true
        });
    }

    pub fn forget(&self, name: &str) {
        self.change(|tools| tools.remove(name).is_some());
    }

    /// Replaces every tool of a source at once, so no request sees a server half loaded.
    pub fn replace_source(&self, source: &str, defs: Vec<ToolDef>) {
        self.change(|tools| {
            let before = tools.len();
            tools.retain(|_, d| d.source.as_deref() != Some(source));
            let changed = before != tools.len() || !defs.is_empty();
            tools.extend(defs.into_iter().map(|d| (d.name.clone(), Arc::new(d))));
            changed
        });
    }

    pub fn get(&self, name: &str) -> Option<Arc<ToolDef>> {
        self.tools
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned()
    }

    /// Sorted by name, so the tool list — and the provider's prompt cache — stays stable.
    pub fn list(&self) -> Vec<Arc<ToolDef>> {
        let mut list: Vec<_> = self
            .tools
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        list.sort_by(|a, b| locale_compare(&a.name, &b.name));
        list
    }

    pub fn names(&self) -> HashSet<String> {
        self.tools
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    pub fn on_change(&self, listener: impl Fn() + Send + Sync + 'static) {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::new(listener));
    }

    /// The schema the provider receives for this tool.
    pub fn schema_for(&self, def: &ToolDef, flavor: Flavor) -> Value {
        if def.checked {
            def.schema.clone()
        } else {
            sanitize_schema(&def.schema, flavor)
        }
    }

    /// The description for the tools registered now (it names only tools the turn can reach) and the mode.
    pub fn description_of(&self, def: &ToolDef) -> String {
        def.tool
            .description(&self.names(), self.mode())
            .unwrap_or_else(|| def.description.clone())
    }

    /// Rough token cost of sending these definitions.
    pub fn estimate_tokens<'a>(
        &self,
        defs: impl IntoIterator<Item = &'a Arc<ToolDef>>,
        flavor: Flavor,
    ) -> u64 {
        let size = |def: &Arc<ToolDef>| {
            js::len(&def.name)
                + js::len(&def.description)
                + js::len(&js::stringify(&self.schema_for(def, flavor)))
        };
        defs.into_iter().map(size).sum::<usize>().div_ceil(4) as u64
    }

    /// The tools for one request: schemas fit for the provider, the visible set capped (native first, then
    /// MCP servers in config order). Deferred tools are declared too but kept out of `names`; the agent loop
    /// sends them once loaded.
    pub fn tool_set(&self, options: &ToolSetOptions) -> BuiltToolSet {
        let loaded = |def: &ToolDef| options.loaded.contains(&def.name);
        let mut ordered = self.list();
        ordered.retain(|d| !d.on_demand || loaded(d));
        ordered.sort_by_key(|d| d.priority.unwrap_or(-1));
        let by_policy = |def: &ToolDef| match options.defer {
            Defer::Off => false,
            Defer::Default => def.deferrable && def.defer_by_default,
            Defer::All => def.deferrable,
        };
        let is_deferred = |def: &ToolDef| by_policy(def) && !loaded(def);
        let native = options.native && options.defer != Defer::Off;
        // Always-visible tools by name, then loaded deferred ones in load order (appended, never inserted).
        let (mut visible, mut joined): (Vec<_>, Vec<_>) = ordered
            .iter()
            .filter(|d| !is_deferred(d))
            .cloned()
            .partition(|d| !by_policy(d));
        joined.sort_by_key(|d| options.loaded.get_index_of(&d.name));
        visible.extend(joined);
        let kept = &visible[..visible.len().min(MAX_TOOLS_PER_REQUEST)];
        let mut hidden: IndexMap<String, usize> = IndexMap::new();
        for def in &visible[kept.len()..] {
            *hidden
                .entry(def.source.clone().unwrap_or_else(|| "?".into()))
                .or_default() += 1;
        }
        let deferred: Vec<_> = ordered.iter().filter(|d| is_deferred(d)).cloned().collect();
        let declared: Vec<Arc<ToolDef>> = if options.defer == Defer::Off {
            let mut by_name = kept.to_vec();
            by_name.sort_by(|a, b| locale_compare(&a.name, &b.name));
            by_name
        } else {
            visible.iter().chain(&deferred).cloned().collect()
        };
        let declare = |def: Arc<ToolDef>| {
            let schema = self.schema_for(&def, options.flavor);
            let marks = if native && is_deferred(&def) {
                json!({ "anthropic": { "deferLoading": true } })
            } else {
                json!({})
            };
            let declared = Declared {
                name: def.name.clone(),
                description: self.description_of(&def),
                input_schema: if def.checked {
                    close_objects(&schema)
                } else {
                    schema
                },
                options: marks.as_object().cloned().unwrap_or_default(),
            };
            (def.name.clone(), (def, declared))
        };
        let names = |list: &[Arc<ToolDef>]| list.iter().map(|d| d.name.clone()).collect();
        BuiltToolSet {
            tokens: self.estimate_tokens(kept, options.flavor),
            names: names(kept),
            deferred: names(&deferred),
            deferrable: ordered
                .iter()
                .filter(|d| by_policy(d))
                .map(|d| d.name.clone())
                .collect(),
            deferring: options.defer,
            hidden: hidden.into_iter().collect(),
            native,
            tools: declared.into_iter().map(declare).collect(),
        }
    }
}

fn image_note(media_type: &str, why: &str) -> String {
    format!("[image {media_type} — {why}]")
}

/// What the model receives for a tool result: text, plus images only when it can see them.
pub fn model_output(reply: &Reply, images: bool) -> ToolOutput {
    let fits: Vec<_> = reply
        .images
        .iter()
        .filter(|i| images && i.data.len() <= MAX_IMAGE_BASE64)
        .collect();
    let sent = &fits[..fits.len().min(MAX_IMAGES_PER_RESULT)];
    let why = if images {
        "too large or too many images, not sent to the model"
    } else {
        "this model cannot view images"
    };
    let notes = reply
        .images
        .iter()
        .filter(|i| !sent.iter().any(|s| std::ptr::eq(*s, *i)));
    let text: Vec<String> = std::iter::once(reply.output.clone())
        .chain(notes.map(|i| image_note(&i.media_type, why)))
        .chain(reply.provenance.as_ref().map(|p| format!("[{p}]")))
        .filter(|line| !line.is_empty())
        .collect();
    let text = text.join("\n");
    if sent.is_empty() {
        return ToolOutput::text(text);
    }
    let files = sent.iter().map(
        |i| json!({ "type": "file", "mediaType": i.media_type, "data": { "type": "data", "data": i.data } }),
    );
    ToolOutput::Content {
        value: std::iter::once(json!({ "type": "text", "text": text }))
            .chain(files)
            .collect(),
    }
}

/// History for a model that cannot see images (or for the session file): tool results and user messages that
/// carried images become plain text with a placeholder. Needed per request, because the user may switch from a
/// vision model to one that would choke on base64.
pub fn strip_images(messages: &[Message], tool: bool, user: bool) -> Vec<Message> {
    let mut out = messages.to_vec();
    for message in &mut out {
        let role = message.role;
        let Content::Parts(parts) = &mut message.content else {
            continue;
        };
        for part in parts {
            let media_type = match part {
                Part::Image(p) => p.media_type.clone(),
                Part::File(p) => Some(p.media_type.clone()),
                Part::ToolResult(result) if role == Role::Tool && tool => {
                    if let Some(ToolOutput::Content { value }) = &result.output {
                        let line = |item: &Value| {
                            if let Some(text) = item["text"].as_str().filter(|_| item["type"] == "text") {
                                return text.to_owned();
                            }
                            let kind = item["mediaType"]
                                .as_str()
                                .or(item["type"].as_str())
                                .unwrap_or_default();
                            image_note(kind, "no longer in the history")
                        };
                        result.output = Some(ToolOutput::text(
                            value.iter().map(line).collect::<Vec<_>>().join("\n"),
                        ));
                    }
                    continue;
                }
                _ => continue,
            };
            if role == Role::User && user {
                let kind = media_type.unwrap_or_else(|| "image".into());
                let why = "this model cannot view images, or the image is no longer in the history";
                *part = Part::text(image_note(&kind, why));
            }
        }
    }
    out
}

/// For the tests of the tools.
#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub mod golden {
    use super::*;
    use crate::tools::def::{Tool, ToolContext};

    struct Nothing;

    #[async_trait::async_trait]
    impl Tool for Nothing {
        async fn execute(&self, _: Value, _: ToolContext) -> Result<Reply, String> {
            Ok("".into())
        }
    }

    pub fn def(name: &str) -> ToolDef {
        ToolDef::new(name, name, json!({ "type": "object", "properties": {} }), Nothing)
    }

    /// Each tool is declared exactly as 0.7.0 declared it, with all of its tools present.
    pub fn check_defs(defs: Vec<ToolDef>) {
        let file = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/golden/tools/notebook.json"
        );
        let old: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let present = old
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        for def in defs {
            let old = old.iter().find(|t| t["name"] == def.name.as_str()).unwrap();
            let own = def.tool.description(&present, Mode::ReadOnly);
            assert_eq!(
                own.as_ref().unwrap_or(&def.description),
                old["description"].as_str().unwrap()
            );
            let flag = |key: &str| old[key] == true;
            let of = |key: &str| old[key].as_str().map(str::to_owned);
            let timeout = old["timeoutMs"].as_u64().unwrap_or(60_000);
            assert_eq!(
                (
                    def.read_only,
                    def.timeout.as_millis() as u64,
                    def.source.clone(),
                    def.priority
                ),
                (flag("readOnly"), timeout, of("source"), old["priority"].as_i64()),
                "{}",
                def.name
            );
            assert_eq!(
                (def.deferrable, def.defer_by_default, def.on_demand),
                (flag("deferrable"), flag("deferByDefault"), flag("onDemand")),
                "{}",
                def.name
            );
            let mut schema = old["schema"].clone();
            schema.as_object_mut().unwrap().shift_remove("$schema");
            assert_eq!(def.schema, schema, "{}", def.name);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::golden::def;
    use super::*;
    use crate::tools::def::Image;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        check_plain("core/tools/registry", "modelOutput", |a| {
            let images = a[0]["images"].as_array().into_iter().flatten();
            let reply = Reply {
                output: a[0]["output"].as_str().unwrap().into(),
                images: images
                    .map(|i| Image {
                        data: i["data"].as_str().unwrap().into(),
                        media_type: i["mediaType"].as_str().unwrap().into(),
                    })
                    .collect(),
                chart: None,
                provenance: a[0]["provenance"].as_str().map(str::to_owned),
            };
            json!(model_output(&reply, a[1] == true))
        });
        check_plain("core/tools/registry", "stripImages", |a| {
            let on = |key: &str| a.get(1).is_none_or(|o| o[key] != false);
            json!(strip_images(
                &serde_json::from_value::<Vec<Message>>(a[0].clone()).unwrap(),
                on("tool"),
                on("user")
            ))
        });
    }

    fn server(name: &str, priority: i64) -> ToolDef {
        ToolDef {
            source: Some("mcp:s".into()),
            deferrable: true,
            priority: Some(priority),
            ..def(name)
        }
    }

    #[test]
    fn a_loaded_tool_joins_at_the_end() {
        let registry = ToolRegistry::default();
        for d in [
            def("b"),
            def("a"),
            server("mcp__s__x", 1),
            server("mcp__s__y", 1),
            server("mcp__r__z", 0),
        ] {
            registry.register(d);
        }
        registry.register(ToolDef {
            on_demand: true,
            ..def("desk")
        });
        let off = registry.tool_set(&ToolSetOptions::default());
        assert_eq!(off.names, ["a", "b", "mcp__r__z", "mcp__s__x", "mcp__s__y"]);
        let mut options = ToolSetOptions {
            defer: Defer::All,
            ..ToolSetOptions::default()
        };
        let before = registry.tool_set(&options);
        assert_eq!(
            (before.names, before.deferred.len()),
            (vec!["a".to_owned(), "b".into()], 3)
        );
        options.loaded = ["mcp__s__y", "mcp__r__z", "desk"].map(str::to_owned).into();
        let after = registry.tool_set(&options);
        assert_eq!(after.names, ["a", "b", "desk", "mcp__s__y", "mcp__r__z"]);
        assert_eq!(
            (after.deferrable.len(), after.deferred),
            (3, vec!["mcp__s__x".into()])
        );
        options.native = true;
        let native = registry.tool_set(&options);
        assert_eq!(
            native.tools["mcp__s__x"].1.options["anthropic"]["deferLoading"],
            true
        );
        assert!(native.tools["mcp__s__y"].1.options.is_empty());
    }

    #[test]
    fn past_the_limit_the_last_servers_are_hidden() {
        let registry = ToolRegistry::default();
        registry.register(def("a"));
        (0..130).for_each(|i| registry.register(server(&format!("mcp__s__{i}"), 0)));
        let set = registry.tool_set(&ToolSetOptions::default());
        assert_eq!(
            (set.names.len(), set.tools.len(), set.hidden),
            (128, 128, vec![("mcp:s".into(), 3)])
        );
    }

    #[test]
    fn native_schemas_go_out_closed() {
        let registry = ToolRegistry::default();
        registry.register(ToolDef {
            schema: crate::tool_schema!("ask_user"),
            ..def("ask_user")
        });
        let set = registry.tool_set(&ToolSetOptions::default());
        let schema = &set.tools["ask_user"].1.input_schema;
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["properties"]["questions"]["items"]["additionalProperties"],
            false
        );
    }
}
