//! A run on disk: `sessions/…/<session>/desk/<run>/journal.jsonl`, a line per agent that answered, and
//! `meta.json`, what resuming needs.
//!
//! Resuming takes answers from the journal by key: the call itself (version, prompt, identity) and how many the
//! same came before it, since the order agents start in depends on which finished first. A changed answer
//! upstream changes the prompts that quote it, so their keys change too.

use super::{Counters, RunStatus, RunView, Size};
use crate::subagents::Tokens;
use ot_base::js;
use ot_llm::effort::Effort;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub key: String,
    pub label: String,
    pub phase: String,
    /// The structured data, or the report's text.
    pub value: Value,
    pub requests: u32,
    pub tokens: Tokens,
    pub agent_id: Option<String>,
    pub data_gaps: Vec<String>,
}

/// A recorded run, as /desk lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Recorded {
    pub id: String,
    pub playbook: String,
    pub version: String,
    pub args: Value,
    pub size: Size,
    /// Chosen for this run; otherwise resuming follows `desk.effort` as it is then.
    pub effort: Option<Effort>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
    pub counters: Counters,
}

/// The hash of one call: the playbook's version, the prompt, and what changes the answer.
pub fn call_hash(version: &str, prompt: &str, identity: &Value) -> String {
    let text = js::stringify(&json!([version, prompt, identity]));
    format!("{:x}", Sha256::digest(text))[..16].to_owned()
}

pub struct Journal {
    dir: PathBuf,
    /// Whether the file's end was checked for a line a crash cut short.
    tail_checked: Mutex<bool>,
}

impl Journal {
    pub fn new(session_dir: &Path, run: &str) -> Self {
        Self {
            dir: session_dir.join("desk").join(run),
            tail_checked: Mutex::new(false),
        }
    }

    fn file(&self) -> PathBuf {
        self.dir.join("journal.jsonl")
    }

    /// Answers so far, by key. A line cut by a crash is skipped: that agent simply runs again.
    pub fn load(&self) -> HashMap<String, Entry> {
        let text = fs::read(self.file()).unwrap_or_default();
        let lines = String::from_utf8_lossy(&text).into_owned();
        let read = |line: &str| {
            let v: Value = ot_base::js::parse(line).ok()?;
            let text = |key: &str| v[key].as_str().map(str::to_owned);
            let count = |of: &Value| of.as_u64().unwrap_or(0);
            let key = text("key").filter(|_| v["type"] == "result")?;
            let gaps = v["dataGaps"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str);
            let entry = Entry {
                label: text("label").unwrap_or_default(),
                phase: text("phase").unwrap_or_default(),
                value: v["value"].clone(),
                requests: count(&v["requests"]) as u32,
                tokens: Tokens {
                    input: count(&v["tokens"]["input"]),
                    output: count(&v["tokens"]["output"]),
                },
                agent_id: text("agentId"),
                data_gaps: gaps.map(str::to_owned).collect(),
                key: key.clone(),
            };
            Some((key, entry))
        };
        lines.lines().filter_map(read).collect()
    }

