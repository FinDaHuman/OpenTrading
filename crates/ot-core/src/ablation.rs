//! Parts of the loop an eval can switch off one at a time, to see which ones earn their place. Only the
//! eval runner sets these, so a user's run has them all.

use std::collections::BTreeSet;

pub const ABLATIONS: [&str; 18] = [
    "gate-empty",
    "gate-fragment",
    "gate-length",
    "gate-malformed",
    "gate-text-call",
    "gate-promise",
    "gate-unfetched",
    "gate-draft",
    "gate-question-echo",
    "gate-nudge-echo",
    "strip-echoes",
    "strip-markup",
    "tool-nudge",
    "todo-nudge",
    "failure-nudge",
    "operand-note",
    "skill-hints",
    "citations-prompt",
];

/// What is switched off.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ablations(BTreeSet<&'static str>);

impl Ablations {
    /// None for a name that is not an ablation.
    pub fn parse<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        names
            .into_iter()
            .map(|n| ABLATIONS.into_iter().find(|a| *a == n))
            .collect::<Option<_>>()
            .map(Self)
    }

    pub fn has(&self, name: &str) -> bool {
        debug_assert!(ABLATIONS.contains(&name), "{name}");
        self.0.contains(name)
    }
}
