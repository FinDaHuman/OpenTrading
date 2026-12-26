//! Every text field of the app: the prompt, a filter, a form's box. A paste or a picture sits in the text as
//! one character of a private range, drawn as its label: the cursor steps over it and one Backspace takes all
//! of it, without a rule of its own anywhere.

use super::key::Key;
use super::text::cells;
use super::theme;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const FIRST_PILL: u32 = 0x10_0000;
/// Steps Ctrl+Z goes back.
const UNDO: usize = 200;

pub fn pill(id: u32) -> char {
    char::from_u32(FIRST_PILL + id).unwrap_or('\u{fffd}')
}

/// The number of the pill a character stands for.
pub fn pill_id(c: char) -> Option<u32> {
    (c as u32).checked_sub(FIRST_PILL)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    Typing,
    Other,
}

#[derive(Debug, Default)]
pub struct Editor {
    text: String,
    cursor: usize,
    /// Where a selection began.
    anchor: Option<usize>,
    /// The column ↑ and ↓ keep to.
    goal: Option<usize>,
    undo: Vec<(String, usize)>,
    redo: Vec<(String, usize)>,
    last: Option<Edit>,
    labels: HashMap<u32, (String, Style)>,
    /// One line: a newline becomes a space.
    pub single: bool,
    width: Cell<usize>,
    top: Cell<usize>,
}

/// The rows a field shows.
#[derive(Debug, Default)]
pub struct Drawn {
    pub lines: Vec<Line<'static>>,
    pub cursor: (u16, u16),
    /// All of its rows, shown or not.
    pub total: usize,
}

struct Unit {
    at: Range<usize>,
    cells: usize,
}

impl Editor {
    pub fn line(text: &str) -> Self {
        let mut editor = Self {
            single: true,
            ..Self::default()
        };
        editor.set(text);
        editor
    }

    pub fn multi(text: &str) -> Self {
        let mut editor = Self::default();
        editor.set(text);
        editor
    }

    /// With pills as their characters.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Replaces everything; Ctrl+Z does not bring the old text back.
    pub fn set(&mut self, text: &str) {
        self.text = text.to_owned();
        self.cursor = self.text.len();
        self.anchor = None;
        (self.undo, self.redo, self.last, self.goal) = Default::default();
    }

    pub fn move_to(&mut self, at: usize) {
        self.cursor = at.min(self.text.len());
        while !self.text.is_char_boundary(self.cursor) {
            self.cursor -= 1;
        }
        (self.anchor, self.goal, self.last) = Default::default();
    }

    pub fn label(&mut self, id: u32, label: &str, style: Style) {
        self.labels.insert(id, (label.to_owned(), style));
    }

    pub fn selection(&self) -> Option<Range<usize>> {
        let anchor = self.anchor.filter(|a| *a != self.cursor)?;
        Some(anchor.min(self.cursor)..anchor.max(self.cursor))
    }

    pub fn select(&mut self, range: Range<usize>) {
        (self.anchor, self.cursor) = (Some(range.start), range.end);
    }

    /// As a drag does: from where it began to here.
    pub fn select_to(&mut self, to: usize) {
        self.select(self.anchor.unwrap_or(self.cursor)..to);
    }

    pub fn unselect(&mut self) {
        self.anchor = None;
    }

