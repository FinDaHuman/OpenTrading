use crate::skills::catalog::available_skills;
use crate::skills::loader::read_skill_file;
use crate::skills::schema::{Activation, Skill};
use crate::tool_schema;
use crate::tools::ToolRegistry;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use crate::tools::loaded::LOADED_PREFIX;
use crate::tools::patterns::match_tool_pattern;
use async_trait::async_trait;
use indexmap::IndexSet;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, RwLock, Weak};

/// The skills loaded now; `/skill reload` swaps them.
pub type SkillSource = Arc<RwLock<Arc<Vec<Skill>>>>;

/// Progressive skill loading: the system prompt lists skills (name + when to use), the body is fetched only
/// when the model decides it needs it. `file` reads a supporting file inside the skill's own directory.
struct LoadSkill {
    skills: SkillSource,
    registry: Weak<ToolRegistry>,
}

pub fn load_skill(skills: SkillSource, registry: Weak<ToolRegistry>) -> ToolDef {
    ToolDef::new(
        "load_skill",
        "Loads the detailed instructions of a skill listed in <skill_catalog>, then follow them. Use when: a skill hint matches the question, or you see this task needs a skill's procedure. Do not load a skill whose full text is already in the system prompt (always group) or one the user has not switched on (manual group) — the call fails. The optional file parameter reads an extra file inside the skill's folder, when the skill's instructions mention it.",
        tool_schema!("load_skill"),
        LoadSkill { skills, registry },
    )
}

/// Skills the model may load itself: always-group bodies are in the prompt, manual ones are the user's. With
/// `tools`, also without those the catalog hides for a missing `requires_tools`.
pub fn loadable_names(skills: &[Skill], tools: Option<&HashSet<String>>) -> Vec<String> {
    let seen = tools.map_or_else(
        || skills.iter().collect(),
        |tools| available_skills(skills, tools),
    );
    seen.into_iter()
        .filter(|s| s.activation == Activation::Auto)
        .map(|s| s.name.clone())
        .collect()
}

#[async_trait]
impl Tool for LoadSkill {
    fn summarize(&self, input: &Value) -> Option<String> {
        let file = input["file"]
            .as_str()
            .filter(|f| !f.is_empty())
            .map(|f| format!(" · {f}"))
            .unwrap_or_default();
        Some(format!("load_skill {}{file}", input["name"].as_str()?))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let skills = self
            .skills
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let defs = self.registry.upgrade().map(|r| r.list()).unwrap_or_default();
        let tools: Vec<&str> = defs.iter().map(|d| d.name.as_str()).collect();
        let deferrable: Vec<&str> = defs
            .iter()
            .filter(|d| d.deferrable)
            .map(|d| d.name.as_str())
            .collect();
        open(
            &skills,
            &tools,
            &deferrable,
            input["name"].as_str().unwrap_or_default(),
            input["file"].as_str(),
        )
        .map(Reply::from)
    }
}

fn open(
    skills: &[Skill],
    tools: &[&str],
    deferrable: &[&str],
    name: &str,
    file: Option<&str>,
) -> Result<String, String> {
    let Some(skill) = skills.iter().find(|s| s.name == name) else {
        let names = loadable_names(skills, None).join(", ");
        let names = if names.is_empty() { "none" } else { &names };
        return Err(format!("No skill \"{name}\". Available skills: {names}."));
    };
    if skill.activation == Activation::Manual {
        return Err(format!(
            "Skill \"{name}\" can only be switched on by the user (/skill {name})."
        ));
    }
    // The catalog hides such a skill; naming it anyway must not load instructions whose tools are not there.
    let matching = |pattern: &String, names: &[&str]| -> Vec<String> {
        match_tool_pattern(pattern, names.iter().copied())
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    let missing: Vec<&str> = skill
        .requires_tools
        .iter()
        .filter(|t| !tools.contains(&t.as_str()) && matching(t, tools).is_empty())
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "Skill \"{name}\" is off because tools are missing: {} (the MCP server is not connected or lacks the tool; see /mcp).",
            missing.join(", ")
        ));
    }
    if let Some(file) = file.filter(|f| !f.is_empty()) {
        return read_skill_file(skill, file);
    }
    // A skill is instructions plus the tools they use: load those too, so the model can follow it without a
    // tool_search first. On the first line, so the agent loop still sees it when a long body is cut.
    let wanted = skill.uses_tools.as_ref().unwrap_or(&skill.requires_tools);
    let preload: IndexSet<String> = wanted.iter().flat_map(|p| matching(p, deferrable)).collect();
    let loaded = if preload.is_empty() {
        String::new()
    } else {
        format!(
            "{LOADED_PREFIX}{}\n",
            preload.into_iter().collect::<Vec<_>>().join(", ")
        )
    };
    Ok(format!(
        "{loaded}Skill folder: {}\n\n{}",
        skill.dir.display(),
        skill.body
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_brings_its_tools() {
        let skill = |name: &str, activation, requires: &[&str]| Skill {
            name: name.into(),
            activation,
            requires_tools: requires.iter().map(|r| (*r).to_owned()).collect(),
            body: "Làm theo.".into(),
            dir: "/s".into(),
            ..Skill::default()
        };
        let skills = [
            skill("a", Activation::Auto, &["mcp__ot__*"]),
            skill("m", Activation::Manual, &[]),
            skill("gone", Activation::Auto, &["mcp__x__*"]),
        ];
        let tools = ["mcp__ot__quote", "current_time"];
        let load = |name: &str| open(&skills, &tools, &tools[..1], name, None).unwrap_or_else(|e| e);
        assert_eq!(
            load("a"),
            "Tools loaded: mcp__ot__quote\nSkill folder: /s\n\nLàm theo."
        );
        assert!(load("m").contains("only be switched on by the user"));
        assert!(load("gone").contains("tools are missing: mcp__x__*"));
        assert_eq!(load("b"), "No skill \"b\". Available skills: a, gone.");
    }
}
