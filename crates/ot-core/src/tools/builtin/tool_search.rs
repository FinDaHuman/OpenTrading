use super::load_skill::{SkillSource, loadable_names};
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::tool_schema;
use crate::tools::ToolRegistry;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use crate::tools::loaded::LOADED_PREFIX;
use crate::tools::search::{describe_tool, resolve_tool_name, score_tools};
use async_trait::async_trait;
use indexmap::IndexMap;
use ot_base::re;
use serde_json::Value;
use std::sync::{Arc, PoisonError, Weak};

pub const TOOL_SEARCH: &str = "tool_search";
const DEFAULT_RESULTS: usize = 5;
const MAX_RESULTS: usize = 20;

/// Names of MCP servers still connecting.
type Pending = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// Loads deferred tools on demand. The result starts with `Tools loaded: …`, which the agent loop reads back
/// from history to make those tools callable, in later turns and resumed sessions too.
struct ToolSearch {
    registry: Weak<ToolRegistry>,
    pending: Pending,
    /// A model that puts a skill's name in `select:` is sent to load_skill.
    skills: SkillSource,
}

pub fn tool_search(registry: Weak<ToolRegistry>, pending: Pending, skills: SkillSource) -> ToolDef {
    let description = [
        "Loads deferred tools (names in <tool_hoan>) so they can be called right away. Use when you need a tool that has no schema yet.",
        "query: \"select:name_a,name_b\" loads those exact names (put every tool you will need in one call); or Vietnamese/English keywords such as \"gia lich su\", \"foreign flow\"; \"+word\" must match; \"mcp__server\" takes the whole server.",
    ];
    ToolDef::new(
        TOOL_SEARCH,
        description.join(" "),
        tool_schema!("tool_search"),
        ToolSearch {
            registry,
            pending,
            skills,
        },
    )
}

#[async_trait]
impl Tool for ToolSearch {
    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!("tool_search {}", input["query"].as_str()?))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let registry = self.registry.upgrade().ok_or("No tools.")?;
        let limit = input["max_results"]
            .as_u64()
            .map_or(DEFAULT_RESULTS, |n| n as usize)
            .min(MAX_RESULTS);
        let skills = self.skills.read().unwrap_or_else(PoisonError::into_inner).clone();
        let skills = loadable_names(&skills, Some(&registry.names()));
        let query = input["query"].as_str().unwrap_or_default().trim();
        Ok(search(&registry, query, limit, &skills, &(self.pending)()).into())
    }
}

