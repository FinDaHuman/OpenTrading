//! Agent types: `<name>.md` with frontmatter, the body being the agent's own instructions.

use crate::skills::loader::{Problem, Root};
use crate::skills::schema::{Source, split_frontmatter};
use crate::tools::ToolDef;
use crate::tools::patterns::match_tool_pattern;
use crate::tools::renamed::renamed_names;
use indexmap::IndexMap;
use ot_base::js::locale_compare;
use ot_llm::effort::Effort;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

/// The type a call that names none gets.
pub const DEFAULT_TYPE: &str = "nghien-cuu";
const READ_ONLY: &str = "@chi-doc";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentType {
    pub name: String,
    /// When the main agent should pick it.
    pub description: String,
    /// Tools it may use, as patterns. None or `*`: every tool a subagent can have. `@chi-doc`: read-only tools
    /// only, alone or narrowing the patterns next to it.
    pub tools: Option<Vec<String>>,
    /// Patterns taken away after `tools`.
    pub disallowed_tools: Vec<String>,
    /// Its own model; none: config `subagents`, then the session's.
    pub provider: Option<String>,
    pub model: Option<String>,
    pub max_steps: Option<u32>,
    pub effort: Option<Effort>,
    /// False: named only in spawn_subagent's list, still callable by name.
    pub listed: bool,
    pub body: String,
    pub file: PathBuf,
    pub source: Source,
    /// A definition of the same name this one wins over.
    pub overrides: Option<Source>,
}

/// The types loaded now, shared with the tools that name them.
pub type AgentSource = Arc<RwLock<Arc<Vec<AgentType>>>>;

pub fn parse_agent(text: &str) -> Result<AgentType, String> {
    let (fields, body) = split_frontmatter(text)?;
    let efforts = Effort::ALL.map(|e| (e.as_str(), e));
    let max_steps = match fields.get("maxSteps") {
        None => None,
        Some(v) => Some(fields.whole("maxSteps", v, 1, 30)?),
    };
    let listed = match fields.get("listed") {
        None => true,
        Some(v) => fields.flag("listed", v)?,
    };
    let agent = AgentType {
        name: fields.name()?,
        description: fields.description()?,
        tools: fields.list("tools")?,
        disallowed_tools: fields.list("disallowedTools")?.unwrap_or_default(),
        provider: fields.optional("provider")?,
        model: fields.optional("model")?,
        max_steps,
        effort: fields.choice("effort", &efforts)?,
        listed,
        body,
        ..AgentType::default()
    };
    if agent.provider.is_some() && agent.model.is_none() {
        return Err("trường \"model\": có provider thì phải ghi cả model".into());
    }
    Ok(agent)
}

/// Loads every `<root>/<name>.md`; the first root wins a name. Broken files are reported, never fatal.
pub fn load_agents(roots: &[Root]) -> (Vec<AgentType>, Vec<Problem>) {
    let mut found: IndexMap<String, AgentType> = IndexMap::new();
    let mut problems = Vec::new();
    for root in roots {
        let entries = fs::read_dir(&root.dir).into_iter().flatten().flatten();
        let mut names: Vec<String> = entries
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort_by(|a, b| locale_compare(a, b));
        for name in names {
            let Some(stem) = name.strip_suffix(".md") else {
                continue;
            };
            let file = root.dir.join(&name);
            let read = fs::read_to_string(&file)
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    let agent = parse_agent(&text)?;
                    if agent.name != stem {
                        return Err(format!("name \"{}\" phải trùng tên file \"{name}\"", agent.name));
                    }
                    Ok(AgentType {
                        file: file.clone(),
                        source: root.source,
                        ..agent
                    })
                });
            match read {
                Ok(agent) => match found.get_mut(&agent.name) {
                    Some(winner) => _ = winner.overrides.get_or_insert(root.source),
                    None => _ = found.insert(agent.name.clone(), agent),
                },
                Err(error) => problems.push(Problem {
                    file,
                    source: root.source,
                    error,
                }),
            }
        }
    }
    let mut agents: Vec<AgentType> = found.into_values().collect();
    agents.sort_by(|a, b| locale_compare(&a.name, &b.name));
    (agents, problems)
}

fn matches(patterns: &[String], name: &str) -> bool {
    patterns.iter().any(|p| !match_tool_pattern(p, [name]).is_empty())
}

/// Names of tools since merged never grant more than they did: the whole tool only when every old name is
/// listed, otherwise its read-only version when a name that only read is.
fn granted_by_old(patterns: &[String], tool: &ToolDef) -> bool {
    let (matched, all) = renamed_names(|old| matches(patterns, old), &tool.name);
    !matched.is_empty() && (all || (tool.read_only && matched.iter().any(|r| !r.writes)))
}

/// Any old name takes the whole tool away; one that only wrote leaves the read-only version.
fn denied_by_old(patterns: &[String], tool: &ToolDef) -> bool {
    let (matched, _) = renamed_names(|old| matches(patterns, old), &tool.name);
    !matched.is_empty() && (!tool.read_only || matched.iter().any(|r| !r.writes))
}

impl AgentType {
    /// The `tools` patterns, and whether only read-only tools are meant.
    fn patterns(&self) -> (Vec<String>, bool) {
        let listed = self.tools.clone().unwrap_or_default();
        let read_only = listed.iter().any(|p| p == READ_ONLY);
        (listed.into_iter().filter(|p| p != READ_ONLY).collect(), read_only)
    }

