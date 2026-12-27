//! What the user told OpenTrading to remember: constraints, presentation style, theses, lessons and
//! decisions, in `~/.opentrading/memory.db`.
//!
//! - [`Store`]: the user's own handle, every read and write, many in one transaction;
//! - [`Gate`]: the only part model-facing code gets. What each purpose may read is its method's return type:
//!   the index names a thesis by its ticker, a thesis's detail comes only when asked for, and there is no way
//!   to a decision;
//! - [`ReadOnly`]: opened for one read, never creating, migrating or writing.

mod constraints;
mod decisions;
pub mod error;
mod gate;
mod lessons;
pub mod limits;
mod open;
mod presence;
mod read_only;
pub mod secrets;
mod subjects;
pub mod text;
mod theses;
pub mod types;

pub use error::{Current, ErrorKind, StoreError};
pub use gate::{BlockThesis, Gate, IndexThesis, MatchEntry, ReadLesson};
pub use limits::Limit;
pub use open::{Options, Reader, Store, Writer};
pub use presence::{PresenceRef, Present};
pub use read_only::{ReadOnly, is_lasting};
pub use subjects::alias_key;
pub use theses::check_date;
