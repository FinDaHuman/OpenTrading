//! Text measured in terminal cells, one letter (with its accents) at a time.

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub use ot_core::skills::catalog::fold;

pub fn width(text: &str) -> usize {
    text.graphemes(true).map(cells).sum()
}

/// Cells of one letter. The terminal draws an emoji of several characters in two.
pub fn cells(letter: &str) -> usize {
    if letter.is_ascii() {
        return letter.chars().filter(|c| !c.is_control()).count();
    }
    letter.width().min(2)
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    let (mut out, mut used) = (String::new(), 0);
    for letter in text.graphemes(true) {
        used += cells(letter);
        if used + 1 > max {
            break;
        }
        out += letter;
    }
    out.truncate(out.trim_end().len());
    if max > 0 { out + "…" } else { String::new() }
}

/// At most `max` cells, ending in "…" when something was left out; runs of space become one.
pub fn truncate(text: &str, max: usize) -> String {
    cut(&ot_base::re!(r"\s+").replace_all(text, " "), max)
}

/// The same for text in columns: spaces stay.
pub fn truncate_columns(text: &str, max: usize) -> String {
    let text = text.replace('\t', "  ");
    cut(ot_base::re!(r"[\r\n]+").replace_all(&text, " ").trim_end(), max)
}

/// Exactly `cells` wide.
pub fn pad(text: &str, cells: usize) -> String {
    let text = truncate(text, cells);
    let left = cells.saturating_sub(width(&text));
    text + &" ".repeat(left)
}

pub fn pad_left(text: &str, cells: usize) -> String {
    " ".repeat(cells.saturating_sub(width(text))) + text
}

/// A long path loses its start, not the file's name.
pub fn keep_end(text: &str, max: usize) -> String {
    let letters: Vec<&str> = text.graphemes(true).collect();
    if letters.len() <= max {
        return text.to_owned();
    }
    format!("…{}", letters[letters.len() - max.max(2) + 1..].concat())
}

/// A row of wrapped text. `joins`: it goes on the row above, with these characters between them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wrapped {
    pub spans: Vec<Span<'static>>,
    pub joins: Option<&'static str>,
}

struct Rows {
    out: Vec<Wrapped>,
    row: Wrapped,
    used: usize,
}

impl Rows {
    fn letter(&mut self, letter: &str, style: Style) {
        self.used += cells(letter);
        if let Some(last) = self.row.spans.last_mut().filter(|s| s.style == style) {
            last.content.to_mut().push_str(letter);
        } else {
            self.row.spans.push(Span::styled(letter.to_owned(), style));
        }
    }

    fn end(&mut self, joins: Option<&'static str>) {
        let next = Wrapped {
            joins,
            ..Wrapped::default()
        };
        self.out.push(std::mem::replace(&mut self.row, next));
        self.used = 0;
    }
}

/// Wraps between words at `max` cells; a longer word is cut. A newline in the text starts a row of its own.
pub fn wrap(spans: &[Span], max: usize) -> Vec<Wrapped> {
    let max = max.max(1);
    let mut rows = Rows {
        out: Vec::new(),
        row: Wrapped::default(),
        used: 0,
    };
    let letters: Vec<(&str, Style)> = spans
        .iter()
        .flat_map(|s| s.content.graphemes(true).map(move |g| (g, s.style)))
        .collect();
    let mut at = 0;
    // Spaces between two words: they vanish where a row breaks.
    let mut spaces: Vec<(&str, Style)> = Vec::new();
    while at < letters.len() {
        let (letter, style) = letters[at];
        if letter.contains('\n') {
            spaces.clear();
            rows.end(None);
            at += 1;
            continue;
        }
        if letter == " " {
            spaces.push((letter, style));
            at += 1;
            continue;
        }
        let end = letters[at..]
            .iter()
            .position(|(l, _)| *l == " " || l.contains('\n'))
            .map_or(letters.len(), |n| at + n);
        let word = &letters[at..end];
        let size: usize = word.iter().map(|(l, _)| cells(l)).sum();
        if rows.used > 0
            && rows.used + spaces.len() + size > max
            && (size <= max || rows.used + spaces.len() + 8 > max)
        {
            rows.end(Some(" "));
            spaces.clear();
        }
        for (letter, style) in spaces.drain(..).chain(word.iter().copied()) {
            if rows.used + cells(letter) > max && rows.used > 0 {
                rows.end(Some(""));
            }
            rows.letter(letter, style);
        }
        at = end;
    }
    for (letter, style) in spaces {
        if rows.used < max {
            rows.letter(letter, style);
        }
    }
    rows.end(None);
    rows.out
}

/// A line's spans, with the line's own style under theirs.
pub fn spans(line: Line<'static>) -> Vec<Span<'static>> {
    let own = line.style;
    line.spans
        .into_iter()
        .map(|s| Span::styled(s.content, own.patch(s.style)))
        .collect()
}

/// Plain wrapped lines of one style.
pub fn paragraph(text: &str, max: usize, style: Style) -> Vec<Line<'static>> {
    wrap(&[Span::styled(text.replace('\t', "  "), style)], max)
        .into_iter()
        .map(|w| Line::from(w.spans))
        .collect()
}

/// Lines cut at the cell, not between words: JSON is one long word.
pub fn cut_lines(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.replace('\t', "  ").lines() {
        let (mut line, mut used) = (String::new(), 0);
        for letter in raw.graphemes(true) {
            if used + cells(letter) > max.max(1) {
                out.push(std::mem::take(&mut line));
                used = 0;
            }
            used += cells(letter);
            line += letter;
        }
        out.push(line);
    }
    out
}

