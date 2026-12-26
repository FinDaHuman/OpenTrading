//! What was asked before, for ↑ and Ctrl+R: one file for every folder, the newest last.

use ot_base::js;
use ot_base::store::{Privacy, write_file};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

/// How far back ↑ reaches.
const MAX_RECALL: usize = 100;
/// The file is cut back to that once it has more lines than this.
const MAX_LINES: usize = 500;
/// Longer pastes are not written; their labels stay as text.
const MAX_PASTES: usize = 1_000_000;

pub type Pastes = BTreeMap<String, String>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Entry {
    text: String,
    #[serde(default)]
    ts: f64,
    /// What "[Pasted text #1]" stands for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pastes: Option<Pastes>,
}

#[derive(Debug, Default)]
pub struct History {
    file: PathBuf,
    entries: Vec<Entry>,
    /// How far back ↑ stands, from 1; 0 is the draft.
    at: usize,
    draft: String,
}

impl History {
    pub fn open(file: PathBuf) -> Self {
        let text = fs::read(&file).unwrap_or_default();
        let read = |line: &str| {
            js::parse::<Entry>(line)
                .ok()
                .filter(|e| !e.text.trim().is_empty())
        };
        let mut entries: Vec<Entry> = String::from_utf8_lossy(&text).lines().filter_map(read).collect();
        let long = entries.len() > MAX_LINES;
        entries.drain(..entries.len().saturating_sub(MAX_RECALL));
        let history = Self {
            file,
            entries,
            ..Self::default()
        };
        if long {
            let lines: String = history.entries.iter().filter_map(line).collect();
            let _ = write_file(&history.file, lines.as_bytes(), Privacy::Secret);
        }
        history
    }

    /// Remembers what was sent or cleared, also a command with a typing error, to correct it.
    pub fn add(&mut self, text: &str, pastes: Pastes, now: i64) {
        self.reset();
        if text.trim().is_empty() {
            return;
        }
        let size: usize = pastes.values().map(|p| js::len(p)).sum();
        let entry = Entry {
            text: text.to_owned(),
            ts: now as f64,
            pastes: (size > 0 && size <= MAX_PASTES).then_some(pastes),
        };
        if self
            .entries
            .last()
            .is_some_and(|last| last.text == entry.text && last.pastes == entry.pastes)
        {
            return;
        }
        if let Some(line) = line(&entry) {
            let _ = self.append(&line);
        }
        self.entries.push(entry);
        if self.entries.len() > MAX_RECALL {
            self.entries.remove(0);
        }
    }

    /// Prompts can hold private notes: only the user reads the file.
    fn append(&self, line: &str) -> std::io::Result<()> {
        if !self.file.exists() {
            return write_file(&self.file, line.as_bytes(), Privacy::Secret).map_err(std::io::Error::other);
        }
        fs::OpenOptions::new()
            .append(true)
            .open(&self.file)?
            .write_all(line.as_bytes())
    }

    fn text(&self, back: usize) -> Option<&str> {
        let i = self.entries.len().checked_sub(back)?;
        self.entries.get(i).map(|e| e.text.as_str())
    }

    pub fn pastes(&self, text: &str) -> Pastes {
        let found = self.entries.iter().rev().find(|e| e.text == text);
        found.and_then(|e| e.pastes.clone()).unwrap_or_default()
    }

    pub fn reset(&mut self) {
        (self.at, self.draft) = Default::default();
    }

    /// Typing over a recalled entry makes it the new draft.
    fn check(&mut self, now: &str) {
        if self.at > 0 && self.text(self.at) != Some(now) {
            self.reset();
        }
    }

    pub fn older(&mut self, now: &str) -> Option<String> {
        self.check(now);
        let text = self.text(self.at + 1)?.to_owned();
        if self.at == 0 {
            self.draft = now.to_owned();
        }
        self.at += 1;
        Some(text)
    }

    /// The draft again after the newest entry.
    pub fn newer(&mut self, now: &str) -> Option<String> {
        self.check(now);
        self.at = self.at.checked_sub(1)?;
        if self.at == 0 {
            Some(std::mem::take(&mut self.draft))
        } else {
            self.text(self.at).map(str::to_owned)
        }
    }

    /// Newest first, each once.
    pub fn search(&self, query: &str) -> Vec<String> {
        let query = query.to_lowercase();
        let mut out: Vec<String> = Vec::new();
        for entry in self.entries.iter().rev() {
            if entry.text.to_lowercase().contains(&query) && !out.contains(&entry.text) {
                out.push(entry.text.clone());
            }
        }
        out
    }
}

fn line(entry: &Entry) -> Option<String> {
    serde_json::to_string(entry).ok().map(|l| l + "\n")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn older_and_newer() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("prompt-history.jsonl");
        // As 0.7.0 writes it, with a line cut off by a crash.
        fs::write(&file, "{\"text\":\"một\",\"ts\":1767000000000}\n{\"text\":\"hai\",\"ts\":1,\"pastes\":{\"1\":\"dán\"}}\n{\"te").unwrap();
        fs::write(&file, fs::read_to_string(&file).unwrap() + "\n").unwrap();
        let mut h = History::open(file.clone());
        h.add("ba", Pastes::new(), 3);
        h.add("ba", Pastes::new(), 4);
        assert_eq!(h.older("nháp").as_deref(), Some("ba"));
        assert_eq!(h.older("ba").as_deref(), Some("hai"));
        assert_eq!(h.pastes("hai")["1"], "dán");
        assert_eq!(h.newer("hai").as_deref(), Some("ba"));
        assert_eq!(h.newer("ba").as_deref(), Some("nháp"));
        assert_eq!(h.newer("nháp"), None);
        h.older("");
        assert_eq!(h.older("sửa").as_deref(), Some("ba"));
        assert_eq!(h.search("A"), ["ba", "hai"]);
        let again = History::open(file.clone());
        assert_eq!(
            again.entries.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(),
            ["một", "hai", "ba"]
        );
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&file).unwrap().permissions()) & 0o077,
            0o044
        );
    }

    #[test]
    fn a_long_file_is_cut_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("h.jsonl");
        fs::write(
            &file,
            (0..501)
                .map(|i| format!("{{\"text\":\"câu {i}\",\"ts\":1}}\n"))
                .collect::<String>(),
        )
        .unwrap();
        assert_eq!(History::open(file.clone()).text(1), Some("câu 500"));
        assert_eq!(fs::read_to_string(&file).unwrap().lines().count(), MAX_RECALL);
    }
}
