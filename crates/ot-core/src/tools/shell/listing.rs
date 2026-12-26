//! A shell command that only lists a folder of the workspace, by an exact form: such a command runs without a
//! prompt in every permission mode, like the arithmetic of `math`. Nobody is asked at all, so the set is small
//! and every part is spelled out: `pwd` with no argument, and `ls`/`dir`/`Get-ChildItem` with listed flags and
//! plain paths.
//!
//! What keeps it a listing:
//! - one command: no `;`, `&`, `|`, redirect, line break, substitution;
//! - nothing the shell expands: no `$`, backtick, `~`, `%VAR%`, glob or brace, and no single quotes;
//! - every path, as the shell will resolve it, is one `read_file` may read unasked. A network path is refused:
//!   listing `\\host\share` signs in to that host;
//! - a colon only in a drive: `dir env:` lists the environment, `dir HKLM:` the registry;
//! - only flags from a list: an unknown one asks, so does recursion.
//!
//! git, pip, npm and `--version` are not here on purpose: they run programs that files of the folder can
//! configure.

use super::run::ShellKind;
use crate::fs::paths::Platform;
use ot_base::{js, look, re};

const MAX_CHARS: usize = 1000;
const MAX_PATHS: usize = 8;

/// Where the command would run.
pub struct Place<'a> {
    pub shell: ShellKind,
    pub platform: Platform,
    /// The path the shell will use for what was typed.
    pub resolve: &'a dyn Fn(&str) -> String,
    /// A read of this path needs no approval.
    pub readable: &'a dyn Fn(&str) -> bool,
}

/// The words of the command and whether each was quoted; none when anything is outside the two forms.
fn words(text: &str) -> Option<Vec<(&str, bool)>> {
    // A tilde only inside a Windows 8.3 short name (`RUNNER~1`).
    let expands = |word: &str| look!(r"(?<![\p{L}\p{N}])~|~(?![0-9])").is_match(word);
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            return Some(out);
        }
        let (word, after, quoted) = match rest.strip_prefix('"') {
            Some(inner) => {
                let (word, after) = inner.split_once('"')?;
                (word, after, true)
            }
            None => {
                let end = rest.find([' ', '\t']).unwrap_or(rest.len());
                (&rest[..end], &rest[end..], false)
            }
        };
        // Inside quotes a path may also hold spaces, commas and brackets (`Program Files (x86)`). A quoted
        // word ends at a space: `"a"b` is joined by the shell.
        let plain = if quoted {
            re!(r"^[\p{L}\p{N}._\-\\/: ,()+@~]+$")
        } else {
            re!(r"^[\p{L}\p{N}._\-\\/:=~]+$")
        };
        if !plain.is_match(word) || expands(word) || !(after.is_empty() || after.starts_with([' ', '\t'])) {
            return None;
        }
        out.push((word, quoted));
        rest = after;
    }
}

/// A plain path the caller may list.
fn is_plain_path(word: &str, place: &Place) -> bool {
    let ps = place.shell.is_powershell();
    // bash reads a backslash as an escape: a path that needs one is not plain.
    if !ps && word.contains('\\') {
        return false;
    }
    // A network or device path: refused on the text alone, resolving it would already sign in to that host.
    if re!(r"^[\\/]{2}").is_match(word) {
        return false;
    }
    // Windows drops trailing dots and spaces from each part of a path, and the path check would not.
    if word
        .split(['/', '\\'])
        .any(|part| !matches!(part, "." | "..") && part.ends_with(['.', ' ']))
    {
        return false;
    }
    // Never a PowerShell provider (`env:`), an alternate data stream or a drive-relative path (`C:x`).
    let drive = place.platform == Platform::Windows && re!(r"^[A-Za-z]:[\\/][^:]*$").is_match(word);
    if (word.contains(':') && !drive) || word.starts_with(['-', '=']) {
        return false;
    }
    // PowerShell takes both separators on every system.
    let word = if ps {
        word.replace('\\', "/")
    } else {
        word.to_owned()
    };
    (place.readable)(&(place.resolve)(&word))
}

