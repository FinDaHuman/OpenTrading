//! `session_list` and `session_get`: this user's saved conversations. Kept from subagents.

use crate::agent::shape::visible_user_text;
use crate::memory::redaction::RedactionCheck;
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::session::{list_sessions, load_session};
use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use ot_base::paths::Home;
use ot_base::{js, re};
use ot_llm::{Message, Role};
use serde_json::Value;
use std::sync::Arc;

fn clip(text: &str, max: usize) -> String {
    let flat = re!(r"\s+").replace_all(text, " ").trim().to_owned();
    if js::len(&flat) > max {
        format!("{}…", js::head(&flat, max - 1))
    } else {
        flat
    }
}

/// Each question of the user with the last answer text before the next one: its conclusion.
fn turns_of(messages: &[Message]) -> Vec<(String, String)> {
    let mut turns: Vec<(String, String)> = Vec::new();
    for message in messages {
        match message.role {
            Role::User => {
                let question = visible_user_text(message);
                if !question.is_empty() {
                    turns.push((question, String::new()));
                }
            }
            Role::Assistant => {
                let text = message.text().trim().to_owned();
                if let Some(turn) = turns.last_mut().filter(|_| !text.is_empty()) {
                    turn.1 = text;
                }
            }
            _ => {}
        }
    }
    turns
}

struct SessionList(Home);
struct SessionGet(Home, Option<Arc<dyn RedactionCheck>>);

fn def(name: &str, about: &str, schema: Value, tool: impl Tool + 'static) -> ToolDef {
    ToolDef {
        deferrable: true,
        defer_by_default: true,
        main_agent_only: true,
        source: Some(LOCAL_SOURCE.into()),
        ..ToolDef::new(name, about, schema, tool)
    }
}

/// `redaction`: what the user deleted from memory.
pub fn session_tools(home: &Home, redaction: Option<Arc<dyn RedactionCheck>>) -> [ToolDef; 2] {
    [
        def(
            "session_list",
            "Lists the conversations saved on this machine (newest first). Use when the user asks about an earlier session. Not for market data (that is the MCP tools).",
            tool_schema!("session_list"),
            SessionList(home.clone()),
        ),
        def(
            "session_get",
            "Reads an earlier session by id: each user question and the conclusion given (shortened). Use when you need the context or conclusions of an earlier session.",
            tool_schema!("session_get"),
            SessionGet(home.clone(), redaction),
        ),
    ]
}

#[async_trait]
impl Tool for SessionList {
    fn summarize(&self, _: &Value) -> Option<String> {
        Some("session_list()".into())
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let limit = input["limit"].as_u64().unwrap_or(10) as usize;
        let line = |s: &crate::session::Summary| {
            format!("- {} · {} turns · {} ({})", s.id, s.turns, s.title, s.updated_at)
        };
        let lines: Vec<String> = list_sessions(&self.0, None)
            .iter()
            .take(limit)
            .map(line)
            .collect();
        Ok(if lines.is_empty() {
            "No saved sessions yet.".into()
        } else {
            lines.join("\n").into()
        })
    }
}

#[async_trait]
impl Tool for SessionGet {
    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!("session_get({})", input["id"].as_str()?))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let id = input["id"].as_str().unwrap_or_default();
        let matches: Vec<String> = list_sessions(&self.0, None)
            .into_iter()
            .map(|s| s.id)
            .filter(|known| known.starts_with(id))
            .collect();
        if matches.len() > 1 && !matches.iter().any(|known| known == id) {
            let some = matches[..matches.len().min(5)].join(", ");
            return Err(format!(
                "Prefix \"{id}\" matches {} sessions: {some}. Use a longer id.",
                matches.len()
            ));
        }
        // Read with the masks: what the user deleted does not come back through an old session.
        let loaded = load_session(&self.0, id, self.1.as_deref()).await?;
        // The whole conversation, not just what is left after the last compaction.
        let turns = turns_of(&loaded.display);
        let s = &loaded.summary;
        let mut lines = vec![format!(
            "Session {} · {} turns · {} ({})",
            s.id, s.turns, s.title, s.updated_at
        )];
        for (i, (question, answer)) in turns[turns.len().saturating_sub(12)..].iter().enumerate() {
            let answer = if answer.is_empty() {
                String::new()
            } else {
                format!("\n   A: {}", clip(answer, 400))
            };
            lines.push(format!("{}. Q: {}{answer}", i + 1, clip(question, 200)));
        }
        Ok(lines.join("\n").into())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::registry::golden::check_defs;
    use serde_json::json;

    #[test]
    fn as_before() {
        check_defs(session_tools(&Home::new("x"), None).into());
        ot_golden::check_plain("core/tools/session/history", "turnsOf", |a| {
            let messages: Vec<Message> = serde_json::from_value(a[0].clone()).unwrap();
            turns_of(&messages)
                .into_iter()
                .map(|(q, a)| json!({ "question": q, "answer": a }))
                .collect()
        });
    }

    #[tokio::test]
    async fn an_old_session_by_its_prefix() {
        let old = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/home-0.7.0");
        let [list, get] = session_tools(&Home::new(&old), None);
        let run = async |def: &ToolDef, input: Value| {
            def.tool
                .execute(input, ToolContext::new("c"))
                .await
                .map(|r| r.output)
        };
        let all = run(&list, json!({ "limit": 1 })).await.unwrap();
        let id = all.trim_start_matches("- ").split(' ').next().unwrap().to_owned();
        let one = run(&get, json!({ "id": id })).await.unwrap();
        assert!(
            all.lines().count() == 1
                && one.starts_with(&format!("Session {id} · "))
                && one.contains("\n1. Q: "),
            "{one}"
        );
        assert!(run(&get, json!({ "id": "khong-co" })).await.is_err());
        let none = session_tools(&Home::new("/khong/co"), None);
        assert_eq!(run(&none[0], json!({})).await.unwrap(), "No saved sessions yet.");
    }
}
