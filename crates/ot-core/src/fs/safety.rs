//! Which paths are secret, odd or protected, by the path alone.
//!
//! - Secret files (keys, tokens, `.env`): once read, their content goes to the model's provider.
//! - Network paths (`\\server\share`): touching one can leak the user's NTLM hash to that host, so nothing
//!   reads it before the user says yes.
//! - Odd Windows spellings (alternate data streams, `\\?\`, device names, trailing dots) that can make a path
//!   check and the real file disagree.

use super::paths::Platform;
use ot_base::{look, re};

/// Files under the data folder that hold keys and tokens.
const DATA_SECRETS: [&str; 3] = ["auth.json", "mcp-auth.json", "mcp.json"];
/// Copies of the user's files: a backup of `.env` is named `0001-.env`, so the name rule alone would miss it.
const DATA_SECRET_DIRS: [&str; 1] = ["file-history"];

/// Folders under home that hold credentials, browser profiles included.
const HOME_SECRET_DIRS: [&str; 19] = [
    ".ssh",
    ".aws",
    ".azure",
    ".gnupg",
    ".kube",
    ".docker",
    ".config/gcloud",
    ".password-store",
    "AppData/Local/Google/Chrome/User Data",
    "AppData/Local/Microsoft/Edge/User Data",
    "AppData/Local/BraveSoftware/Brave-Browser/User Data",
    "AppData/Roaming/Mozilla/Firefox/Profiles",
    "AppData/Roaming/Opera Software",
    "Library/Application Support/Google/Chrome",
    "Library/Application Support/Firefox",
    "Library/Keychains",
    ".config/google-chrome",
    ".config/chromium",
    ".mozilla/firefox",
];
const HOME_SECRET_FILES: [&str; 8] = [
    ".git-credentials",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".pypirc",
    ".codex/auth.json",
    ".claude/.credentials.json",
    ".claude.json",
];
/// Folder names whose content runs code or holds tool config, wherever they are.
const PROTECTED_DIRS: [&str; 8] = [
    ".git",
    ".opentrading",
    ".vscode",
    ".idea",
    ".husky",
    ".github",
    ".devcontainer",
    ".ssh",
];
/// Folders under home where a file starts at login.
const AUTOSTART: [&str; 3] = [
    "AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup",
    ".config/autostart",
    "Library/LaunchAgents",
];

fn is_secret_name(name: &str) -> bool {
    let secret = re!(
        r"(?i)^(\.env|\.env\..+|id_rsa.*|id_dsa.*|id_ecdsa.*|id_ed25519.*|.*\.pem|.*\.key|.*\.p12|.*\.pfx|.*\.kdbx|.*\.keystore|\.htpasswd)$"
    );
    // Template env files hold placeholders, not secrets.
    secret.is_match(name) && !re!(r"(?i)^\.env\.(example|sample|template|dist)$").is_match(name)
}

/// File names that configure a shell, git, a package manager or a hook runner: writing one is persistence.
fn is_protected_name(name: &str) -> bool {
    re!(r"(?i)^(\.bashrc|\.bash_profile|\.bash_login|\.bash_logout|\.bash_aliases|\.profile|\.zshrc|\.zprofile|\.zshenv|\.zlogin|\.zlogout|\.envrc|\.gitconfig|\.gitmodules|\.npmrc|\.yarnrc|\.yarnrc\.yml|bunfig\.toml|\.bunfig\.toml|\.pre-commit-config\.yaml|lefthook\.ya?ml|\.mcp\.json|.*profile\.ps1)$").is_match(name)
}

/// The home and data folders the rules count from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    pub home: String,
    pub data: String,
    pub platform: Platform,
}

/// Where a write may go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteCheck {
    /// Never: why.
    Block(String),
    /// The approval scope: `protected:` / `outside:` (the user decides each time), `scratch:<folder>` (the
    /// session's temp folder, runs without asking outside ‖) or `edit:<folder>` (an ordinary write).
    Scope(String),
}

/// `\\server\share\…` or `//server/share/…`, not the `\\?\` prefixes.
pub fn is_unc(path: &str) -> bool {
    look!(r"^(\\\\|//)(?![?.][\\/])[^\\/]+[\\/]").is_match(path)
}

