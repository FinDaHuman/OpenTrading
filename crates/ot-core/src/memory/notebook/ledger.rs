//! What the notebook keeps per session, in memory only: which subjects are in focus, and the index as this
//! session's requests carry it. What was sent, noted or pointed to is read from the history each turn, so a
//! restart, a resumed session or a dropped turn never makes it wrong.

use crate::mentions::MENTION_TAG;
use crate::prompt::budget::Tier;
use crate::reminder::REMINDER_TAG;
use ot_llm::message::{Content, Message, Part, Role};
use std::collections::HashSet;

/// Typed turns kept for focus: this one and the two before.
const WINDOW: usize = 3;

/// The index sits in front of the first user message, so any change to it sends the whole conversation again
/// uncached. It is written once and kept while its entries all exist; one added later is announced by a note.
/// Only a delete, a compaction or another tier writes it again.
pub struct PinnedIndex {
    pub tier: Tier,
    pub theses: HashSet<i64>,
    pub lessons: HashSet<i64>,
    pub text: Option<String>,
}

#[derive(Default)]
pub struct Ledger {
    pub pinned: Option<PinnedIndex>,
    /// The newest compaction the history held at the last turn.
    pub last_compact: Option<String>,
    window: Vec<Vec<i64>>,
    last: Option<(String, usize)>,
    /// This turn has no typed words: it picks no subject.
    notice_turn: bool,
    started: bool,
}

impl Ledger {
    /// Before the first turn the window is rebuilt from the earlier typed turns of the history, oldest first,
    /// so a follow-up question after a restart keeps its subjects.
    pub fn seed(&mut self, past: &[String], detect: impl Fn(&str) -> Vec<i64>) {
        if !self.started {
            let from = past.len().saturating_sub(WINDOW - 1);
            self.window = past[from..].iter().map(|t| detect(t)).collect();
            self.started = true;
        }
    }

    /// `typed`: none for a message of notifications only. The same words with no turn added to the history since
    /// are the previous turn sent again, not a new one.
    pub fn begin(&mut self, typed: Option<&str>, detected: Vec<i64>, history: usize) {
        self.started = true;
        self.notice_turn = typed.is_none();
        let Some(typed) = typed else { return };
        if self
            .last
            .as_ref()
            .is_some_and(|(text, len)| text == typed && history <= *len)
        {
            self.window.pop();
        }
        self.window.push(detected);
        if self.window.len() > WINDOW {
            self.window.remove(0);
        }
        self.last = Some((typed.to_owned(), history));
    }

    /// Subjects in focus, highest priority first: this turn's, then the previous one's, then the one before.
    pub fn focus(&self) -> Vec<i64> {
        let mut out = Vec::new();
        if !self.notice_turn {
            for id in self.window.iter().rev().flatten() {
                if !out.contains(id) {
                    out.push(*id);
                }
            }
        }
        out
    }
}

/// What the user typed in each message, oldest first: reminders and attached files left out, notifications
/// still in.
pub fn typed_turns(history: &[Message]) -> Vec<String> {
    let harness = [format!("<{REMINDER_TAG}>"), format!("<{MENTION_TAG} ")];
    let typed = |m: &Message| {
        let parts: Vec<&str> = match &m.content {
            Content::Text(text) => vec![text],
            Content::Parts(parts) => parts
                .iter()
                .filter_map(|p| {
                    if let Part::Text(t) = p {
                        Some(t.text.as_str())
                    } else {
                        None
                    }
                })
                .collect(),
        };
        let own = parts
            .into_iter()
            .filter(|t| !harness.iter().any(|h| t.starts_with(h)));
        own.collect::<Vec<_>>().join("\n").trim().to_owned()
    };
    history
        .iter()
        .filter(|m| m.role == Role::User)
        .map(typed)
        .filter(|t| !t.is_empty())
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn focus_lasts_this_turn_and_the_two_before() {
        ot_golden::check_plain("core/memory/notebook/session-ledger", "typedTurns", |a| {
            typed_turns(&serde_json::from_value::<Vec<Message>>(a[0].clone()).unwrap()).into()
        });
        let mut l = Ledger::default();
        l.begin(Some("a"), vec![7], 0);
        l.begin(Some("b"), vec![8, 7], 2);
        l.begin(Some("c"), vec![9], 4);
        assert_eq!(l.focus(), [9, 8, 7]);
        // Dropped, then sent again: replaces the turn.
        l.begin(Some("c"), vec![], 4);
        l.begin(None, vec![], 6);
        assert_eq!(l.focus(), Vec::<i64>::new());
        l.begin(Some("d"), vec![], 6);
        assert_eq!(l.focus(), [8, 7]);
        l.begin(Some("e"), vec![], 8);
        assert!(l.focus().is_empty());
        let mut restarted = Ledger::default();
        restarted.seed(&["1".into(), "2".into(), "3".into()], |t| {
            vec![t.parse().unwrap()]
        });
        restarted.begin(Some("x"), vec![], 6);
        assert_eq!(restarted.focus(), [3, 2]);
    }
}
