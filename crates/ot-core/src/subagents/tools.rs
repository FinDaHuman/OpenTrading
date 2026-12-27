//! The main agent's three tools for subagents.

use super::brief::Brief;
use super::types::{AgentType, DEFAULT_TYPE};
use super::{Manager, StartSpec, Status};
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use ot_base::re;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

pub const SPAWN_SUBAGENT: &str = "spawn_subagent";

const ABOUT: &str = "Hands a task to a subagent: a separate agent with an empty context that calls tools over several steps and returns a report only you see (present it to the user, keeping sources and times; reconcile contradictions).
Use when: an independent task needs many tool calls and you only need the conclusion; several tasks in parallel (make every spawn_subagent call in the SAME round). Do not use when: the task needs only 1–2 tool calls, needs to ask the user, or you need each step's result.
The subagent cannot see the conversation: purpose and context must be enough for it to decide on its own; questions specific (\"NIM 3 quý gần nhất?\"), not vague (\"Phân tích VCB\"). The harness assembles the fields into a fixed brief.
A subagent cannot call other subagents or ask the user; its write tools ask the user to confirm; images in its tool results never reach the user.
run_in_background: returns the agent_id at once; the result arrives later in <thong_bao_subagent>; do not wait or duplicate its work. More work for an existing subagent: send_message. If a subagent reports quota exhausted (429), tell the user; do not start a new subagent.";

fn flat(text: &str) -> String {
    re!(r"\s+").replace_all(text, " ").trim().to_owned()
}

/// The description's first sentence without "Use to/for": the list goes out with every request that has this
/// tool. The whole one comes back when a call names no such type.
fn type_line(description: &str) -> String {
    let text = flat(description);
    let first = text.split_inclusive(". ").next().unwrap_or_default().trim();
    re!("^Use (?:to|for) ")
        .replace(first, "")
        .trim_end_matches('.')
        .to_owned()
}

fn describe(agents: &[AgentType]) -> String {
    if agents.is_empty() {
        return ABOUT.into();
    }
    let lines: Vec<String> = agents
        .iter()
        .filter(|a| a.listed)
        .map(|a| format!("- {}: {}", a.name, type_line(&a.description)))
        .collect();
    let others: Vec<&str> = agents
        .iter()
        .filter(|a| !a.listed)
        .map(|a| a.name.as_str())
        .collect();
    let more = if others.is_empty() {
        String::new()
    } else {
        format!(
            "\nOther types (call by name when a skill asks): {}.",
            others.join(", ")
        )
    };
    format!(
        "{ABOUT}\n\nSubagent types (subagent_type, default {DEFAULT_TYPE}):\n{}{more}",
        lines.join("\n")
    )
}

struct Spawn(Arc<Manager>);

fn kind_of(input: &Value) -> &str {
    input["subagent_type"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or(DEFAULT_TYPE)
}

#[async_trait]
impl Tool for Spawn {
    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!(
            "{}({})",
            kind_of(input),
            input["description"].as_str().unwrap_or_default()
        ))
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        let kind = kind_of(&input).to_owned();
        let agents = self.0.agents();
        let agent = self.0.agent_type(&kind);
        // Without definitions (a broken install) the default type still runs, with every tool.
        if agent.is_none() && !(agents.is_empty() && kind == DEFAULT_TYPE) {
            let detail = |a: &AgentType| {
                format!(
                    "- {}: {} (Tools: {})",
                    a.name,
                    flat(&a.description),
                    a.tool_summary(true)
                )
            };
            let listed: Vec<String> = agents.iter().filter(|a| a.listed).map(detail).collect();
            let others: Vec<&str> = agents
                .iter()
                .filter(|a| !a.listed)
                .map(|a| a.name.as_str())
                .collect();
            let listed = if listed.is_empty() {
                format!("- {DEFAULT_TYPE}")
            } else {
                listed.join("\n")
            };
            let others = if others.is_empty() {
                String::new()
            } else {
                format!("\nOther types: {}.", others.join(", "))
            };
            return Err(format!(
                "No subagent type \"{kind}\". Available types:\n{listed}{others}"
            ));
        }
        let brief: Brief = serde_json::from_value(input.clone()).map_err(|e| e.to_string())?;
        let description = input["description"].as_str().unwrap_or_default().to_owned();
        let background = input["run_in_background"] == true;
        let tools = agent
            .as_ref()
            .map(|a| format!(" · tools: {}", a.tool_summary(true)))
            .unwrap_or_default();
        let handle = self.0.start(StartSpec {
            kind: kind.clone(),
            agent,
            description: description.clone(),
            prompt: brief.render(),
            max_steps: input["maxSteps"].as_u64().map(|n| n as u32),
            parent_call: Some(ctx.call_id.clone()),
            // A background run outlives this turn: Esc on the main answer does not stop it.
            cancel: (!background).then(|| ctx.cancel.clone()),
            background,
            caller: ctx.caller.clone(),
            ..StartSpec::default()
        })?;
        let id = handle.id;
        if background {
            return Ok(format!(
                "Subagent {id} started in the background ({kind} · {description}{tools}).\nThe result will arrive by itself in a <thong_bao_subagent> message when done: do not wait, do not poll its status, do not duplicate its work.\nMore work: send_message with to=\"{id}\". Stop: stop_agent."
            )
            .into());
        }
        let result = handle
            .done
            .await
            .map_err(|_| "Subagent failed: it crashed".to_owned())?;
        match result.status {
            Status::Stopped if ctx.cancel.is_cancelled() => Err("Stopped.".into()),
            // Half a result is still worth returning; with nothing at all, the call fails.
            Status::Failed if result.text.is_empty() => Err(format!(
                "Subagent failed: {}",
                result.error.as_deref().unwrap_or("unknown cause")
            )),
            _ => Ok(result.format(&id, &kind).into()),
        }
    }
}

