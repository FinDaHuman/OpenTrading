//! Raw results of recent data tool calls, by a short ref the model can name (`r3`).
//!
//! Provider call ids are not visible to every model, so the harness stamps `[ref rN]` at the head of each MCP
//! result that carries data and keeps the untruncated text here: a chart then reads the numbers itself, the
//! model never re-types them. Subagent results are reachable too. RAM holds the recent ones; the session's
//! evidence file answers for the rest, also after a restart.
//!
//! Each result belongs to the session that was open when it came in: another session's `r1` must not answer
//! for this one's.

use super::envelope::parse_result;
use jiff::Timestamp;
use ot_base::{js, re};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub const REF_PREFIX: &str = "[ref ";
const MAX_ENTRIES: usize = 40;
const MAX_BYTES: usize = 8 * 1024 * 1024;
/// A data result written as `<ref>.json` is at most this big; larger ones stay in RAM and evidence only.
const FILE_MAX_BYTES: usize = 5 * 1024 * 1024;
/// All result files of a session together.
const FILES_MAX_BYTES: usize = 50 * 1024 * 1024;
/// A session past this keeps working on what it has.
const EVIDENCE_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// One MCP result in full, as a line of `<session>/evidence/results.jsonl`: market data fetched again differs
/// from what an answer already cited, so the numbers an answer rests on have to stay readable.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Evidence {
    /// `rN` when the result got one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<String>,
    pub call_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_input: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible_sha256: Option<String>,
    pub tool: String,
    pub input: Value,
    pub text: String,
    /// When it was fetched. The envelope in `text` says how old the data is.
    pub at: String,
}

impl Evidence {
    fn bytes(&self) -> usize {
        self.text.len() + self.raw_text.as_ref().map_or(0, String::len)
    }
}

pub type ExportDir = Arc<dyn Fn() -> Option<PathBuf> + Send + Sync>;

#[derive(Default)]
struct State {
    /// Recent results with the session each came in, oldest first.
    recent: VecDeque<(String, Evidence)>,
    bytes: usize,
    counter: u64,
    session: String,
    file: Option<EvidenceFile>,
    export: Option<ExportDir>,
    exported: usize,
}

/// The results of this process. Clones share them.
#[derive(Clone, Default)]
pub struct Results(Arc<Mutex<State>>);

