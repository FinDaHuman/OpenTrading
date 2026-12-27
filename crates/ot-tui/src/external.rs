//! Ctrl+G: the draft in the user's own editor.

use crate::app::App;
use crate::notify::Level;
use std::path::Path;
use std::time::{Duration, Instant};

/// Words of $EDITOR, with quoted ones whole. No shell reads it.
fn words(value: &str) -> Vec<String> {
    let found = ot_base::re!(r#""([^"]*)"|'([^']*)'|(\S+)"#).captures_iter(value);
    found
        .filter_map(|m| Some(m.get(1).or(m.get(2)).or(m.get(3))?.as_str().to_owned()))
        .collect()
}

fn command(env: impl Fn(&str) -> Option<String>, windows: bool) -> Vec<String> {
    let set = |name| env(name).filter(|v| !v.trim().is_empty());
    set("VISUAL").or_else(|| set("EDITOR")).map_or_else(
        || vec![if windows { "notepad" } else { "vi" }.into()],
        |v| words(&v),
    )
}

/// The text as saved, and whether the editor came back at once without a change: Windows 11's Notepad can hand
/// the file to an open window and end.
async fn edit(text: &str, program: &[String]) -> Result<(String, bool), String> {
    let file = std::env::temp_dir().join(format!(
        "opentrading-prompt-{}-{}.md",
        std::process::id(),
        crate::ui::clock::now()
    ));
    let result = open(text, program, &file).await;
    let _ = std::fs::remove_file(&file);
    result
}

async fn open(text: &str, program: &[String], file: &Path) -> Result<(String, bool), String> {
    let name = program[0].as_str();
    let failed = |e: std::io::Error| {
        format!("Không mở được trình soạn thảo {name}: {e}. Đặt biến EDITOR (ví dụ \"code --wait\").")
    };
    // Only for this user: a draft can hold anything.
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(file)
        .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
        .map_err(failed)?;
    let started = Instant::now();
    let found =
        ot_core::tools::shell::which(name).map_or_else(|| name.into(), |p| p.to_string_lossy().into_owned());
    let mut run = tokio::process::Command::new(&found);
    run.args(&program[1..]).arg(file).kill_on_drop(false);
    let status = run.status().await.map_err(failed)?;
    if !status.success() {
        return Err(format!(
            "Trình soạn thảo {name} thoát với mã {}",
            status.code().unwrap_or(-1)
        ));
    }
    let saved = std::fs::read_to_string(file).map_err(failed)?;
    let at_once = started.elapsed() < Duration::from_millis(1500) && saved == text;
    let saved = saved.replace("\r\n", "\n");
    Ok((saved.strip_suffix('\n').unwrap_or(&saved).to_owned(), at_once))
}

impl App {
    /// Runs while the screen is the editor's.
    pub async fn edit_outside(&mut self) {
        let draft = self.prompt.draft();
        let program = command(|name| std::env::var(name).ok(), cfg!(windows));
        match edit(&draft.sent(), &program).await {
            Err(error) => self.say_for(Level::Error, error, 6000),
            Ok((_, true)) => self.say_for(
                Level::Warning,
                "Trình soạn thảo đóng ngay (Notepad có thể đã mở thành tab) · đặt biến EDITOR, ví dụ \"code --wait\"",
                6000,
            ),
            // Pastes nobody touched become pills again.
            Ok((text, false)) => self.prompt.set(&draft.edited(&text)),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_users_own_editor() {
        let env = |pairs: &'static [(&str, &str)]| {
            move |name: &str| pairs.iter().find(|p| p.0 == name).map(|p| p.1.to_owned())
        };
        assert_eq!(
            command(env(&[("EDITOR", "code --wait"), ("VISUAL", " ")]), false),
            ["code", "--wait"]
        );
        assert_eq!(
            command(env(&[("VISUAL", "\"C:\\Program Files\\x.exe\" -n")]), true),
            ["C:\\Program Files\\x.exe", "-n"]
        );
        assert_eq!(command(env(&[]), true), ["notepad"]);
        assert_eq!(command(env(&[]), false), ["vi"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn what_was_saved_comes_back() {
        let run = |script: &str| vec!["sh".to_owned(), "-c".into(), script.into(), "sh".into()];
        assert_eq!(
            edit("một", &run("printf 'hai\\r\\nba\\n' > \"$1\""))
                .await
                .unwrap(),
            ("hai\nba".into(), false)
        );
        assert_eq!(edit("một", &run("true")).await.unwrap(), ("một".into(), true));
        assert_eq!(
            edit("một", &run("exit 3")).await.unwrap_err(),
            "Trình soạn thảo sh thoát với mã 3"
        );
        assert!(
            edit("một", &["khong-co-lenh-nay".into()])
                .await
                .unwrap_err()
                .starts_with("Không mở được trình soạn thảo khong-co-lenh-nay")
        );
    }
}
