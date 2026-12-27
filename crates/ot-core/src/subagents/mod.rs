//! Subagents: separate agents with an empty context that do a task over several steps and hand back a report.

mod brief;
mod limiter;
pub(crate) mod manager;
pub mod pick;
pub mod result;
mod sidechain;
pub mod tools;
pub mod types;

pub use limiter::{Limiter, Slot};
pub use manager::{Change, Handle, Manager, SessionRef, Setup, StartSpec, child_tools};
pub use result::{AgentResult, Failure};
pub use sidechain::stored_views;
pub use types::{AgentSource, AgentType};

use indexmap::IndexMap;
use ot_llm::retry::RetryNotice;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    /// Waiting for a slot.
    #[default]
    Queued,
    Running,
    Completed,
    /// The model or a setup step failed.
    Failed,
    /// Esc, stop_agent, exit.
    Stopped,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "done",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
}

impl Tokens {
    pub fn total(self) -> u64 {
        self.input + self.output
    }
}

/// One tool call of a subagent, as its row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolView {
    pub call_id: String,
    pub name: String,
    pub label: String,
    /// None while it runs.
    pub ok: Option<bool>,
    pub millis: Option<u64>,
    /// The user's answer when the call needed approval.
    pub decision: Option<String>,
}

/// What a UI sees of a subagent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// `ag-` and six characters: how the model names it.
    pub id: String,
    /// Agent type.
    pub kind: String,
    pub description: String,
    pub prompt: String,
    /// The spawn_subagent call that started it.
    pub parent_call: Option<String>,
    pub background: bool,
    /// `Provider · model`.
    pub model: String,
    pub status: Status,
    /// Epoch milliseconds.
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub ended_at: Option<i64>,
    /// The latest calls; `tool_count` stays exact.
    pub tools: Vec<ToolView>,
    pub tool_count: u32,
    /// Billed over every request it made.
    pub tokens: Tokens,
    pub requests: u32,
    /// Requests per upstream provider, when a gateway says.
    pub served_by: IndexMap<String, u32>,
    /// The answer, or what was written before a failure or a stop.
    pub text: String,
    pub error: Option<String>,
    /// Something the user should know (its model fell back to the session's).
    pub notice: Option<String>,
    /// Waiting to send a failed request again.
    pub retry: Option<RetryNotice>,
    pub session: Option<String>,
    /// The ultradesk run it works for: shown as that run, not on its own.
    pub desk_run: Option<String>,
}
