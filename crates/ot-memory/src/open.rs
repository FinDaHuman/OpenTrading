//! Opening memory.db from an explicit path, and the one way to read and to write it. Calls block; the one wait
//! they can do, for another process's write, is capped.

use crate::error::{ErrorKind, StoreError};
use jiff::Timestamp;
use rusqlite::{Connection, Row, TransactionBehavior};
use std::cell::Cell;
use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Marks the file as an OpenTrading memory store ("OTM1"), so another program's file is refused.
pub(crate) const APPLICATION_ID: i64 = 0x4f54_4d31;

/// Step `i` takes the store from version `i` to `i + 1`, in one transaction with the version. Append new steps;
/// never edit a released one.
const MIGRATIONS: [&str; 1] = [include_str!("v1.sql")];
pub(crate) const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

type Clock = Box<dyn Fn() -> Timestamp + Send + Sync>;

pub struct Options {
    pub now: Clock,
    /// How long a write waits for another window's before it fails as busy.
    pub busy_timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            now: Box::new(Timestamp::now),
            busy_timeout: Duration::from_secs(1),
        }
    }
}

/// Reads of one snapshot; the kinds' modules add theirs.
pub struct Reader<'a> {
    pub(crate) db: &'a Connection,
}

/// Writes of one transaction, which also reads.
pub struct Writer<'a> {
    reader: Reader<'a>,
    pub(crate) at: &'a str,
    /// Something was deleted.
    pub(crate) deleted: Cell<bool>,
}

impl<'a> Deref for Writer<'a> {
    type Target = Reader<'a>;

    fn deref(&self) -> &Reader<'a> {
        &self.reader
    }
}

struct Inner {
    conn: Connection,
    /// `data_version` at the last [`Store::changed`]: it moves for other connections' commits only.
    seen: i64,
    /// This connection has written since.
    wrote: bool,
}

/// The user's handle: every kind, decisions included.
pub struct Store {
    pub path: PathBuf,
    now: Clock,
    busy_timeout: Duration,
    inner: Mutex<Inner>,
}

pub(crate) fn pragma(conn: &Connection, name: &str) -> rusqlite::Result<i64> {
    conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0))
}

pub(crate) fn is_empty(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row("SELECT count(*) = 0 FROM sqlite_master", [], |r| r.get(0))
}

pub(crate) fn newer_schema(file: &Path, version: i64) -> StoreError {
    let message = format!(
        "Kho memory do phiên bản OpenTrading mới hơn tạo (lược đồ bản {version}, bản này hiểu tới bản {SCHEMA_VERSION}). Kho được giữ nguyên: {}",
        file.display()
    );
    StoreError::new(ErrorKind::NewerSchema, message)
}

/// Readable by the user only, where the system has such modes; SQLite gives its side files the same.
fn create_private(file: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)
        {
            // Another window may have made it first.
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
    }
    let _ = file;
    Ok(())
}

fn prepare(conn: &mut Connection, file: &Path) -> Result<(), StoreError> {
    let sql = |e: rusqlite::Error| StoreError::opening(&e, file);
    // Looked at before anything is written: a newer or foreign file is left exactly as it is.
    if !is_empty(conn).map_err(sql)? && pragma(conn, "application_id").map_err(sql)? != APPLICATION_ID {
        return Err(StoreError::not_a_store(file, ""));
    }
    let version = pragma(conn, "user_version").map_err(sql)?;
    if version > SCHEMA_VERSION {
        return Err(newer_schema(file, version));
    }
    // Deleting sets content to NULL; secure_delete also zeroes the old bytes in the file. That shrinks what is
    // left on disk; it is no promise: backups and what was sent to a provider are out of reach.
    conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;")
        .map_err(sql)?;
    // Up to date: opened without the write lock, so another window's long write cannot block it.
    if version == SCHEMA_VERSION {
        return Ok(());
    }
    // A file system without WAL keeps the old mode: still correct, only less concurrent.
    conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
        .map_err(sql)?;
    // The version is read again inside each step: another window may have migrated meanwhile.
    loop {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let at = pragma(&tx, "user_version").map_err(sql)?;
        if at > SCHEMA_VERSION {
            return Err(newer_schema(file, at));
        }
        let Some(step) = MIGRATIONS.get(at as usize) else {
            return Ok(());
        };
        tx.execute_batch(step).map_err(sql)?;
        tx.execute_batch(&format!(
            "PRAGMA user_version = {}; PRAGMA application_id = {APPLICATION_ID};",
            at + 1
        ))
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
    }
}