    /// Whether this type gets a tool a subagent may have.
    pub fn allows(&self, tool: &ToolDef) -> bool {
        let (patterns, read_only) = self.patterns();
        if matches(&self.disallowed_tools, &tool.name)
            || denied_by_old(&self.disallowed_tools, tool)
            || (read_only && !tool.read_only)
        {
            return false;
        }
        patterns.is_empty()
            || patterns.iter().any(|p| p == "*")
            || matches(&patterns, &tool.name)
            || granted_by_old(&patterns, tool)
    }

    /// "tất cả", "chỉ đọc" or the patterns, for /agents; in English for the description the model reads.
    pub fn tool_summary(&self, english: bool) -> String {
        let [all, only, except] = if english {
            ["all", "read-only", "except"]
        } else {
            ["tất cả", "chỉ đọc", "trừ"]
        };
        let (mut patterns, read_only) = self.patterns();
        patterns.retain(|p| p != "*");
        let base = match (patterns.is_empty(), read_only) {
            (true, true) => only.to_owned(),
            (true, false) => all.to_owned(),
            (false, true) => format!("{} ({only})", patterns.join(", ")),
            (false, false) => patterns.join(", "),
        };
        if self.disallowed_tools.is_empty() {
            base
        } else {
            format!("{base}, {except} {}", self.disallowed_tools.join(", "))
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::builtin::current_time;
    use ot_golden::{check, check_plain};
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        check("core/agents/schema", "parseAgent", |a| {
            let agent = parse_agent(a[0].as_str().unwrap())?;
            let mut meta = json!({ "name": agent.name, "description": agent.description });
            let some = |meta: &mut Value, key: &str, v: Value| {
                if !v.is_null() {
                    meta[key] = v
                }
            };
            some(&mut meta, "tools", json!(agent.tools));
            if !agent.disallowed_tools.is_empty() {
                meta["disallowedTools"] = json!(agent.disallowed_tools);
            }
            some(&mut meta, "provider", json!(agent.provider));
            some(&mut meta, "model", json!(agent.model));
            some(&mut meta, "maxSteps", json!(agent.max_steps));
            some(&mut meta, "effort", json!(agent.effort.map(Effort::as_str)));
            if !agent.listed {
                meta["listed"] = json!(false);
            }
            Ok(json!({ "meta": meta, "body": agent.body }))
        });
        check_plain("core/agents/resolve", "toolSummary", |a| {
            let list = |key: &str| {
                a[0].get(key)
                    .map(|v| serde_json::from_value::<Vec<String>>(v.clone()).unwrap())
            };
            let agent = AgentType {
                tools: list("tools"),
                disallowed_tools: list("disallowedTools").unwrap_or_default(),
                ..AgentType::default()
            };
            agent.tool_summary(a.get(1).is_some_and(|l| l == "en")).into()
        });
    }

    #[test]
    fn who_gets_which_tools() {
        let tool = |name: &str, read_only| ToolDef {
            name: name.into(),
            read_only,
            ..current_time(None)
        };
        let gets = |tools: &[&str], not: &[&str], tool: &ToolDef| {
            let list = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            let agent = AgentType {
                tools: (!tools.is_empty()).then(|| list(tools)),
                disallowed_tools: list(not),
                ..AgentType::default()
            };
            agent.allows(tool)
        };
        let (read, write) = (tool("mcp__ot__vn_news", true), tool("write_file", false));
        assert!(gets(&[], &[], &write) && gets(&["*"], &[], &write) && !gets(&["@chi-doc"], &[], &write));
        assert!(
            gets(&["ot/vn_*"], &[], &read)
                && !gets(&["ot/vn_*"], &[], &write)
                && !gets(&["*news*"], &["ot/*"], &read)
        );
        // watchlist_local was several tools once.
        let (all, only_read) = (tool("watchlist_local", false), tool("watchlist_local", true));
        assert!(
            !gets(&["watchlist_local_list"], &[], &all) && gets(&["watchlist_local_list"], &[], &only_read)
        );
        assert!(
            !gets(&["watchlist_local_delete"], &[], &only_read) && gets(&["watchlist_local_*"], &[], &all)
        );
        assert!(
            !gets(&[], &["watchlist_local_delete"], &all)
                && gets(&[], &["watchlist_local_delete"], &only_read)
        );
    }

    #[test]
    fn project_over_user_and_the_shipped_ones_load() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let text = |name: &str, about: &str| format!("---\nname: {name}\ndescription: {about}\n---\nx");
        fs::write(a.join("mot.md"), text("mot", "của dự án")).unwrap();
        fs::write(b.join("mot.md"), text("mot", "của tôi")).unwrap();
        fs::write(b.join("hai.md"), text("khac", "x")).unwrap();
        fs::write(b.join("ghi-chu.txt"), "x").unwrap();
        let root = |dir: &std::path::Path, source| Root {
            dir: dir.into(),
            source,
        };
        let (agents, problems) = load_agents(&[root(&a, Source::Project), root(&b, Source::User)]);
        assert_eq!(
            (agents.len(), agents[0].description.as_str(), agents[0].overrides),
            (1, "của dự án", Some(Source::User))
        );
        assert_eq!(problems[0].error, "name \"khac\" phải trùng tên file \"hai.md\"");
        let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../agents");
        let (agents, problems) = load_agents(&[root(&shipped, Source::Bundled)]);
        assert!(agents.len() == 17 && problems.is_empty() && agents.iter().any(|a| a.name == DEFAULT_TYPE));
    }
}
