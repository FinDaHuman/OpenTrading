//! Copies of files before the write tools change them, so /undo can put them back: an investor's folder is
//! rarely under git. One folder per run, `<data>/file-history/<run>/`, with the copies and an `index.jsonl`;
//! old runs are deleted at startup. Only changes made by these tools are covered, not the shell's.

use super::paths::path_key;
use super::state::hash_bytes;
use crate::time::iso_now;
use ot_base::js;
use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

pub const KEEP_DAYS: u64 = 30;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    /// 1 = first change of this run.
    pub n: usize,
    pub path: PathBuf,
    pub tool: &'static str,
    pub at: String,
    /// The file did not exist: undo deletes it.
    pub created: bool,
    /// Copy of the file before the change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<PathBuf>,
    /// sha1 of what the tool wrote: undo asks before overwriting a file changed since.
    pub after: String,
    #[serde(skip)]
    pub undone: bool,
}

#[derive(Default)]
struct State {
    changes: Vec<Change>,
    /// Backups numbered so far, those of failed writes included.
    next: usize,
    /// Files this conversation created: auto mode treats them as the session's own.
    created: HashSet<String>,
}

pub struct FileHistory {
    dir: PathBuf,
    state: Mutex<State>,
}

impl FileHistory {
    pub fn new(root: &Path) -> Self {
        let run = format!(
            "{}-{}",
            js::head(&iso_now(), 19).replace(':', "-"),
            std::process::id()
        );
        Self {
            dir: root.join(run),
            state: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Copies the old bytes, then writes: a crash between the two still leaves the copy.
    pub fn change(
        &self,
        file: &Path,
        before: Option<&[u8]>,
        after: &[u8],
        tool: &'static str,
        write: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let mut state = self.state();
        state.next += 1;
        let n = state.next;
        fs::create_dir_all(&self.dir)?;
        let backup = before.map(|_| {
            let name = file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            self.dir.join(format!("{n:04}-{name}"))
        });
        if let (Some(bytes), Some(copy)) = (before, &backup) {
            fs::write(copy, bytes)?;
        }
        write()?;
        let created = before.is_none();
        let change = Change {
            n,
            path: file.into(),
            tool,
            at: iso_now(),
            created,
            backup,
            after: hash_bytes(after),
            undone: false,
        };
        let line = js::stringify(&serde_json::to_value(&change)?);
        state.changes.push(change);
        if created {
            state.created.insert(path_key(file));
        }
        let mut index = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.dir.join("index.jsonl"))?;
        writeln!(index, "{line}")
    }

    /// Newest first.
    pub fn list(&self) -> Vec<Change> {
        self.state().changes.iter().rev().cloned().collect()
    }

    /// Files an earlier conversation created are no longer "the session's own". /undo still has them.
    pub fn new_conversation(&self) {
        self.state().created.clear();
    }

    pub fn created_here(&self, file: &Path) -> bool {
        self.state().created.contains(&path_key(file))
    }

    /// Puts change `n` back. Refuses (unless `force`) when the file changed after the tool wrote it.
    pub fn undo(&self, n: usize, force: bool) -> Result<String, String> {
        let mut state = self.state();
        let change = state.changes.iter_mut().find(|c| c.n == n);
        let change = change.ok_or_else(|| format!("Không có thay đổi số {n}. Gõ /undo để xem danh sách."))?;
        if change.undone {
            return Err(format!("Thay đổi số {n} đã được hoàn tác."));
        }
        let file = change.path.display();
        let current = fs::read(&change.path).ok();
        if !force
            && current
                .as_ref()
                .is_some_and(|bytes| hash_bytes(bytes) != change.after)
        {
            return Err(format!(
                "{file} đã thay đổi sau lần {} này; hoàn tác sẽ mất các thay đổi đó. Gõ /undo {n} --force nếu vẫn muốn.",
                change.tool
            ));
        }
        let done = match &change.backup {
            None if current.is_some() => fs::remove_file(&change.path),
            None => Ok(()),
            Some(copy) => {
                let dir = change.path.parent().map_or(Ok(()), fs::create_dir_all);
                dir.and_then(|()| fs::write(&change.path, fs::read(copy)?))
            }
        };
        done.map_err(|e| format!("Không hoàn tác được {file}: {e}"))?;
        change.undone = true;
        Ok(if change.created {
            format!("Đã xoá {file} (file do {} tạo).", change.tool)
        } else {
            format!(
                "Đã khôi phục {file} về trước lần {} lúc {}.",
                change.tool,
                &change.at[11..19]
            )
        })
    }
}

/// Deletes entries (history folders, saved tool output) older than `days`; best effort, at startup.
pub fn prune(root: &Path, days: u64) {
    let limit = Duration::from_secs(days * 86_400);
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok();
        if old.is_some_and(|t| SystemTime::now().duration_since(t).is_ok_and(|age| age > limit)) {
            let _ = super::scratch::remove_tree(&entry.path());
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_change_can_be_undone_unless_the_file_moved_on() {
        let dir = tempfile::tempdir().unwrap();
        let history = FileHistory::new(&dir.path().join("h"));
        let file = dir.path().join("a.md");
        let write = |before: Option<&[u8]>, after: &str| {
            history
                .change(&file, before, after.as_bytes(), "write_file", || {
                    fs::write(&file, after)
                })
                .unwrap();
        };
        write(None, "một");
        write(Some("một".as_bytes()), "hai");
        assert!(history.created_here(&file) && history.list()[0].n == 2);
        assert!(
            history
                .undo(1, false)
                .unwrap_err()
                .contains("đã thay đổi sau lần")
        );
        assert!(history.undo(2, false).unwrap().starts_with("Đã khôi phục"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "một");
        assert!(history.undo(2, false).is_err());
        assert!(history.undo(1, false).unwrap().starts_with("Đã xoá"));
        assert!(!file.exists());
        history.new_conversation();
        assert!(!history.created_here(&file));
    }
}
