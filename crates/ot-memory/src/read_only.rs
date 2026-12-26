//! memory.db opened only to read, for the constraints that apply whatever /config chose, and for checking a
//! session's memory blocks. It never creates the file or its folder, never migrates and never writes, so a
//! store of a newer build, a foreign file or a damaged one is left exactly as it is. No handle is kept: Windows
//! never sees the file held.
//!
//! A migration that changes the tables read here must update this: every version from 1 is accepted as it is.

use crate::error::{ErrorKind, StoreError};
use crate::gate::constraint_lines;
use crate::open::{APPLICATION_ID, SCHEMA_VERSION, is_empty, newer_schema, pragma, read};
use crate::presence::{self, PresenceRef, Present};
use crate::types::ConstraintVersion;
use rusqlite::{Connection, ErrorCode, OpenFlags};
use std::path::Path;
use std::time::Duration;

pub enum ReadOnly {
    Missing,
    /// A file with no tables yet: a first open that stopped before making them.
    Empty,
    Open(Reader),
}

pub struct Reader(Connection);

impl ReadOnly {
    pub fn open(file: &Path, busy_timeout: Duration) -> Result<Self, StoreError> {
        if !file.exists() {
            return Ok(Self::Missing);
        }
        let sql = |e: rusqlite::Error| StoreError::opening(&e, file);
        // Not SQLite's own read-only mode: a store with a write-ahead log then needs a side file that may not
        // be there. Nothing below writes, and query_only refuses it.
        let conn = match Connection::open_with_flags(
            file,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) {
            Ok(conn) => conn,
            // Moved away between the look and the open.
            Err(e) if e.sqlite_error_code() == Some(ErrorCode::CannotOpen) && !file.exists() => {
                return Ok(Self::Missing);
            }
            Err(e) => return Err(sql(e)),
        };
        conn.busy_timeout(busy_timeout).map_err(sql)?;
        conn.execute_batch("PRAGMA query_only = ON").map_err(sql)?;
        if is_empty(&conn).map_err(sql)? {
            return Ok(Self::Empty);
        }
        if pragma(&conn, "application_id").map_err(sql)? != APPLICATION_ID {
            return Err(StoreError::not_a_store(file, ""));
        }
        match pragma(&conn, "user_version").map_err(sql)? {
            0 => Ok(Self::Empty),
            version if version > SCHEMA_VERSION => Err(newer_schema(file, version)),
            _ => Ok(Self::Open(Reader(conn))),
        }
    }
}

impl Reader {
    pub fn constraints(&mut self) -> Result<Vec<ConstraintVersion>, StoreError> {
        read(&mut self.0, constraint_lines)
    }

    pub fn presence(
        &mut self,
        refs: &[PresenceRef],
        printed: impl Fn(&str) -> String,
    ) -> Result<Vec<Vec<Present>>, StoreError> {
        read(&mut self.0, |db| presence::read(db, refs, printed))
    }
}

/// Will not pass on its own: the user has to act.
pub fn is_lasting(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::NewerSchema | ErrorKind::NotAStore | ErrorKind::Corrupt
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::open::{Options, Store};
    use crate::types::*;
    use std::fs;

    fn open(file: &Path) -> Result<ReadOnly, StoreError> {
        ReadOnly::open(file, Duration::from_millis(50))
    }

    #[test]
    fn reads_and_leaves_everything_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("memory.db");
        assert!(matches!(open(&file), Ok(ReadOnly::Missing)) && !file.exists());
        fs::write(&file, "").unwrap();
        assert!(matches!(open(&file), Ok(ReadOnly::Empty)));
        fs::remove_file(&file).unwrap();
        let store = Store::open(&file, Options::default()).unwrap();
        store
            .write(|w| w.add_constraint(ConstraintKind::Constraint, "Không margin", Source::Manual))
            .unwrap();
        store
            .write(|w| w.add_constraint(ConstraintKind::Style, "Ngắn", Source::Manual))
            .unwrap();
        let Ok(ReadOnly::Open(mut reader)) = open(&file) else {
            panic!()
        };
        assert_eq!(reader.constraints().unwrap().len(), 1);
        assert!(reader.0.execute("DELETE FROM constraints", []).is_err());
        // Closed first, or the write-ahead log still answers for the file.
        drop((reader, store));
        fs::write(&file, "hỏng ".repeat(500)).unwrap();
        assert!(open(&file).err().is_some_and(|e| is_lasting(e.kind)));
    }

    /// The store 0.7.0 wrote.
    #[test]
    fn a_store_of_0_7_0_reads_the_same() {
        let old = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden/home-0.7.0/memory.db");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("memory.db");
        fs::copy(&old, &file).unwrap();
        let store = Store::open(&file, Options::default()).unwrap();
        assert!(!store.changed().unwrap());
        let rules = store.read(|r| r.constraints(ConstraintKind::Constraint)).unwrap();
        assert_eq!(
            (rules[0].version, rules[0].text.as_str()),
            (2, "Không mua mã có nợ/vốn trên 1,5")
        );
        assert_eq!(store.read(|r| r.constraint(3)).unwrap(), Some(Entry::Deleted));
        let fpt = store.read(|r| r.subject_by_alias("fpt")).unwrap().unwrap();
        let thesis = store.read(|r| r.thesis(fpt.id)).unwrap().unwrap();
        assert_eq!(
            (thesis.version, thesis.text.as_str(), thesis.detail.as_deref()),
            (2, "Tăng trưởng nhờ AI", Some("Chi tiết"))
        );
        let decision = &store.read(|r| r.decisions()).unwrap()[0];
        assert_eq!(
            (decision.basis, decision.constraint_set, decision.confidence),
            (
                Some(Basis {
                    version: 2,
                    deleted: false
                }),
                2,
                Some(Confidence::Medium)
            )
        );
        let gate = crate::Gate::new(std::sync::Arc::new(store));
        assert_eq!(
            (
                gate.index_theses().unwrap().len(),
                gate.index_lessons().unwrap().len()
            ),
            (1, 1)
        );
        assert_eq!(gate.blocks(&[fpt.id]).unwrap()[0].detail, None);
        let Ok(ReadOnly::Open(mut reader)) = open(&file) else {
            panic!()
        };
        let refs = [
            PresenceRef::Thesis {
                name: "FPT".into(),
                version: 1,
            },
            PresenceRef::Thesis {
                name: "FPT".into(),
                version: 9,
            },
        ];
        let found = reader.presence(&refs, str::to_owned).unwrap();
        assert!(matches!(&found[0][..], [Present::Thesis(t)] if t.version == 1) && found[1].is_empty());
    }
}
