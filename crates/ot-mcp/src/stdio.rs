//! A server that is a program on this machine, spoken to over its standard input and output.

use crate::client::{Link, Transport};
use crate::errors::Error;
use async_trait::async_trait;
use ot_base::process::kill_tree;
use serde_json::Value;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::Mutex as AsyncMutex;
use tokio_util::sync::CancellationToken;

/// All a server gets of our environment, besides what its config sets: provider keys never reach it. The
/// Windows ones let a program find `.cmd` files, temp and program folders.
const PASSED: &[&str] = if cfg!(windows) {
    &[
        "APPDATA",
        "HOMEDRIVE",
        "HOMEPATH",
        "LOCALAPPDATA",
        "PATH",
        "PROCESSOR_ARCHITECTURE",
        "SYSTEMDRIVE",
        "SYSTEMROOT",
        "TEMP",
        "USERNAME",
        "USERPROFILE",
        "PROGRAMFILES",
        "PATHEXT",
        "COMSPEC",
        "WINDIR",
        "TMP",
        "PROGRAMDATA",
        "PROGRAMFILES(X86)",
    ]
} else {
    &["HOME", "LOGNAME", "PATH", "SHELL", "TERM", "USER"]
};
/// How long a program gets to end by itself once its input closes.
const GRACE: Duration = Duration::from_secs(2);
const MAX_STDERR: usize = 16 * 1024;

pub struct Program {
    stdin: Arc<AsyncMutex<Option<ChildStdin>>>,
    ended: CancellationToken,
}

/// Windows starts `.exe` files by their bare name, but not the `.cmd` that npx and uvx are.
fn program(command: &str) -> PathBuf {
    if !cfg!(windows) || command.contains(['/', '\\']) || Path::new(command).extension().is_some() {
        return command.into();
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let kinds = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let names: Vec<String> = kinds.split(';').map(|kind| format!("{command}{kind}")).collect();
    let mut files = std::env::split_paths(&path).flat_map(|dir| names.iter().map(move |n| dir.join(n)));
    files
        .find(|file| file.is_file())
        .unwrap_or_else(|| command.into())
}

impl Program {
    pub fn start(
        command: &str,
        args: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
        link: &Arc<Link>,
        stderr: &Arc<Mutex<String>>,
    ) -> Result<Self, Error> {
        let mut start = Command::new(program(command));
        // An exported shell function is code, not a value.
        let passed = PASSED
            .iter()
            .filter_map(|name| Some((*name, std::env::var(name).ok().filter(|v| !v.starts_with("()"))?)));
        start
            .args(args)
            .env_clear()
            .envs(passed)
            .envs(env.iter().map(|(k, v)| (k, v)));
        start
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = cwd {
            start.current_dir(cwd);
        }
        #[cfg(unix)]
        start.process_group(0);
        #[cfg(windows)]
        start.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = start.spawn().map_err(|e| match e.kind() {
            ErrorKind::NotFound => Error::Spawn(format!("spawn {command} ENOENT")),
            _ => Error::Spawn(format!("spawn {command}: {e}")),
        })?;
        let (Some(input), Some(output), Some(mut errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(Error::Spawn("no pipes".into()));
        };
        let stderr = stderr.clone();
        tokio::spawn(async move {
            let mut chunk = vec![0; 4096];
            while let Ok(n @ 1..) = errors.read(&mut chunk).await {
                let mut text = stderr.lock().unwrap_or_else(PoisonError::into_inner);
                text.push_str(&String::from_utf8_lossy(&chunk[..n]));
                let extra = text.len().saturating_sub(MAX_STDERR);
                let extra = text.ceil_char_boundary(extra);
                text.drain(..extra);
            }
        });
        let reader = Arc::downgrade(link);
        tokio::spawn(async move {
            let mut lines = BufReader::new(output);
            let mut line = Vec::new();
            while let Ok(1..) = lines.read_until(b'\n', &mut line).await {
                let Some(link) = reader.upgrade() else { return };
                // Programs also print greetings and logs here.
                if let Ok(message) = ot_base::js::parse_bytes::<Value>(&line) {
                    link.deliver(message);
                }
                line.clear();
            }
            if let Some(link) = reader.upgrade() {
                link.lose("Connection closed");
            }
        });
        let stdin = Arc::new(AsyncMutex::new(Some(input)));
        let ended = CancellationToken::new();
        let (closed, theirs, done) = (link.closed.clone(), stdin.clone(), ended.clone());
        let pid = child.id();
        tokio::spawn(async move {
            tokio::select! {
                _ = child.wait() => {}
                () = closed.cancelled() => {
                    drop(theirs.lock().await.take());
                    if tokio::time::timeout(GRACE, child.wait()).await.is_err() {
                        if let Some(pid) = pid {
                            kill_tree(pid);
                        }
                        let _ = tokio::time::timeout(GRACE, child.wait()).await;
                    }
                }
            }
            done.cancel();
        });
        Ok(Self { stdin, ended })
    }
}

#[async_trait]
impl Transport for Program {
    async fn send(&self, message: &Value, _: &Arc<Link>) -> Result<(), Error> {
        let mut line = message.to_string();
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        let input = stdin.as_mut().ok_or_else(|| Error::lost("Connection closed"))?;
        let written = async {
            input.write_all(line.as_bytes()).await?;
            input.flush().await
        };
        written
            .await
            .map_err(|e| Error::lost(format!("Connection closed ({e})")))
    }

    async fn close(&self) {
        drop(self.stdin.lock().await.take());
        // The program ends by itself, or the task above ends it.
        if tokio::time::timeout(GRACE, self.ended.cancelled()).await.is_err() {
            // The caller cancels the link next, which is what the task waits for.
        }
    }
}
