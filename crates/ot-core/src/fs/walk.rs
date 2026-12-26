//! Walks a folder for the search tools. Folders nobody wants searched (version control, package caches,
//! virtualenvs) are pruned, secret folders and key files are skipped silently, and the walk stops after a
//! number of entries so a search rooted at a huge folder cannot hang the turn.

use super::safety::Places;
use ot_base::js::locale_compare;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use tokio_util::sync::CancellationToken;

const PRUNE: [&str; 15] = [
    ".git",
    ".hg",
    ".svn",
    ".jj",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".next",
    ".cache",
    ".Trash",
    "$RECYCLE.BIN",
    "System Volume Information",
];
pub const MAX_ENTRIES: usize = 50_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// Relative to the walk's root, with `/` separators.
    pub rel: String,
}

/// The files, and whether the entry limit stopped the walk early.
pub fn walk(
    root: &Path,
    places: &Places,
    cancel: &CancellationToken,
    accept: impl Fn(&str) -> bool,
) -> Result<(Vec<Entry>, bool), String> {
    let mut files = Vec::new();
    let mut queue = VecDeque::from([(root.to_owned(), String::new())]);
    let mut seen = 0;
    while let Some((dir, prefix)) = queue.pop_front() {
        if cancel.is_cancelled() {
            return Err("Cancelled.".into());
        }
        // An unreadable folder is skipped.
        let entries = fs::read_dir(&dir).into_iter().flatten().flatten();
        let mut entries: Vec<_> = entries
            .map(|e| {
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.path(),
                    e.file_type().ok(),
                )
            })
            .collect();
        entries.sort_by(|a, b| locale_compare(&a.0, &b.0));
        for (name, path, kind) in entries {
            seen += 1;
            if seen > MAX_ENTRIES {
                return Ok((files, true));
            }
            let Some(kind) = kind else { continue };
            let text = path.to_string_lossy();
            let rel = format!("{prefix}{name}");
            if kind.is_dir() {
                if !PRUNE.contains(&name.as_str()) && !places.is_secret_dir(&text) {
                    queue.push_back((path, rel + "/"));
                }
            } else if kind.is_file() && places.secret_reason(&text).is_none() && accept(&rel) {
                files.push(Entry { path, rel });
            }
        }
    }
    Ok((files, false))
}
