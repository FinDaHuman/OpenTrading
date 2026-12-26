//! What the user told OpenTrading to remember: constraints, presentation style, theses, lessons and
//! decisions, in `~/.opentrading/memory.db`.

pub mod error;
pub mod limits;
pub mod secrets;
pub mod text;

pub use error::{ErrorKind, StoreError};
pub use limits::Limit;
