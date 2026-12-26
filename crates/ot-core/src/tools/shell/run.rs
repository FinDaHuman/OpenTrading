//! Running one shell command: which shell, how output comes back, how a timeout or Esc stops it. Windows uses
//! PowerShell (pwsh, else Windows PowerShell 5.1, which every machine has); elsewhere bash, else sh. The
//! command goes to PowerShell as -EncodedCommand, so quotes and Vietnamese text reach it unchanged, and
//! console output is switched to UTF-8 first.

use super::math::{awk_with_precision, is_math};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ot_base::{js, re};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellKind {
    Pwsh,
    Powershell,
    Bash,
    Sh,
}

impl ShellKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pwsh => "pwsh",
            Self::Powershell => "powershell",
            Self::Bash => "bash",
            Self::Sh => "sh",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::Pwsh, Self::Powershell, Self::Bash, Self::Sh]
            .into_iter()
            .find(|k| k.as_str() == name)
    }

    pub fn is_powershell(self) -> bool {
        matches!(self, Self::Pwsh | Self::Powershell)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shell {
    pub kind: ShellKind,
    pub path: PathBuf,
}

/// The program a name runs, from PATH's absolute entries.
pub fn which(name: &str) -> Option<PathBuf> {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let path = std::env::var_os("PATH")?;
    let mut found = std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&file));
    found.find(|file| is_program(file))
}

#[cfg(unix)]
fn is_program(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(file: &Path) -> bool {
    file.is_file()
}

impl Shell {
    /// The one this machine uses.
    pub fn here() -> &'static Self {
        static HERE: LazyLock<Shell> = LazyLock::new(|| {
            let of = |kind: ShellKind, path| Shell { kind, path };
            if cfg!(windows) {
                return match which("pwsh") {
                    Some(path) => of(ShellKind::Pwsh, path),
                    None => of(
                        ShellKind::Powershell,
                        which("powershell").unwrap_or_else(|| "powershell.exe".into()),
                    ),
                };
            }
            which("bash").map_or_else(
                || of(ShellKind::Sh, "/bin/sh".into()),
                |path| of(ShellKind::Bash, path),
            )
        });
        &HERE
    }

    /// The program and arguments that run `command`.
    pub fn argv(&self, command: &str) -> Vec<String> {
        let path = self.path.to_string_lossy().into_owned();
        if self.kind.is_powershell() {
            let script: Vec<u8> = powershell_script(command)
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            let flags = ["-NoLogo", "-NoProfile", "-NonInteractive", "-EncodedCommand"].map(str::to_owned);
            return [path]
                .into_iter()
                .chain(flags)
                .chain([BASE64_STANDARD.encode(script)])
                .collect();
        }
        // awk's printf may follow LC_NUMERIC (a comma locale prints 1,50): arithmetic runs in the C locale, and
        // `print` keeps a value's digits.
        let command = if is_math(command, self.kind) {
            format!("LC_ALL=C {}", awk_with_precision(command))
        } else {
            command.to_owned()
        };
        vec![path, "-c".into(), command]
    }
}

/// With a redirected stderr, Windows PowerShell writes errors (and progress) as CLIXML, so the command runs in
/// a script block with its error stream merged into stdout and each error record printed as one "ERROR: …"
/// line; progress is off; tables become text at 200 columns. Exit code: the last native program's, else 1
/// after an error.
fn powershell_script(command: &str) -> String {
    let mut lines = vec!["$ProgressPreference='SilentlyContinue';$ErrorActionPreference='Continue'"];
    // Arithmetic prints 1.5, not the user's culture (vi-VN: 1,5 reads as a thousands separator).
    if is_math(command, ShellKind::Powershell) {
        lines.push("[System.Threading.Thread]::CurrentThread.CurrentCulture=[cultureinfo]::InvariantCulture");
    }
    lines.extend([
        "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;$OutputEncoding=[System.Text.Encoding]::UTF8",
        "$__otErr = $false",
        "& {",
        command,
        "} 2>&1 | ForEach-Object { if ($_ -is [System.Management.Automation.ErrorRecord]) { $__otErr = $true; \"ERROR: \" + $_.ToString() } else { $_ } } | Out-String -Stream -Width 200",
        "if ($LASTEXITCODE) { exit $LASTEXITCODE } elseif ($__otErr) { exit 1 }",
    ]);
    lines.join("\n")
}