/// Windows spellings a path check can misread, and why.
pub fn suspicious(path: &str, platform: Platform, short_names: bool) -> Option<String> {
    if platform != Platform::Windows {
        return None;
    }
    if re!(r"^\\\\[?.]\\").is_match(path) {
        return Some(r"a \\?\ or \\.\ prefix".into());
    }
    let rest = re!("^[a-zA-Z]:").replace(path, "");
    if rest.contains(':') {
        return Some("an alternate data stream (a : inside the path)".into());
    }
    for segment in rest.split(['/', '\\']).filter(|s| !matches!(*s, "" | "." | "..")) {
        if re!(r"(?i)^(con|prn|aux|nul|com[0-9]|lpt[0-9])(\..*)?$").is_match(segment) {
            return Some(format!("a DOS device name ({segment})"));
        }
        if segment.ends_with(['.', ' ']) {
            return Some(format!("a path segment ending in a dot or space ({segment})"));
        }
        if short_names && re!("~[0-9]").is_match(segment) {
            return Some(format!("an 8.3 short name ({segment})"));
        }
    }
    None
}

/// Scopes that must never be stored as "always allow": approval asks per exact path.
pub fn is_sensitive_scope(scope: &str) -> bool {
    ["secret:", "unc:", "odd:", "protected:", "outside:"]
        .iter()
        .any(|kind| scope.starts_with(kind))
}

/// A word of a shell command that names something `write_file` would protect or `read_file` would ask about.
/// Same lists as above, so the shell and the file tools cannot drift apart.
pub fn names_protected(word: &str) -> Option<&str> {
    let word = word.strip_prefix(['"', '\'']).unwrap_or(word);
    let word = word.strip_suffix(['"', '\'']).unwrap_or(word);
    let parts: Vec<&str> = word.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    let name = parts.last().copied().unwrap_or_default();
    if is_secret_name(name) || is_protected_name(name) || DATA_SECRETS.contains(&name.to_lowercase().as_str())
    {
        return Some(name);
    }
    parts
        .into_iter()
        .find(|p| PROTECTED_DIRS.contains(&p.to_lowercase().as_str()))
}

