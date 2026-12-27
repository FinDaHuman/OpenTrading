//! A subagent's own transcript, next to its parent session:
//! `sessions/YYYY/MM/<session>/subagents/agent-<id>.jsonl` and `agent-<id>.meta.json`. The session file only
//! holds the spawn_subagent call and its result.

use super::result::AgentResult;
use super::{Status, Tokens, View};
use crate::tools::registry::strip_images;
use ot_llm::Message;
use serde_json::{Map, Value, json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct Sidechain {
    file: PathBuf,
    meta: PathBuf,
}

/// What a transcript says about its agent.
pub struct Saved {
    pub meta: Map<String, Value>,
    pub messages: Vec<Message>,
    pub tool_count: u32,
}

pub fn iso(millis: i64) -> String {
    jiff::Timestamp::from_millisecond(millis)
        .unwrap_or_default()
        .strftime("%Y-%m-%dT%H:%M:%S.%3fZ")
        .to_string()
}

fn now() -> String {
    iso(jiff::Timestamp::now().as_millisecond())
}

/// Drops the members that say nothing.
fn compact(value: Value) -> Value {
    let Value::Object(mut map) = value else {
        return value;
    };
    map.retain(|_, v| !v.is_null());
    Value::Object(map)
}

pub fn notice(text: &str) -> Value {
    json!({ "type": "notice", "ts": now(), "text": text })
}

pub fn messages(messages: &[Message]) -> Vec<Value> {
    strip_images(messages, true, true)
        .iter()
        .map(|m| json!({ "type": "message", "ts": now(), "message": m }))
        .collect()
}

fn usage(tokens: Tokens) -> Value {
    json!({ "input": tokens.input, "output": tokens.output })
}

pub fn head(view: &View, session: &str, provider: &str, model: &str) -> Value {
    compact(json!({
        "type": "agent_meta", "format": 1, "agentId": view.id, "agentType": view.kind, "description": view.description,
        "prompt": view.prompt, "parentSessionId": session, "parentCallId": view.parent_call, "deskRunId": view.desk_run,
        "background": view.background, "provider": provider, "model": model, "createdAt": iso(view.created_at),
    }))
}

pub fn end(result: &AgentResult) -> Value {
    let mut end = json!({
        "type": "agent_end", "ts": now(), "status": result.status.stored(), "text": result.text, "error": result.error,
        "failure": result.failure.map(|f| f.as_str()), "data": result.data, "toolCount": result.tool_count,
        "usage": usage(result.tokens), "requests": result.requests, "durationMs": result.millis,
    });
    if !result.data_gaps.is_empty() {
        end["dataGaps"] = json!(result.data_gaps);
    }
    compact(end)
}

impl Sidechain {
    pub fn new(session_dir: &Path, id: &str) -> Self {
        let dir = session_dir.join("subagents");
        Self {
            file: dir.join(format!("agent-{id}.jsonl")),
            meta: dir.join(format!("agent-{id}.meta.json")),
        }
    }

    pub fn write(&self, entries: &[Value], view: &View) -> std::io::Result<()> {
        fs::create_dir_all(self.file.parent().unwrap_or(Path::new(".")))?;
        let lines: String = entries.iter().map(|e| format!("{e}\n")).collect();
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)?
            .write_all(lines.as_bytes())?;
        let meta = compact(json!({
            "agentId": view.id, "agentType": view.kind, "description": view.description, "status": view.status.stored(),
            "createdAt": iso(view.created_at), "updatedAt": now(), "toolCount": view.tool_count,
            "usage": usage(view.tokens), "parentCallId": view.parent_call, "deskRunId": view.desk_run,
        }));
        fs::write(&self.meta, format!("{}\n", ot_base::js::stringify_pretty(&meta)))
    }

    pub fn read(&self) -> Option<Saved> {
        let text = fs::read_to_string(&self.file).ok()?;
        let entries: Vec<Value> = text.lines().filter_map(|l| ot_base::js::parse(l).ok()).collect();
        let of = |kind: &'static str| entries.iter().filter(move |e| e["type"] == kind);
        let messages = of("message").filter_map(|e| serde_json::from_value(e["message"].clone()).ok());
        Some(Saved {
            meta: of("agent_meta").next()?.as_object()?.clone(),
            messages: messages.collect(),
            tool_count: of("agent_end")
                .filter_map(|e| e["toolCount"].as_u64())
                .sum::<u64>() as u32,
        })
    }
}

/// The agents a session's folder holds, for a session opened again. Those of a desk run belong to their run.
pub fn stored_views(session_dir: &Path) -> Vec<View> {
    let at = |v: &Value| {
        v.as_str()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            .map_or(0, |t| t.as_millisecond())
    };
    let read = |file: PathBuf| {
        let meta: Value = ot_base::js::parse_bytes(&fs::read(&file).ok()?).ok()?;
        let id = meta["agentId"].as_str().filter(|_| meta["deskRunId"].is_null())?;
        let text =
            fs::read(session_dir.join("subagents").join(format!("agent-{id}.jsonl"))).unwrap_or_default();
        let entries: Vec<Value> = String::from_utf8_lossy(&text)
            .lines()
            .filter_map(|l| ot_base::js::parse(l).ok())
            .collect();
        let last = |kind: &str, field: &str| {
            let found = entries.iter().rev().find(|e| e["type"] == kind);
            found
                .and_then(|e| e[field].as_str())
                .unwrap_or_default()
                .to_owned()
        };
        Some(View {
            id: id.into(),
            kind: meta["agentType"].as_str().unwrap_or("subagent").into(),
            description: meta["description"].as_str().unwrap_or_default().into(),
            prompt: last("agent_meta", "prompt"),
            text: last("agent_end", "text"),
            // One cut off with the app is not running any more.
            status: meta["status"]
                .as_str()
                .and_then(Status::parse)
                .filter(|s| !s.is_active())
                .unwrap_or(Status::Stopped),
            created_at: at(&meta["createdAt"]),
            ended_at: Some(at(&meta["updatedAt"])),
            tool_count: meta["toolCount"].as_u64().unwrap_or(0) as u32,
            tokens: Tokens {
                input: meta["usage"]["input"].as_u64().unwrap_or(0),
                output: meta["usage"]["output"].as_u64().unwrap_or(0),
            },
            ..View::default()
        })
    };
    let files = fs::read_dir(session_dir.join("subagents"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path());
    files
        .filter(|p| p.to_string_lossy().ends_with(".meta.json"))
        .filter_map(read)
        .collect()
}

impl Status {
    /// The word in the files.
    pub fn stored(self) -> &'static str {
        if self == Self::Completed {
            "completed"
        } else {
            self.as_str()
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        [
            Self::Queued,
            Self::Running,
            Self::Completed,
            Self::Failed,
            Self::Stopped,
        ]
        .into_iter()
        .find(|s| s.stored() == word)
    }
}