    fn save(&mut self, edit: Edit) {
        if edit == Edit::Other || self.last != Some(edit) {
            self.undo.push((self.text.clone(), self.cursor));
            if self.undo.len() > UNDO {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = Some(edit);
        self.goal = None;
    }

    fn replace(&mut self, range: Range<usize>, with: &str, edit: Edit) {
        self.save(edit);
        self.text.replace_range(range.clone(), with);
        self.cursor = range.start + with.len();
        self.anchor = None;
    }

    /// Puts text at the cursor, over the selection.
    pub fn insert(&mut self, text: &str) {
        let text: String = if self.single {
            text.replace(['\n', '\r'], " ")
        } else {
            text.to_owned()
        };
        let range = self.selection().unwrap_or(self.cursor..self.cursor);
        // A word is one step back, not a letter.
        let edit = if text.chars().count() == 1 && !text.starts_with(char::is_whitespace) && range.is_empty()
        {
            Edit::Typing
        } else {
            Edit::Other
        };
        self.replace(range, &text, edit);
    }

    pub fn delete(&mut self, range: Range<usize>) {
        if !range.is_empty() {
            self.replace(range, "", Edit::Other);
        }
    }

    fn back(&self, from: usize) -> usize {
        self.text[..from]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self, from: usize) -> usize {
        self.text[from..]
            .graphemes(true)
            .next()
            .map_or(from, |g| from + g.len())
    }

    fn word_back(&self) -> usize {
        let before = self.text[..self.cursor].trim_end();
        if before.ends_with(|c| pill_id(c).is_some()) {
            return self.back(before.len());
        }
        let stop = |c: char| c.is_whitespace() || pill_id(c).is_some();
        before
            .char_indices()
            .rev()
            .find(|(_, c)| stop(*c))
            .map_or(0, |(i, c)| i + c.len_utf8())
    }

    fn word_next(&self) -> usize {
        let rest = &self.text[self.cursor..];
        let skipped = rest.len() - rest.trim_start().len();
        let word = &rest[skipped..];
        self.cursor + skipped + word.find(char::is_whitespace).unwrap_or(word.len())
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i)
    }

    fn go(&mut self, to: usize, keep: bool) {
        if keep {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        (self.cursor, self.goal, self.last) = (to, None, None);
    }

    fn step(&mut self, back: bool) {
        let (from, to) = if back {
            (&mut self.undo, &mut self.redo)
        } else {
            (&mut self.redo, &mut self.undo)
        };
        if let Some((text, cursor)) = from.pop() {
            to.push((std::mem::replace(&mut self.text, text), self.cursor));
            self.cursor = cursor;
        }
        (self.anchor, self.last, self.goal) = Default::default();
    }

    /// Up or down a row on the screen; false at the first or last one.
    pub fn vertical(&mut self, down: bool, keep: bool) -> bool {
        // Not drawn yet: nothing wraps.
        let width = Some(self.width.get()).filter(|w| *w > 0).unwrap_or(4096);
        let rows = self.rows(width);
        let (row, column) = self.place(&rows, self.cursor);
        let Some(to) = (if down {
            Some(row + 1).filter(|r| *r < rows.len())
        } else {
            row.checked_sub(1)
        }) else {
            return false;
        };
        let goal = self.goal.unwrap_or(column);
        let at = self.at_column(&rows, to, goal);
        self.go(at, keep);
        self.goal = Some(goal);
        true
    }

    /// True when the key was the field's.
    pub fn key(&mut self, key: &Key) -> bool {
        if let Some(c) = key.types {
            if pill_id(c).is_none() {
                self.insert(&c.to_string());
            }
            return true;
        }
        let selection = self.selection();
        let name = key.name.replace("shift+", "");
        let keep = key.shift;
        match name.as_str() {
            "backspace" | "ctrl+h" => self.delete(selection.unwrap_or(self.back(self.cursor)..self.cursor)),
            "delete" | "ctrl+d" => self.delete(selection.unwrap_or(self.cursor..self.next(self.cursor))),
            "ctrl+w" | "alt+backspace" | "ctrl+backspace" => {
                self.delete(selection.unwrap_or(self.word_back()..self.cursor))
            }
            "alt+d" | "ctrl+delete" => self.delete(selection.unwrap_or(self.cursor..self.word_next())),
            "ctrl+u" => self.delete(selection.unwrap_or(self.line_start()..self.cursor)),
            "ctrl+k" => self.delete(selection.unwrap_or(self.cursor..self.line_end())),
            "left" | "ctrl+b" => {
                let to = selection
                    .filter(|_| !keep)
                    .map_or_else(|| self.back(self.cursor), |s| s.start);
                self.go(to, keep);
            }
            "right" | "ctrl+f" => {
                let to = selection
                    .filter(|_| !keep)
                    .map_or_else(|| self.next(self.cursor), |s| s.end);
                self.go(to, keep);
            }
            "ctrl+left" | "alt+left" | "alt+b" => self.go(self.word_back(), keep),
            "ctrl+right" | "alt+right" | "alt+f" => self.go(self.word_next(), keep),
            "home" | "ctrl+a" => self.go(self.line_start(), keep),
            "end" | "ctrl+e" => self.go(self.line_end(), keep),
            "up" | "down" if self.single => return false,
            "up" => return self.vertical(false, keep),
            "down" => return self.vertical(true, keep),
            "ctrl+j" if !self.single => self.insert("\n"),
            "ctrl+z" | "ctrl+-" => self.step(!keep),
            "ctrl+y" | "ctrl+." => self.step(false),
            _ => return false,
        }
        true
    }

    fn label_of(&self, letter: &str) -> Option<&(String, Style)> {
        self.labels.get(&pill_id(letter.chars().next()?)?)
    }

    fn rows(&self, width: usize) -> Vec<Range<usize>> {
        let width = width.max(1);
        let mut rows = Vec::new();
        let (mut start, mut used) = (0, 0);
        // After the last space of the row: where it may break.
        let mut gap: Option<(usize, usize)> = None;
        for (i, letter) in self.text.grapheme_indices(true) {
            let end = i + letter.len();
            if letter.contains('\n') {
                rows.push(start..i);
                (start, used, gap) = (end, 0, None);
                continue;
            }
            let size = self
                .label_of(letter)
                .map_or_else(|| cells(letter), |l| super::text::width(&l.0).min(width));
            if used + size > width && i > start && letter != " " {
                let (at, before) = gap.take().filter(|g| g.0 > start).unwrap_or((i, used));
                rows.push(start..at);
                (start, used) = (at, used - before);
            }
            used += size;
            if letter == " " {
                gap = Some((end, used));
            }
        }
        rows.push(start..self.text.len());
        rows
    }

    fn units(&self, row: &Range<usize>, width: usize) -> Vec<Unit> {
        let unit = |(i, letter): (usize, &str)| Unit {
            at: row.start + i..row.start + i + letter.len(),
            cells: self
                .label_of(letter)
                .map_or_else(|| cells(letter), |l| super::text::width(&l.0).min(width)),
        };
        self.text[row.clone()].grapheme_indices(true).map(unit).collect()
    }

    /// Row and column of a place in the text.
    fn place(&self, rows: &[Range<usize>], at: usize) -> (usize, usize) {
        let row = rows.iter().rposition(|r| r.start <= at).unwrap_or(0);
        let before = self.units(&rows[row], self.width.get().max(1));
        (
            row,
            before.iter().filter(|u| u.at.start < at).map(|u| u.cells).sum(),
        )
    }

    fn at_column(&self, rows: &[Range<usize>], row: usize, column: usize) -> usize {
        let Some(range) = rows.get(row) else {
            return self.text.len();
        };
        let mut used = 0;
        for unit in self.units(range, self.width.get().max(1)) {
            if used + unit.cells.div_ceil(2) > column {
                return unit.at.start;
            }
            used += unit.cells;
        }
        // The end of a wrapped row is the start of the next.
        let wrapped = rows.get(row + 1).is_some_and(|next| next.start == range.end);
        if wrapped && !range.is_empty() {
            self.back(range.end)
        } else {
            range.end
        }
    }

    /// The place in the text under a cell of the field.
    pub fn under(&self, x: usize, y: usize) -> usize {
        let rows = self.rows(self.width.get());
        self.at_column(&rows, (self.top.get() + y).min(rows.len() - 1), x)
    }

    /// `marks`: parts drawn in another style.
    pub fn draw(&self, width: usize, height: usize, style: Style, marks: &[(Range<usize>, Style)]) -> Drawn {
        // The cursor needs a cell after a full row.
        let width = width.saturating_sub(1).max(1);
        self.width.set(width);
        let rows = self.rows(width);
        let (row, column) = self.place(&rows, self.cursor);
        let height = height.max(1);
        let top = self
            .top
            .get()
            .min(rows.len().saturating_sub(height))
            .clamp((row + 1).saturating_sub(height), row);
        self.top.set(top);
        let selected = self.selection().unwrap_or_default();
        let mut lines = Vec::new();
        for range in rows.iter().skip(top).take(height) {
            let mut spans: Vec<Span<'static>> = Vec::new();
            for unit in self.units(range, width) {
                let letter = &self.text[unit.at.clone()];
                let mark = marks
                    .iter()
                    .find(|m| m.0.contains(&unit.at.start))
                    .map_or(style, |m| m.1);
                let (text, mut own) = self.label_of(letter).map_or_else(
                    || (letter.replace('\t', " "), mark),
                    |(label, own)| (super::text::truncate(label, width), *own),
                );
                if selected.contains(&unit.at.start) {
                    own = own.bg(theme::mix(theme::PANEL, theme::SAN, 0.35));
                }
                match spans.last_mut().filter(|s| s.style == own) {
                    Some(last) => last.content.to_mut().push_str(&text),
                    None => spans.push(Span::styled(text, own)),
                }
            }
            lines.push(Line::from(spans));
        }
        Drawn {
            lines,
            cursor: (column.min(width) as u16, (row - top) as u16),
            total: rows.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(editor: &mut Editor, keys: &str) {
        for name in keys.split(' ') {
            editor.key(&Key::named(name));
        }
    }

    fn shown(editor: &Editor, width: usize, height: usize) -> (Vec<String>, (u16, u16)) {
        let drawn = editor.draw(width, height, Style::new(), &[]);
        (
            drawn.lines.iter().map(ToString::to_string).collect(),
            drawn.cursor,
        )
    }

    #[test]
    fn typing_and_undoing() {
        let mut e = Editor::default();
        typed(&mut e, "g i á");
        e.insert(" ");
        typed(&mut e, "F P T");
        assert_eq!(e.text(), "giá FPT");
        typed(&mut e, "ctrl+z");
        assert_eq!(e.text(), "giá ");
        typed(&mut e, "ctrl+y ctrl+w ctrl+w");
        assert_eq!(e.text(), "");
        typed(&mut e, "ctrl+z ctrl+z home shift+right shift+right");
        assert_eq!((e.text(), e.selection()), ("giá FPT", Some(0..2)));
        typed(&mut e, "x end left ctrl+k ctrl+j");
        assert_eq!(e.text(), "xá FP\n");
        typed(&mut e, "ctrl+a ctrl+u backspace ctrl+u");
        assert_eq!(e.text(), "");
        let mut one = Editor::line("a");
        one.insert("b\nc");
        assert_eq!(one.text(), "ab c");
        assert!(!one.key(&Key::named("enter")) && !one.key(&Key::named("up")));
    }

    #[test]
    fn rows_and_the_cursor() {
        let mut e = Editor::multi("biên lãi gộp\n\ntăng");
        assert_eq!(
            shown(&e, 10, 5),
            (
                vec!["biên lãi ".into(), "gộp".into(), String::new(), "tăng".into()],
                (4, 3)
            )
        );
        // Only as many rows as there is room for, around the cursor.
        assert_eq!(shown(&e, 10, 2).0, ["", "tăng"]);
        typed(&mut e, "up up");
        assert_eq!(shown(&e, 10, 2), (vec!["gộp".into(), String::new()], (3, 0)));
        typed(&mut e, "up");
        assert_eq!(shown(&e, 10, 2).1, (4, 0));
        assert!(!e.vertical(false, false));
        e.move_to(0);
        shown(&e, 10, 4);
        assert_eq!(
            (e.under(5, 0), e.under(99, 1), e.under(0, 9)),
            (6, "biên lãi gộp".len(), "biên lãi gộp\n\n".len())
        );
        let long = Editor::multi("0123456789");
        assert_eq!(shown(&long, 6, 5), (vec!["01234".into(), "56789".into()], (5, 1)));
    }

    #[test]
    fn a_pill_is_one_letter() {
        let mut e = Editor::default();
        e.insert("xem ");
        e.label(1, "[Pasted text #1 +49 lines]", Style::new());
        e.insert(&pill(1).to_string());
        e.insert(" nhé");
        assert_eq!(shown(&e, 40, 2).0, ["xem [Pasted text #1 +49 lines] nhé"]);
        typed(&mut e, "ctrl+w backspace backspace");
        assert_eq!(e.text(), "xem ");
        typed(&mut e, "ctrl+z");
        assert_eq!(shown(&e, 40, 2).0, ["xem [Pasted text #1 +49 lines]"]);
        typed(&mut e, "ctrl+w");
        assert_eq!(e.text(), "xem ");
        assert_eq!(shown(&e, 12, 3).0.len(), 1);
    }
}