impl Store {
    /// Creates the file when it is missing. A failed open never deletes it, even one it just made: another
    /// window may have opened it meanwhile, and an empty file is built at the next open.
    pub fn open(file: &Path, options: Options) -> Result<Self, StoreError> {
        let disk = |e: std::io::Error| {
            StoreError::new(
                ErrorKind::OpenFailed,
                format!("Không mở được kho memory {}: {e}", file.display()),
            )
        };
        fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).map_err(disk)?;
        create_private(file).map_err(disk)?;
        let sql = |e: rusqlite::Error| StoreError::opening(&e, file);
        let mut conn = Connection::open(file).map_err(sql)?;
        conn.busy_timeout(options.busy_timeout).map_err(sql)?;
        prepare(&mut conn, file)?;
        let seen = pragma(&conn, "data_version").map_err(sql)?;
        Ok(Self {
            path: file.to_owned(),
            now: options.now,
            busy_timeout: options.busy_timeout,
            inner: Mutex::new(Inner {
                conn,
                seen,
                wrote: false,
            }),
        })
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One snapshot: a read of several entries never sees half of another window's delete.
    pub fn read<T>(&self, work: impl FnOnce(&Reader) -> Result<T, StoreError>) -> Result<T, StoreError> {
        read(&mut self.inner().conn, |db| work(&Reader { db }))
    }

    /// One transaction: all of it is stored, or nothing. The write lock is taken first, so a version check and
    /// its write cannot be split by another process.
    pub fn write<T>(&self, work: impl FnOnce(&Writer) -> Result<T, StoreError>) -> Result<T, StoreError> {
        let mut inner = self.inner();
        let changes =
            |conn: &Connection| conn.query_row("SELECT total_changes()", [], |r| r.get::<_, i64>(0));
        let before = changes(&inner.conn)?;
        let tx = inner
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // One time per transaction, so a version's end equals the next one's start exactly.
        let at = (self.now)().strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string();
        let writer = Writer {
            reader: Reader { db: &tx },
            at: &at,
            deleted: Cell::new(false),
        };
        let result = work(&writer)?;
        let deleted = writer.deleted.get();
        tx.commit()?;
        // Setting a state it already has changes nothing.
        inner.wrote |= changes(&inner.conn)? != before;
        if deleted {
            // Moves the log into the file and empties it, so the deleted text does not linger there. Never waits
            // and never fails the delete, which is done; SQLite finishes a partial one later.
            let _ = inner.conn.busy_timeout(Duration::ZERO);
            let _ = inner
                .conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
            let _ = inner.conn.busy_timeout(self.busy_timeout);
        }
        Ok(result)
    }

    /// Whether the store changed, here or in another window, since the last time this was asked.
    pub fn changed(&self) -> Result<bool, StoreError> {
        let mut inner = self.inner();
        let now = pragma(&inner.conn, "data_version")?;
        let changed = std::mem::take(&mut inner.wrote) || now != inner.seen;
        inner.seen = now;
        Ok(changed)
    }
}

pub(crate) fn read<T>(
    conn: &mut Connection,
    work: impl FnOnce(&Connection) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let tx = conn.transaction()?;
    work(&tx)
}

