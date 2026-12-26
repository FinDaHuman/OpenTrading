//! Conversations on disk: append-only JSONL, one file per session, crash-safe and readable by people.
//!
//! ```text
//! ~/.opentrading/sessions/2026/09/20260930-101500-a1b2.jsonl
//! ~/.opentrading/sessions/2026/09/20260930-101500-a1b2.images/<sha256>.png
//! ~/.opentrading/sessions/index.jsonl    one line per write; the last one per session wins
//! ```

mod entry;
pub mod export;
mod images;
mod load;
pub mod title;
pub mod transcript;
mod write;

pub use entry::{CompactTrigger, SessionInfo, Summary, TurnInfo};
pub use load::{Loaded, LoadedCard, LoadedGaps, Meta, list_sessions, load_session};
pub use write::{Receipt, Session};
