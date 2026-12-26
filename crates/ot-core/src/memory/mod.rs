//! What memory brings to a turn: the constraints every turn is bound by, and the cards that suggest saving
//! something. Nothing is stored until the user confirms.

pub mod binding;
pub mod cards;
pub mod escape;
pub mod history;
pub mod notebook;
pub mod redaction;
pub mod render;
pub mod settings;
pub mod stored;

use crate::prompt::budget::Tier;
use async_trait::async_trait;
use cards::{CardKind, CardState};
use ot_llm::Message;

/// What the harness lets memory put into a request: the index, and the items recalled for a turn.
pub const MAX_CHARS: usize = 4_000;
pub const MAX_RECALLED: usize = 5;

/// Where a card stands, for the notebook's notes to the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardOutcome {
    pub id: String,
    pub kind: CardKind,
    pub state: CardState,
    /// What the user saved it as: the form may turn a constraint into a style.
    pub saved: Option<(CardKind, i64)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryItem {
    pub text: String,
    /// A few words naming the item in the user's notice.
    pub title: Option<String>,
}

pub struct MemoryContext<'a> {
    pub session_id: &'a str,
    /// The history this turn sends, before the user's message, with masks applied. A provider decides from it
    /// what the model already has in view.
    pub history: &'a [Message],
    pub tier: Tier,
    /// The suggestion cards of this session, so a pending one is not suggested again.
    pub cards: &'a [CardOutcome],
}

/// What memory puts into a turn. The harness decides where it goes in the prompt and caps its size; the
/// provider decides what. Only the user makes memory take effect: no tool writes it.
#[async_trait]
pub trait MemoryProvider: Send + Sync {
    /// Static system-prompt section: how the model should use memory.
    fn instructions(&self) -> Option<String>;
    /// Always-on summary for the context channel.
    async fn index(&self, ctx: &MemoryContext<'_>) -> Option<String>;
    /// Items relevant to this message, sent as a reminder.
    async fn recall(&self, query: &str, ctx: &MemoryContext<'_>) -> Vec<MemoryItem>;
}
