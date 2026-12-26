//! Ultradesk: many research subagents on a fixed script. A playbook's code holds the loop, the branching and
//! the results in between; the main agent only gets the final one.

pub mod approval;
pub mod engine;
pub mod journal;
pub mod keyword;
pub mod notice;
pub mod playbooks;
pub mod sanitize;
pub mod settings;
pub mod tool;

pub use engine::{Call, Change, Desk, Engine, Start, Starter};
pub use playbooks::playbooks;

use crate::subagents::Tokens;
use async_trait::async_trait;
use ot_llm::effort::Effort;
use serde_json::Value;

/// How big a run may get.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Size {
    #[default]
    Small,
    Medium,
    Large,
    Unrestricted,
}

impl Size {
    pub const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::Unrestricted];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Unrestricted => "unrestricted",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == word)
    }
}

/// A rough cost before running: agents started, and model requests (the sum of their steps).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Estimate {
    pub agents: u32,
    pub requests: u32,
}

pub struct Meta {
    pub name: &'static str,
    /// Raised when prompts or the flow change: a resumed run never reuses answers across versions.
    pub version: &'static str,
    pub description: &'static str,
    /// When the main agent should pick it.
    pub when_to_use: &'static str,
    /// The types it may start; any other is refused.
    pub agent_types: &'static [&'static str],
    pub phases: &'static [&'static str],
}

impl Meta {
    /// Its key in desk_run's input.
    pub fn key(&self) -> String {
        self.name.replace('-', "_")
    }
}

#[async_trait]
pub trait Playbook: Send + Sync {
    fn meta(&self) -> &Meta;
    /// The arguments checked and made uniform. The error is what the model reads.
    fn parse(&self, args: &Value) -> Result<Value, String>;
    fn estimate(&self, args: &Value, size: Size) -> Estimate;
    /// One line about the arguments, for the approval card.
    fn summarize(&self, args: &Value) -> String;
    async fn run(&self, desk: Desk) -> Result<String, DeskError>;
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DeskError {
    /// The run ends early on purpose; what is left is skipped.
    #[error("{}", .0.text())]
    Cut(Cut),
    /// An agent failed: its row says so already.
    #[error("{0}")]
    Agent(String),
    /// Too little came back to give a result, or the playbook is wrong. The run ends as failed, to be resumed.
    #[error("{0}")]
    Failed(String),
}

/// Why a run ended early.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    Quota,
    /// Repeated 429s.
    Rate,
    Agents,
    Requests,
    Stop,
}

impl Cut {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quota => "quota",
            Self::Rate => "rate",
            Self::Agents => "agents",
            Self::Requests => "requests",
            Self::Stop => "stop",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::Quota => "The model's daily quota is exhausted: no new agents run.",
            Self::Agents => "The run hit its agent cap (desk.maxAgents).",
            Self::Requests => "The run hit its request cap (desk.maxRequests).",
            Self::Rate => {
                "The model kept reporting rate limits (429): the run stopped; continue later with /desk resume."
            }
            Self::Stop => "The run was stopped.",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunStatus {
    #[default]
    Running,
    /// Agents already running finish; no new one starts.
    Paused,
    Done,
    /// Cut short; can be resumed.
    Partial,
    Failed,
    Stopped,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Done => "done",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }

    pub fn is_live(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentStatus {
    #[default]
    Queued,
    Running,
    Done,
    /// Its answer came from the journal.
    Cached,
    Failed,
    /// The run was cut before it started.
    Skipped,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeskAgent {
    pub label: String,
    pub phase: String,
    pub kind: String,
    pub status: AgentStatus,
    /// The subagent, once started.
    pub agent_id: Option<String>,
    pub requests: u32,
    pub tokens: Tokens,
    pub error: Option<String>,
    pub data_gaps: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Phase {
    pub title: String,
    pub total: u32,
    pub done: u32,
    pub failed: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub agents: u32,
    pub cached: u32,
    pub requests: u32,
    pub tokens: Tokens,
}

/// What a UI sees of a run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunView {
    pub id: String,
    pub playbook: String,
    pub version: String,
    pub args: Value,
    pub size: Size,
    pub effort: Option<Effort>,
    pub status: RunStatus,
    pub cut: Option<Cut>,
    pub phases: Vec<Phase>,
    pub agents: Vec<DeskAgent>,
    pub logs: Vec<String>,
    pub created_at: i64,
    pub ended_at: Option<i64>,
    pub counters: Counters,
    pub result: Option<String>,
    pub error: Option<String>,
    pub session: Option<String>,
}
