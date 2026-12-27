//! Errors of the memory store. A message may quote user text only after it passed the input checks, which
//! refuse secrets; anything unchecked is never quoted.

use crate::types::{ConstraintVersion, LessonVersion, ThesisVersion};
use rusqlite::ffi::ErrorCode;
use std::path::Path;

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

/// The record as it is now, on a conflict, so that a form can show what differs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Current {
    Constraint(ConstraintVersion),
    Thesis(ThesisVersion),
    Lesson(LessonVersion),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct StoreError {
    pub kind: ErrorKind,
    /// In Vietnamese, for the user.
    pub message: String,
    pub current: Option<Box<Current>>,
}

impl StoreError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            current: None,
        }
    }

    pub(crate) fn not_a_store(file: &Path, detail: &str) -> Self {
        let message = format!(
            "File {} không phải kho memory của OpenTrading{detail}. File được giữ nguyên.",
            file.display()
        );
        Self::new(ErrorKind::NotAStore, message)
    }

    /// Opening, checking or migrating the file failed.
    pub(crate) fn opening(error: &rusqlite::Error, file: &Path) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked | ErrorCode::DatabaseCorrupt) => {
                Self::from(error)
            }
            Some(ErrorCode::NotADatabase) => Self::not_a_store(file, &format!(" ({error})")),
            _ => Self::new(
                ErrorKind::OpenFailed,
                format!("Không mở được kho memory {}: {error}", file.display()),
            ),
        }
    }
}

/// An error inside a read or a write.
impl From<&rusqlite::Error> for StoreError {
    fn from(error: &rusqlite::Error) -> Self {
        use rusqlite::Error::{FromSqlConversionFailure, IntegralValueOutOfRange, InvalidColumnType};
        let damaged = || {
            Self::new(
                ErrorKind::Corrupt,
                format!("Dữ liệu trong kho memory bị hỏng: {error}"),
            )
        };
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::new(
                ErrorKind::Busy,
                "Kho memory đang bận (một cửa sổ OpenTrading khác đang ghi). Thử lại.",
            ),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => damaged(),
            // A value of the wrong kind was put there outside the store: said so, never read as empty.
            None if matches!(
                error,
                FromSqlConversionFailure(..) | InvalidColumnType(..) | IntegralValueOutOfRange(..)
            ) =>
            {
                damaged()
            }
            _ => Self::new(ErrorKind::WriteFailed, format!("Kho memory báo lỗi: {error}")),
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::from(&error)
    }
}