impl Results {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The session new results belong to and refs resolve in. `history`: the resumed conversation as text, so
    /// new refs never reuse a number it already names. `dir`: the session's folder.
    pub fn use_session(&self, id: &str, history: &str, dir: Option<&Path>) {
        let mut state = self.state();
        state.session = id.into();
        state.exported = 0;
        state.file = dir.map(|dir| EvidenceFile::new(dir.join("evidence").join("results.jsonl")));
        let named = re!(r"\[ref r([0-9]+)\]")
            .captures_iter(history)
            .filter_map(|m| m[1].parse().ok())
            .max();
        let saved = state.file.as_mut().map(EvidenceFile::read).unwrap_or_default();
        let saved = saved
            .iter()
            .filter_map(|e| e.r#ref.as_ref()?.get(1..)?.parse().ok())
            .max();
        state.counter = state.counter.max(named.unwrap_or(0)).max(saved.unwrap_or(0));
    }

    /// Forgets every result, and refs start at r1 again.
    pub fn clear(&self) {
        let mut state = self.state();
        (state.bytes, state.counter, state.exported) = (0, 0, 0);
        state.recent.clear();
    }

    /// Write data results as `<ref>.json` into this folder: a shell command cannot read the results the model
    /// sees, so without a file it re-types the numbers. A function, since the folder may move.
    pub fn export_to(&self, dir: Option<ExportDir>) {
        self.state().export = dir;
    }

    /// The folder data results are written to now, if any.
    pub fn export_dir(&self) -> Option<PathBuf> {
        let dir = self.state().export.clone();
        dir.and_then(|dir| dir())
    }

    /// Keeps a data result under a new ref.
    pub fn remember(&self, result: Evidence) -> String {
        let dir = self.export_dir();
        let mut state = self.state();
        state.counter += 1;
        let id = format!("r{}", state.counter);
        // The text the model read (dates already ISO, not yet capped), not the raw reply: a script must see
        // the same dates as the model.
        if let Some(dir) = dir {
            state.write_file(&dir, &id, &result.text);
        }
        let result = Evidence {
            r#ref: Some(id.clone()),
            at: Timestamp::now().to_string(),
            ..result
        };
        state.bytes += result.bytes();
        let session = state.session.clone();
        state.recent.push_back((session, result));
        while state.recent.len() > MAX_ENTRIES || state.bytes > MAX_BYTES {
            let Some((_, gone)) = state.recent.pop_front() else {
                break;
            };
            state.bytes -= gone.bytes();
        }
        id
    }

    /// Keeps a full result for the session, on disk.
    pub fn keep(&self, result: &Evidence) {
        let mut state = self.state();
        if let Some(file) = &mut state.file {
            file.append(&Evidence {
                at: Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string(),
                ..result.clone()
            });
        }
    }

    /// A ref of the current session, as the model writes it (`r3`, `[ref r3]`).
    pub fn recall(&self, name: &str) -> Option<Evidence> {
        let id = re!(r"(?i)^\[?ref\s+").replace(name.trim(), "");
        let id = id.strip_suffix(']').unwrap_or(&id);
        let mut state = self.state();
        let of = |e: &Evidence| e.r#ref.as_deref() == Some(id);
        let recent = state
            .recent
            .iter()
            .find(|(session, e)| *session == state.session && of(e));
        if let Some((_, found)) = recent {
            return Some(found.clone());
        }
        state.file.as_mut()?.read().iter().find(|e| of(e)).cloned()
    }

    /// A result of the open session by ref or call id.
    pub fn find(&self, id: &str) -> Option<Evidence> {
        let saved = self.state().file.as_mut().and_then(|file| {
            file.read()
                .iter()
                .find(|e| e.r#ref.as_deref() == Some(id) || e.call_id == id)
                .cloned()
        });
        saved.or_else(|| self.recall(id))
    }

    /// Refs of the current session still in RAM, oldest first.
    pub fn recent(&self) -> Vec<Evidence> {
        let state = self.state();
        state
            .recent
            .iter()
            .filter(|(session, _)| *session == state.session)
            .map(|(_, e)| e.clone())
            .collect()
    }
}

impl State {
    fn write_file(&mut self, dir: &Path, id: &str, text: &str) {
        let Some(body) = json_body(text) else { return };
        if body.len() > FILE_MAX_BYTES || self.exported + body.len() > FILES_MAX_BYTES {
            return;
        }
        // A full disk or a read-only folder only loses the copy; the result itself is unaffected.
        if fs::create_dir_all(dir)
            .and_then(|()| fs::write(dir.join(format!("{id}.json")), body))
            .is_ok()
        {
            self.exported += body.len();
        }
    }
}

/// The JSON a result carries (the text after any label line). A label may itself open with "[".
fn json_body(text: &str) -> Option<&str> {
    let head = js::head(text, 200).len();
    text.match_indices(['[', '{'])
        .take_while(|(at, _)| *at <= head)
        .map(|(at, _)| &text[at..])
        .find(|body| ot_base::js::parse::<serde::de::IgnoredAny>(body).is_ok())
}

/// Whether a result earns a ref: a series, or one row of figures (a quote, a one-period statement).
pub fn holds_data(text: &str) -> bool {
    fn number(v: &Value, depth: u32) -> bool {
        depth < 12
            && match v {
                Value::Number(_) => true,
                Value::Array(items) => items.iter().any(|v| number(v, depth + 1)),
                Value::Object(o) => o.values().any(|v| number(v, depth + 1)),
                _ => false,
            }
    }
    parse_result(text).is_some_and(|v| super::envelope::has_data_array(&v) || number(&v, 0))
}

/// The session's evidence, one JSON line per result, so a killed process keeps what it wrote. The file only
/// grows by appends, so a later read parses only the bytes after the last complete line.
struct EvidenceFile {
    path: PathBuf,
    /// The byte just past its last complete line.
    end: u64,
    records: Vec<Evidence>,
}

impl EvidenceFile {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            end: 0,
            records: Vec::new(),
        }
    }

