//! The `opentrading` command.

pub mod args;
mod mcp;
mod print;
mod self_check;
mod update;

use args::Cli;
use ot_base::Home;
use ot_base::build::VERSION;
use ot_core::update::{Install, compare, known_latest};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

/// Set by the release build: "linux-x64".
const TARGET: Option<&str> = option_env!("OPENTRADING_TARGET");

fn install() -> Install {
    Install::of(&std::env::current_exe().unwrap_or_default(), TARGET)
}

/// `opentrading 0.8.0 (<commit>, <target>)`. The first line is read by the updaters of every version since
/// 0.7.0: keep its form.
fn version() -> String {
    let built = match (option_env!("OPENTRADING_COMMIT"), TARGET) {
        (Some(commit), Some(target)) => format!(" ({commit}, {target})"),
        _ => String::new(),
    };
    let at = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let mut text = format!("opentrading {VERSION}{built}\ncài tại {at}\n");
    let latest = known_latest(&Home::from_env()).filter(|l| TARGET.is_some() && compare(l, VERSION).is_gt());
    if let Some(latest) = latest {
        text += &format!("có bản mới {latest}: opentrading update\n");
    }
    text
}

fn fail(message: &str) -> ExitCode {
    eprintln!("{message}");
    ExitCode::FAILURE
}

/// The stack Windows gives a program's first thread is 1 MB: too little for a whole turn in one future.
const STACK: usize = 8 * 1024 * 1024;

/// On a thread with room for deep futures.
pub fn block_on<F: Future<Output = ExitCode>>(work: impl FnOnce() -> F + Send) -> ExitCode {
    let run = move || {
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_stack_size(STACK / 2)
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => return fail(&error.to_string()),
        };
        let code = runtime.block_on(work());
        // A search still walking a big folder must not keep the program open.
        runtime.shutdown_timeout(Duration::from_millis(300));
        code
    };
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, run);
        thread.map_or_else(
            |e| fail(&e.to_string()),
            |t| t.join().unwrap_or(ExitCode::FAILURE),
        )
    })
}

/// The interface, on this data folder and in this folder.
pub async fn interface(home: Home, cwd: PathBuf, sandbox: bool, options: ot_tui::Options) -> ExitCode {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return fail("Giao diện cần một terminal. Hỏi một câu không cần giao diện: ot -p \"câu hỏi\".");
    }
    let setup = ot_core::runtime::Options {
        scratch: true,
        sandbox,
        ..ot_core::runtime::Options::default()
    };
    let runtime = match ot_core::runtime::Runtime::open(home, cwd, setup) {
        Ok(runtime) => runtime,
        Err(error) => return fail(&error),
    };
    match ot_tui::run(runtime.into(), options).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(&format!("Terminal lỗi: {error}")),
    }
}

pub fn main() -> ExitCode {
    if ot_core::fs::documents::is_helper() {
        return ot_core::fs::documents::serve();
    }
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
        Cli::Print(options) => block_on(move || print::run(options)),
        Cli::Mcp(args) => block_on(|| mcp::run(&args)),
        Cli::Tui {
            resume,
            yolo,
            sandbox,
            ..
        } => block_on(move || {
            let options = ot_tui::Options {
                resume,
                yolo,
                install: Some(install()),
            };
            let cwd = std::env::current_dir().unwrap_or_default();
            interface(Home::from_env(), cwd, sandbox, options)
        }),
        Cli::SelfCheck => self_check::run(),
        Cli::Update(args) => block_on(|| update::run(&args)),
    }
}
