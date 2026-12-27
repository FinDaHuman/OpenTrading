//! Answers of the data servers kept in a file, so that every run of a question set sees the same data and costs
//! no server quota. One line per answer, so a killed recording keeps what it wrote.
//!
//! `Record` reads through: a known request is answered from the file and only a new one goes to the server, so
//! the first answer stays. `Replay` never touches the network.

use ot_base::js;
use ot_core::tools::loop_guard::stable_json;
use ot_core::tools::outcome::{Availability, read_source_state};
use ot_mcp::{Error, Tape};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

/// Starts the answer of a request the file does not have.
pub const MISS: &str = "[replay] Không có trong bản ghi";

pub struct Cassette {
    file: PathBuf,
    replay: bool,
    known: Mutex<HashMap<String, Value>>,
    /// A run with any is not on fixed data.
    pub misses: AtomicU64,
}

/// A request's metadata (progress tokens) says nothing about its answer.
fn essence(method: &str, params: &Value) -> Value {
    if method == "initialize" {
        return Value::Null;
    }
    let mut params = params.clone();
    if let Some(params) = params.as_object_mut() {
        params.shift_remove("_meta");
    }
    params
}

fn key(server: &str, method: &str, params: &Value) -> String {
    let params = essence(method, params);
    let params = if params.is_null() {
        "undefined".into()
    } else {
        stable_json(&params)
    };
    format!("{server}\0{method}\0{params}")
}

/// An outage must not become the data of a benchmark.
fn is_worth_keeping(method: &str, result: &Value) -> bool {
    if method != "tools/call" {
        return true;
    }
    if result["isError"] == true {
        return false;
    }
    let texts: Vec<&str> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str())
        .collect();
    let state = read_source_state(&texts.join("\n\n"));
    !state.is_some_and(|s| s.availability == Availability::Unavailable && s.retryable != Some(false))
}

impl Cassette {
    pub fn open(file: &Path, replay: bool) -> Result<Self, String> {
        let text = match fs::read_to_string(file) {
            Err(e) if e.kind() == ErrorKind::NotFound && !replay => String::new(),
            other => other.map_err(|e| format!("{}: {e}", file.display()))?,
        };
        let mut known = HashMap::new();
        for line in text.lines().filter(|l| !l.is_empty()) {
            let tape: Value = js::parse(line).map_err(|e| format!("{}: {e}", file.display()))?;
            let of = |name: &str| tape[name].as_str().unwrap_or_default();
            known.insert(
                key(of("server"), of("method"), &tape["params"]),
                tape["result"].clone(),
            );
        }
        if let Some(dir) = file.parent().filter(|_| !replay) {
            fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        Ok(Self {
            file: file.to_owned(),
            replay,
            known: Mutex::new(known),
            misses: AtomicU64::new(0),
        })
    }
}

impl Cassette {
    /// How many requests it can answer.
    pub fn known(&self) -> usize {
        self.known.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

impl Tape for Cassette {
    fn answer(&self, server: &str, method: &str, params: &Value) -> Option<Result<Value, Error>> {
        let known = self
            .known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key(server, method, params))
            .cloned();
        if known.is_some() || !self.replay {
            return known.map(Ok);
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        // The error of a tool reaches the model and the trace; one of the protocol would look like a dead server.
        Some(if method == "tools/call" {
            let text = format!("{MISS}: {}", stable_json(&essence(method, params)));
            Ok(json!({ "isError": true, "content": [{ "type": "text", "text": text }] }))
        } else {
            Err(Error::Other(format!("{MISS}: {method}")))
        })
    }

    fn heard(&self, server: &str, method: &str, params: &Value, result: &Value) {
        let key = key(server, method, params);
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if !is_worth_keeping(method, result) || known.contains_key(&key) {
            return;
        }
        let mut line = json!({ "server": server, "method": method, "params": essence(method, params), "result": result, "at": jiff::Timestamp::now().to_string() });
        if let Some(line) = line.as_object_mut().filter(|l| l["params"].is_null()) {
            line.shift_remove("params");
        }
        let written = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
            .and_then(|mut f| writeln!(f, "{line}"));
        if let Err(error) = written {
            eprintln!("{}: {error}", self.file.display());
        }
        known.insert(key, result.clone());
    }

    fn is_all(&self) -> bool {
        self.replay
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_first_answer_stays_and_outages_are_not_data() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a/tape.jsonl");
        assert!(Cassette::open(&file, true).is_err());
        let tape = Cassette::open(&file, false).unwrap();
        let ask =
            json!({ "name": "price", "arguments": { "b": 1, "a": 2 }, "_meta": { "progressToken": 7 } });
        let same = json!({ "arguments": { "a": 2, "b": 1 }, "name": "price" });
        let says = |text: &str| json!({ "content": [{ "type": "text", "text": text }] });
        assert!(tape.answer("ot", "tools/call", &ask).is_none());
        tape.heard("ot", "tools/call", &ask, &says("120"));
        tape.heard("ot", "tools/call", &same, &says("999"));
        let down = json!({ "name": "down" });
        tape.heard(
            "ot",
            "tools/call",
            &down,
            &json!({ "isError": true, "content": [] }),
        );
        tape.heard(
            "ot",
            "tools/call",
            &down,
            &says("{\"data\":{},\"availability\":\"unavailable\",\"retryable\":true}"),
        );
        let settled = json!({ "name": "none" });
        tape.heard(
            "ot",
            "tools/call",
            &settled,
            &says("{\"data\":{},\"availability\":\"unavailable\",\"retryable\":false}"),
        );

        let tape = Cassette::open(&file, true).unwrap();
        assert_eq!(
            tape.answer("ot", "tools/call", &same).unwrap().unwrap(),
            says("120")
        );
        assert!(tape.answer("ot", "tools/call", &settled).unwrap().is_ok());
        assert_eq!(tape.misses.load(Ordering::Relaxed), 0);
        let missing = tape.answer("ot", "tools/call", &down).unwrap().unwrap();
        assert!(
            missing["isError"] == true && missing["content"][0]["text"].as_str().unwrap().starts_with(MISS)
        );
        assert!(tape.answer("other", "tools/list", &json!({})).unwrap().is_err());
        assert_eq!(tape.misses.load(Ordering::Relaxed), 2);
    }
}
