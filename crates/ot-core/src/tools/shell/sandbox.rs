//! Optional sandbox for the shell tool (config `shell.sandbox`, flag `--sandbox`). With it on, every command
//! runs with no network and may write only in the workspace and the temp folder; OpenTrading's own data folder
//! stays read-only even when it sits inside one of those. Permission prompts are unchanged: this is a second
//! wall, not a reason to ask less.
//!
//! - Linux: bubblewrap. macOS: `sandbox-exec` with a Seatbelt profile; the folders are parameters, never pasted
//!   into the profile text. Windows: no isolation, and the user is warned.
//!
//! Fails closed: on Linux and macOS, a sandbox that is on but cannot run stops every shell command with an
//! error. Reads are not restricted, and the file tools, MCP and web tools are not sandboxed.

use super::run::which;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sandbox {
    Ready {
        tool: &'static str,
        path: PathBuf,
    },
    /// The tool is not installed.
    Missing {
        tool: &'static str,
    },
    /// Installed but a trial run failed (no unprivileged user namespaces, AppArmor).
    Broken {
        tool: &'static str,
        detail: String,
    },
    /// No sandbox on this system: commands run without isolation.
    Unsupported,
}

const BWRAP: &str = "bwrap";
const SEATBELT: &str = "sandbox-exec";

/// `/run` is an empty folder: a new network namespace does not stop `connect()` on a socket file, and `/run`
/// holds the ones that reach outside (the Docker socket, the D-Bus and systemd user buses).
const BWRAP_BASE: [&str; 13] = [
    "--ro-bind",
    "/",
    "/",
    "--dev",
    "/dev",
    "--proc",
    "/proc",
    "--tmpfs",
    "/run",
    "--unshare-net",
    "--unshare-pid",
    "--unshare-ipc",
    "--die-with-parent",
];

fn trial(tool: &'static str, path: PathBuf, args: &[&str]) -> Sandbox {
    let mut run = Command::new(&path);
    run.args(args)
        .args(["/bin/sh", "-c", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    match run.output() {
        Ok(out) if out.status.success() => Sandbox::Ready { tool, path },
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let detail = stderr
                .trim()
                .lines()
                .next()
                .map_or_else(|| out.status.to_string(), str::to_owned);
            Sandbox::Broken { tool, detail }
        }
        Err(e) => Sandbox::Broken {
            tool,
            detail: e.to_string(),
        },
    }
}

impl Sandbox {
    /// Whether it can run on this machine; checked once, by a trial run.
    pub fn here() -> &'static Self {
        static HERE: OnceLock<Sandbox> = OnceLock::new();
        HERE.get_or_init(|| {
            if cfg!(target_os = "linux") {
                let args: Vec<&str> = BWRAP_BASE.into_iter().chain(["--"]).collect();
                return which(BWRAP).map_or(Self::Missing { tool: BWRAP }, |path| trial(BWRAP, path, &args));
            }
            if cfg!(target_os = "macos") {
                let path = PathBuf::from("/usr/bin/sandbox-exec");
                let profile = ["-p", "(version 1)(allow default)"];
                return if path.exists() {
                    trial(SEATBELT, path, &profile)
                } else {
                    Self::Missing { tool: SEATBELT }
                };
            }
            Self::Unsupported
        })
    }

    /// The argv that runs `argv` inside. The error is for the model: the command does not run.
    pub fn wrap(&self, plan: &Plan, argv: Vec<String>, cwd: &str) -> Result<Vec<String>, String> {
        let why = match self {
            Self::Unsupported => return Ok(argv),
            Self::Ready { tool, path } => {
                let args = if *tool == BWRAP {
                    plan.bwrap(cwd)
                } else {
                    plan.seatbelt()
                };
                return Ok([path.to_string_lossy().into_owned()]
                    .into_iter()
                    .chain(args)
                    .chain(argv)
                    .collect());
            }
            Self::Missing { tool } => format!("{tool} is not installed"),
            Self::Broken { tool, detail } => format!("{tool} cannot run here ({detail})"),
        };
        Err(format!(
            "The command did not run: the shell sandbox is on but {why}. No shell command can run until the user fixes the sandbox or turns it off; tell the user, do not retry."
        ))
    }

    /// The sentence the shell's description gets.
    pub fn description(&self) -> &'static str {
        if *self == Self::Unsupported {
            ""
        } else {
            "Commands run in a sandbox: no network, and files can be written only in the workspace and the temp folder, so downloads and package installs fail. "
        }
    }

    /// What the user is told when the session starts, and whether it is a warning: commands run without
    /// isolation, or not at all.
    pub fn notice(&self) -> (bool, String) {
        let (tool, why) = match self {
            Self::Unsupported => return (true, "Sandbox shell đang bật nhưng Windows chưa có cách ly: lệnh shell vẫn chạy thẳng trên máy, có mạng và ghi được mọi nơi bạn ghi được.".into()),
            Self::Ready { .. } => return (false, "Sandbox shell bật: lệnh shell không có mạng, chỉ ghi được trong workspace và thư mục tạm.".into()),
            Self::Missing { tool } => (tool, None),
            Self::Broken { tool, detail } => (tool, Some(detail)),
        };
        let fix = if *tool == BWRAP {
            "Cài bubblewrap (vd. sudo apt install bubblewrap)"
        } else {
            "Cần /usr/bin/sandbox-exec của macOS"
        };
        let why = why.map_or_else(
            || format!("không tìm thấy {tool}. {fix}"),
            |detail| {
                format!(
                    "{tool} không chạy được ở đây ({detail}); máy hoặc container có thể chặn user namespace"
                )
            },
        );
        (
            true,
            format!(
                "Sandbox shell đang bật nhưng {why}. Mọi lệnh shell (kể cả phép tính) sẽ bị từ chối cho tới khi sửa hoặc tắt shell.sandbox."
            ),
        )
    }
}