    /// Losing a copy must not fail the tool call, so errors are dropped.
    fn append(&self, record: &Evidence) {
        let write = || -> std::io::Result<()> {
            if fs::metadata(&self.path).is_ok_and(|m| m.len() > EVIDENCE_MAX_BYTES) {
                return Ok(());
            }
            if let Some(dir) = self.path.parent() {
                fs::create_dir_all(dir)?;
            }
            let line = js::stringify(&serde_json::to_value(record)?);
            let mut file = fs::File::options().create(true).append(true).open(&self.path)?;
            file.write_all(format!("{line}\n").as_bytes())
        };
        let _ = write();
    }

    /// A line cut by a crash is skipped; the ones before it stay good.
    fn read(&mut self) -> &[Evidence] {
        let _ = self.catch_up();
        &self.records
    }

    fn catch_up(&mut self) -> std::io::Result<()> {
        let size = fs::metadata(&self.path)?.len();
        // Shorter than before (not an append): parse it from the start.
        if size < self.end {
            (self.end, self.records) = (0, Vec::new());
        }
        if size == self.end {
            return Ok(());
        }
        let mut file = fs::File::open(&self.path)?;
        file.seek(SeekFrom::Start(self.end))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let complete = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let lines = String::from_utf8_lossy(&bytes[..complete]);
        self.records
            .extend(lines.lines().filter_map(|line| ot_base::js::parse(line).ok()));
        self.end += complete as u64;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn result(call: &str, text: &str) -> Evidence {
        Evidence {
            call_id: call.into(),
            tool: "mcp__ot__quote".into(),
            text: text.into(),
            ..Evidence::default()
        }
    }

    #[test]
    fn refs_belong_to_their_session_and_outlive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let results = Results::default();
        results.use_session("a", "đã có [ref r4] và [ref r2]", Some(dir.path()));
        let id = results.remember(result("c1", "[1,2,3]"));
        results.keep(&Evidence {
            r#ref: Some(id.clone()),
            ..result("c1", "[1,2,3]")
        });
        results.keep(&result("c2", "không số"));
        assert_eq!(id, "r5");
        assert_eq!(results.recall("[ref r5]").unwrap().text, "[1,2,3]");
        assert_eq!(results.find("c2").unwrap().text, "không số");
        results.use_session("b", "", None);
        assert!(results.recall("r5").is_none() && results.recent().is_empty());

        // Another process: numbering goes on after what the evidence holds, a torn line is skipped.
        let file = dir.path().join("evidence/results.jsonl");
        let mut text = fs::read_to_string(&file).unwrap();
        text.push_str("{\"ref\":\"r9\"");
        fs::write(&file, text).unwrap();
        let next = Results::default();
        next.use_session("a", "", Some(dir.path()));
        assert_eq!(next.recall("r5").unwrap().call_id, "c1");
        assert_eq!(next.remember(result("c3", "[]")), "r6");
    }

    #[test]
    fn old_results_make_room() {
        let results = Results::default();
        for _ in 0..50 {
            results.remember(result("c", "[1]"));
        }
        assert_eq!(
            (
                results.recent().len(),
                results.recall("r10"),
                results.recall("r11").is_some()
            ),
            (40, None, true)
        );
        results.remember(result("c", &"x".repeat(MAX_BYTES)));
        assert_eq!(results.recent().len(), 1);
    }

    #[test]
    fn data_goes_to_a_file_a_script_can_read() {
        let dir = tempfile::tempdir().unwrap();
        let results = Results::default();
        let at = dir.path().join("kq");
        let folder = at.clone();
        results.export_to(Some(Arc::new(move || Some(folder.clone()))));
        results.remember(result("c", "[nguồn: x] {\"p\":[1,2]}"));
        results.remember(result("c", "chữ"));
        assert_eq!(fs::read_to_string(at.join("r1.json")).unwrap(), "{\"p\":[1,2]}");
        assert!(!at.join("r2.json").exists());
    }

    #[test]
    fn what_earns_a_ref() {
        for (text, yes) in [
            (json!({"data":{"pe":12.5}}).to_string(), true),
            ("kết quả: [1,2,3]".into(), true),
            (json!({"note":"không có"}).to_string(), false),
            ("văn bản".into(), false),
        ] {
            assert_eq!(holds_data(&text), yes, "{text}");
        }
    }
}
