//! PDF, Excel and Word files are read in a process of their own: this same program, started with a flag nobody
//! types. Their readers call themselves as deep as a file nests, and a stack that overflows ends the process at
//! once, with the turn and whatever else runs in it. There it ends a helper, and the caller gets an error.

use super::office::{Workbook, read_docx, read_xlsx};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::alloc::System;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// The first argument of the helper.
const FLAG: &str = "--read-document";
const LIMIT: Duration = Duration::from_secs(60);
/// Of the helper's answer. Far more than any tool shows; a crafted file can blow up into much more.
const MAX_ANSWER: u64 = 64 * 1024 * 1024;
/// Honest files nest too: more room than a thread of the app has.
const STACK: usize = 64 * 1024 * 1024;

/// Counts what is allocated. The app itself has no limit; the helper takes one, the same on every system.
#[global_allocator]
static MEMORY: cap::Cap<System> = cap::Cap::new(System, usize::MAX);
/// Of the helper. A PDF of 7 MB needs 50 MB; one built to blow up takes all there is within seconds.
const MAX_MEMORY: usize = 1 << 30;

/// What is asked of the helper: one line of JSON, then the file.
#[derive(Serialize, Deserialize)]
enum Ask {
    Pdf,
    Docx,
    Xlsx { sheet: Option<String> },
}

/// The text of every page.
pub fn pdf(bytes: &[u8], stop: &CancellationToken) -> Result<Vec<String>, String> {
    read(&Ask::Pdf, bytes, stop)
}

pub fn docx(bytes: &[u8], stop: &CancellationToken) -> Result<String, String> {
    read(&Ask::Docx, bytes, stop)
}

pub fn xlsx(bytes: &[u8], sheet: Option<&str>, stop: &CancellationToken) -> Result<Workbook, String> {
    let sheet = sheet.map(str::to_owned);
    read(&Ask::Xlsx { sheet }, bytes, stop)
}

/// This very program, also when an update has just put another in its place.
fn program() -> std::io::Result<PathBuf> {
    let own = PathBuf::from("/proc/self/exe");
    if cfg!(target_os = "linux") && own.exists() {
        Ok(own)
    } else {
        std::env::current_exe()
    }
}

