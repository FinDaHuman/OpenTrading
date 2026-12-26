//! The notebook's write commands. Each opens a form that runs on this machine only; none is a chat turn.
//! Recognised before the prompt history is written, so only "/<name>" is ever kept there: a pasted key or a
//! private thesis must not land in a file.

pub const NOTEBOOK_COMMANDS: [&str; 4] = ["nho", "luandiem", "baihoc", "quyetdinh"];

/// "/NHO  Không dùng margin" is `nho`.
pub fn notebook_command_of(text: &str) -> Option<&'static str> {
    let name = text
        .trim()
        .strip_prefix('/')?
        .split_whitespace()
        .next()
        .filter(|_| !text.trim()[1..].starts_with(char::is_whitespace))?
        .to_lowercase();
    NOTEBOOK_COMMANDS.into_iter().find(|c| *c == name)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/memory/notebook/commands", "notebookCommandOf", |a| {
            super::notebook_command_of(a[0].as_str().unwrap()).into()
        });
    }
}