struct Send(Arc<Manager>);

#[async_trait]
impl Tool for Send {
    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!(
            "send_message({})",
            input["to"].as_str().unwrap_or_default()
        ))
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        let to = input["to"].as_str().unwrap_or_default().trim().to_owned();
        let message = input["message"].as_str().unwrap_or_default();
        Ok(if self.0.resume(&to, message, ctx.caller.clone()).await? {
            format!("Message queued for subagent {to}; it gets it after its current turn. The result comes with its completion notice.")
        } else {
            format!("Subagent {to} is continuing in the background with this message. The result will arrive in <thong_bao_subagent>.")
        }
        .into())
    }
}

struct Stop(Arc<Manager>);

#[async_trait]
impl Tool for Stop {
    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!(
            "stop_agent({})",
            input["id"].as_str().unwrap_or_default()
        ))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let id = input["id"].as_str().unwrap_or_default().trim();
        if self.0.stop(id) {
            return Ok(format!("Stopped subagent {id}.").into());
        }
        let view = self.0.get(id).ok_or_else(|| format!("No subagent \"{id}\"."))?;
        Ok(format!(
            "Subagent {id} is no longer running (status: {}).",
            view.status.stored()
        )
        .into())
    }
}

/// spawn_subagent holds no lock (a child's write would wait forever behind this call) and has no timeout: the
/// manager stops a child that stalls, and waiting for a slot or an approval is not running. Made again when the
/// agent types change: its description lists them.
pub fn spawn_subagent(manager: Arc<Manager>) -> ToolDef {
    ToolDef {
        unlocked: true,
        timeout: Duration::ZERO,
        ..ToolDef::new(
            SPAWN_SUBAGENT,
            describe(&manager.agents()),
            tool_schema!("spawn_subagent"),
            Spawn(manager),
        )
    }
}

/// Only useful once a subagent exists: spawn_subagent loads them.
pub fn message_tools(manager: Arc<Manager>) -> [ToolDef; 2] {
    let send = "Sends more work or information to an existing subagent, by agent_id (from <subagent_meta> or a background start). The subagent keeps its context. Running: it gets the message after its current turn. Finished: it continues in the background and the result arrives in <thong_bao_subagent>. Write the message as clearly as a new task.";
    let stop = "Stops a subagent that is running or waiting for a slot, by agent_id. Use when its work is no longer needed.";
    let local = |def: ToolDef| ToolDef {
        deferrable: true,
        defer_by_default: true,
        source: Some(LOCAL_SOURCE.into()),
        ..def
    };
    [
        local(ToolDef::new(
            "send_message",
            send,
            tool_schema!("send_message"),
            Send(manager.clone()),
        )),
        local(ToolDef::new(
            "stop_agent",
            stop,
            tool_schema!("stop_agent"),
            Stop(manager),
        )),
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/tools/subagent/spawn", "typeLine", |a| {
            super::type_line(a[0].as_str().unwrap()).into()
        });
    }
}