fn search(
    registry: &ToolRegistry,
    query: &str,
    limit: usize,
    skills: &[String],
    pending: &[String],
) -> String {
    let candidates: Vec<Arc<ToolDef>> = registry
        .list()
        .into_iter()
        .filter(|d| d.deferrable && !d.on_demand)
        .collect();
    let mut notes = Vec::new();
    let mut found: Vec<Arc<ToolDef>> = Vec::new();
    let select = query
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("select:"))
        .map(|_| &query[7..]);
    if let Some(list) = select {
        for raw in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let names = resolve_tool_name(registry, raw);
            let def = names
                .first()
                .filter(|_| names.len() == 1)
                .and_then(|n| registry.get(n));
            match def {
                Some(def) if def.on_demand => notes.push(format!("{} is only available when the user turns it on for a request (e.g. by typing ultradesk); it cannot be loaded with tool_search.", def.name)),
                Some(def) => found.push(def),
                None if names.len() > 1 => notes.push(format!("\"{raw}\" matches several tools: {} — give server/name.", names.join(", "))),
                None if skills.iter().any(|s| s == raw) => notes.push(format!("\"{raw}\" is a skill, not a tool: call load_skill with name \"{raw}\".")),
                None => notes.push(format!("No tool \"{raw}\".")),
            }
        }
    } else if re!("^mcp__[A-Za-z0-9_-]+$").is_match(query) {
        let prefix = if query.ends_with("__") {
            query.to_owned()
        } else {
            format!("{query}__")
        };
        found = candidates
            .iter()
            .filter(|d| d.name.starts_with(&prefix))
            .take(limit)
            .cloned()
            .collect();
    } else {
        // Loading is permanent for the session: keep only hits close to the best one, so a search does not
        // drag in every tool that merely mentions a word.
        let hits = score_tools(&candidates, query);
        let best = hits.first().map_or(0, |h| h.1);
        found = hits
            .into_iter()
            .filter(|h| h.1 * 2 >= best)
            .take(limit)
            .map(|h| h.0)
            .collect();
    }
    let found: IndexMap<String, Arc<ToolDef>> = found.into_iter().map(|d| (d.name.clone(), d)).collect();
    if !found.is_empty() {
        let names: Vec<&str> = found.keys().map(String::as_str).collect();
        let mut lines = vec![format!("{LOADED_PREFIX}{}", names.join(", "))];
        lines.extend(notes);
        lines.push(String::new());
        lines.extend(found.values().map(|d| describe_tool(registry, d)));
        return lines.join("\n");
    }
    let mut servers: IndexMap<&str, usize> = IndexMap::new();
    let mut local = Vec::new();
    for def in &candidates {
        match def.source.as_deref() {
            Some(LOCAL_SOURCE) => local.push(def.name.as_str()),
            source => *servers.entry(source.unwrap_or("?")).or_default() += 1,
        }
    }
    let list: Vec<String> = servers
        .iter()
        .map(|(s, n)| format!("{} ({n} tool)", s.strip_prefix("mcp:").unwrap_or(s)))
        .collect();
    let mut lines = vec![format!("No tool matches \"{query}\".")];
    lines.extend(notes);
    if !list.is_empty() {
        lines.push(format!("Servers with deferred tools: {}. Try other keywords or \"mcp__<server>\" to see one server's tools.", list.join(", ")));
    }
    if !local.is_empty() {
        lines.push(format!(
            "Deferred built-in tools (load with \"select:<name>\"): {}.",
            local.join(", ")
        ));
    }
    if list.is_empty() && local.is_empty() {
        lines.push("No deferred tools.".into());
    }
    if !pending.is_empty() {
        lines.push(format!(
            "Servers still connecting (try again later): {}.",
            pending.join(", ")
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::registry::golden::def;

    #[test]
    fn finds_and_names_tools() {
        let registry = ToolRegistry::default();
        let mcp = |name: &str, about: &str| ToolDef {
            description: about.into(),
            source: Some("mcp:ot".into()),
            deferrable: true,
            ..def(name)
        };
        registry.register(mcp("mcp__ot__price_history", "Daily closing prices"));
        registry.register(mcp("mcp__ot__foreign_flow", "Net buying by foreign investors"));
        registry.register(ToolDef {
            on_demand: true,
            deferrable: true,
            ..def("desk_run")
        });
        let skills = ["dinh-gia".to_owned()];
        let run = |query: &str| search(&registry, query, 5, &skills, &["vn".to_owned()]);
        let first = |query: &str| run(query).lines().next().map(str::to_owned).unwrap_or_default();
        assert_eq!(first("lịch sử giá"), "Tools loaded: mcp__ot__price_history");
        assert_eq!(
            first("select:ot/foreign_flow, price_history"),
            "Tools loaded: mcp__ot__foreign_flow, mcp__ot__price_history"
        );
        assert_eq!(
            first("mcp__ot"),
            "Tools loaded: mcp__ot__foreign_flow, mcp__ot__price_history"
        );
        let none = run("select:desk_run,dinh-gia,abc");
        for part in [
            "only available when the user",
            "call load_skill with name \"dinh-gia\"",
            "No tool \"abc\"",
            "ot (2 tool)",
            "still connecting (try again later): vn",
        ] {
            assert!(none.contains(part), "{part}: {none}");
        }
    }
}
