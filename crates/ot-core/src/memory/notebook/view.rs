//! What the model already has in view, read from the history this turn is sent with. Nothing of it is kept
//! between turns.

use crate::compact_marker::is_compact_marker;
use crate::memory::history::{HistoryBlock, HistoryLine, ItemRef, memory_lines};
use crate::memory::render::Note;
use indexmap::IndexMap;
use ot_llm::message::{Content, Message};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};

pub const STATE_LINE: &str = "Trạng thái: ";

/// A thesis as the history shows it sent, at its highest version.
pub struct Sent {
    pub version: i64,
    state: Option<String>,
}

#[derive(Default)]
pub struct HistoryView {
    /// By the name in the label.
    pub theses: IndexMap<String, Sent>,
    /// Lesson number and highest version shown.
    pub lessons: IndexMap<i64, i64>,
    /// Notes and pointers, by [`Note::key`].
    said: HashSet<String>,
    pub masked_theses: Vec<String>,
    pub masked_lessons: Vec<i64>,
    /// The reason in the last thing memory said, when that was a store error: anything said after it means the
    /// store was read again, so a later failure is told again.
    pub error_sent: Option<String>,
    /// The state last seen of a name's version: a block shows it, a later note changes it.
    states: HashMap<(String, i64), String>,
}

/// Blocks the model sees whole; one it may not have read in full never counts.
pub fn whole_blocks(messages: &[Message]) -> Vec<HistoryBlock> {
    memory_lines(messages)
        .0
        .into_iter()
        .filter(|b| b.complete && b.label_sure)
        .collect()
}

impl HistoryView {
    pub fn of(history: &[Message]) -> Self {
        let mut view = Self::default();
        // Message by message, so "later" means later in what the model read. In one reminder the notes come
        // before the blocks.
        for message in history {
            let (blocks, lines) = memory_lines(std::slice::from_ref(message));
            if !blocks.is_empty() || !lines.is_empty() {
                view.error_sent = match lines.last() {
                    Some(HistoryLine::Error(reason)) if blocks.is_empty() => Some(reason.clone()),
                    _ => None,
                };
            }
            for line in lines {
                match line {
                    HistoryLine::Note(key) | HistoryLine::Pointer(key) => {
                        if let Some(m) = ot_base::re!(r"^thesisState:(.+):([0-9]+):(.+)$").captures(&key)
                            && let Ok(version) = m[2].parse()
                        {
                            view.states.insert((m[1].to_owned(), version), m[3].to_owned());
                        }
                        view.said.insert(key);
                    }
                    HistoryLine::Masked(ItemRef::Lesson(id)) => view.masked_lessons.push(id),
                    HistoryLine::Masked(ItemRef::Thesis(name)) => view.masked_theses.push(name),
                    HistoryLine::Error(_) => {}
                }
            }
            for b in blocks.into_iter().filter(|b| b.complete && b.label_sure) {
                match b.item {
                    ItemRef::Lesson(id) => {
                        let shown = view.lessons.entry(id).or_insert(b.version);
                        *shown = b.version.max(*shown);
                    }
                    ItemRef::Thesis(name) => {
                        let state = b
                            .lines
                            .iter()
                            .find_map(|l| l.strip_prefix(STATE_LINE))
                            .map(str::to_owned);
                        if let Some(state) = &state {
                            view.states.insert((name.clone(), b.version), state.clone());
                        }
                        if view.theses.get(&name).is_none_or(|s| s.version <= b.version) {
                            view.theses.insert(
                                name,
                                Sent {
                                    version: b.version,
                                    state,
                                },
                            );
                        }
                    }
                }
            }
        }
        view
    }

    pub fn has_said(&self, note: &Note) -> bool {
        self.said.contains(&note.key())
    }

    /// Whether a new version of an item was noted, whatever version it was said to replace.
    pub fn new_version_noted(&self, note: &Note) -> bool {
        let key = note.key();
        let prefix = key.rfind(':').map_or(key.as_str(), |end| &key[..=end]);
        self.said.iter().any(|k| k.starts_with(prefix))
    }

    /// The state the model last saw of that version.
    pub fn state_of<'a>(&'a self, name: &str, sent: &'a Sent) -> Option<&'a str> {
        self.states
            .get(&(name.to_owned(), sent.version))
            .or(sent.state.as_ref())
            .map(String::as_str)
    }
}

/// A short code for the newest compaction: the start of its summary's SHA-1. The same after a restart, another
/// for each compaction, so the note about one never stands for the next.
pub fn compact_code(history: &[Message]) -> Option<String> {
    let at = history.iter().rposition(is_compact_marker)?;
    let text = match history.get(at + 1).map(|m| &m.content) {
        Some(Content::Text(text)) => text.clone(),
        Some(parts) => serde_json::to_string(parts).unwrap_or_default(),
        None => "\"\"".into(),
    };
    Some(format!("{:x}", Sha1::digest(text))[..6].to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/memory/notebook/provider", "compactCode", |a| {
            super::compact_code(&serde_json::from_value::<Vec<_>>(a[0].clone()).unwrap()).into()
        });
    }
}
