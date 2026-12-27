//! What the permission gate needs to know about a shell command before it runs, by looking at the text only: best
//! effort, there is no shell parser. The plan relies on the user, or the classifier, for what this misses.
//!
//! - whether it is one simple command (no chaining, pipes, redirection, substitution), so a rule "always allow
//!   `git status …`" can never match `git status; Remove-Item …`;
//! - its prefix for such rules;
//! - whether it starts an interpreter: never offered "always";
//! - a recursive delete aimed at a drive root, home, a system folder or the workspace root: never runs;
//! - whether it names a key file or OpenTrading's own config: asked every time.

use crate::fs::safety::names_protected;
use ot_base::{look, re};

/// Programs that run arbitrary code from their arguments.
const INTERPRETERS: &str = "python python3 python2 py node deno bun bunx npx tsx ts-node ruby perl php lua rscript bash sh zsh fish pwsh powershell cmd wsl env sudo su runas xargs eval exec ssh iex invoke-expression invoke-command icm start-process saps start start-job add-type new-object uv uvx pipx conda";

/// Commands that change or delete files, processes, settings or remote state: approving one covers only that
/// exact command, never its prefix.
const MUTATING: &str = "rm rmdir rd del erase remove-item ri mv move move-item mi cp copy copy-item cpi xcopy robocopy ren rename rename-item rni set-content sc add-content ac out-file clear-content clc new-item ni tee tee-object truncate dd sed chmod chown icacls takeown attrib set-acl set-itemproperty sp new-itemproperty remove-itemproperty reg setx stop-process kill taskkill pkill killall shutdown restart-computer stop-computer format format-volume diskpart set-executionpolicy curl wget invoke-webrequest iwr invoke-restmethod irm scp rsync ftp mklink new-psdrive";

/// Second words that make a git or package-manager command change something.
const MUTATING_SUB: [(&str, &str); 11] = [
    (
        "git",
        "push reset clean checkout switch restore rebase merge commit rm mv am apply cherry-pick revert stash tag branch remote config submodule gc prune filter-branch update-ref pull fetch clone init worktree",
    ),
    (
        "npm",
        "install i add uninstall remove rm update publish ci link exec run init",
    ),
    ("pnpm", "install i add remove update publish exec run dlx"),
    ("yarn", "install add remove upgrade publish run dlx"),
    ("pip", "install uninstall download"),
    ("pip3", "install uninstall download"),
    ("winget", "install uninstall upgrade import"),
    ("choco", "install uninstall upgrade"),
    (
        "docker",
        "run rm rmi stop kill exec build push pull compose system volume network",
    ),
    ("gh", "pr issue release repo api gist workflow secret auth"),
    (
        "kubectl",
        "apply delete create edit patch scale exec drain replace rollout",
    ),
];

/// Programs that only list or print state, whatever their arguments (but see [`is_read_only`]).
const LISTERS: &str = "ls dir gci get-childitem pwd get-location where which get-command gcm whoami hostname get-process gps ps tasklist";

/// Second words that make these programs only read.
const READ_SUB: [(&str, &str); 5] = [
    (
        "git",
        "status log diff show blame rev-parse ls-files shortlog describe",
    ),
    ("pip", "list show freeze"),
    ("pip3", "list show freeze"),
    ("conda", "list info"),
    ("npm", "ls list"),
];

/// Programs whose `--version` is a plain read.
const VERSIONED: &str =
    "python python3 py node bun deno npm pnpm yarn pip pip3 uv conda git dotnet java go cargo rustc gh";

/// Names of key files, OpenTrading's own data and login autostart, wherever they appear in a command.
const SENSITIVE: &str = r#"(?i)(auth\.json|mcp-auth\.json|\.opentrading\b|[\\/]\.ssh\b|^\.ssh\b|\s\.ssh\b|\.aws[\\/]|\.git-credentials|\.netrc|id_rsa|id_ed25519|\.pem\b|(^|[\s\\/"'])\.env(\.[a-z]+)?\b|\$profile\b|start menu[\\/]programs[\\/]startup|currentversion[\\/]run|crontab|\.bashrc|\.zshrc|\.profile\b|launchagents|user data[\\/]default|register-scheduledtask|schtasks|new-service|set-mppreference|executionpolicy\s+bypass)"#;