/// Said with `--yolo` when the sandbox is off: nothing asks before a command runs.
pub fn recommendation() -> Option<&'static str> {
    cfg!(any(target_os = "linux", target_os = "macos")).then_some("Khuyến nghị: chạy kèm --sandbox (hoặc shell.sandbox: true trong config) để lệnh shell không có mạng và chỉ ghi được trong workspace + thư mục tạm.")
}

/// Folders a command may write to, those over them that stay read-only, and the writable ones inside a
/// read-only one, opened again (`<data>/workspace` stays writable while the config next to it does not).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    writable: Vec<String>,
    read_only: Vec<String>,
    reopened: Vec<String>,
}

/// Existing folders, links resolved, without repeats: bwrap refuses a source that does not exist.
fn real_dirs(dirs: impl IntoIterator<Item = PathBuf>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for dir in dirs.into_iter().filter_map(|dir| dir.canonicalize().ok()) {
        let dir = dir.to_string_lossy().into_owned();
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

fn seatbelt_profile(writable: usize, read_only: usize, reopened: usize) -> String {
    let paths = |prefix: &str, n: usize| {
        (0..n)
            .map(|i| format!("(subpath (param \"{prefix}{i}\"))"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut lines = vec![
        "(version 1)".to_owned(),
        "(allow default)".into(),
        "(deny network*)".into(),
        "(deny file-write*)".into(),
        format!(
            "(allow file-write* {} (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/dtracehelper\") (regex #\"^/dev/tty\") (regex #\"^/dev/fd/\"))",
            paths("W", writable)
        ),
    ];
    // The last matching rule wins.
    if read_only > 0 {
        lines.push(format!("(deny file-write* {})", paths("R", read_only)));
    }
    if reopened > 0 {
        lines.push(format!("(allow file-write* {})", paths("O", reopened)));
    }
    lines.join("\n")
}

impl Plan {
    pub fn new(
        writable: impl IntoIterator<Item = PathBuf>,
        read_only: impl IntoIterator<Item = PathBuf>,
    ) -> Self {
        let (writable, read_only) = (real_dirs(writable), real_dirs(read_only));
        let inside = |dir: &&String| {
            read_only
                .iter()
                .any(|root| *dir != root && Path::new(dir).starts_with(root))
        };
        Self {
            reopened: writable.iter().filter(inside).cloned().collect(),
            writable,
            read_only,
        }
    }

    fn bwrap(&self, cwd: &str) -> Vec<String> {
        let mut out: Vec<String> = BWRAP_BASE.map(str::to_owned).into();
        let mut add =
            |flag: &str, dirs: &[&str]| out.extend([flag].iter().chain(dirs).map(|s| (*s).to_owned()));
        // `/var/run` when it is a folder of its own instead of the usual link to `/run`.
        if Path::new("/var/run")
            .canonicalize()
            .is_ok_and(|real| real != Path::new("/run"))
        {
            add("--tmpfs", &["/var/run"]);
        }
        self.writable.iter().for_each(|dir| add("--bind", &[dir, dir]));
        // The X server's sockets in a writable temp folder: a window client can type into other windows.
        for dir in &self.writable {
            let sockets = Path::new(dir).join(".X11-unix");
            if sockets.exists() {
                add("--tmpfs", &[&sockets.to_string_lossy()]);
            }
        }
        self.read_only
            .iter()
            .for_each(|dir| add("--ro-bind", &[dir, dir]));
        self.reopened.iter().for_each(|dir| add("--bind", &[dir, dir]));
        add("--chdir", &[cwd, "--"]);
        out
    }

    fn seatbelt(&self) -> Vec<String> {
        let profile = seatbelt_profile(self.writable.len(), self.read_only.len(), self.reopened.len());
        let mut out = vec!["-p".to_owned(), profile];
        for (prefix, dirs) in [
            ("W", &self.writable),
            ("R", &self.read_only),
            ("O", &self.reopened),
        ] {
            out.extend(
                dirs.iter()
                    .enumerate()
                    .flat_map(|(i, dir)| ["-D".to_owned(), format!("{prefix}{i}={dir}")]),
            );
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain, plain};
    use serde_json::{Value, json};

    fn sandbox(v: &Value) -> Sandbox {
        let tool = if v["tool"] == SEATBELT { SEATBELT } else { BWRAP };
        match v["kind"].as_str().unwrap() {
            "ready" => Sandbox::Ready {
                tool,
                path: v["path"].as_str().unwrap().into(),
            },
            "missing" => Sandbox::Missing { tool },
            "broken" => Sandbox::Broken {
                tool,
                detail: v["detail"].as_str().unwrap().into(),
            },
            _ => Sandbox::Unsupported,
        }
    }

    #[test]
    fn as_before() {
        let module = "core/tools/shell/sandbox";
        check_plain(module, "seatbeltProfile", |a| {
            let n = |i: usize| a[i].as_u64().unwrap() as usize;
            seatbelt_profile(n(0), n(1), n(2)).into()
        });
        for case in calls(module, "sandboxNotice") {
            let args = plain(&case.args.into());
            if args[0] == true && args[1].is_object() {
                let (warning, text) = sandbox(&args[1]).notice();
                assert_eq!(
                    json!({ "level": if warning { "warning" } else { "info" }, "text": text }),
                    plain(&case.outcome.unwrap())
                );
            }
        }
        check_plain(module, "sandboxDescription", |a| {
            Some(sandbox(&a[1]).description())
                .filter(|d| !d.is_empty())
                .into()
        });
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_data_folder_stays_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().canonicalize().unwrap();
        let (data, own) = (real.join("data"), real.join("data/workspace"));
        std::fs::create_dir_all(&own).unwrap();
        let plan = Plan::new([real.clone(), own.clone(), real.join("khong-co")], [data.clone()]);
        let args = plan.bwrap("/w").join(" ");
        let at = |text: String| args.find(&text).unwrap();
        let (data, own) = (data.display(), own.display());
        assert!(at(format!("--ro-bind {data} {data}")) < args.rfind(&format!("--bind {own} {own}")).unwrap());
        assert!(args.ends_with("--chdir /w --"));
        let missing = Sandbox::Missing { tool: BWRAP };
        assert!(
            missing
                .wrap(&plan, vec!["sh".into()], "/")
                .unwrap_err()
                .contains("bwrap is not installed")
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_sandboxed_command_cannot_write_outside() {
        // Only where bubblewrap works: CI installs it.
        let sandbox = Sandbox::here();
        if !matches!(sandbox, Sandbox::Ready { .. }) {
            assert!(std::env::var_os("OT_REQUIRE_BWRAP").is_none(), "{sandbox:?}");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (own, other) = (dir.path().join("own"), dir.path().join("other"));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let plan = Plan::new([own.clone()], []);
        let script = format!(
            "echo 1 > {}/a; echo 1 > {}/a; cat /proc/net/dev | wc -l",
            own.display(),
            other.display()
        );
        let argv = sandbox
            .wrap(&plan, vec!["/bin/sh".into(), "-c".into(), script], "/")
            .unwrap();
        let out = Command::new(&argv[0]).args(&argv[1..]).output().unwrap();
        assert!(own.join("a").exists() && !other.join("a").exists(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "3");
    }
}
