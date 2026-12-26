//! What may run without asking, and what the model reads when a call does not.

pub mod auto;
pub mod denial;
pub mod gate;
pub mod mode;

pub use gate::{ApprovalRequest, Choice, PermissionGate};
