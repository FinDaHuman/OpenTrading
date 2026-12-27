//! `shell`: runs one command on the user's machine (a Python script that crunches a CSV, a converter, git).
//! Every call asks in ‖ and ▸, with per-call scopes:
//! - `cmd:<prefix>` for one simple command: "this session" and "always" cover that prefix, and such a rule never
//!   matches a chained command;
//! - `cmd!<command>` for anything else: only that exact command;
//! - `outside:` (working folder outside the workspace) and `protected:` (names a key file, OpenTrading's
//!   config, login autostart): asked every time.
//!
//! A recursive delete of a drive root, home, a system folder or the workspace never runs. A command that only
//! computes numbers gets `math:`, one that only lists a workspace folder `read:`: both run without a prompt in
//! every mode.

mod command;
mod listing;
mod math;
mod run;
pub mod sandbox;

pub use math::{compute_intent, is_math, is_math_here};
pub use run::{Shell, ShellKind, child_env, finishes_with, is_program, is_secret_name, python, which};

use crate::diff::{DiffKind, DiffLine};
use crate::fs::paths::Platform;
use crate::fs::safety::is_unc;
use crate::fs::workspace::Workspace;
use crate::permission::mode::Mode;
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::tool_schema;
use crate::tools::ToolRegistry;
use crate::tools::def::{ApprovalPreview, Effect, Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use command::{command_prefix, critical_delete, is_read_only, mentions_sensitive, starts_interpreter};
use listing::{Place, is_listing};
use math::{math_hint, rewrite_advice};
use ot_base::{js, re};
use run::{RunOptions, SPILL_CAP};
use sandbox::{Plan, Sandbox};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// How the tool error for arithmetic in a form the grammar does not take starts.
pub const NEAR_MISS: &str = "This command is a calculation but not in the arithmetic-only form";
const DEFAULT_TIMEOUT_MS: u64 = 120_000;
/// A listing of the workspace runs unasked, so it gets a short limit.
const LISTING_TIMEOUT_MS: u64 = 20_000;
const MAX_TIMEOUT_MS: u64 = 600_000;
/// Output beyond this goes to a file the model can page with read_file.
const OUTPUT_CHARS: usize = 30_000;
/// The file tools the description sends the model to instead of a command.
const FILE_TOOLS: [&str; 5] = ["read_file", "glob_files", "grep_files", "write_file", "edit_file"];

struct ShellTool {
    workspace: Arc<Workspace>,
    shell: Shell,
    sandbox: Option<Sandbox>,
}

fn command_of(input: &Value) -> &str {
    input["command"].as_str().unwrap_or_default()
}

/// The tool error for arithmetic the grammar does not take: why, and the form that runs unasked.
fn near_miss(command: &str, shell: ShellKind, workdir: bool) -> Option<String> {
    if workdir && is_math(command, shell) {
        return Some(format!(
            "{NEAR_MISS} because it has a workdir, so it did not run; a calculation needs no folder: call again without workdir and it runs at once, with no approval."
        ));
    }
    let advice = rewrite_advice(compute_intent(command, shell)?, shell);
    let head =
        format!("{NEAR_MISS}, so it did not run; rewritten in that form it runs at once, with no approval.");
    let parts = [head.as_str(), &advice, math_hint(shell)];
    Some(
        parts
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// How to compute in ▸▸▸. Python is named only when it was seen to run: naming it "if the machine has it" sent
/// the model to the Windows Store alias. PowerShell already runs the command, so it is never wrapped again.
fn bypass_math(ps: bool) -> String {
    let short = if ps {
        "Numbers: write PowerShell expressions directly; arrays and foreach work, e.g. `$p = 48.5, 50.2, 51.8; ($p | Measure-Object -Average).Average`; the command already runs in PowerShell, so never wrap it in another `powershell -Command`."
    } else {
        "Numbers: use awk; arrays and loops work, e.g. `awk 'BEGIN{ g = 128.4/112 - 1; printf \"%.15g\\n\", g*100 }'`."
    };
    match python() {
        None => short.into(),
        Some(python) => {
            let or = if ps { "" } else { " or a heredoc" };
            format!(
                "{short} Multi-step calculations or work on a series of numbers can be written in Python: `{python} -c`{or}."
            )
        }
    }
}

/// `present`: the tools the turn has; the description names only those. In ▸▸▸ nothing asks, so a command runs
/// as written, and saying the arithmetic grammar applies kept the model off Python for series work.
fn describe(shell: ShellKind, present: &HashSet<String>, mode: Mode, sandbox: &str) -> String {
    let about = match shell {
        ShellKind::Powershell => "Shell: Windows PowerShell 5.1. There is no && or ||: chain commands with ; or `if ($?) { … }`; read text files with Get-Content -Encoding UTF8; environment variables are $env:NAME; quote paths containing spaces.".into(),
        ShellKind::Pwsh => "Shell: PowerShell 7 (pwsh). Chain commands with ; or &&; environment variables are $env:NAME; quote paths containing spaces.".into(),
        other => format!("Shell: {}. Chain commands with && ; quote paths containing spaces.", other.as_str()),
    };
    let files: Vec<&str> = FILE_TOOLS.into_iter().filter(|t| present.contains(*t)).collect();
    let not_for = if files.is_empty() {
        "Not for commands that wait for keyboard input or run forever (servers).".to_owned()
    } else {
        format!(
            "Not for reading, finding or editing files (use {}), and not for commands that wait for keyboard input or run forever (servers).",
            files.join(", ")
        )
    };
    let how = if mode == Mode::Bypass {
        format!(
            "Commands run immediately as written; nobody approves them. {} Keep all digits in intermediate steps; round only the final result. Write a short description of what the command does.",
            bypass_math(shell.is_powershell())
        )
    } else {
        format!(
            "{} Listing workspace directories (ls, dir, pwd) also runs at once. Any other command needs the user's approval; write a short description so the user knows what it does.",
            math_hint(shell)
        )
    };
    let read_on = if present.contains("read_file") {
        " to read on with read_file"
    } else {
        ""
    };
    format!(
        "Runs one shell command on the user's machine, in the workspace by default; returns the output (stdout and stderr) and the exit code. {about} {sandbox}Use it to run programs: scripts that read data files or draw charts to a file, format conversion, installing libraries the user agreed to. {not_for} {how} Default timeout {}s, max {}s; long output is saved to a file{read_on}.",
        DEFAULT_TIMEOUT_MS / 1000,
        MAX_TIMEOUT_MS / 1000
    )
}

/// `sandbox`: on for the whole session, read once: a command can never turn it off.
pub fn shell(workspace: Arc<Workspace>, sandbox: bool) -> ToolDef {
    let sandbox = sandbox.then(|| Sandbox::here().clone());
    tool(ShellTool {
        workspace,
        shell: Shell::here().clone(),
        sandbox,
    })
}

fn tool(tool: ShellTool) -> ToolDef {
    let kind = tool.shell.kind;
    let tool = Arc::new(tool);
    let calculator = calculator(tool.clone());
    let all = FILE_TOOLS.map(str::to_owned).into();
    let def = ToolDef::new(
        "shell",
        describe(kind, &all, Mode::ReadOnly, ""),
        tool_schema!("shell"),
        Shared(tool),
    );
    ToolDef {
        read_only: false,
        effect: Some(Effect::Shell),
        // Always declared: the model's arithmetic goes through it.
        source: Some(LOCAL_SOURCE.into()),
        // The tool keeps its own time: its timeout kills the whole process tree, not just the wait.
        timeout: Duration::from_millis(MAX_TIMEOUT_MS + 15_000),
        max_output: OUTPUT_CHARS + 2_000,
        read_only_variant: Some(Arc::new(calculator)),
        ..def
    }
}

impl ShellTool {
    fn cwd(&self, input: &Value) -> String {
        let raw = input["workdir"].as_str().filter(|w| !w.is_empty());
        raw.map_or_else(
            || self.workspace.primary.clone(),
            |raw| self.workspace.resolve(raw),
        )
    }

    /// A network working folder: refused by the text alone. Resolving it is already the lookup that can leak
    /// the user's NTLM hash.
    fn network_dir(&self, input: &Value) -> Option<String> {
        let raw = input["workdir"].as_str().filter(|w| !w.is_empty())?;
        let network = |p: &str| {
            re!(r"^[\\/]{2}[?.][\\/]").is_match(p) || (is_unc(p) && (cfg!(windows) || p.starts_with(r"\\")))
        };
        [raw.to_owned(), self.cwd(input)].into_iter().find(|p| network(p))
    }

    fn is_listing(&self, command: &str, cwd: &str) -> bool {
        let ws = &self.workspace;
        // The same answer read_file gives for a path. read_scope first: it refuses a network path before
        // anything resolves it.
        let readable =
            |path: &str| ws.read_scope(path).is_none() && (ws.contains(path) || ws.in_scratch(path));
        let resolve = |raw: &str| Platform::HERE.resolve(cwd, raw);
        is_listing(
            command,
            &Place {
                shell: self.shell.kind,
                platform: Platform::HERE,
                resolve: &resolve,
                readable: &readable,
            },
        )
    }

    /// Writable: the workspace and the temp folder. Read-only on top: OpenTrading's data folder, so a command
    /// can never turn the sandbox off or rewrite permission rules.
    fn plan(&self) -> Plan {
        let ws = &self.workspace;
        let told = std::env::var_os("OPENTRADING_TMPDIR").map(PathBuf::from);
        let writable = ws
            .roots()
            .into_iter()
            .map(PathBuf::from)
            .chain([std::env::temp_dir()])
            .chain(told);
        Plan::new(
            writable.chain(ws.scratch.as_ref().and_then(|s| s.dir())),
            [PathBuf::from(&ws.places.data)],
        )
    }

    async fn run(&self, command: &str, cwd: &str, timeout_ms: u64, call_id: &str) -> Result<String, String> {
        // A listing that ran unasked never needs long, and nobody approved it.
        let timeout_ms = if self.is_listing(command, cwd) {
            LISTING_TIMEOUT_MS
        } else {
            timeout_ms.min(MAX_TIMEOUT_MS)
        };
        // Long output goes to this file as it streams, before the memory cap drops its middle.
        let name = re!("[^0-9A-Za-z_-]").replace_all(call_id, "_");
        let file = Path::new(&self.workspace.places.data)
            .join("tool-output")
            .join(format!("{name}.txt"));
        let plan = self.plan();
        if let Some(sandbox) = &self.sandbox {
            // Fails closed: before anything starts.
            sandbox.wrap(&plan, Vec::new(), cwd)?;
        }
        let wrap = |argv: Vec<String>| match &self.sandbox {
            Some(sandbox) => sandbox.wrap(&plan, argv, cwd).unwrap_or_default(),
            None => argv,
        };
        let timeout = Duration::from_millis(timeout_ms);
        let options = RunOptions {
            cwd,
            timeout,
            spill: (file, OUTPUT_CHARS),
            wrap: Some(&wrap),
        };
        let result = run::run(&self.shell, command, options).await?;
        let status = if result.timed_out {
            format!(
                "stopped after {}s (child processes killed too); raise timeout_ms for longer commands; commands waiting for input cannot run",
                timeout_ms.div_ceil(1000)
            )
        } else {
            format!(
                "exit code {}",
                result
                    .exit_code
                    .map_or_else(|| "?".into(), |code| code.to_string())
            )
        };
        let meta = format!("[{status} · {:.1}s · {cwd}]", result.took.as_secs_f64());
        let output = result.output.trim_end();
        let chars = js::len(output);
        if chars <= OUTPUT_CHARS && result.dropped == 0 {
            return Ok(format!(
                "{meta}\n{}",
                if output.is_empty() { "(no output)" } else { output }
            ));
        }
        // In the file as it came, head and tail here.
        let place = match result.saved {
            None if result.dropped > 0 => format!(
                "could not be saved to a file; the middle ({} characters) is lost",
                result.dropped
            ),
            None => "could not be saved to a file".into(),
            Some(saved) if saved.cut => format!(
                "file {} keeps only the first {} characters (limit {} MB), the rest was not saved; read it with read_file and offset or search it with grep_files",
                saved.file.display(),
                saved.chars,
                SPILL_CAP / 1024 / 1024
            ),
            Some(saved) => format!(
                "the full output ({} characters) is in {}; read on with read_file and offset or search it with grep_files",
                saved.chars,
                saved.file.display()
            ),
        };
        let size = if result.dropped > 0 {
            String::new()
        } else {
            format!(" of {chars} characters")
        };
        Ok(format!("{meta}\n(Long output{size}; {place}.)\n{output}"))
    }
}

fn label(input: &Value) -> Option<String> {
    let about = input["description"]
        .as_str()
        .filter(|d| !d.is_empty())
        .map(|d| format!("{d} · "))
        .unwrap_or_default();
    Some(format!(
        "shell {about}{}",
        re!(r"\s+").replace_all(input["command"].as_str()?, " ")
    ))
}

struct Shared(Arc<ShellTool>);

#[async_trait]
impl Tool for Shared {
    fn description(&self, present: &HashSet<String>, mode: Mode) -> Option<String> {
        let sandbox = self.0.sandbox.as_ref().map_or("", Sandbox::description);
        Some(describe(self.0.shell.kind, present, mode, sandbox))
    }

    fn block_for(&self, input: &Value) -> Option<String> {
        if let Some(dir) = self.0.network_dir(input) {
            return Some(format!(
                "workdir {dir} is a network path: commands do not run there. Copy the data into the workspace and run it there"
            ));
        }
        let ws = &self.0.workspace;
        let roots: Vec<String> = [ws.places.home.clone()].into_iter().chain(ws.roots()).collect();
        let why = critical_delete(command_of(input), &roots)?;
        Some(format!(
            "{why}. Delete exactly the subfolder you mean, by its specific path"
        ))
    }

    fn ask_for(&self, input: &Value) -> Option<String> {
        let command = input["command"].as_str()?;
        let (tool, trimmed) = (&self.0, command.trim());
        if input["workdir"].as_str().is_none_or(str::is_empty) && is_math(command, tool.shell.kind) {
            return Some(format!("math:{trimmed}"));
        }
        // Before anything resolves the folder: the gate asks for the scope before it blocks.
        if let Some(dir) = tool.network_dir(input) {
            return Some(format!("outside:{dir}"));
        }
        let cwd = tool.cwd(input);
        // The session's temp folder is a fine place to run a script; the command still asks.
        if !tool.workspace.contains(&cwd) && !tool.workspace.in_scratch(&cwd) {
            return Some(format!("outside:{cwd}"));
        }
        if mentions_sensitive(command).is_some() {
            return Some(format!("protected:{trimmed}"));
        }
        if tool.is_listing(command, &cwd) {
            return Some(format!("read:{trimmed}"));
        }
        let prefix = command_prefix(command).filter(|_| !starts_interpreter(command));
        Some(prefix.map_or_else(|| format!("cmd!{trimmed}"), |prefix| format!("cmd:{prefix}")))
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    fn subject(&self, input: &Value) -> Option<String> {
        input["command"].as_str().map(str::to_owned)
    }

    fn rewrite(&self, input: &Value) -> Option<String> {
        near_miss(
            command_of(input),
            self.0.shell.kind,
            input["workdir"].as_str().is_some_and(|w| !w.is_empty()),
        )
    }

    async fn auto_safe(&self, input: &Value) -> bool {
        is_read_only(command_of(input))
    }

    async fn validate(&self, input: &Value) -> Result<(), String> {
        let cwd = self.0.cwd(input);
        match std::fs::metadata(&cwd) {
            Err(_) => Err(format!("No directory {cwd}.")),
            Ok(info) if !info.is_dir() => Err(format!("{cwd} is not a directory.")),
            Ok(_) => Ok(()),
        }
    }

    async fn preview(&self, input: &Value) -> Option<ApprovalPreview> {
        let line = |kind, text: &str| DiffLine {
            kind,
            text: text.into(),
            n: None,
        };
        let mut diff: Vec<DiffLine> = command_of(input)
            .lines()
            .map(|text| line(DiffKind::Same, text))
            .collect();
        if let Some(about) = input["description"].as_str().filter(|d| !d.is_empty()) {
            diff.extend([
                line(DiffKind::Gap, ""),
                line(DiffKind::Same, &format!("# {about}")),
            ]);
        }
        let seconds = input["timeout_ms"]
            .as_u64()
            .unwrap_or(DEFAULT_TIMEOUT_MS)
            .div_ceil(1000);
        Some(ApprovalPreview {
            title: format!("trong {} · tối đa {seconds}s", self.0.cwd(input)),
            diff,
            added: 0,
            removed: 0,
        })
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        label(input)
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        let timeout = input["timeout_ms"].as_u64().unwrap_or(DEFAULT_TIMEOUT_MS);
        self.0
            .run(command_of(&input), &self.0.cwd(&input), timeout, &ctx.call_id)
            .await
            .map(Reply::from)
    }
}

/// shell for agents limited to read-only tools: arithmetic only, in the workspace. Anything else is refused at
/// once, never put to the user.
struct Calculator(Arc<ShellTool>);

fn calculator(tool: Arc<ShellTool>) -> ToolDef {
    let hint = math_hint(tool.shell.kind);
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "command": { "type": "string", "minLength": 1, "description": "Expression to compute" },
            "description": { "type": "string", "maxLength": 200, "description": "What this calculation is for, 5–10 Vietnamese words" }
        },
        "required": ["command"],
        "additionalProperties": false
    });
    let about = format!(
        "Calculator: runs one command made only of arithmetic and returns the result. Use when: you need a figure computed from figures you have (ratios, % change, CAGR, P/E, unit conversion); put several operations in one command. Do not use for: running programs, reading or writing files (refused). {hint}"
    );
    ToolDef {
        source: Some(LOCAL_SOURCE.into()),
        timeout: Duration::from_secs(30),
        max_output: 4_000,
        ..ToolDef::new("shell", about, schema, Calculator(tool))
    }
}

#[async_trait]
impl Tool for Calculator {
    // Arithmetic goes through the gate as `math:`, so deny and ask rules apply; anything else never reaches the
    // user.
    fn ask_for(&self, input: &Value) -> Option<String> {
        let command = input["command"].as_str()?;
        is_math(command, self.0.shell.kind).then(|| format!("math:{}", command.trim()))
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    fn subject(&self, input: &Value) -> Option<String> {
        input["command"].as_str().map(str::to_owned)
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        label(input)
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        let (command, kind) = (command_of(&input), self.0.shell.kind);
        if !is_math(command, kind) {
            // A tool error, not a permission denial: the model should try again as arithmetic, not stop.
            return Err(near_miss(command, kind, false).unwrap_or_else(|| {
                format!("This command is not pure arithmetic, so it did not run (this agent uses the shell only to compute numbers). Rewrite it as a numeric expression. {}", math_hint(kind))
            }));
        }
        self.0
            .run(command, &self.0.workspace.primary, 20_000, &ctx.call_id)
            .await
            .map(Reply::from)
    }
}

/// A program caller with nobody to approve anything: the shell becomes the calculator. Any other command would
/// be refused anyway.
pub fn use_calculator(registry: &ToolRegistry) {
    if let Some(calculator) = registry.get("shell").and_then(|d| d.read_only_variant.clone()) {
        registry.register_shared(calculator);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::registry::golden::check_defs;
    #[cfg(unix)]
    use serde_json::json;

    fn bench(dir: &Path, sandbox: Option<Sandbox>) -> ToolDef {
        let root = dir.join("a/w");
        std::fs::create_dir_all(root.join("con")).unwrap();
        let workspace = Arc::new(Workspace::with(
            &dir.join("nha"),
            &dir.join("nha/.opentrading"),
            &root,
            &[],
            None,
        ));
        let path = Shell::here().path.clone();
        tool(ShellTool {
            workspace,
            shell: Shell {
                kind: ShellKind::Bash,
                path,
            },
            sandbox,
        })
    }

    #[test]
    fn declared_as_before() {
        let dir = tempfile::tempdir().unwrap();
        check_defs(vec![bench(dir.path(), None)]);
    }

    #[test]
    #[cfg(unix)]
    fn each_command_asks_for_what_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let def = bench(dir.path(), None);
        let scope = |command: &str| def.tool.ask_for(&json!({ "command": command })).unwrap();
        for (command, want) in [
            ("awk 'BEGIN{print 1/3}'", "math:awk 'BEGIN{print 1/3}'"),
            ("ls -la con", "read:ls -la con"),
            ("git status -s", "cmd:git status"),
            ("git status; rm a", "cmd!git status; rm a"),
            ("python3 x.py", "cmd!python3 x.py"),
            ("cat .env", "protected:cat .env"),
        ] {
            assert_eq!(scope(command), want);
        }
        let outside = json!({ "command": "ls", "workdir": "/etc" });
        assert_eq!(def.tool.ask_for(&outside).unwrap(), "outside:/etc");
        assert!(
            def.tool
                .block_for(&json!({ "command": "ls", "workdir": r"\\may\chung" }))
                .unwrap()
                .contains("network path")
        );
        assert!(def.tool.block_for(&json!({ "command": "rm -rf ~" })).is_some());
        assert!(
            def.tool
                .rewrite(&json!({ "command": "python3 -c 'print(1+2)'" }))
                .unwrap()
                .contains("Rewrite that calculation as awk")
        );
        assert!(
            def.tool
                .rewrite(&json!({ "command": "awk 'BEGIN{print 1}'", "workdir": "con" }))
                .unwrap()
                .contains("because it has a workdir")
        );
        assert_eq!(def.tool.rewrite(&json!({ "command": "python3 x.py" })), None);
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn runs_and_reports() {
        let dir = tempfile::tempdir().unwrap();
        let def = bench(dir.path(), None);
        let run = async |def: &ToolDef, input: Value| {
            def.tool
                .execute(input, ToolContext::new("call/1"))
                .await
                .map(|r| r.output)
        };
        let got = run(&def, json!({ "command": "echo $PWD; exit 2", "workdir": "con" }))
            .await
            .unwrap();
        assert!(
            got.starts_with("[exit code 2 · ") && got.trim_end().ends_with("a/w/con"),
            "{got}"
        );
        assert!(
            run(&def, json!({ "command": "true" }))
                .await
                .unwrap()
                .ends_with("(no output)")
        );
        let long = run(&def, json!({ "command": "yes | head -20000" }))
            .await
            .unwrap();
        assert!(long.contains("the full output (40000 characters) is in ") && long.contains("call_1.txt"));
        assert!(
            run(&def, json!({ "command": "sleep 30", "timeout_ms": 1000 }))
                .await
                .unwrap()
                .contains("stopped after 1s")
        );
        let calculator = def.read_only_variant.clone().unwrap();
        assert!(
            run(&calculator, json!({ "command": "awk 'BEGIN{print 6*7}'" }))
                .await
                .unwrap()
                .ends_with("\n42")
        );
        assert!(
            run(&calculator, json!({ "command": "ls" }))
                .await
                .unwrap_err()
                .contains("not pure arithmetic")
        );
        // A sandbox that cannot run stops even arithmetic.
        let boxed = bench(dir.path(), Some(Sandbox::Missing { tool: "bwrap" }));
        assert!(
            run(&boxed, json!({ "command": "awk 'BEGIN{print 1}'" }))
                .await
                .unwrap_err()
                .contains("bwrap is not installed")
        );
    }
}
