//! JSON files in the data folder: read, and changed under a lock without ever losing what was there.

use crate::js;
use crate::lock::{HeldLock, LockError, LockOptions};
use serde_json::{Map, Value};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;
use std::thread;
use std::time::Duration;

pub type Object = Map<String, Value>;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("Không đọc được {file} ({why}): chưa ghi để không mất dữ liệu cũ. Sửa hoặc xoá file này.")]
    Unreadable { file: String, why: String },
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Editors like Notepad and PowerShell 5 put a UTF-8 BOM first.
pub fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// The file's JSON, or `None` when it is missing, unreadable or broken. A byte that is not UTF-8 is replaced:
/// one bad letter must not make a whole settings file read as missing.
pub fn read_json(file: &Path) -> Option<Value> {
    js::parse(strip_bom(&String::from_utf8_lossy(&fs::read(file).ok()?))).ok()
}

/// A file another process has open for a moment on Windows (a reader, an antivirus scan).
fn busy(error: &io::Error) -> bool {
    error.kind() == ErrorKind::PermissionDenied
        || matches!(error.raw_os_error(), Some(32 | 33) if cfg!(windows))
}

/// Runs `step`, retrying briefly while the file is busy.
fn patiently<T>(mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for attempt in 1..10 {
        match step() {
            Err(error) if busy(&error) => thread::sleep(Duration::from_millis(20 * attempt)),
            done => return done,
        }
    }
    step()
}

/// Reads an object that is about to be changed and written back. Only a missing file counts as empty: one
/// that is locked, broken or not an object is an error, so a save never replaces what it could not read.
pub fn read_for_update(file: &Path) -> Result<Object, StoreError> {
    let unreadable = |why: String| StoreError::Unreadable {
        file: file.display().to_string(),
        why,
    };
    let text = match patiently(|| fs::read(file)) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Object::new()),
        Err(error) => return Err(unreadable(error.to_string())),
    };
    match js::parse(strip_bom(&text)) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err(unreadable("không phải object JSON".into())),
        Err(_) => Err(unreadable("JSON lỗi".into())),
    }
}

/// Whether a file holds keys: readable by its owner only, where the OS has such modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Privacy {
    Normal,
    Secret,
}

/// Writes through a temporary file and a rename, so a crash never leaves half a file. `before_commit` runs
/// before every rename attempt; when it fails, the file stays as it was.
pub fn write_json(
    file: &Path,
    value: &Value,
    privacy: Privacy,
    before_commit: impl Fn() -> Result<(), LockError>,
) -> Result<(), StoreError> {
    let text = js::stringify_pretty(value) + "\n";
    replace_file(file, text.as_bytes(), privacy, before_commit)
}

/// Writes a whole file at once: a reader sees the old one or the new one, never half of it.
pub fn write_file(file: &Path, bytes: &[u8], privacy: Privacy) -> Result<(), StoreError> {
    replace_file(file, bytes, privacy, || Ok(()))
}

fn replace_file(
    file: &Path,
    bytes: &[u8],
    privacy: Privacy,
    before_commit: impl Fn() -> Result<(), LockError>,
) -> Result<(), StoreError> {
    let dir = file.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut name = file.as_os_str().to_owned();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    let tmp = Path::new(&name);
    let result = write_private(tmp, bytes, privacy)
        .map_err(StoreError::from)
        .and_then(|()| {
            // The lock can be lost while waiting, hence the check inside every attempt.
            let mut lost = None;
            patiently(|| {
                if let Err(error) = before_commit() {
                    lost = Some(error);
                    return Ok(());
                }
                fs::rename(tmp, file)
            })?;
            lost.map_or(Ok(()), |error| Err(error.into()))
        });
    if result.is_err() {
        // Never leave the copy behind: for auth.json it holds the key.
        let _ = fs::remove_file(tmp);
    }
    result
}

fn write_private(file: &Path, bytes: &[u8], privacy: Privacy) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if privacy == Privacy::Secret { 0o600 } else { 0o644 });
    }
    #[cfg(not(unix))]
    let _ = privacy;
    io::Write::write_all(&mut options.open(file)?, bytes)
}

/// Read-modify-write of a JSON object under the file's lock, from what is on disk inside it. Returns what
/// was written.
pub fn update_json(
    file: &Path,
    privacy: Privacy,
    change: impl FnOnce(&mut Object),
) -> Result<Object, StoreError> {
    let lock = HeldLock::acquire(file, LockOptions::default())?;
    let mut object = read_for_update(file)?;
    change(&mut object);
    let value = Value::Object(object);
    write_json(file, &value, privacy, || lock.assert_held())?;
    match value {
        Value::Object(object) => Ok(object),
        _ => unreachable!("built as an object above"),
    }
}
