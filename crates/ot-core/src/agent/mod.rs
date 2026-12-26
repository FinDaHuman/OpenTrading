//! The agent: one user turn, from the message to the answer.

mod budget;
mod call;
mod event;
mod offer;
mod prepare;
pub mod shape;
mod step;
mod turn;

pub use budget::{Budget, SUBAGENT_MIN_REQUESTS};
pub use event::{Done, Emit, ErrorKind, Event, Outcome};
pub use offer::{accepts_images, deferred_by_server};
pub use prepare::{FinalTool, Harness, Turn, TurnError, summarize};
pub use turn::run;
