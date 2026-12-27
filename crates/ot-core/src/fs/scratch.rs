//! The session's temp folder, where the agent keeps scripts, intermediate results and exports that do not
//! belong in the user's project, and writes without asking (except in ‖):
//! `<tmp>/opentrading/<cwd>/<session id>/scratchpad`.
//!
//! What skips approval is the project's folder (`<tmp>/opentrading/<cwd>`), fixed for the process, while the
//! session id changes on /new and resume: a background subagent started before keeps writing where it was
//! told to.
//!
//! Sizes and deletions never follow a link: a junction in a session folder may point at home.

use super::paths::{Platform, realish};
use ot_base::re;
use sha2::{Digest, Sha256};
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

pub const KEEP_DAYS: u64 = 30;
pub const WARN_MB: u64 = 1024;
/// Longest cwd part of the path: Windows still trips over 260-character paths.
const CWD_MAX: usize = 60;
/// Entries one size walk looks at; past that the size is "at least".
const MAX_ENTRIES: usize = 50_000;
/// Another window in the same folder may be using a session folder changed this recently.
const CLEAR_SPARE: Duration = Duration::from_secs(3600);

/// The cwd as one folder name, with a hash when cut.
fn folder_name(cwd: &str) -> String {
    let name = re!("[^a-zA-Z0-9]").replace_all(cwd, |m: &ot_base::Captures| {
        "-".repeat(m[0].encode_utf16().count())
    });
    if name.len() <= CWD_MAX {
        return name.into_owned();
    }
    format!(
        "{}-{}",
        &name[..CWD_MAX],
        &format!("{:x}", Sha256::digest(cwd))[..8]
    )
}

#[cfg(unix)]
fn owned(info: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    info.is_dir() && info.uid() == rustix::process::getuid().as_raw()
}

/// Windows: the temp folder is already per user.
#[cfg(not(unix))]
fn owned(info: &Metadata) -> bool {
    info.is_dir()
}

/// A real folder of ours, never a link: a shared /tmp lets anyone plant one there first.
fn owned_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|info| owned(&info))
}

fn base(tmp: &Path) -> PathBuf {
    #[cfg(unix)]
    return tmp.join(format!("opentrading-{}", rustix::process::getuid().as_raw()));
    #[cfg(not(unix))]
    tmp.join("opentrading")
}

struct State {
    enabled: bool,
    /// The base folder failed the ownership check: off for the process.
    unsafe_base: bool,
    session: Option<String>,
}

pub struct Scratchpad {
    /// `<tmp>/opentrading/<cwd>`, links and short names resolved once.
    pub project: PathBuf,
    /// The folder old sessions are pruned from.
    pub base: PathBuf,
    /// As built, before resolving: the ownership check looks at this one, not at a link's target.
    raw_base: PathBuf,
    state: Mutex<State>,
}

impl Scratchpad {
    pub fn new(cwd: &Path) -> Self {
        let tmp = std::env::var_os("OPENTRADING_TMPDIR")
            .filter(|t| !t.is_empty())
            .map(PathBuf::from);
        Self::under(&tmp.unwrap_or_else(std::env::temp_dir), cwd)
    }