/// Every row a query gives.
pub(crate) fn all<T>(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
    row: impl FnMut(&Row) -> rusqlite::Result<T>,
) -> Result<Vec<T>, StoreError> {
    let mut statement = conn.prepare_cached(sql)?;
    let rows = statement.query_map(params, row)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The first row, if there is one.
pub(crate) fn first<T>(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
    row: impl FnOnce(&Row) -> rusqlite::Result<T>,
) -> Result<Option<T>, StoreError> {
    use rusqlite::OptionalExtension;
    Ok(conn.prepare_cached(sql)?.query_row(params, row).optional()?)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::types::*;

    #[test]
    fn a_new_store_is_private_and_opens_twice() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a/memory.db");
        let one = Store::open(&file, Options::default()).unwrap();
        let two = Store::open(&file, Options::default()).unwrap();
        assert!(!one.changed().unwrap() && !two.changed().unwrap());
        one.write(|w| w.add_constraint(ConstraintKind::Constraint, "Không margin", Source::Manual))
            .unwrap();
        assert!(one.changed().unwrap() && two.changed().unwrap() && !two.changed().unwrap());
        assert_eq!(
            two.read(|r| r.constraints(ConstraintKind::Constraint)).unwrap()[0].text,
            "Không margin"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn foreign_and_newer_files_stay_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let open = |name: &str, sql: &str| {
            let file = dir.path().join(name);
            Connection::open(&file).unwrap().execute_batch(sql).unwrap();
            let before = fs::read(&file).unwrap();
            let kind = Store::open(&file, Options::default()).err().unwrap().kind;
            assert_eq!(fs::read(&file).unwrap(), before);
            kind
        };
        assert_eq!(open("khac.db", "CREATE TABLE a (b)"), ErrorKind::NotAStore);
        let newer =
            format!("CREATE TABLE a (b); PRAGMA application_id = {APPLICATION_ID}; PRAGMA user_version = 9;");
        assert_eq!(open("moi.db", &newer), ErrorKind::NewerSchema);
        let text = dir.path().join("chu.db");
        fs::write(&text, "không phải SQLite, dài hơn mười sáu byte").unwrap();
        assert_eq!(
            Store::open(&text, Options::default()).err().unwrap().kind,
            ErrorKind::NotAStore
        );
        assert_eq!(
            Store::open(dir.path(), Options::default()).err().unwrap().kind,
            ErrorKind::OpenFailed
        );
    }

    #[test]
    fn a_write_waits_for_another_window_then_says_busy() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("memory.db");
        let quick = || Options {
            busy_timeout: Duration::from_millis(50),
            ..Options::default()
        };
        let store = Store::open(&file, quick()).unwrap();
        let mut other = Connection::open(&file).unwrap();
        let held = other
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        let add = || store.write(|w| w.add_constraint(ConstraintKind::Style, "Ngắn", Source::Manual));
        assert_eq!(add().unwrap_err().kind, ErrorKind::Busy);
        // Reading and opening do not wait.
        assert!(
            store
                .read(|r| r.constraints(ConstraintKind::Style))
                .unwrap()
                .is_empty()
                && Store::open(&file, quick()).is_ok()
        );
        drop(held);
        add().unwrap();
    }

    #[test]
    fn deleted_text_leaves_the_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("memory.db");
        let store = Store::open(&file, Options::default()).unwrap();
        let mark = "DẤU-VẾT-RẤT-RIÊNG-7731";
        let id = store
            .write(|w| w.add_constraint(ConstraintKind::Constraint, mark, Source::Manual))
            .unwrap()
            .id;
        store.write(|w| w.delete_constraint(id, 1)).unwrap();
        for entry in fs::read_dir(dir.path()).unwrap() {
            let bytes = fs::read(entry.unwrap().path()).unwrap();
            assert!(!bytes.windows(mark.len()).any(|w| w == mark.as_bytes()));
        }
    }

    /// Two windows saving over the same version: one is stored, the other told.
    #[test]
    fn one_of_two_saves_wins() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("memory.db");
        let first = Store::open(&file, Options::default()).unwrap();
        first
            .write(|w| w.add_constraint(ConstraintKind::Constraint, "a", Source::Manual))
            .unwrap();
        let save = |text: &'static str| {
            let store = Store::open(&file, Options::default()).unwrap();
            std::thread::spawn(move || store.write(|w| w.revise_constraint(1, 1, text)))
        };
        let results = [save("b"), save("c")].map(|t| t.join().unwrap());
        let lost = results
            .iter()
            .filter_map(|r| r.as_ref().err())
            .map(|e| e.kind)
            .collect::<Vec<_>>();
        assert_eq!(lost, [ErrorKind::Conflict]);
        // A list damaged outside the app is an error, never "no conditions"; an unknown column is fine.
        let raw = Connection::open(&file).unwrap();
        raw.execute_batch("ALTER TABLE lessons ADD COLUMN moi TEXT")
            .unwrap();
        first
            .write(|w| {
                w.add_lesson(
                    &LessonInput {
                        title: "t".into(),
                        summary: "s".into(),
                        ..LessonInput::default()
                    },
                    Source::Manual,
                )
            })
            .unwrap();
        raw.execute_batch("UPDATE lesson_versions SET tags = '{'")
            .unwrap();
        assert_eq!(first.read(|r| r.lessons()).unwrap_err().kind, ErrorKind::Corrupt);
    }
}
