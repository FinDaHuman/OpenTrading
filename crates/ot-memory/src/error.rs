//! Errors of the memory store. A message may quote user text only after it passed the input checks, which
//! refuse secrets; anything unchecked is never quoted.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    NewerSchema,
    NotAStore,
    OpenFailed,
    Busy,
    WriteFailed,
    Corrupt,
    Conflict,
    Deleted,
    NotFound,
    Invalid,
    Limit,
    Secret,
    AliasTaken,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct StoreError {
    pub kind: ErrorKind,
    /// In Vietnamese, for the user.
    pub message: String,
}

impl StoreError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}
