//! Which part of an answer still being written is ready to show. A line shows once it ends, so half a heading
//! or half a table never flips between raw marks and the finished form. Two things come sooner: the last line
//! of plain prose, up to its first mark still open, and a note that a table is on its way.

use ot_base::look::Look;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub markdown: String,
    /// Rows of a table held back until it ends.
    pub held: usize,
    /// The cursor goes after the last word.
    pub writing: bool,
}

/// A list or quote item that has text: it can no longer become another block.
fn is_item(line: &str) -> bool {
    ot_base::re!(r"^\s*([-*+]|[0-9]{1,9}[.)]|>)\s+\S").is_match(line)
}

fn opens_block(line: &str) -> bool {
    ot_base::re!(r"^\s*(#|\||>|[-*+](\s|$)|[0-9]{1,9}[.)]?(\s|$)|`{1,3}|~{1,3}|[-*_=]+\s*$)").is_match(line)
}

fn settled(line: &str) -> &str {
    static LONE: LazyLock<Look> = LazyLock::new(|| Look::new(r"(?<!\*)\*(?!\*)"));
    let odd = |at: Vec<usize>| {
        if at.len() % 2 == 1 {
            at.last().copied()
        } else {
            None
        }
    };
    let all = |mark: &str| line.match_indices(mark).map(|(i, _)| i).collect::<Vec<_>>();
    let marker = ot_base::re!(r"^\s*[*]\s").find(line).map_or(0, |m| m.len());
    let base = line.as_ptr() as usize;
    let lone = LONE
        .find_iter(&line[marker..])
        .map(|m| m.as_ptr() as usize - base)
        .collect();
    let link = ot_base::re!(r"\[[^\]]*(\](\([^)]*)?)?$")
        .find(line)
        .map(|m| m.start());
    let cut = [odd(all("**")), odd(all("`")), odd(lone), link]
        .into_iter()
        .flatten()
        .min();
    cut.map_or(line, |at| line[..at].trim_end())
}

/// What the unfinished last line can show.
fn partial(line: &str) -> &str {
    if line.trim().is_empty() || (opens_block(line) && !is_item(line)) {
        return "";
    }
    let shown = settled(line);
    if is_item(shown) || (!shown.trim().is_empty() && !opens_block(shown)) {
        shown
    } else {
        ""
    }
}

pub fn view(text: &str, done: bool) -> View {
    if done {
        return View {
            markdown: text.trim_end().to_owned(),
            ..View::default()
        };
    }
    let (whole, last) = text.rsplit_once('\n').map_or((None, text), |(w, l)| (Some(w), l));
    let mut lines: Vec<&str> = whole.map(|w| w.split('\n').collect()).unwrap_or_default();
    let mut fence = None;
    for line in &lines {
        if let Some(m) = ot_base::re!(r"^\s{0,3}(`{3,}|~{3,})").captures(line) {
            let mark = m[1].chars().next();
            if fence.is_none() {
                fence = mark;
            } else if fence == mark {
                fence = None;
            }
        }
    }
    let is_row = |line: &str| line.trim_start().starts_with('|');
    let mut held = 0;
    if fence.is_none() && (last.is_empty() || is_row(last)) {
        let start = lines.iter().rposition(|l| !is_row(l)).map_or(0, |i| i + 1);
        if start < lines.len() {
            let rule = ot_base::re!(r"^\s*\|?\s*:?-{2,}");
            held = lines[start..].iter().filter(|l| !rule.is_match(l)).count()
                + usize::from(!last.trim().is_empty());
            lines.truncate(start);
        }
    }
    let mut body = lines.join("\n");
    let mut writing = false;
    if held == 0 && !last.is_empty() {
        let shown = if fence.is_some() {
            // A closing fence still being typed is not code.
            Some(last)
                .filter(|l| !ot_base::re!(r"^\s*(`+|~+)\s*$").is_match(l))
                .unwrap_or_default()
        } else {
            writing = !partial(last).is_empty();
            partial(last)
        };
        if !shown.is_empty() {
            if !body.is_empty() {
                body.push('\n');
            }
            body += shown;
        }
    }
    body.truncate(body.trim_end().len());
    View {
        markdown: body,
        held,
        writing,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::view;
    use serde_json::json;

    #[test]
    fn as_before() {
        ot_golden::check_plain("tui/ui/stream-view", "streamView", |a| {
            let v = view(a[0].as_str().unwrap(), a[1].as_bool().unwrap());
            let cursor = if v.writing { " ▍" } else { "" };
            json!({ "markdown": v.markdown + cursor, "heldTableRows": v.held })
        });
    }
}