fn helper() -> std::io::Result<Command> {
    let mut command = Command::new(program()?);
    // It needs nothing of ours, least of all the keys.
    command.env_clear();
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    #[cfg(not(test))]
    command.arg(FLAG);
    // The test program knows no flags of ours: there one of its tests is the helper.
    #[cfg(test)]
    command
        .args(["--exact", "fs::documents::tests::helper", "--nocapture"])
        .env("OT_HELPER", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(command)
}

fn read<T: DeserializeOwned>(ask: &Ask, bytes: &[u8], stop: &CancellationToken) -> Result<T, String> {
    let command = helper().map_err(|e| format!("its reader could not be started: {e}"))?;
    let answer = run(command, ask, bytes, stop, LIMIT, MAX_ANSWER)?;
    // The last line: a library may have printed something before it.
    let line = answer.trim_ascii_end().rsplit(|b| *b == b'\n').next();
    serde_json::from_slice::<Result<T, String>>(line.unwrap_or_default())
        .unwrap_or_else(|_| Err("it is damaged, or built in a way that breaks its reader".into()))
}

/// The helper's whole output. It is over, one way or another, when this returns.
fn run(
    mut command: Command,
    ask: &Ask,
    bytes: &[u8],
    stop: &CancellationToken,
    limit: Duration,
    max: u64,
) -> Result<Vec<u8>, String> {
    let mut child = command
        .spawn()
        .map_err(|e| format!("its reader could not be started: {e}"))?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let result = std::thread::scope(|scope| {
        scope.spawn(move || {
            let Some(mut stdin) = stdin else { return };
            let mut head = serde_json::to_vec(ask).unwrap_or_default();
            head.push(b'\n');
            // A helper that has ended already takes no more: its silence is what counts.
            let _ = stdin.write_all(&head).and_then(|()| stdin.write_all(bytes));
        });
        let (tell, told) = channel();
        scope.spawn(move || {
            let mut answer = Vec::new();
            if let Some(stdout) = stdout {
                let _ = stdout.take(max + 1).read_to_end(&mut answer);
            }
            let _ = tell.send(answer);
        });
        let end = Instant::now() + limit;
        let result = loop {
            match told.recv_timeout(Duration::from_millis(20)) {
                Ok(answer) if answer.len() as u64 > max => break Err("it holds too much text".to_owned()),
                Ok(answer) => break Ok(answer),
                Err(RecvTimeoutError::Disconnected) => break Ok(Vec::new()),
                Err(RecvTimeoutError::Timeout) if stop.is_cancelled() => {
                    break Err("stopped by the user".to_owned());
                }
                Err(RecvTimeoutError::Timeout) if Instant::now() >= end => {
                    break Err(format!("reading it took more than {} seconds", limit.as_secs()));
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        // Also ends the two threads, which wait on its pipes.
        let _ = child.kill();
        result
    });
    let _ = child.wait();
    result
}

/// Whether the program was started as the helper.
pub fn is_helper() -> bool {
    std::env::args_os().nth(1).is_some_and(|a| a == FLAG)
}

/// An allocation over the limit ends the helper. A crash that was reckoned with leaves no core file.
fn limit_itself() {
    let _ = MEMORY.set_limit(MAX_MEMORY);
    #[cfg(unix)]
    {
        use rustix::process::{Resource, Rlimit, setrlimit};
        let none = Rlimit {
            current: Some(0),
            maximum: Some(0),
        };
        let _ = setrlimit(Resource::Core, none);
    }
}

/// The helper: one question, one answer.
pub fn serve() -> ExitCode {
    limit_itself();
    // Whoever asked may be gone by then, and nobody would end it.
    std::thread::spawn(|| {
        std::thread::sleep(LIMIT + Duration::from_secs(5));
        std::process::exit(1);
    });
    let work = || {
        let mut input = Vec::new();
        std::io::stdin().read_to_end(&mut input).ok()?;
        let at = input.iter().position(|b| *b == b'\n')?;
        let (ask, bytes) = (serde_json::from_slice(&input[..at]).ok()?, &input[at + 1..]);
        let answer = match ask {
            Ask::Pdf => serde_json::to_vec(
                &pdf_extract::extract_text_from_mem_by_pages(bytes).map_err(|e| e.to_string()),
            ),
            Ask::Docx => serde_json::to_vec(&read_docx(bytes)),
            Ask::Xlsx { sheet } => serde_json::to_vec(&read_xlsx(bytes, sheet.as_deref())),
        };
        let mut out = std::io::stdout().lock();
        out.write_all(b"\n").ok()?;
        out.write_all(&answer.ok()?).ok()?;
        out.write_all(b"\n").ok()?;
        out.flush().ok()
    };
    let thread = std::thread::Builder::new().stack_size(STACK).spawn(work);
    match thread.map(std::thread::JoinHandle::join) {
        Ok(Ok(Some(()))) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Not a test: what [`helper`] starts.
    #[test]
    fn helper() {
        if std::env::var_os("OT_HELPER").is_some() {
            let _ = serve();
            std::process::exit(0);
        }
    }

    fn hostile(name: &str) -> Vec<u8> {
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files/hostile/").to_owned() + name).unwrap()
    }

    /// Rows that each reach the last column: small in the file, more than the memory once read.
    #[test]
    fn a_sheet_with_too_many_cells() {
        let row = "<row><c r=\"XFD1\"><v>1</v></c></row>".repeat(2000);
        let bytes = super::super::office::tests::package(&[
            (
                "xl/workbook.xml",
                "<workbook><sheets><sheet name=\"S\"/></sheets></workbook>",
            ),
            (
                "xl/worksheets/sheet1.xml",
                &format!("<worksheet>{row}</worksheet>"),
            ),
        ]);
        let result = xlsx(&bytes, None, &CancellationToken::new());
        assert!(result.err().unwrap().contains("too many cells"));
    }

    #[test]
    fn no_file_ends_the_program() {
        let stop = CancellationToken::new();
        // Whatever comes back, it comes back; the honest ones are read.
        for name in ["content", "deep10400", "deeppages", "dict", "form", "loop"] {
            let _ = pdf(&hostile(&format!("{name}.pdf")), &stop);
        }
        assert!(pdf(&hostile("fine.pdf"), &stop).unwrap().len() == 1);
        assert!(pdf(&hostile("form.pdf"), &stop).is_err());
        assert!(docx(&hostile("lol.docx"), &stop).is_err());
        assert!(docx(&hostile("ok.docx"), &stop).is_ok());
        for name in ["deep.docx", "manytags.docx", "runs.docx"] {
            let _ = docx(&hostile(name), &stop);
        }
        for name in ["cells.xlsx", "deep.xlsx", "far.xlsx"] {
            let _ = xlsx(&hostile(name), None, &stop);
        }
    }

    /// Small files that would take all memory, or minutes, end soon and the same everywhere.
    #[test]
    fn small_files_that_blow_up() {
        let stop = CancellationToken::new();
        let began = Instant::now();
        assert!(pdf(&hostile("bomb.pdf"), &stop).is_err());
        assert!(
            docx(&hostile("tables.docx"), &stop)
                .unwrap_err()
                .contains("tables inside each other")
        );
        assert!(began.elapsed() < LIMIT, "{:?}", began.elapsed());
        // The app has no limit of its own.
        assert_eq!(MEMORY.limit(), usize::MAX);
    }

    /// Something that never answers, and something that never stops answering.
    #[test]
    #[cfg(unix)]
    fn limits() {
        let run = |script: &str, stop: &CancellationToken, seconds, max| {
            let mut command = Command::new("sh");
            command
                .args(["-c", script])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            let began = Instant::now();
            let result = run(
                command,
                &Ask::Pdf,
                &[0; 300_000],
                stop,
                Duration::from_secs(seconds),
                max,
            );
            (result, began.elapsed())
        };
        let stop = CancellationToken::new();
        let (slow, took) = run("exec sleep 30", &stop, 1, 100);
        assert!(slow.unwrap_err().contains("more than 1 seconds") && took < Duration::from_secs(5));
        let (much, _) = run("exec yes", &stop, 20, 5000);
        assert!(much.unwrap_err().contains("too much text"));
        assert_eq!(run("exec cat >/dev/null", &stop, 20, 100).0, Ok(Vec::new()));
        let later = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            later.cancel();
        });
        let (stopped, took) = run("exec sleep 30", &stop, 20, 100);
        assert!(stopped.is_err() && took < Duration::from_secs(5));
    }
}
