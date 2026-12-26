//! Where the agent works: the folder OpenTrading was opened in, plus folders the user adds with /add-dir.
//! Relative paths resolve against the first one, and writes outside them always ask.
//!
//! Opened from the home folder, a drive root or a system folder, "the workspace" would be the whole disk, so
//! `<data>/workspace` takes its place: an investor's current folder often is not a project.

use super::paths::{Platform, realish};
use super::safety::{Places, WriteCheck};
use super::scratch::Scratchpad;
use ot_base::paths::Home;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

/// Top-level Windows folders that belong to the system, on any drive.
const WINDOWS_SYSTEM: [&str; 10] = [
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "users",
    "perflogs",
    "$recycle.bin",
    "system volume information",
    "recovery",
    "boot",
];

/// Why `dir` is too broad to be a workspace.
pub fn unsafe_root(dir: &str, places: &Places) -> Option<&'static str> {
    let platform = places.platform;
    let path = platform.resolve("/", dir);
    if platform.key(&path) == platform.key(&places.home) {
        return Some("the home folder");
    }
    if platform.is_root(&path) {
        return Some("a drive root");
    }
    // Windows: D:\Dau-tu is an ordinary folder; only the system ones are off limits. Elsewhere every direct
    // child of / is a system folder.
    let name = platform.basename(&path).to_lowercase();
    if platform.is_root(&platform.dirname(&path))
        && (platform != Platform::Windows || WINDOWS_SYSTEM.contains(&name.as_str()))
    {
        return Some("a top-level system folder");
    }
    platform
        .is_inside(&path, &places.data)
        .then_some("OpenTrading's data folder")
}

/// What the user typed or dropped into the terminal: quotes removed, `~` and `file://` expanded, relative to
/// `base`.
pub fn resolve_user_path(raw: &str, base: &str, home: &str) -> String {
    let raw = raw.trim();
    let quoted = |q: char| raw.strip_prefix(q)?.strip_suffix(q);
    let raw = quoted('"').or_else(|| quoted('\'')).unwrap_or(raw);
    let platform = Platform::HERE;
    if let Some(rest) = raw
        .strip_prefix('~')
        .filter(|r| r.is_empty() || r.starts_with(['/', '\\']))
    {
        return platform.resolve(home, rest.trim_start_matches(['/', '\\']));
    }
    if raw.starts_with("file://")
        && let Some(path) = url::Url::parse(raw).ok().and_then(|u| u.to_file_path().ok())
    {
        return path.to_string_lossy().into_owned();
    }
    platform.resolve(base, raw)
}

fn real(path: &str) -> String {
    realish(Path::new(path)).to_string_lossy().into_owned()
}

pub struct Workspace {
    /// Relative paths resolve here.
    pub primary: String,
    /// Why the current folder was replaced by `<data>/workspace`.
    pub fallback: Option<&'static str>,
    pub places: Places,
    pub scratch: Option<Arc<Scratchpad>>,
    extra: RwLock<Vec<String>>,
}

impl Workspace {
    pub fn new(home: &Home, cwd: &Path, dirs: &[String], scratch: Option<Arc<Scratchpad>>) -> Self {
        let user = std::env::home_dir().unwrap_or_default();
        Self::with(&user, home.dir(), cwd, dirs, scratch)
    }

    pub fn with(
        user_home: &Path,
        data: &Path,
        cwd: &Path,
        dirs: &[String],
        scratch: Option<Arc<Scratchpad>>,
    ) -> Self {
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let places = Places {
            home: text(user_home),
            data: text(data),
            platform: Platform::HERE,
        };
        let fallback = unsafe_root(&text(cwd), &places);
        let primary = if fallback.is_some() {
            let dir = data.join("workspace");
            // If this fails, the first write creates it.
            let _ = fs::create_dir_all(&dir);
            text(&dir)
        } else {
            Platform::HERE.resolve("/", &text(cwd))
        };
        let out = Self {
            primary,
            fallback,
            places,
            scratch,
            extra: RwLock::default(),
        };
        for dir in dirs {
            let _ = out.add(dir);
        }
        out
    }

    pub fn roots(&self) -> Vec<String> {
        let extra = self.extra.read().unwrap_or_else(PoisonError::into_inner);
        std::iter::once(&self.primary)
            .chain(extra.iter())
            .cloned()
            .collect()
    }

    pub fn resolve(&self, raw: &str) -> String {
        resolve_user_path(raw, &self.primary, &self.places.home)
    }

    /// Inside one of the folders, links resolved on both sides.
    pub fn contains(&self, path: &str) -> bool {
        let path = real(path);
        self.roots()
            .iter()
            .any(|root| self.places.platform.is_inside(&path, &real(root)))
    }

    /// In the project's temp folders: writes there skip approval.
    pub fn in_scratch(&self, path: &str) -> bool {
        self.scratch.as_ref().is_some_and(|s| s.contains(path))
    }

    pub fn read_scope(&self, path: &str) -> Option<String> {
        self.places.read_scope(path, real)
    }

    pub fn write_check(&self, path: &str) -> WriteCheck {
        self.places
            .write_check(path, real, |p| self.contains(p), |p| self.in_scratch(p))
    }

