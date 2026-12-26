//! Paths as text, by the rules of one system. Windows rules also run elsewhere: a check must not change with
//! the machine its tests run on.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Mac,
    Linux,
}

impl Platform {
    pub const HERE: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::Mac
    } else {
        Self::Linux
    };

    fn is_sep(self, c: char) -> bool {
        c == '/' || (self == Self::Windows && c == '\\')
    }

    pub fn sep(self) -> char {
        if self == Self::Windows { '\\' } else { '/' }
    }

    /// The root of an absolute path (`/`, `C:\`, `\\server\share\`) and what follows it.
    fn split_root(self, path: &str) -> Option<(String, &str)> {
        let after = |rest: &str| rest.trim_start_matches(|c| self.is_sep(c)).len();
        if self != Self::Windows {
            return path
                .starts_with('/')
                .then(|| ("/".to_owned(), &path[path.len() - after(path)..]));
        }
        let mut chars = path.chars();
        let (first, second) = (chars.next()?, chars.next());
        if first.is_ascii_alphabetic() && second == Some(':') {
            let rest = &path[2..];
            return rest
                .starts_with(['/', '\\'])
                .then(|| (format!("{first}:\\"), &rest[rest.len() - after(rest)..]));
        }
        if self.is_sep(first) && second.is_some_and(|c| self.is_sep(c)) {
            let names = &path[2..];
            let (server, rest) = names
                .split_once(['/', '\\'])
                .filter(|(server, _)| !server.is_empty())?;
            let rest = &rest[rest.len() - after(rest)..];
            let end = rest.find(['/', '\\']).unwrap_or(rest.len());
            let (share, rest) = rest.split_at(end);
            if !share.is_empty() {
                return Some((
                    format!("\\\\{server}\\{share}\\"),
                    &rest[rest.len() - after(rest)..],
                ));
            }
        }
        None
    }

    pub fn is_absolute(self, path: &str) -> bool {
        self.split_root(path).is_some() || (self == Self::Windows && path.starts_with(['/', '\\']))
    }

    /// `path` from `base` (absolute), without `.`, `..` and doubled separators.
    pub fn resolve(self, base: &str, path: &str) -> String {
        let joined;
        let (root, rest) = match self.split_root(path) {
            Some(found) => found,
            None => {
                let (root, own) = self
                    .split_root(base)
                    .unwrap_or_else(|| (self.sep().to_string(), base));
                // Rooted without a drive (`\x`): the base's drive.
                let own = if self.is_absolute(path) { "" } else { own };
                joined = format!("{own}{}{path}", self.sep());
                (root, joined.as_str())
            }
        };
        let mut parts: Vec<&str> = Vec::new();
        for part in rest.split(|c| self.is_sep(c)) {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                part => parts.push(part),
            }
        }
        root + &parts.join(&self.sep().to_string())
    }

    pub fn basename(self, path: &str) -> &str {
        let path = path.trim_end_matches(|c| self.is_sep(c));
        path.rsplit(|c| self.is_sep(c)).next().unwrap_or_default()
    }

    /// The folder holding an absolute path; a root holds itself.
    pub fn dirname(self, path: &str) -> String {
        self.resolve(path, "..")
    }

    /// The names of a path's folders and file, without the root.
    pub fn segments(self, path: &str) -> Vec<String> {
        let rest = self.split_root(path).map_or(path, |(_, rest)| rest);
        rest.split(|c| self.is_sep(c))
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// `/`, `C:\` or a network share's root.
    pub fn is_root(self, path: &str) -> bool {
        self.split_root(path).is_some_and(|(_, rest)| rest.is_empty())
    }

    /// For comparing paths the way the system does: case-insensitive on Windows and macOS.
    pub fn key(self, path: &str) -> String {
        let cwd = std::env::current_dir().unwrap_or_default();
        let path = self.resolve(&cwd.to_string_lossy(), path);
        if self == Self::Linux {
            path
        } else {
            path.to_lowercase()
        }
    }

    /// `child` is `parent` or inside it (both absolute).
    pub fn is_inside(self, child: &str, parent: &str) -> bool {
        let (child, parent) = (self.key(child), self.key(parent));
        child == parent || {
            let parent = parent.strip_suffix(self.sep()).unwrap_or(&parent);
            child
                .strip_prefix(parent)
                .is_some_and(|rest| rest.starts_with(self.sep()))
        }
    }
}

/// The real path of `path`, or of its nearest existing ancestor plus the missing tail (links resolved).
pub fn realish(path: &Path) -> PathBuf {
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut tail = Vec::new();
    let mut current = whole.as_path();
    loop {
        if let Ok(real) = dunce::canonicalize(current) {
            return tail.iter().rev().fold(real, |path, name| path.join(name));
        }
        let (Some(parent), Some(name)) = (current.parent(), current.file_name()) else {
            return whole;
        };
        tail.push(name);
        current = parent;
    }
}

/// Compares paths the way this system does.
pub fn path_key(path: &Path) -> String {
    Platform::HERE.key(&path.to_string_lossy())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub mod tests {
    use super::*;
    use serde_json::Value;

    pub fn platform(v: Option<&Value>) -> Platform {
        match v.and_then(Value::as_str) {
            Some("win32") => Platform::Windows,
            Some("darwin") => Platform::Mac,
            _ => Platform::Linux,
        }
    }

    #[test]
    #[cfg(unix)]
    fn as_before() {
        ot_golden::check_plain("core/fs/path-safety", "samePathKey", |a| {
            platform(a.get(1)).key(a[0].as_str().unwrap()).into()
        });
    }

    #[test]
    fn windows_paths_anywhere() {
        let win = Platform::Windows;
        assert_eq!(win.resolve(r"C:\a\b", r"..\c/./d\"), r"C:\a\c\d");
        assert_eq!(win.resolve(r"C:\a", r"\x"), r"C:\x");
        assert_eq!(win.resolve(r"C:\a", r"\\sv\share\x\..\y"), r"\\sv\share\y");
        assert!(win.is_inside(r"c:\A\B", r"C:\a") && !win.is_inside(r"C:\ab", r"C:\a"));
        assert!(Platform::Linux.is_inside("/a/b", "/") && !Platform::Linux.is_inside("/a/../b", "/a"));
    }
}