fn in_order(text: &str, query: &str) -> bool {
    let mut letters = text.chars();
    query.chars().all(|q| letters.any(|c| c == q))
}

/// How well an item answers what was typed, higher is better: its name whole, its start, inside it, its
/// letters in order; another name of it; then the words of its description. Accents do not count.
pub fn score(query: &str, name: &str, about: &str, aliases: &[&str]) -> Option<i64> {
    let (q, n) = (fold(query.trim()), fold(name));
    let size = |s: &str| ot_base::js::len(s) as i64;
    let mut best = if n == q {
        Some(1000)
    } else if n.starts_with(&q) {
        Some(800 - size(&n))
    } else if let Some(at) = n.find(&q) {
        Some(600 - size(&n[..at]))
    } else {
        in_order(&n, &q).then(|| 400 - size(&n))
    };
    for alias in aliases {
        let alias = fold(alias);
        // Partly typed it stays under every match on a name: "/q" is /quyetdinh, not /exit by "quit".
        let found = if alias == q {
            999
        } else if alias.starts_with(&q) {
            300 - size(&alias)
        } else if let Some(at) = alias.find(&q) {
            250 - size(&alias[..at])
        } else {
            continue;
        };
        best = Some(best.map_or(found, |b| b.max(found)));
    }
    best.or_else(|| {
        let about = fold(about);
        let word = about
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w.starts_with(&q));
        if word {
            Some(200)
        } else {
            about.contains(&q).then_some(100)
        }
    })
}

/// The positions of the items that match, best first; all of them, in order, when nothing is typed.
pub fn rank<T>(items: &[T], query: &str, of: impl Fn(&T) -> (String, String, Vec<String>)) -> Vec<usize> {
    if fold(query.trim()).is_empty() {
        return (0..items.len()).collect();
    }
    let mut found: Vec<(i64, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let (name, about, aliases) = of(item);
            let aliases: Vec<&str> = aliases.iter().map(String::as_str).collect();
            Some((score(query, &name, &about, &aliases)?, i))
        })
        .collect();
    found.sort_by_key(|(score, i)| (-score, *i));
    found.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        let module = "tui/ui/text";
        let text = |a: &serde_json::Value| a.as_str().unwrap_or_default().to_owned();
        check_plain(module, "width", |a| width(&text(&a[0])).into());
        check_plain(module, "fold", |a| fold(&text(&a[0])).into());
        check_plain(module, "pad", |a| {
            pad(&text(&a[0]), a[1].as_u64().unwrap() as usize).into()
        });
        check_plain(module, "truncate", |a| {
            let max = a[1].as_u64().unwrap() as usize;
            if a.get(2).is_some_and(|k| k == true) {
                truncate_columns(&text(&a[0]), max)
            } else {
                truncate(&text(&a[0]), max)
            }
            .into()
        });
    }

    fn rows(text: &str, max: usize) -> Vec<(String, Option<&'static str>)> {
        let row = |w: Wrapped| (w.spans.iter().map(|s| s.content.as_ref()).collect(), w.joins);
        wrap(&[Span::raw(text.to_owned())], max)
            .into_iter()
            .map(row)
            .collect()
    }

    #[test]
    fn wrapping() {
        let want = |list: &[(&str, Option<&'static str>)]| {
            list.iter()
                .map(|(t, j)| ((*t).to_owned(), *j))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows("biên lãi gộp tăng", 9),
            want(&[("biên lãi", None), ("gộp tăng", Some(" "))])
        );
        assert_eq!(
            rows("a\n\n  b", 9),
            want(&[("a", None), ("", None), ("  b", None)])
        );
        assert_eq!(
            rows("0123456789abc", 5),
            want(&[("01234", None), ("56789", Some("")), ("abc", Some(""))])
        );
        // A decomposed accent stays on its letter.
        assert_eq!(
            rows("ti\u{301}n", 2),
            want(&[("ti\u{301}", None), ("n", Some(""))])
        );
        assert_eq!(rows("", 5), want(&[("", None)]));
        assert_eq!(cut_lines("abcdef\ngh", 4), ["abcd", "ef", "gh"]);
        assert_eq!(keep_end("/rất/dài/file.md", 8), "…file.md");
    }

    #[test]
    fn ranking() {
        let items = [
            ("connect", "Nhập API key", vec!["login"]),
            ("context", "Xem request", vec!["stats"]),
            ("compact", "Nén hội thoại", vec![]),
            ("exit", "Thoát", vec!["quit"]),
            ("quyetdinh", "Ghi nhật ký", vec![]),
        ];
        let find = |q: &str| {
            let of = |i: &(&str, &str, Vec<&str>)| {
                (
                    i.0.to_owned(),
                    i.1.to_owned(),
                    i.2.iter().map(|a| (*a).to_owned()).collect(),
                )
            };
            rank(&items, q, of)
                .into_iter()
                .map(|i| items[i].0)
                .collect::<Vec<_>>()
        };
        assert_eq!(find("con"), ["connect", "context"]);
        assert_eq!(find("login"), ["connect"]);
        assert_eq!(find("nen hoi"), ["compact"]);
        assert_eq!(find("q"), ["quyetdinh", "exit", "context"]);
        assert_eq!(find("").len(), 5);
        assert!(find("zzz").is_empty());
    }
}
