//! The files `@` offers in the prompt. In a git repository, `git ls-files` (tracked plus untracked, .gitignore
//! respected); elsewhere the walk the search tools use. Folders come from the file paths. Secret files and
//! folders are never listed.

use super::paths::Platform;
use super::safety::Places;
use super::walk::{MAX_ENTRIES, walk};
use crate::skills::catalog::fold;
use ot_base::js::{self, locale_compare};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::path::Path;
use std::process::{Command, Stdio};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedPath {
    /// Relative to the first root, or absolute for another one; `/` separated. Folders end with `/`.
    pub rel: String,
    /// What queries match against: lower case, accents removed.
    folded: String,
    base: String,
    /// How much of `folded` is another root's own path, which a query must not match: every file under
    /// C:/Users/… would.
    root_len: usize,
}

impl IndexedPath {
    fn new(root: &str, rel: &str) -> Self {
        let name = rel.strip_suffix('/').unwrap_or(rel);
        let prefix = fold(root);
        Self {
            rel: format!("{root}{rel}"),
            folded: prefix.clone() + &fold(rel),
            base: fold(name.rsplit('/').next().unwrap_or_default()),
            root_len: prefix.len(),
        }
    }

    pub fn is_dir(&self) -> bool {
        self.rel.ends_with('/')
    }

    fn depth(&self) -> usize {
        self.rel.trim_end_matches('/').matches('/').count()
    }
}

/// `-z`: names as they are. Without it git quotes every Vietnamese file name.
fn git_files(root: &Path) -> Option<Vec<String>> {
    let out = Command::new("git")
        .args(["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .current_dir(root)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    let text = String::from_utf8_lossy(&out.stdout);
    Some(
        text.split('\0')
            .filter(|f| !f.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// Every file under `root` and the folders above them, sorted. `first`: listed by relative path.
fn index_root(root: &str, first: bool, places: &Places) -> Vec<IndexedPath> {
    let at = |rel: &str| Platform::HERE.resolve(root, rel);
    let mut files = match git_files(Path::new(root)) {
        Some(mut files) => {
            files.retain(|rel| places.secret_reason(&at(rel)).is_none());
            files
        }
        None => {
            let found = walk(Path::new(root), places, &CancellationToken::new(), |_| true)
                .unwrap_or_default()
                .0;
            found.into_iter().map(|f| f.rel).collect()
        }
    };
    files.truncate(MAX_ENTRIES);
    let prefix = if first {
        String::new()
    } else {
        format!("{}/", root.replace('\\', "/").trim_end_matches('/'))
    };
    let mut dirs: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    for rel in &files {
        let mut above = rel.match_indices('/').map(|(i, _)| &rel[..=i]);
        let secret = above.any(|dir| {
            if dirs.contains(dir) {
                return false;
            }
            if places.is_secret_dir(&at(dir)) {
                return true;
            }
            dirs.insert(dir);
            out.push(IndexedPath::new(&prefix, dir));
            false
        });
        if !secret {
            out.push(IndexedPath::new(&prefix, rel));
        }
    }
    out.sort_by(|a, b| locale_compare(&a.rel, &b.rel));
    out
}

pub fn index_files(roots: &[String], places: &Places) -> Vec<IndexedPath> {
    roots
        .iter()
        .enumerate()
        .flat_map(|(i, root)| index_root(root, i == 0, places))
        .collect()
}

/// Paths for a query, best first: the name starts with it, the name contains it, the path contains it, then
/// its letters in order; shorter paths first within each. An empty query lists the top level, one ending in
/// `/` that folder.
pub fn match_paths<'a>(paths: &'a [IndexedPath], query: &str, limit: usize) -> Vec<&'a IndexedPath> {
    let q = fold(&query.replace('\\', "/"));
    if q.is_empty() || q.ends_with('/') {
        let depth = q.matches('/').count();
        let inside = |p: &&IndexedPath| p.folded.starts_with(&q) && p.folded != q && p.depth() == depth;
        let mut found: Vec<&IndexedPath> = paths.iter().filter(inside).collect();
        found.sort_by(|a, b| {
            b.is_dir()
                .cmp(&a.is_dir())
                .then_with(|| locale_compare(&a.rel, &b.rel))
        });
        found.truncate(limit);
        return found;
    }
    let score = |p: &IndexedPath| {
        let own = &p.folded[p.root_len..];
        let kind = if p.base.starts_with(&q) {
            4000
        } else if p.base.contains(&q) {
            3000
        } else if own.contains(&q) {
            2000
        } else {
            let mut rest = q.chars().peekable();
            own.chars().for_each(|c| {
                rest.next_if_eq(&c);
            });
            rest.peek().is_none().then_some(1000)?
        };
        Some(kind - js::len(&p.rel).min(999))
    };
    let mut found: Vec<(usize, &IndexedPath)> = paths.iter().filter_map(|p| Some((score(p)?, p))).collect();
    found.sort_by(|a, b| {
        Reverse(a.0)
            .cmp(&Reverse(b.0))
            .then_with(|| locale_compare(&a.1.rel, &b.1.rel))
    });
    found.into_iter().take(limit).map(|(_, p)| p).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/fs/file-index", "matchPaths", |a| {
            let text = |v: &Value| v.as_str().unwrap().to_owned();
            let paths: Vec<IndexedPath> = a[0]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| IndexedPath {
                    rel: text(&p["rel"]),
                    folded: text(&p["folded"]),
                    base: text(&p["base"]),
                    root_len: p["rootLength"].as_u64().unwrap_or(0) as usize,
                })
                .collect();
            let limit = a.get(2).and_then(Value::as_u64).unwrap_or(50) as usize;
            let found = match_paths(&paths, a[1].as_str().unwrap(), limit);
            let at = |p: &IndexedPath| paths.iter().position(|q| std::ptr::eq(p, q)).unwrap();
            found.into_iter().map(|p| a[0][at(p)].clone()).collect()
        });
    }

    #[test]
    fn other_roots_are_listed_by_their_whole_path() {
        let dir = tempfile::tempdir().unwrap();
        let root = |name: &str, file: &str| {
            let path = dir.path().join(name).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
            dir.path().join(name).to_string_lossy().into_owned()
        };
        let roots = [root("một", "báo cáo/Quý 3.md"), root("hai", "số liệu.csv")];
        root("một", ".env");
        let places = Places {
            home: "/nha".into(),
            data: "/nha/.opentrading".into(),
            platform: Platform::HERE,
        };
        let paths = index_files(&roots, &places);
        let names = |q: &str| {
            match_paths(&paths, q, 9)
                .iter()
                .map(|p| p.rel.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("quy 3"), ["báo cáo/Quý 3.md"]);
        assert_eq!(names("bao cao/"), ["báo cáo/Quý 3.md"]);
        assert!(
            names("so lieu")[0].ends_with("/hai/số liệu.csv")
                && names("env").is_empty()
                && names("hai").is_empty()
        );
    }
}