    pub fn append(&self, entry: &Entry) -> io::Result<()> {
        let mut line = json!({
            "type": "result", "key": entry.key, "label": entry.label, "phase": entry.phase, "value": entry.value,
            "requests": entry.requests, "tokens": { "input": entry.tokens.input, "output": entry.tokens.output }, "agentId": entry.agent_id,
        });
        if !entry.data_gaps.is_empty() {
            line["dataGaps"] = json!(entry.data_gaps);
        }
        line["ts"] = jiff::Timestamp::now()
            .strftime("%Y-%m-%dT%H:%M:%S.%3fZ")
            .to_string()
            .into();
        let mut checked = self.tail_checked.lock().unwrap_or_else(PoisonError::into_inner);
        fs::create_dir_all(&self.dir)?;
        // After a line without its end, the next one would be glued to it and lost with it.
        let cut = !*checked && fs::read(self.file()).is_ok_and(|b| b.last().is_some_and(|b| *b != b'\n'));
        *checked = true;
        let lead = if cut { "\n" } else { "" };
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.file())?;
        file.write_all(format!("{lead}{}\n", js::stringify(&line)).as_bytes())
    }

    /// `effort_chosen`: for this run, rather than inherited from `desk.effort`.
    pub fn write_meta(&self, view: &RunView, effort_chosen: bool) -> io::Result<()> {
        let iso = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms)
                .unwrap_or_default()
                .strftime("%Y-%m-%dT%H:%M:%S.%3fZ")
                .to_string()
        };
        let c = view.counters;
        let mut meta = json!({
            "format": 1, "id": view.id, "playbook": view.playbook, "version": view.version, "args": view.args, "size": view.size.as_str(),
            "effort": view.effort.map(Effort::as_str), "effortOverride": effort_chosen.then_some(true), "status": view.status.as_str(),
            "cut": view.cut.map(super::Cut::as_str), "createdAt": iso(view.created_at), "updatedAt": iso(jiff::Timestamp::now().as_millisecond()),
            "counters": { "agents": c.agents, "cached": c.cached, "requests": c.requests, "input": c.tokens.input, "output": c.tokens.output },
            "sessionId": view.session,
        });
        if let Some(meta) = meta.as_object_mut() {
            meta.retain(|_, v| !v.is_null());
        }
        fs::create_dir_all(&self.dir)?;
        fs::write(
            self.dir.join("meta.json"),
            format!("{}\n", js::stringify_pretty(&meta)),
        )
    }

    /// None when it is missing, damaged, or not one that can be shown.
    pub fn read_meta(&self) -> Option<Recorded> {
        let meta: Map<String, Value> =
            ot_base::js::parse_bytes(&fs::read(self.dir.join("meta.json")).ok()?).ok()?;
        let text = |key: &str| {
            meta.get(key)?
                .as_str()
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let count = |key: &str| meta.get("counters")?.get(key)?.as_u64();
        let chosen = meta.get("effortOverride") == Some(&json!(true));
        Some(Recorded {
            id: text("id").filter(|_| meta.get("format") == Some(&json!(1)))?,
            playbook: text("playbook")?,
            version: text("version")?,
            args: meta.get("args").cloned().unwrap_or_default(),
            size: text("size").and_then(|s| Size::parse(&s)).unwrap_or_default(),
            effort: text("effort").filter(|_| chosen).and_then(|e| Effort::parse(&e)),
            status: text("status")?,
            created_at: text("createdAt")?,
            updated_at: meta.get("updatedAt")?.as_str()?.to_owned(),
            counters: Counters {
                agents: count("agents")? as u32,
                cached: count("cached")? as u32,
                requests: count("requests")? as u32,
                tokens: Tokens {
                    input: count("input")?,
                    output: count("output")?,
                },
            },
        })
    }
}

/// Runs recorded in a session's folder, newest first. One that cannot be read is skipped alone.
pub fn recorded_runs(session_dir: &Path) -> Vec<Recorded> {
    let ids = fs::read_dir(session_dir.join("desk"))
        .into_iter()
        .flatten()
        .flatten();
    let mut runs: Vec<Recorded> = ids
        .filter_map(|e| Journal::new(session_dir, e.file_name().to_str()?).read_meta())
        .collect();
    runs.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    runs
}

/// Whether a recorded run can go on.
pub fn is_unfinished(status: &str) -> bool {
    status != RunStatus::Done.as_str()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{check_plain, plain};

    fn entry(key: &str) -> Entry {
        Entry {
            key: key.into(),
            label: "a".into(),
            phase: "p".into(),
            value: json!({ "x": 1.0 }),
            requests: 2,
            tokens: Tokens { input: 3, output: 4 },
            agent_id: None,
            data_gaps: vec!["vn_news".into()],
        }
    }

    #[test]
    fn as_before() {
        check_plain("core/desk/journal", "callHash", |a| {
            call_hash(a[0].as_str().unwrap(), a[1].as_str().unwrap(), &plain(&a[2])).into()
        });
    }

    #[test]
    fn a_line_cut_by_a_crash_takes_nothing_else_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let journal = Journal::new(dir.path(), "dk-1");
        journal.append(&entry("a#0")).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .open(journal.file())
            .unwrap()
            .write_all("{\"type\":\"result\",\"key\":\"b#0\",\"lab".as_bytes())
            .unwrap();
        let again = Journal::new(dir.path(), "dk-1");
        again.append(&entry("c#0")).unwrap();
        again.append(&entry("d#0")).unwrap();
        let found = again.load();
        assert_eq!(
            (
                found.len(),
                found.contains_key("c#0"),
                found["a#0"].data_gaps.len()
            ),
            (3, true, 1)
        );
        assert!(again.read_meta().is_none() && recorded_runs(dir.path()).is_empty());
        again
            .write_meta(
                &RunView {
                    id: "dk-1".into(),
                    playbook: "nganh".into(),
                    version: "1".into(),
                    effort: Some(Effort::Low),
                    ..RunView::default()
                },
                false,
            )
            .unwrap();
        assert_eq!(
            (recorded_runs(dir.path()).len(), again.read_meta().unwrap().effort),
            (1, None)
        );
        fs::write(again.dir.join("meta.json"), "{ \"format\": 1, \"id\": \"x\" }").unwrap();
        assert!(recorded_runs(dir.path()).is_empty() && recorded_runs(Path::new("/khong/co")).is_empty());
    }
}
