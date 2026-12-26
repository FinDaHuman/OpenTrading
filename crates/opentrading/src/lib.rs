//! The `opentrading` command.

pub mod args;
mod mcp;
mod print;

use args::Cli;
use std::process::ExitCode;

/// `opentrading 0.8.0 (<commit>, <target>)`. The first line is read by the updater of 0.7.0: keep its form.
fn version() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let built = match (
        option_env!("OPENTRADING_COMMIT"),
        option_env!("OPENTRADING_TARGET"),
    ) {
        (Some(commit), Some(target)) => format!(" ({commit}, {target})"),
        _ => String::new(),
    };
    let at = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    format!("opentrading {version}{built}\ncài tại {at}\n")
}

fn fail(message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::FAILURE
}

fn block_on(work: impl Future<Output = ExitCode>) -> ExitCode {
    match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime.block_on(work),
        Err(error) => fail(&error.to_string()),
    }
}

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let cli = args::parse(&args);
    let dir = match &cli {
        Cli::Tui { dir, .. } => dir.clone(),
        Cli::Print(p) => p.dir.clone(),
        _ => None,
    };
    if let Some(dir) = dir {
        // Before anything reads the current folder: the workspace, project skills, .mcp.json and sessions
        // all follow the folder the user asked for.
        let entered =
            args::resolve_dir(&dir, &std::env::current_dir().unwrap_or_default()).and_then(|path| {
                std::env::set_current_dir(&path).map_err(|e| format!("{}: {e}", path.display()))
            });
        if let Err(message) = entered {
            return fail(&message);
        }
    }
    match cli {
        Cli::Help => {
            print!("{}", args::HELP);
            ExitCode::SUCCESS
        }
        Cli::Version => {
            print!("{}", version());
            ExitCode::SUCCESS
        }
        Cli::Error(message) => fail(&message),
        Cli::Print(options) => block_on(print::run(options)),
        Cli::Mcp(args) => block_on(mcp::run(&args)),
        Cli::SelfCheck | Cli::Update(_) | Cli::Tui { .. } => {
            fail("Bản Rust chưa có phần này (docs/decisions/0007-rust.md).")
        }
    }
}