    /// Adds a folder for this session.
    pub fn add(&self, raw: &str) -> Result<String, String> {
        let dir = self.resolve(raw);
        match fs::metadata(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(format!("Không có thư mục {dir}."));
            }
            Err(e) => return Err(format!("Không đọc được {dir}: {e}")),
            Ok(info) if !info.is_dir() => return Err(format!("{dir} không phải thư mục.")),
            Ok(_) => {}
        }
        if let Some(reason) = unsafe_root(&dir, &self.places) {
            return Err(format!(
                "Không thêm {dir} ({reason}): quá rộng để agent ghi file. Chọn một thư mục con."
            ));
        }
        if self
            .roots()
            .iter()
            .any(|root| self.places.platform.is_inside(&dir, root))
        {
            return Err(format!("{dir} đã nằm trong workspace."));
        }
        self.extra
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(dir.clone());
        Ok(dir)
    }

    /// A path as a mention writes it: relative to the first folder when inside it, `/` separated.
    pub fn display(&self, path: &str) -> String {
        let platform = self.places.platform;
        if !platform.is_inside(path, &self.primary) || platform.key(path) == platform.key(&self.primary) {
            return path.to_owned();
        }
        let above = platform.segments(&self.primary).len();
        platform.segments(path)[above..].join("/")
    }

    /// The workspace part of the `<quyen_tep>` reminder. `present`: the tools the turn has; the hint names only
    /// those.
    pub fn describe(&self, present: &HashSet<String>) -> String {
        let hints = [
            (
                "read_file",
                "Read files/folders the user gives (even outside the workspace) with read_file",
            ),
            ("glob_files", "find files with glob_files"),
            ("grep_files", "search text in files with grep_files"),
        ];
        let hints: Vec<&str> = hints
            .iter()
            .filter(|(tool, _)| present.contains(*tool))
            .map(|(_, hint)| *hint)
            .collect();
        let fallback = self
            .fallback
            .map(|why| format!(" (the user opened OpenTrading in {why}, so this separate folder is used)"));
        let mut lines = vec![format!(
            "Workspace: {}{}.",
            self.primary,
            fallback.unwrap_or_default()
        )];
        let extra = &self.roots()[1..];
        if !extra.is_empty() {
            lines.push(format!("Extra folders: {}.", extra.join("; ")));
        }
        let mut hint = String::from("Relative paths are from the workspace.");
        if hints.len() == 3 {
            hint += &format!(" {}; {}, {}.", hints[0], hints[1], hints[2]);
        } else if let Some(first) = hints.first() {
            // The sentence opens with a capital whichever hint comes first.
            let joined = hints.join("; ");
            hint += &format!(" {}{}.", first[..1].to_uppercase(), &joined[1..]);
        }
        lines.push(hint);
        if let Some(dir) = self.scratch.as_ref().and_then(|s| s.dir()) {
            lines.push(format!("Session temp folder: {}. Use it for temporary files (scripts, intermediate results, exports that are not part of the user's project) instead of %TEMP% or /tmp (files the user wants to keep still go in the workspace); writing here needs no approval (except in read-only mode), shell commands are approved as usual. Use another temp folder only if the user asks.", dir.display()));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::paths::tests::platform;
    use super::*;

    #[test]
    fn as_before() {
        for case in ot_golden::calls("core/fs/workspace", "unsafeRoot") {
            let env = ot_golden::plain(&case.args[1]);
            let text = |key: &str| env[key].as_str().unwrap().to_owned();
            let places = Places {
                home: text("home"),
                data: text("data"),
                platform: platform(env.get("platform")),
            };
            let want = ot_golden::plain(&case.outcome.unwrap());
            assert_eq!(
                unsafe_root(case.args[0].as_str().unwrap(), &places),
                want.as_str(),
                "{:?}",
                case.args
            );
        }
    }

    #[test]
    fn folders_are_added_and_named() {
        let dir = tempfile::tempdir().unwrap();
        let (home, work, more) = (
            dir.path().join("nha"),
            dir.path().join("a").join("du-an"),
            dir.path().join("a").join("them"),
        );
        [&home, &work, &more]
            .iter()
            .for_each(|d| fs::create_dir_all(d).unwrap());
        let data = home.join(".opentrading");
        let ws = Workspace::with(&home, &data, &work, &[], None);
        let inside = work.join("x").join("y.md").to_string_lossy().into_owned();
        assert_eq!(
            (ws.resolve("x/y.md"), ws.resolve("\"~/z\"")),
            (inside.clone(), home.join("z").to_string_lossy().into_owned())
        );
        assert!(ws.contains(&inside) && !ws.contains(&more.to_string_lossy()));
        assert_eq!(ws.display(&inside), "x/y.md");
        ws.add(&more.to_string_lossy()).unwrap();
        assert!(ws.contains(&more.to_string_lossy()));
        assert!(ws.add("x").unwrap_err().starts_with("Không có thư mục"));
        assert!(ws.add("~").unwrap_err().contains("quá rộng"));
        let tools = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect();
        assert!(
            ws.describe(&tools(&["glob_files", "grep_files"]))
                .contains("from the workspace. Find files with glob_files; search text")
        );
        assert!(
            ws.describe(&tools(&["read_file", "glob_files", "grep_files"]))
                .contains("with read_file; find files with glob_files, search text")
        );
        let fallback = Workspace::with(&home, &data, &home, &[], None);
        assert!(fallback.fallback == Some("the home folder") && Path::new(&fallback.primary).is_dir());
    }
}
