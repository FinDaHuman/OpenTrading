//! The files OpenTrading ships: `skills/`, `agents/`, `prompts/` and `market/`.
//!
//! They are compiled in, and written out once per version to `~/.opentrading/bundled/<version>-<hash>/`,
//! because the loaders walk real folders and the model may read a skill's side files. A debug build reads
//! the checkout itself, so an edited prompt applies at the next turn.

use include_dir::{Dir, DirEntry, include_dir};
use ot_base::paths::Home;
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

static ASSETS: [(&str, Dir); 4] = [
    ("agents", include_dir!("$CARGO_MANIFEST_DIR/../../agents")),
    ("market", include_dir!("$CARGO_MANIFEST_DIR/../../market")),
    ("prompts", include_dir!("$CARGO_MANIFEST_DIR/../../prompts")),
    ("skills", include_dir!("$CARGO_MANIFEST_DIR/../../skills")),
];

/// Its presence says a copy is complete.
const MARK: &str = ".complete";

/// The folder holding the shipped files.
#[derive(Clone, Debug)]
pub struct Bundle(PathBuf);

impl Bundle {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self(root.into())
    }

    /// This build's files, ready to read.
    pub fn open(home: &Home) -> io::Result<Self> {
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        if cfg!(debug_assertions) && checkout.join("prompts/identity.md").is_file() {
            return Ok(Self(dunce::canonicalize(&checkout).unwrap_or(checkout)));
        }
        write_out(&files(), &home.dir().join("bundled")).map(Self)
    }

    pub fn root(&self) -> &Path {
        &self.0
    }

    pub fn prompts(&self) -> PathBuf {
        self.0.join("prompts")
    }

    pub fn skills(&self) -> PathBuf {
        self.0.join("skills")
    }

    pub fn agents(&self) -> PathBuf {
        self.0.join("agents")
    }

    pub fn calendar(&self) -> PathBuf {
        self.0.join("market/calendar.json")
    }
}

/// Every shipped file: its path and content.
fn files() -> Vec<(PathBuf, &'static [u8])> {
    fn walk(root: &str, dir: &'static Dir, out: &mut Vec<(PathBuf, &'static [u8])>) {
        for entry in dir.entries() {
            match entry {
                DirEntry::Dir(dir) => walk(root, dir, out),
                DirEntry::File(file) => out.push((Path::new(root).join(file.path()), file.contents())),
            }
        }
    }
    let mut out = Vec::new();
    for (root, dir) in &ASSETS {
        walk(root, dir, &mut out);
    }
    out.sort();
    out
}

/// Writes `files` below `base` unless a complete copy is there. Written to a temporary folder and renamed,
/// so a crash never leaves a half copy that looks done.
fn write_out(files: &[(PathBuf, &[u8])], base: &Path) -> io::Result<PathBuf> {
    let mut hash = Sha256::new();
    for (path, content) in files {
        hash.update(path.to_string_lossy().replace('\\', "/"));
        hash.update((content.len() as u64).to_le_bytes());
        hash.update(content);
    }
    let id = format!(
        "{}-{}",
        env!("CARGO_PKG_VERSION"),
        &ot_base::hex(hash.finalize())[..8]
    );
    let target = base.join(&id);
    if !target.join(MARK).exists() {
        // A copy someone emptied by hand: the rename below needs the name free.
        let _ = fs::remove_dir_all(&target);
        let unique = ot_base::unique_id();
        let tmp = base.join(format!(".tmp-{id}-{unique}"));
        for (path, content) in files {
            let file = tmp.join(path);
            fs::create_dir_all(file.parent().unwrap_or(&tmp))?;
            fs::write(file, content)?;
        }
        fs::write(tmp.join(MARK), &id)?;
        if let Err(error) = fs::rename(&tmp, &target) {
            let _ = fs::remove_dir_all(&tmp);
            // Another process won the race (Windows never renames onto an existing folder).
            if !target.join(MARK).exists() {
                return Err(error);
            }
        }
    }
    prune(base, &id);
    Ok(target)
}

/// Keeps the newest older copy (a session of the previous version may still be open and read its skills)
/// and removes the rest. What cannot be removed now (in use, on Windows) goes at a later start.
fn prune(base: &Path, keep: &str) {
    let mut copies = Vec::new();
    for entry in fs::read_dir(base).into_iter().flatten().flatten() {
        let (name, dir) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
        let written = |path: &Path| fs::metadata(path).and_then(|m| m.modified()).ok();
        if name.starts_with(".tmp-") {
            // Left by a crash; a live writer finishes in well under an hour.
            let old = |at: SystemTime| at.elapsed().is_ok_and(|age| age > Duration::from_secs(3600));
            if written(&dir).is_some_and(old) {
                let _ = fs::remove_dir_all(&dir);
            }
        } else if name != keep
            && let Some(at) = written(&dir.join(MARK))
        {
            copies.push((at, dir));
        }
    }
    copies.sort_by_key(|copy| std::cmp::Reverse(copy.0));
    for (_, dir) in copies.into_iter().skip(1) {
        let _ = fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn writes_once_and_keeps_one_older_copy() {
        let dir = tempfile::tempdir().unwrap();
        let copy =
            |text: &'static str| write_out(&[("prompts/a.md".into(), text.as_bytes())], dir.path()).unwrap();
        let first = copy("một");
        assert_eq!(fs::read_to_string(first.join("prompts/a.md")).unwrap(), "một");
        // A complete copy is left as it is; one without its mark is written again.
        fs::write(first.join("prompts/a.md"), "sửa").unwrap();
        assert_eq!(
            fs::read_to_string(copy("một").join("prompts/a.md")).unwrap(),
            "sửa"
        );
        fs::remove_file(first.join(MARK)).unwrap();
        assert_eq!(
            fs::read_to_string(copy("một").join("prompts/a.md")).unwrap(),
            "một"
        );
        std::thread::sleep(Duration::from_millis(20));
        let second = copy("hai");
        std::thread::sleep(Duration::from_millis(20));
        let third = copy("ba");
        assert!(!first.exists() && second.exists() && third.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn everything_is_compiled_in() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let files = files();
        for must in ["prompts/identity.md", "market/calendar.json", "agents/bull.md"] {
            assert!(files.iter().any(|(p, _)| p == Path::new(must)), "{must}");
        }
        for (path, content) in files {
            assert_eq!(fs::read(root.join(&path)).unwrap(), content, "{}", path.display());
        }
    }
}
