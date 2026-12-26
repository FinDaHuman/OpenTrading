//! Copies through the terminal (OSC 52, also over SSH) and through the system's own command, since some
//! terminals ignore the first.

use base64::Engine;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Megabytes of escape sequence stall a terminal.
const MAX_OSC52: usize = 100_000;

pub fn osc52(text: &str) -> Option<Vec<u8>> {
    let data = base64::engine::general_purpose::STANDARD.encode(text);
    (text.len() <= MAX_OSC52).then(|| format!("\x1b]52;c;{data}\x07").into_bytes())
}

/// `clip.exe` would mangle Vietnamese.
const WINDOWS: [&str; 5] = [
    "powershell.exe",
    "-NonInteractive",
    "-NoProfile",
    "-Command",
    "[Console]::InputEncoding = [System.Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())",
];

fn command(os: &str, has: impl Fn(&str) -> bool) -> Option<&'static [&'static str]> {
    match os {
        "windows" => Some(&WINDOWS),
        "macos" => Some(&["pbcopy"]),
        _ if has("wl-copy") => Some(&["wl-copy"]),
        _ if has("xclip") => Some(&["xclip", "-selection", "clipboard"]),
        _ if has("xsel") => Some(&["xsel", "--clipboard", "--input"]),
        _ => None,
    }
}

/// A program of ours, without a console window of its own on Windows: sharing ours, PowerShell resets the code
/// page and Vietnamese turns into "?".
pub fn quiet(program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    command
}

/// True when the system's command took the text.
pub async fn copy(text: String) -> bool {
    let Some(words) = command(std::env::consts::OS, |c| {
        ot_core::tools::shell::which(c).is_some()
    }) else {
        return false;
    };
    let mut run = quiet(words[0]);
    let Ok(mut child) = run.args(&words[1..]).stdin(Stdio::piped()).spawn() else {
        return false;
    };
    let work = async {
        if let Some(mut input) = child.stdin.take() {
            input.write_all(text.as_bytes()).await?;
        }
        child.wait().await
    };
    let done = tokio::time::timeout(Duration::from_secs(15), work).await;
    done.is_ok_and(|status| status.is_ok_and(|s| s.success()))
}

/// Text taken from the screen: without the spaces that only fill it.
pub fn clean(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim_end_matches([' ', '\t', '\u{a0}']))
        .collect();
    lines.join("\n").trim_end_matches('\n').to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("tui/clipboard", "cleanSelection", |a| {
            clean(a[0].as_str().unwrap()).into()
        });
        assert_eq!(command("windows", |_| false), Some(&WINDOWS[..]));
        assert_eq!(command("linux", |c| c == "xsel").unwrap()[0], "xsel");
        assert_eq!(command("linux", |_| false), None);
        assert_eq!(osc52("giá").unwrap(), b"\x1b]52;c;Z2nDoQ==\x07");
        assert!(osc52(&"x".repeat(MAX_OSC52 + 1)).is_none());
    }
}