/// The Python command that really runs on this machine. Found on PATH is not enough: Windows ships `python3`
/// aliases that only open the Microsoft Store, so each candidate must print the answer to a tiny script.
/// `OPENTRADING_PYTHON` (a name, or "none") replaces the check for a host whose commands run in another
/// environment than OpenTrading itself.
pub fn python() -> Option<&'static str> {
    static FOUND: OnceLock<Option<String>> = OnceLock::new();
    let found = FOUND.get_or_init(|| {
        let told = std::env::var("OPENTRADING_PYTHON")
            .ok()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
        if let Some(told) = told {
            return Some(told).filter(|t| t != "none");
        }
        let runs = |name: &&str| {
            let Some(path) = which(name) else { return false };
            let mut child = std::process::Command::new(path);
            child
                .args(["-c", "print(6*7)"])
                .stdin(Stdio::null())
                .stderr(Stdio::null());
            finishes_with(child, Duration::from_secs(5)).is_some_and(|(ok, out)| ok && out.trim() == "42")
        };
        ["python3", "python"]
            .into_iter()
            .find(|name| runs(name))
            .map(str::to_owned)
    });
    found.as_deref()
}

/// Whether a short program succeeded, and what it printed. None when it does not run or takes too long.
pub fn finishes_with(mut command: std::process::Command, limit: Duration) -> Option<(bool, String)> {
    let mut child = command.stdout(Stdio::piped()).spawn().ok()?;
    let deadline = Instant::now() + limit;
    loop {
        if child.try_wait().ok()?.is_some() {
            let out = child.wait_with_output().ok()?;
            return Some((
                out.status.success(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
            ));
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Names that hold keys and tokens stay out of a child's environment: `printenv` would put them in the
/// transcript the model's provider receives.
pub fn is_secret_name(name: &str) -> bool {
    re!("(?i)(API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIALS?)(_|$)|^OPENTRADING_").is_match(name)
}

/// PATH without empty or relative entries: those make the shell look in the working folder, so a bare `ls` or
/// `awk`, which run unasked, would run an `ls` file of a freshly cloned repository.
fn absolute_path_only(path: &str) -> String {
    path.split(':')
        .filter(|entry| entry.starts_with('/'))
        .collect::<Vec<_>>()
        .join(":")
}

/// The environment of a child process.
pub fn child_env() -> Vec<(String, String)> {
    let own = std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
    let mut env: Vec<(String, String)> = own.filter(|(name, _)| !is_secret_name(name)).collect();
    if cfg!(unix) {
        env.iter_mut()
            .filter(|(name, _)| name == "PATH")
            .for_each(|(_, path)| *path = absolute_path_only(path));
    }
    env
}

/// Collected output is capped in memory: past this, the middle is dropped.
const MEMORY_CAP: usize = 4 * 1024 * 1024;
/// A runaway command must not fill the disk.
pub const SPILL_CAP: usize = 64 * 1024 * 1024;

/// The file a long output goes to as it streams.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Saved {
    pub file: PathBuf,
    pub chars: usize,
    /// Stopped at the limit.
    pub cut: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunResult {
    /// stdout and stderr in the order they arrived.
    pub output: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub took: Duration,
    /// Characters dropped from the middle of `output`.
    pub dropped: usize,
    pub saved: Option<Saved>,
}

pub struct RunOptions<'a> {
    pub cwd: &'a str,
    pub timeout: Duration,
    /// Past so many characters, everything goes to this file.
    pub spill: (PathBuf, usize),
    /// Turns the shell's argv into the one started (the sandbox).
    pub wrap: Option<&'a (dyn Fn(Vec<String>) -> Vec<String> + Sync)>,
}

struct Collector {
    /// The first half of the cap as it came, then a rolling tail: a long build log keeps its start and its
    /// end.
    head: String,
    tail: String,
    dropped: usize,
    total: usize,
    after: usize,
    spill: PathBuf,
    sink: Option<File>,
    saved: Option<Saved>,
}

impl Collector {
    fn new((spill, after): (PathBuf, usize)) -> Self {
        Self {
            head: String::new(),
            tail: String::new(),
            dropped: 0,
            total: 0,
            after,
            spill,
            sink: None,
            saved: None,
        }
    }

    fn save(&mut self, text: &str) {
        let (Some(saved), Some(sink)) = (&mut self.saved, &mut self.sink) else {
            return;
        };
        if saved.cut {
            return;
        }
        let part = js::head(text, SPILL_CAP - saved.chars);
        if sink.write_all(part.as_bytes()).is_err() {
            (self.saved, self.sink) = (None, None);
            return;
        }
        saved.chars += js::len(part);
        saved.cut = part.len() < text.len();
    }

    fn add(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n");
        let before = self.total;
        self.total += js::len(&text);
        // Opens once output passes the limit, well before anything is dropped, with all that came so far.
        if before <= self.after && self.total > self.after {
            let open = || {
                fs::create_dir_all(self.spill.parent()?).ok()?;
                File::create(&self.spill).ok()
            };
            if let Some(file) = open() {
                self.sink = Some(file);
                self.saved = Some(Saved {
                    file: self.spill.clone(),
                    chars: 0,
                    cut: false,
                });
                let sofar = format!("{}{}", self.head, self.tail);
                self.save(&sofar);
            }
        }
        self.save(&text);
        let half = MEMORY_CAP / 2;
        let first = &text[..text.floor_char_boundary(half.saturating_sub(self.head.len()))];
        self.head += first;
        self.tail += &text[first.len()..];
        if self.tail.len() > half {
            let gone = self.tail.ceil_char_boundary(self.tail.len() - half);
            self.dropped += js::len(&self.tail[..gone]);
            self.tail.drain(..gone);
        }
    }

    fn output(&self) -> String {
        let (head, tail) = (&self.head, &self.tail);
        let all = if self.dropped > 0 {
            format!(
                "{head}\n[... {} characters dropped from the middle ...]\n{tail}",
                self.dropped
            )
        } else {
            format!("{head}{tail}")
        };
        // A \r\n split across two chunks is joined here.
        all.replace("\r\n", "\n")
    }
}

/// Sends what a pipe carries as text, a character split between two reads kept whole.
async fn pump(mut pipe: impl AsyncRead + Unpin, send: mpsc::Sender<String>) {
    let mut bytes = Vec::with_capacity(64 * 1024);
    while let Ok(n) = pipe.read_buf(&mut bytes).await {
        let whole = match std::str::from_utf8(&bytes) {
            Err(e) if n > 0 && e.error_len().is_none() => e.valid_up_to(),
            _ => bytes.len(),
        };
        let text = String::from_utf8_lossy(&bytes[..whole]).into_owned();
        bytes.drain(..whole);
        if (!text.is_empty() && send.send(text).await.is_err()) || n == 0 {
            return;
        }
    }
}

/// Stops a process and everything it started.
fn kill_tree(pid: u32) {
    #[cfg(unix)]
    {
        use rustix::process::{Pid, Signal, kill_process_group};
        let Some(group) = Pid::from_raw(pid as i32) else {
            return;
        };
        let _ = kill_process_group(group, Signal::TERM);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1500));
            let _ = kill_process_group(group, Signal::KILL);
        });
    }
    #[cfg(not(unix))]
    {
        let mut kill = std::process::Command::new("taskkill");
        let _ = kill
            .args(["/pid", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// Kills the tree when the wait ends early: at the timeout, or when the turn stops and drops the call.
struct Tree(Option<u32>);

impl Drop for Tree {
    fn drop(&mut self) {
        if let Some(pid) = self.0.take() {
            kill_tree(pid);
        }
    }
}

pub async fn run(shell: &Shell, command: &str, options: RunOptions<'_>) -> Result<RunResult, String> {
    let started = Instant::now();
    let argv = shell.argv(command);
    let argv = options
        .wrap
        .map_or_else(|| argv.clone(), |wrap| wrap(argv.clone()));
    let mut child = Command::new(&argv[0]);
    child
        .args(&argv[1..])
        .current_dir(options.cwd)
        .env_clear()
        .envs(child_env())
        // Python prints Vietnamese as UTF-8 even on a Windows console code page.
        .envs([("PYTHONIOENCODING", "utf-8"), ("PYTHONUTF8", "1")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Its own group, so that stopping it stops its children too.
    #[cfg(unix)]
    child.process_group(0);
    #[cfg(windows)]
    child.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = child
        .spawn()
        .map_err(|e| format!("Could not start {}: {e}", argv[0]))?;
    let mut tree = Tree(child.id());
    let (send, mut chunks) = mpsc::channel(64);
    if let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) {
        tokio::spawn(pump(out, send.clone()));
        tokio::spawn(pump(err, send));
    }
    let mut collected = Collector::new(options.spill);
    let mut timed_out = false;
    let deadline = tokio::time::sleep(options.timeout);
    tokio::pin!(deadline);
    let mut exit = None;
    loop {
        tokio::select! {
            chunk = chunks.recv() => match chunk {
                Some(text) => collected.add(&text),
                None => break,
            },
            () = &mut deadline => {
                // Once more after the kill: something may hold the pipes open for good.
                if timed_out {
                    break;
                }
                timed_out = true;
                drop(std::mem::replace(&mut tree, Tree(None)));
                deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(3));
            }
        }
    }
    let status = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
    if let Ok(Ok(status)) = status {
        exit = status.code();
        tree.0 = None;
    }
    Ok(RunResult {
        output: collected.output(),
        exit_code: exit,
        timed_out,
        took: started.elapsed(),
        dropped: collected.dropped,
        saved: collected.saved,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/tools/shell/run";
        check_plain(module, "absolutePathOnly", |a| {
            absolute_path_only(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "childEnv", |a| {
            let mut env = a[0].as_object().unwrap().clone();
            env.retain(|name, _| !is_secret_name(name));
            env.into()
        });
        check_plain(module, "shellArgs", |a| {
            let kind = ShellKind::parse(a[0]["kind"].as_str().unwrap()).unwrap();
            json!(
                Shell {
                    kind,
                    path: a[0]["path"].as_str().unwrap().into()
                }
                .argv(a[1].as_str().unwrap())
            )
        });
    }

    #[cfg(unix)]
    async fn sh(command: &str, timeout: u64, after: usize) -> RunResult {
        let dir = tempfile::tempdir().unwrap();
        let spill = (dir.path().join("out/a.txt"), after);
        let options = RunOptions {
            cwd: "/",
            timeout: Duration::from_millis(timeout),
            spill,
            wrap: None,
        };
        let mut result = run(Shell::here(), command, options).await.unwrap();
        if let Some(saved) = &mut result.saved {
            assert_eq!(js::len(&fs::read_to_string(&saved.file).unwrap()), saved.chars);
        }
        result
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn output_and_exit_code() {
        let got = sh("echo một; echo hai >&2; printf 'a\\r\\nb'; exit 3", 9000, 1000).await;
        assert_eq!((got.exit_code, got.timed_out), (Some(3), false));
        assert!(got.output.contains("một\n") && got.output.contains("hai\n") && got.output.contains("a\nb"));
        assert_eq!(
            sh("awk 'BEGIN{print 2.5e12/3}'", 9000, 1000).await.output,
            "833333333333.333\n"
        );
        let long = sh("for i in $(seq 3000); do echo dòng $i; done", 9000, 1000).await;
        assert!(long.saved.unwrap().chars > 20_000 && long.dropped == 0);
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn a_timeout_stops_the_children_too() {
        let mark = format!("{}", 7_000 + std::process::id() % 1000);
        let got = sh(&format!("sleep {mark} & echo rồi; sleep {mark}"), 300, 1000).await;
        assert!(got.timed_out && got.output == "rồi\n" && got.took < Duration::from_secs(3));
        tokio::time::sleep(Duration::from_millis(200)).await;
        let left = sh(
            &format!("pgrep -f 'sleep [{}]{}' || echo sạch", &mark[..1], &mark[1..]),
            9000,
            1000,
        )
        .await;
        assert_eq!(left.output, "sạch\n");
    }

    #[test]
    fn a_huge_output_keeps_both_ends() {
        let mut all = Collector::new((PathBuf::from("/khong/co/a"), usize::MAX));
        all.add("ĐẦU");
        (0..60).for_each(|_| all.add(&"ă".repeat(50_000)));
        all.add("CUỐI");
        let text = all.output();
        assert!(text.starts_with("ĐẦU") && text.ends_with("CUỐI") && text.len() < MEMORY_CAP + 100);
        assert_eq!(all.dropped + js::len(&all.head) + js::len(&all.tail), 3_000_007);
    }
}
