//! Colours of code blocks, from the board's palette.

use super::theme::{self, fg};
use ratatui::style::Color;
use ratatui::text::Span;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, ScopeStack, SyntaxSet};
use syntect::util::LinesWithEndings;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);
/// More than this takes long enough to be felt.
const MAX: usize = 60_000;

fn color_of(stack: &ScopeStack) -> Color {
    for scope in stack.as_slice().iter().rev() {
        let name = scope.build_string();
        let is = |kinds: &[&str]| kinds.iter().any(|k| name.starts_with(k));
        if is(&["comment", "punctuation.definition.comment"]) {
            return theme::TX3;
        } else if is(&["string", "punctuation.definition.string"]) {
            return theme::TANG;
        } else if is(&["constant"]) {
            return theme::THAM;
        } else if is(&["keyword", "storage"]) {
            return theme::TRAN;
        } else if is(&["entity.name", "support.function", "entity.other.attribute-name"]) {
            return theme::SAN;
        } else if is(&["variable.parameter"]) {
            return theme::SERIES[4];
        }
    }
    theme::TX
}

pub type Lines = Rc<Vec<Vec<Span<'static>>>>;

/// Blocks already coloured: the same one is asked for in every frame.
#[derive(Default)]
pub struct Highlighter(HashMap<u64, Lines>);

impl Highlighter {
    pub fn lines(&mut self, lang: &str, code: &str) -> Lines {
        let mut hasher = DefaultHasher::new();
        (lang, code).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(found) = self.0.get(&key) {
            return found.clone();
        }
        if self.0.len() > 200 {
            self.0.clear();
        }
        let lines = Rc::new(color(lang, code));
        self.0.insert(key, lines.clone());
        lines
    }
}

fn color(lang: &str, code: &str) -> Vec<Vec<Span<'static>>> {
    let plain = || {
        code.lines()
            .map(|l| vec![Span::styled(l.replace('\t', "    "), fg(theme::TX))])
            .collect()
    };
    let lang = lang
        .split([' ', ',', '{'])
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let lang = match lang.as_str() {
        "ts" | "typescript" | "tsx" | "jsx" | "javascript" => "js",
        "shell" | "zsh" | "console" => "bash",
        "jsonc" | "json5" | "jsonl" => "json",
        other => other,
    };
    let syntax = Some(lang)
        .filter(|l| !l.is_empty() && code.len() <= MAX)
        .and_then(|l| SYNTAXES.find_syntax_by_token(l));
    let Some(syntax) = syntax else {
        return plain();
    };
    let (mut state, mut stack) = (ParseState::new(syntax), ScopeStack::new());
    let mut out = Vec::new();
    for line in LinesWithEndings::from(code) {
        let Ok(changes) = state.parse_line(line, &SYNTAXES) else {
            return plain();
        };
        let (mut spans, mut from) = (Vec::new(), 0);
        let push = |spans: &mut Vec<Span<'static>>, text: &str, color: Color| {
            let text = text.trim_end_matches(['\n', '\r']).replace('\t', "    ");
            if !text.is_empty() {
                spans.push(Span::styled(text, fg(color)));
            }
        };
        for (at, change) in changes {
            push(&mut spans, &line[from..at], color_of(&stack));
            from = at;
            if stack.apply(&change).is_err() {
                return plain();
            }
        }
        push(&mut spans, &line[from..], color_of(&stack));
        out.push(spans);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_code() {
        let mut highlighter = Highlighter::default();
        let lines = highlighter.lines("python", "x = \"giá\"  # ghi\nreturn 5");
        let find = |text: &str| {
            lines
                .iter()
                .flatten()
                .find(|s| s.content.contains(text))
                .and_then(|s| s.style.fg)
        };
        assert_eq!(
            (find("giá"), find("ghi"), find("return"), find("5")),
            (
                Some(theme::TANG),
                Some(theme::TX3),
                Some(theme::TRAN),
                Some(theme::THAM)
            )
        );
        assert_eq!(highlighter.lines("", "a\n\tb").len(), 2);
        assert!(Rc::ptr_eq(
            &highlighter.lines("", "a"),
            &highlighter.lines("", "a")
        ));
    }
}
