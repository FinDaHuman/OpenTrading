//! What the agent has read this session, per file: the edit tools require a full read before overwriting, and
//! refuse when the file changed since. In memory only: a resumed session reads again.

use super::paths::path_key;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// A page read: lines `first` to `last` of `lines`, every line shown whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadRange {
    pub first: usize,
    pub last: usize,
    pub lines: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observation {
    /// sha1 of the bytes as read.
    pub hash: String,
    /// The whole file was shown: in one read, or in pages that together cover it.
    pub full: bool,
    /// Line ranges shown so far for these bytes, merged.
    ranges: Vec<(usize, usize)>,
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha1::digest(bytes))
}

#[derive(Default)]
pub struct FileState(Mutex<HashMap<String, Observation>>);

impl FileState {
    fn seen(&self) -> MutexGuard<'_, HashMap<String, Observation>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Pages of the same bytes add up. A page with a cut line passes no range, so it never counts.
    pub fn record(&self, file: &Path, hash: String, full: bool, range: Option<ReadRange>) {
        let mut seen = self.seen();
        let entry = seen.entry(path_key(file)).or_default();
        if entry.hash != hash {
            *entry = Observation {
                hash,
                ..Observation::default()
            };
        }
        entry.full |= full;
        let Some(range) = range else { return };
        entry.ranges.push((range.first, range.last));
        entry.ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (from, to) in entry.ranges.drain(..) {
            match merged.last_mut().filter(|last| from <= last.1 + 1) {
                Some(last) => last.1 = last.1.max(to),
                None => merged.push((from, to)),
            }
        }
        entry.full |= matches!(merged[..], [(first, last)] if first <= 1 && last >= range.lines);
        entry.ranges = merged;
    }

    pub fn get(&self, file: &Path) -> Option<Observation> {
        self.seen().get(&path_key(file)).cloned()
    }

    /// It changed behind the model's back: to be read again first.
    pub fn forget(&self, file: &Path) {
        self.seen().remove(&path_key(file));
    }

    pub fn clear(&self) {
        self.seen().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_add_up_for_the_same_bytes() {
        let state = FileState::default();
        let file = Path::new("/a");
        let page = |hash: &str, first, last| {
            state.record(
                file,
                hash.into(),
                false,
                Some(ReadRange {
                    first,
                    last,
                    lines: 10,
                }),
            );
            state.get(file).is_some_and(|o| o.full)
        };
        assert!(!page("h", 1, 4) && !page("h", 7, 10) && page("h", 5, 6));
        // A partial read after a full one keeps it; other bytes start over.
        assert!(page("h", 2, 2) && !page("i", 2, 10) && page("i", 1, 1));
    }
}