    pub fn under(tmp: &Path, cwd: &Path) -> Self {
        let raw_base = base(tmp);
        let unsafe_base = fs::symlink_metadata(&raw_base).is_ok_and(|info| !owned(&info));
        let base = realish(&raw_base);
        let project = base.join(folder_name(&cwd.to_string_lossy()));
        Self {
            project,
            base,
            raw_base,
            state: Mutex::new(State {
                enabled: true,
                unsafe_base,
                session: None,
            }),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Off in /config: no folder, no prompt line, no approval shortcut.
    pub fn enable(&self, on: bool) {
        self.with(|s| s.enabled = on);
    }

    /// The conversation now writing.
    pub fn attach(&self, session: &str) {
        self.with(|s| s.session = Some(session.into()));
    }

    /// On, and the base folder passed the ownership check.
    pub fn usable(&self) -> bool {
        self.with(|s| s.enabled && !s.unsafe_base)
    }

    fn session_dir(&self) -> Option<PathBuf> {
        let session = self.with(|s| s.session.clone()).filter(|_| self.usable())?;
        Some(self.project.join(session))
    }

    /// This session's folder, or none when off.
    pub fn dir(&self) -> Option<PathBuf> {
        Some(self.session_dir()?.join("scratchpad"))
    }

    /// In the project's temp folders, by the path as given and as resolved.
    pub fn contains(&self, path: &str) -> bool {
        let project = self.project.to_string_lossy();
        let inside = |path: &str| Platform::HERE.is_inside(path, &project);
        self.usable() && inside(path) && inside(&realish(Path::new(path)).to_string_lossy())
    }

    /// Creates the session's folder; each turn, since the OS may have cleaned the temp folder.
    pub fn ensure(&self) -> Option<PathBuf> {
        let dir = self.dir()?;
        private_dir(&self.raw_base).ok()?;
        if !owned_dir(&self.raw_base) {
            self.with(|s| s.unsafe_base = true);
            return None;
        }
        private_dir(&dir).ok()?;
        Some(dir)
    }

    pub fn usage(&self) -> Usage {
        Usage {
            project: tree_size(&self.project),
            session: self.session_dir().map(|dir| tree_size(&dir)).unwrap_or_default(),
            sessions: children(&self.project).len(),
        }
    }

    /// /scratch clear: deletes the project's other session folders not changed in the last hour; `current`
    /// also deletes this session's. Returns how many went and how many were spared.
    pub fn clear(&self, current: bool) -> (usize, usize) {
        let (mine, mut removed, mut spared) = (self.session_dir(), 0, 0);
        if !owned_dir(&self.project) {
            return (0, 0);
        }
        for session in children(&self.project) {
            let own = mine.as_ref() == Some(&session);
            if (own && !current) || !owned_dir(&session) {
                continue;
            }
            let size = tree_size(&session);
            if !own && (size.partial || size.age() < CLEAR_SPARE) || remove_tree(&session).is_err() {
                spared += 1;
            } else {
                removed += 1;
            }
        }
        (removed, spared)
    }
}

fn private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

fn children(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeSize {
    pub bytes: u64,
    pub files: usize,
    pub newest: Option<SystemTime>,
    /// Stopped at the entry limit: the numbers are a lower bound.
    pub partial: bool,
}

impl TreeSize {
    fn age(&self) -> Duration {
        self.newest
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub project: TreeSize,
    pub session: TreeSize,
    /// Session folders in the project.
    pub sessions: usize,
}

fn tree_size(dir: &Path) -> TreeSize {
    let mut size = TreeSize::default();
    let mut stack = vec![dir.to_owned()];
    let mut seen = 0;
    while let Some(path) = stack.pop() {
        seen += 1;
        if seen > MAX_ENTRIES {
            size.partial = true;
            break;
        }
        let Ok(info) = fs::symlink_metadata(&path) else {
            continue;
        };
        size.newest = size.newest.max(info.modified().ok());
        if info.is_dir() {
            stack.extend(children(&path));
        } else if !info.is_symlink() {
            size.bytes += info.len();
            size.files += 1;
        }
    }
    size
}

/// Deletes `path`; a link is removed as a link, its target untouched.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    if info.is_dir() {
        return fs::remove_dir_all(path);
    }
    // Windows: a folder link goes with remove_dir.
    fs::remove_file(path).or_else(|_| fs::remove_dir(path))
}

/// Deletes session folders untouched for `days`, in every project under `base`, then the projects left empty.
pub fn prune(base: &Path, days: u64, skip: Option<&Path>) -> usize {
    let mut removed = 0;
    if !owned_dir(base) {
        return 0;
    }
    for project in children(base).into_iter().filter(|p| owned_dir(p)) {
        for session in children(&project)
            .into_iter()
            .filter(|s| Some(s.as_path()) != skip && owned_dir(s))
        {
            let size = tree_size(&session);
            // A walk that hit the limit keeps its folder: its newest file may be unseen.
            let old = !size.partial && size.age() > Duration::from_secs(days * 86_400);
            removed += usize::from(old && remove_tree(&session).is_ok());
        }
        // Only an empty one goes.
        let _ = fs::remove_dir(&project);
    }
    removed
}

/// "820 MB", "1,3 GB".
pub fn format_size(bytes: u64) -> String {
    let mb = bytes as f64 / 1024.0 / 1024.0;
    if mb < 1.0 {
        format!("{} KB", (bytes as f64 / 1024.0).round())
    } else if mb < 1024.0 {
        format!("{} MB", mb.round())
    } else {
        format!("{:.1} GB", mb / 1024.0).replace('.', ",")
    }
}

/// The size warning under an answer: each step of `warn_bytes` is said once (1 GB, then 2 GB…); dropping below
/// the first one starts over.
#[derive(Default)]
pub struct SizeWarning(u64);

impl SizeWarning {
    pub fn take(&mut self, pad: &Scratchpad, usage: &Usage, warn_bytes: u64) -> Option<String> {
        let step = usage.project.bytes.checked_div(warn_bytes)?;
        let before = self.0;
        self.0 = if step == 0 { 0 } else { before.max(step) };
        let more = if usage.project.partial { "hơn " } else { "" };
        (step > before).then(|| {
            format!(
                "Thư mục tạm của dự án đã {more}{} (phiên này {}, {} phiên): {} · /scratch để xem, /scratch clear để xoá các phiên khác",
                format_size(usage.project.bytes),
                format_size(usage.session.bytes),
                usage.sessions,
                pad.project.display()
            )
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/fs/scratch", "scratchFolderName", |a| {
            folder_name(a[0].as_str().unwrap()).into()
        });
        ot_golden::check_plain("core/fs/scratch-size", "formatSize", |a| {
            format_size(a[0].as_f64().unwrap() as u64).into()
        });
    }

    #[test]
    fn a_folder_per_session() {
        let tmp = tempfile::tempdir().unwrap();
        let pad = Scratchpad::under(tmp.path(), Path::new("/w/du an"));
        assert!(pad.dir().is_none() && pad.ensure().is_none());
        pad.attach("s1");
        let dir = pad.ensure().unwrap();
        assert!(dir.is_dir() && dir.ends_with("-w-du-an/s1/scratchpad"));
        assert!(pad.contains(&dir.join("a.py").to_string_lossy()) && !pad.contains("/w/du an/a.py"));
        fs::write(dir.join("a.py"), vec![0; 2048]).unwrap();
        pad.attach("s2");
        pad.ensure().unwrap();
        let usage = pad.usage();
        assert_eq!(
            (usage.project.bytes, usage.session.bytes, usage.sessions),
            (2048, 0, 2)
        );
        let mut warning = SizeWarning::default();
        assert!(warning.take(&pad, &usage, 1024).unwrap().contains("đã 2 KB"));
        assert!(warning.take(&pad, &usage, 1024).is_none());
        // The other window's folder is too fresh to clear; this one goes when asked.
        assert_eq!((pad.clear(false), pad.clear(true)), ((0, 1), (1, 1)));
        assert_eq!(prune(&pad.base, 30, None), 0);
        pad.enable(false);
        assert!(pad.dir().is_none() && !pad.contains(&dir.to_string_lossy()));
    }

    #[test]
    #[cfg(unix)]
    fn a_planted_link_turns_it_off_and_links_are_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("nha");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("quan-trong"), "x").unwrap();
        std::os::unix::fs::symlink(&target, base(tmp.path())).unwrap();
        let pad = Scratchpad::under(tmp.path(), Path::new("/w"));
        pad.attach("s");
        assert!(!pad.usable() && pad.ensure().is_none());
        let link = tmp.path().join("lk");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(tree_size(&link).files, 0);
        remove_tree(&link).unwrap();
        assert!(target.join("quan-trong").exists());
    }
}