fn listed(list: &str, word: &str) -> bool {
    !word.is_empty() && list.split(' ').any(|w| w == word)
}

fn sub(table: &[(&str, &str)], program: &str, word: Option<&String>) -> bool {
    let word = word.map(|w| w.to_lowercase()).unwrap_or_default();
    table
        .iter()
        .any(|(name, words)| *name == program && listed(words, &word))
}

/// Nothing that chains, pipes, redirects or substitutes.
fn is_simple(command: &str) -> bool {
    !command.trim().is_empty() && !re!(r"[;&|<>`\n\r]|\$\(|@\(|\$\{").is_match(command)
}

/// Words of a simple command, quotes removed: good enough for prefixes and targets.
fn words(command: &str) -> Vec<String> {
    let word = re!(r#""([^"]*)"|'([^']*)'|(\S+)"#);
    word.captures_iter(command)
        .filter_map(|m| m.iter().skip(1).flatten().next().map(|w| w.as_str().to_owned()))
        .collect()
}

/// A program's name: no folder, no extension, lower case.
fn bare(word: &str) -> String {
    let word = word.to_lowercase();
    let word = word.rsplit(['/', '\\']).next().unwrap_or_default();
    re!(r"\.(exe|cmd|bat|ps1)$").replace(word, "").into_owned()
}

/// How many words make a command's identity (`git status`, `npm run build`).
fn arity(first: &str, two: &str) -> usize {
    match two {
        "npm run" | "pnpm run" | "yarn run" | "bun run" | "uv pip" | "docker compose" => return 3,
        _ => {}
    }
    match first {
        "gh" => 3,
        "git" | "npm" | "pnpm" | "yarn" | "bun" | "pip" | "pip3" | "uv" | "conda" | "docker" | "kubectl"
        | "cargo" | "go" | "dotnet" | "winget" | "choco" => 2,
        _ => 1,
    }
}

/// `git status` for `git status -s`: the prefix a longer approval may cover. None (this exact command only)
/// when the command is not simple, changes something, or puts an option inside the prefix
/// (`git -c core.hooksPath=x status` runs code through config).
pub fn command_prefix(command: &str) -> Option<String> {
    let w = words(command);
    // `./my\ script.sh` has no name this can read: an empty prefix would cover every other command like it.
    let first = Some(bare(w.first().filter(|_| is_simple(command))?)).filter(|f| !f.is_empty())?;
    if listed(MUTATING, &first) || sub(&MUTATING_SUB, &first, w.get(1)) {
        return None;
    }
    let two = w.get(1).map_or_else(
        || first.clone(),
        |second| format!("{first} {}", second.to_lowercase()),
    );
    let rest: Vec<String> = w
        .iter()
        .take(arity(&first, &two))
        .skip(1)
        .map(|w| w.to_lowercase())
        .collect();
    if rest.iter().any(|w| w.starts_with(['-', '/'])) {
        return None;
    }
    Some(std::iter::once(first).chain(rest).collect::<Vec<_>>().join(" "))
}

/// One simple command that only lists or prints state: ▸▸ runs it without asking the classifier. Anything
/// chained, redirected, naming a key file or reading file contents is not one.
pub fn is_read_only(command: &str) -> bool {
    let w = words(command);
    let Some(first) = w
        .first()
        .filter(|_| is_simple(command) && mentions_sensitive(command).is_none())
    else {
        return false;
    };
    let (first, rest) = (bare(first), &w[1..]);
    // Arguments that turn a read into something else: git writing a file or running a configured program, a
    // PowerShell drive other than a disk (`env:` prints API keys, `HKLM:` the registry).
    let other = re!(r"(?i)^(--output|--ext-diff|--textconv|-o$)|^[a-z]{2,}:");
    if rest.iter().any(|a| other.is_match(a)) {
        return false;
    }
    let version = rest.len() == 1 && matches!(rest[0].as_str(), "--version" | "-V" | "version");
    listed(LISTERS, &first) || sub(&READ_SUB, &first, rest.first()) || (version && listed(VERSIONED, &first))
}

/// The command starts an interpreter or a wrapper that runs other commands.
pub fn starts_interpreter(command: &str) -> bool {
    let command = re!(r"^&\s*").replace(command.trim(), "");
    words(&command)
        .first()
        .is_some_and(|w| listed(INTERPRETERS, &bare(w)))
}

/// The commands a shell would run.
fn segments(command: &str) -> Vec<&str> {
    let parts = re!(r"\r?\n|;|&&|\|\||\|").split(command);
    parts.map(str::trim).filter(|s| !s.is_empty()).collect()
}

/// A target that names the filesystem root, a drive, home, a top-level folder, a workspace root or
/// everything.
fn critical_target(raw: &str, roots: &[String]) -> bool {
    let t = raw.strip_prefix(['"', '\'']).unwrap_or(raw);
    let t = t.strip_suffix(['"', '\'']).unwrap_or(t);
    let t = re!(r"[\\/]+\*?$").replace(t, "");
    let t = t.strip_suffix('*').unwrap_or(&t);
    let norm = |p: &str| p.trim_end_matches(['/', '\\']).replace('\\', "/").to_lowercase();
    matches!(t, "" | "*" | "." | ".." | "~" | "/")
        || re!(r"(?i)^(\$home|\$env:userprofile|\$env:homedrive|%userprofile%|%homedrive%|\$\{?home\}?|~[\\/]?)$").is_match(t)
        || re!(r"(?i)^[a-z]:$").is_match(t)
        // A direct child of a root: C:\Windows, /usr, /home…
        || re!(r"(?i)^([a-z]:)?[\\/][^\\/]+$").is_match(t)
        || roots.iter().any(|root| norm(root) == norm(t))
}

/// Why this command must never run. `roots`: home and the workspace folders.
pub fn critical_delete(command: &str, roots: &[String]) -> Option<String> {
    for segment in segments(command) {
        // `cmd /c rd /s …`, `& rm -rf …`: look at the command being wrapped.
        let segment = re!(r"(?i)^(?:&\s*|cmd(?:\.exe)?\s+/[ck]\s+)+").replace(segment, "");
        if !re!(r"(?i)^(?:sudo\s+)?(?:rm|rmdir|rd|del|erase|remove-item|ri)(?-u:\b)").is_match(&segment) {
            continue;
        }
        let w = words(&segment);
        let recursive = re!(r"(?i)^(?:-[a-z]*r[a-z]*|--recursive|/s)$");
        // Remove-Item takes a bare * or a path ending in \* as recursive enough on its own.
        let remove_item = w
            .first()
            .is_some_and(|f| re!("(?i)^(remove-item|ri)$").is_match(f));
        if !remove_item && !w.iter().skip(1).any(|a| recursive.is_match(a)) {
            continue;
        }
        let target = |a: &&String| {
            !a.starts_with('-') && !re!("(?i)^/[a-z]$").is_match(a) && critical_target(a, roots)
        };
        if let Some(hit) = w.iter().skip(1).find(target) {
            return Some(format!(
                "a recursive delete aimed at \"{hit}\" (a root folder, drive, home, system folder or the workspace root)"
            ));
        }
    }
    None
}

/// What sensitive name the command mentions.
pub fn mentions_sensitive(command: &str) -> Option<String> {
    if let Some(hit) = look!(SENSITIVE).find_iter(command).next() {
        return Some(hit.trim().to_owned());
    }
    let words = segments(command).into_iter().flat_map(words);
    words
        .into_iter()
        .find_map(|w| names_protected(&w).map(str::to_owned))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        let module = "core/tools/shell/command";
        let text = |a: &[Value]| a[0].as_str().unwrap().to_owned();
        check_plain(module, "isSimpleCommand", |a| is_simple(&text(a)).into());
        check_plain(module, "words", |a| json!(words(&text(a))));
        check_plain(module, "segments", |a| json!(segments(&text(a))));
        check_plain(module, "commandPrefix", |a| command_prefix(&text(a)).into());
        assert_eq!(command_prefix("./my\\ script.sh"), None);
        check_plain(module, "readOnlyCommand", |a| is_read_only(&text(a)).into());
        check_plain(module, "startsInterpreter", |a| {
            starts_interpreter(&text(a)).into()
        });
        check_plain(module, "mentionsSensitive", |a| {
            mentions_sensitive(&text(a)).into()
        });
        check_plain(module, "criticalDelete", |a| {
            critical_delete(
                &text(a),
                &serde_json::from_value::<Vec<String>>(a[1]["roots"].clone()).unwrap(),
            )
            .into()
        });
    }
}