impl Places {
    fn under(&self, base: &str, dirs: &[&'static str], path: &str) -> Option<&'static str> {
        let platform = self.platform;
        dirs.iter()
            .find(|dir| platform.is_inside(path, &platform.resolve(base, dir)))
            .copied()
    }

    /// Why an absolute path is secret.
    pub fn secret_reason(&self, path: &str) -> Option<String> {
        let platform = self.platform;
        let name = platform.basename(path);
        if is_secret_name(name) {
            return Some(format!("a secret file name ({name})"));
        }
        let same =
            |base: &str, file: &&&str| platform.key(path) == platform.key(&platform.resolve(base, file));
        if let Some(file) = DATA_SECRETS.iter().find(|f| same(&self.data, f)) {
            return Some(format!("an OpenTrading key/token file ({file})"));
        }
        if let Some(dir) = self.under(&self.data, &DATA_SECRET_DIRS, path) {
            return Some(format!("OpenTrading's file backups ({dir})"));
        }
        if let Some(dir) = self.under(&self.home, &HOME_SECRET_DIRS, path) {
            return Some(format!("a folder holding login credentials (~/{dir})"));
        }
        let file = HOME_SECRET_FILES.iter().find(|f| same(&self.home, f))?;
        Some(format!("a file holding tokens (~/{file})"))
    }

    /// A folder a search must not walk into.
    pub fn is_secret_dir(&self, path: &str) -> bool {
        self.under(&self.home, &HOME_SECRET_DIRS, path).is_some()
            || self.under(&self.data, &DATA_SECRET_DIRS, path).is_some()
    }

    fn is_secret(&self, path: &str) -> bool {
        self.secret_reason(path).is_some() || self.is_secret_dir(path)
    }

    /// Home and data spelled as the disk does: a resolved link comes back with the long name.
    fn real(&self, real: impl Fn(&str) -> String) -> Self {
        Self {
            home: real(&self.home),
            data: real(&self.data),
            platform: self.platform,
        }
    }

    /// Whether reading `path` must ask the user first, as an approval scope. The checks on the text come first:
    /// resolving links on a network path is itself the network access. `real` resolves them.
    pub fn read_scope(&self, path: &str, real: impl Fn(&str) -> String) -> Option<String> {
        if is_unc(path) {
            return Some(format!("unc:{path}"));
        }
        // 8.3 short names are fine for a read (the temp folder is often C:\Users\RUNNER~1\…): the real path
        // below has the long name.
        if suspicious(path, self.platform, false).is_some() {
            return Some(format!("odd:{path}"));
        }
        let secret = || Some(format!("secret:{path}"));
        if self.is_secret(path) {
            return secret();
        }
        let resolved = real(path);
        if resolved == path {
            return None;
        }
        if is_unc(&resolved) || self.real(&real).is_secret(&resolved) || self.is_secret(&resolved) {
            return secret();
        }
        None
    }

    /// Why writing `path` needs the user's own yes: OpenTrading's data (config.json holds the permission rules;
    /// skills and agents run as instructions), tool config folders, rc files, login autostart, key files.
    pub fn protected_reason(&self, path: &str) -> Option<String> {
        let platform = self.platform;
        if let Some(secret) = self.secret_reason(path) {
            return Some(secret);
        }
        // The fallback workspace sits in the data folder (itself named .opentrading): folder names count from
        // the workspace down, not above it.
        let fallback = platform.resolve(&self.data, "workspace");
        let in_fallback = platform.is_inside(path, &fallback);
        if platform.is_inside(path, &self.data) && !in_fallback {
            return Some("OpenTrading's data and configuration".into());
        }
        let name = platform.basename(path);
        if is_protected_name(name) {
            return Some(format!("a configuration file ({name})"));
        }
        let above = if in_fallback {
            platform.segments(&fallback).len()
        } else {
            0
        };
        let mut segments = platform.segments(&platform.resolve(path, ""));
        segments.pop();
        let dir = segments
            .into_iter()
            .skip(above)
            .find(|s| PROTECTED_DIRS.contains(&s.to_lowercase().as_str()));
        if let Some(dir) = dir {
            return Some(format!("the configuration folder {dir}"));
        }
        self.under(&self.home, &AUTOSTART, path)
            .map(|_| "a folder that runs at login".into())
    }

    /// The approval scope for writing `path`.
    pub fn write_check(
        &self,
        path: &str,
        real: impl Fn(&str) -> String,
        in_workspace: impl Fn(&str) -> bool,
        in_scratch: impl Fn(&str) -> bool,
    ) -> WriteCheck {
        let platform = self.platform;
        if is_unc(path) {
            return WriteCheck::Block(r"no writes to a network path (\\server\share)".into());
        }
        let odd = |why: String| WriteCheck::Block(format!("unusual path form: {why}"));
        if let Some(why) = suspicious(path, platform, false) {
            return odd(why);
        }
        let resolved = real(path);
        // 8.3 short names only on the real path (the given one may be C:\Users\RUNNER~1\…).
        if let Some(why) = suspicious(&resolved, platform, true) {
            return odd(why);
        }
        let real_places = self.real(&real);
        // Before the protected names (`git init`, a .venv in the temp folder are fine), after key files. Both
        // spellings must be inside: a junction in the folder may point at home.
        let secret = self
            .secret_reason(path)
            .or_else(|| real_places.secret_reason(&resolved));
        if in_scratch(path) && in_scratch(&resolved) && secret.is_none() {
            return WriteCheck::Scope(format!("scratch:{}", platform.dirname(path)));
        }
        let link = || {
            self.protected_reason(&resolved)
                .or_else(|| real_places.protected_reason(&resolved))
        };
        if self.protected_reason(path).is_some() || (resolved != path && link().is_some()) {
            return WriteCheck::Scope(format!("protected:{path}"));
        }
        if !in_workspace(path) {
            return WriteCheck::Scope(format!("outside:{path}"));
        }
        WriteCheck::Scope(format!("edit:{}", platform.dirname(path)))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::paths::tests::platform;
    use super::*;
    use ot_golden::check_plain;
    use serde_json::Value;

    fn places(v: Option<&Value>) -> Option<Places> {
        let v = v?;
        let text = |key: &str| v[key].as_str().map(str::to_owned);
        Some(Places {
            home: text("home")?,
            data: text("data")?,
            platform: platform(v.get("platform")),
        })
    }

    fn text(v: &Value) -> &str {
        v.as_str().unwrap()
    }

    #[test]
    fn as_before() {
        let module = "core/fs/path-safety";
        check_plain(module, "isUncPath", |a| is_unc(text(&a[0])).into());
        check_plain(module, "suspiciousWindowsPath", |a| {
            let short = a.get(2).is_none_or(|o| o["shortNames"] != false);
            suspicious(text(&a[0]), platform(a.get(1)), short).into()
        });
        check_plain(module, "isSensitiveScope", |a| {
            a.first()
                .and_then(Value::as_str)
                .is_some_and(is_sensitive_scope)
                .into()
        });
        check_plain(module, "namesProtected", |a| names_protected(text(&a[0])).into());
        // Those recorded with the folders they ran against; the others used the machine's own.
        for (name, f) in [
            (
                "secretReason",
                (|p: &Places, path: &str| p.secret_reason(path).into()) as fn(&Places, &str) -> Value,
            ),
            ("isSecretDir", |p, path| p.is_secret_dir(path).into()),
            ("protectedWriteReason", |p, path| p.protected_reason(path).into()),
            ("readScope", |p, path| p.read_scope(path, str::to_owned).into()),
        ] {
            for case in ot_golden::calls(module, name) {
                if let Some(places) = places(case.args.get(1)) {
                    let want = ot_golden::plain(&case.outcome.unwrap());
                    assert_eq!(f(&places, text(&case.args[0])), want, "{name} {:?}", case.args);
                }
            }
        }
    }

    fn windows() -> Places {
        Places {
            home: r"C:\Users\ban".into(),
            data: r"C:\Users\ban\.opentrading".into(),
            platform: Platform::Windows,
        }
    }

    fn linux() -> Places {
        Places {
            home: "/home/ban".into(),
            data: "/home/ban/.opentrading".into(),
            platform: Platform::Linux,
        }
    }

    #[test]
    fn where_a_write_may_go() {
        let check = |places: &Places, path: &str| {
            let inside = |p: &str| {
                p.starts_with("/home/ban/du-an")
                    || p.starts_with(r"D:\Dau-tu")
                    || p.starts_with("/home/ban/.opentrading/workspace")
            };
            match places.write_check(path, str::to_owned, inside, |p| p.starts_with("/tmp/ot/")) {
                WriteCheck::Scope(scope) => scope.split(':').next().unwrap_or_default().to_owned(),
                WriteCheck::Block(_) => "block".into(),
            }
        };
        for (path, scope) in [
            ("/home/ban/du-an/a.md", "edit"),
            ("/home/ban/khac/a.md", "outside"),
            ("/home/ban/du-an/.git/hooks/x", "protected"),
            ("/home/ban/du-an/.env", "protected"),
            ("/home/ban/du-an/.env.example", "edit"),
            ("/home/ban/.opentrading/config.json", "protected"),
            ("/home/ban/.opentrading/workspace/a.md", "edit"),
            ("/home/ban/.opentrading/workspace/.git/a", "protected"),
            ("/home/ban/.config/autostart/x.desktop", "protected"),
            ("/tmp/ot/a/.git/config", "scratch"),
            ("/tmp/ot/key.pem", "protected"),
        ] {
            assert_eq!(check(&linux(), path), scope, "{path}");
        }
        for (path, scope) in [
            (r"D:\Dau-tu\a.md", "edit"),
            (r"\\may\chung\a.md", "block"),
            (r"D:\Dau-tu\a.md:an", "block"),
            (r"D:\Dau-tu\NUL.txt", "block"),
            (r"D:\Dau-tu\PROGRA~1\a", "block"),
            (r"D:\Dau-tu\.GitHub\a.yml", "protected"),
            (
                r"C:\Users\ban\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\a.bat",
                "protected",
            ),
        ] {
            assert_eq!(check(&windows(), path), scope, "{path}");
        }
    }

    #[test]
    fn a_link_to_a_secret_asks() {
        let real = |p: &str| p.replace("/home/ban/du-an/lien-ket", "/home/ban/.ssh");
        assert_eq!(
            linux().read_scope("/home/ban/du-an/lien-ket/x", real).as_deref(),
            Some("secret:/home/ban/du-an/lien-ket/x")
        );
        assert_eq!(linux().read_scope("/home/ban/du-an/x", real), None);
        assert!(
            windows()
                .read_scope(r"C:\Users\ban\.opentrading\auth.json::$DATA", str::to_owned)
                .unwrap()
                .starts_with("odd:")
        );
    }
}
