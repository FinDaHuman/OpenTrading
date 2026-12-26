//! Stored memory text is the user's, but it may hold anything pasted from elsewhere: a closing tag that would
//! end the prompt section it sits in, or a line that looks like a memory label. Every piece of it goes
//! through here before it reaches a prompt or a tool result.
//!
//! - `&`, `<`, `>` become entities, so no tag can open or close;
//! - stored text never starts a line: a one-line field folds its line breaks into spaces and always sits
//!   after the provider's own words; multi-line content follows a fixed prefix and is indented.

use ot_base::re;

fn entities(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Every character a model may read as a new line, not only `\n`.
fn fold_breaks(text: &str, with: &str) -> String {
    re!("\r\n|[\r\n\u{b}\u{c}\u{85}\u{2028}\u{2029}]")
        .replace_all(&entities(text), with)
        .into_owned()
}

/// A name, a title, an alias: one line, placed after fixed words.
pub fn escape_line(text: &str) -> String {
    fold_breaks(text, " ")
}

/// Multi-line content after `prefix` (a field label such as "Luận điểm: "); later lines are indented.
pub fn escape_text(prefix: &str, text: &str) -> String {
    debug_assert!(!prefix.is_empty(), "stored memory text must follow a prefix");
    format!("{prefix}{}", fold_breaks(text, "\n  "))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        let module = "core/memory/notebook/escape";
        check_plain(module, "escapeMemoryLine", |a| {
            super::escape_line(a[0].as_str().unwrap()).into()
        });
        for case in ot_golden::calls(module, "escapeMemoryText")
            .into_iter()
            .filter(|c| c.outcome.is_ok())
        {
            let got = super::escape_text(case.args[0].as_str().unwrap(), case.args[1].as_str().unwrap());
            assert_eq!(got, case.outcome.unwrap().as_str().unwrap());
        }
    }
}
