//! Everything the agent loop tells a UI while a turn runs. Tool events are correlated by `call_id`.

use crate::memory::cards::CardDraft;
use crate::memory::redaction::{Held, RedactItem};
use crate::prompt::clock::ClockSnapshot;
use crate::turn::stop_gate::RecoveryKind;
use ot_llm::Message;
use ot_llm::request::Usage;
use ot_llm::retry::{FailureKind, RetryNotice};
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Event {
    Text(String),
    ToolStart {
        call_id: String,
        name: String,
        label: String,
        input: Value,
        /// The model request (1, 2, …) that made the call; calls of one step run together.
        step: u32,
    },
    ToolEnd {
        call_id: String,
        ok: bool,
        output: String,
        chart: Option<Value>,
        millis: u64,
    },
    Notice(String),
    /// Text already shown leaves history: a UI takes it off the screen, so the user does not read two answers
    /// in a row. How many of the last model requests: 2 when the last one wrote nothing and the text dropped
    /// is the preamble beside the previous request's calls; 0 when the connection dropped mid-request and that
    /// request's text is written again.
    Retract(u8),
    /// A suggestion card the final answer ended with, checked.
    Card(CardDraft),
    /// At the start of a turn, memory blocks were masked. `kept` replaces the history (masks the store
    /// confirmed), `record` goes into one redact line, `held` says blocks were left out of what is sent only.
    MemoryRedaction {
        kept: Vec<Message>,
        record: Vec<RedactItem>,
        held: Option<Held>,
    },
    /// A model request failed and is sent again; any later event means the wait is over.
    Retry(RetryNotice),
    /// So many steps in a row returned only errors that the model was told, or lost its tools (`stopped`).
    FailurePolicy {
        stopped: bool,
        streak: u32,
        step: u32,
    },
    /// The turn failed; its [`Done`] still follows.
    Error {
        message: String,
        kind: ErrorKind,
    },
    /// One model request finished.
    Step {
        /// The provider a gateway routed to, when it says.
        served_by: Option<String>,
        usage: Usage,
        /// The tools the request declared, in the order sent: a change from the previous request is a full
        /// cache write.
        tools: Vec<String>,
    },
    ThoughtStart,
    Thought(String),
    ThoughtEnd,
    /// The model is at work on something not shown: a sign of life for the subagent watchdog.
    Progress,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    Model(FailureKind),
    Stall,
    /// The model ignored a required final tool: the caller decides.
    ToolChoice,
}

pub type Emit = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    Completed,
    Failed,
    Aborted,
}

/// How a turn ended.
#[derive(Clone, Debug, Default)]
pub struct Done {
    /// To append to history. Never holds a tool call without its result.
    pub messages: Vec<Message>,
    pub clock: Option<ClockSnapshot>,
    /// Context size after this turn.
    pub context_tokens: u64,
    /// The provider gave no count: chars/4.
    pub estimated: bool,
    /// Billed input and output tokens of every request in the turn, when reported.
    pub billed: Option<(u64, u64)>,
    pub outcome: Outcome,
    /// Why the stop gate sent the model back, each time.
    pub recoveries: Vec<RecoveryKind>,
    /// Completed without an answer: the stop gate gave up, and a notice says why.
    pub unanswered: bool,
    /// The answer was written by the harness: the data it lacked, no figure.
    pub fallback: bool,
    /// Items the model left open in this turn's todo list when it answered.
    pub retired_todos: usize,
    /// Tools whose data the turn did not get.
    pub data_gaps: Vec<String>,
    /// Figures of the answer that no tool result held. Measured only.
    pub ungrounded: Vec<String>,
    /// Harness markup taken out of the answer, by tag. Measured only.
    pub markup: Vec<String>,
}