pub fn is_listing(command: &str, place: &Place) -> bool {
    let text = command.trim();
    if text.is_empty() || js::len(text) > MAX_CHARS {
        return false;
    }
    let Some(all) = words(text) else { return false };
    let Some(((name, false), args)) = all.split_first().map(|(first, args)| (*first, args)) else {
        return false;
    };
    let ps = place.shell.is_powershell();
    // bash on Windows maps `/d/x` to `D:\x`, where the path check reads another folder.
    if !ps && place.platform == Platform::Windows {
        return false;
    }
    // The command's name as typed: `./ls` or `LS` on a POSIX shell is another program.
    let name = if ps { name.to_lowercase() } else { name.to_owned() };
    if name == "pwd" || (ps && matches!(name.as_str(), "gl" | "get-location")) {
        return args.is_empty();
    }
    if !ps {
        let is_flag = |(word, quoted): &&(&str, bool)| !quoted && re!("^-[laAh1trSFd]+$").is_match(word);
        let paths: Vec<_> = args.iter().filter(|arg| !is_flag(arg)).collect();
        return name == "ls"
            && paths.len() <= MAX_PATHS
            && paths.iter().all(|(word, _)| is_plain_path(word, place));
    }
    // Get-ChildItem binds a second word to -Filter: one folder per command.
    if !matches!(name.as_str(), "ls" | "dir" | "gci" | "get-childitem") {
        return false;
    }
    let mut paths = Vec::new();
    let mut args = args.iter();
    while let Some((word, quoted)) = args.next() {
        let flag = if *quoted {
            String::new()
        } else {
            word.to_lowercase()
        };
        match flag.as_str() {
            "-force" | "-name" | "-file" | "-directory" | "-hidden" => {}
            "-path" | "-literalpath" => match args.next() {
                Some((value, _)) => paths.push(*value),
                None => return false,
            },
            // PowerShell reads any other word starting with a dash as a parameter, also in quotes.
            _ => paths.push(*word),
        }
    }
    paths.len() <= 1 && paths.iter().all(|word| is_plain_path(word, place))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listings_of_the_workspace() {
        let check = |shell, platform: Platform, command: &str| {
            let base = if platform == Platform::Windows {
                r"D:\w"
            } else {
                "/w"
            };
            is_listing(
                command,
                &Place {
                    shell,
                    platform,
                    resolve: &|raw| platform.resolve(base, raw),
                    readable: &|path| platform.is_inside(path, base) && !path.contains(".ssh"),
                },
            )
        };
        let bash = |command: &str| check(ShellKind::Bash, Platform::Linux, command);
        for command in ["pwd", "ls", "ls -la con \"báo cáo\"", "ls ../w/a", " ls . "] {
            assert!(bash(command), "{command}");
        }
        for command in [
            "pwd x",
            "ls -R",
            "ls ..",
            "ls /etc",
            "ls $HOME",
            "ls ~",
            "ls *",
            "ls; rm a",
            "ls | sh",
            "ls 'a'",
            "ls \"a\"b",
            "./ls",
            "LS",
            "ls .ssh",
            "ls a\\b",
            "ls //may/x",
            "ls\nrm a",
            "\"ls\"",
            "git status",
        ] {
            assert!(!bash(command), "{command}");
        }
        let ps = |command: &str| check(ShellKind::Powershell, Platform::Windows, command);
        for command in [
            "dir",
            r"Get-ChildItem -Force -Path D:\w\con",
            "gci \"báo cáo (1)\"",
            "gl",
            r"ls .\a",
            r"dir D:\w\RUNNER~1",
        ] {
            assert!(ps(command), "{command}");
        }
        for command in [
            "dir env:",
            "dir HKLM:",
            r"dir \\may\chung",
            r"dir D:\w\a.txt:s",
            "dir a b",
            "dir -Recurse",
            r"dir ..\",
            r"dir C:\",
            r"dir a.. ",
            r"dir a..\b",
            "dir -Path",
            "dir \"-Recurse\"",
        ] {
            assert_eq!(ps(command), false, "{command}");
        }
        assert!(!check(ShellKind::Bash, Platform::Windows, "ls"));
    }
}
