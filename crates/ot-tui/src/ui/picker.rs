//! A list to filter by typing. Every item is one row in straight columns; what does not fit ends in "…".

use super::editor::Editor;
use super::key::Key;
use super::text::{pad, rank, truncate, width};
use super::theme::{self, bold, fg};
use ratatui::style::Color;
use ratatui::text::{Line, Span};

#[derive(Clone, Debug)]
pub struct Item<T> {
    pub label: String,
    pub hint: String,
    pub mark: &'static str,
    pub mark_color: Color,
    /// A column of its own at the right.
    pub right: String,
    pub right_color: Color,
    /// Items of one group stand under its heading.
    pub group: String,
    /// Listed again elsewhere (favourites, recent): left out while filtering.
    pub shortcut: bool,
    pub value: T,
}

impl<T> Item<T> {
    pub fn new(label: impl Into<String>, value: T) -> Self {
        Self {
            label: label.into(),
            hint: String::new(),
            mark: " ",
            mark_color: theme::TANG,
            right: String::new(),
            right_color: theme::TX3,
            group: String::new(),
            shortcut: false,
            value,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    pub fn mark(mut self, mark: &'static str) -> Self {
        self.mark = mark;
        self
    }

    pub fn marked(self, mark: &'static str, color: Color) -> Self {
        Self {
            mark,
            mark_color: color,
            ..self
        }
    }

    /// ● or ○.
    pub fn on(self, on: bool) -> Self {
        if on {
            self.marked("●", theme::ACCENT)
        } else {
            self.marked("○", theme::TX3)
        }
    }

    pub fn right(mut self, right: impl Into<String>, color: Color) -> Self {
        (self.right, self.right_color) = (right.into(), color);
        self
    }

    pub fn group(mut self, group: impl Into<String>) -> Self {
        self.group = group.into();
        self
    }
}

pub enum Picked<T> {
    /// The key is not the list's.
    No,
    /// It moved or filtered.
    Moved,
    Chosen(T),
}

pub struct Picker<T> {
    items: Vec<Item<T>>,
    pub filter: Editor,
    placeholder: &'static str,
    index: usize,
    /// ←/→ jump between groups.
    pub jumps: bool,
    rows: std::cell::Cell<usize>,
}

pub struct List {
    pub lines: Vec<Line<'static>>,
    /// The filter's cursor, on the first line.
    pub cursor: u16,
}

impl<T: Clone + PartialEq> Picker<T> {
    pub fn new(items: Vec<Item<T>>) -> Self {
        Self {
            items,
            filter: Editor::line(""),
            placeholder: "gõ để lọc…",
            index: 0,
            jumps: false,
            rows: std::cell::Cell::new(10),
        }
    }

    pub fn placeholder(mut self, text: &'static str) -> Self {
        self.placeholder = text;
        self
    }

    fn visible(&self) -> Vec<usize> {
        let query = self.filter.text();
        let filtering = !query.trim().is_empty();
        let shown: Vec<usize> = (0..self.items.len())
            .filter(|i| !filtering || !self.items[*i].shortcut)
            .collect();
        let of = |i: &usize| {
            let item = &self.items[*i];
            (
                item.label.clone(),
                format!("{} {}", item.hint, item.group),
                Vec::new(),
            )
        };
        rank(&shown, query, of).into_iter().map(|i| shown[i]).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn current(&self) -> Option<&T> {
        let at = *self.visible().get(self.index)?;
        Some(&self.items[at].value)
    }

    fn key_of(&self) -> Option<(T, String)> {
        let item = &self.items[*self.visible().get(self.index)?];
        Some((item.value.clone(), item.group.clone()))
    }

    /// Other items, the same one highlighted.
    pub fn set(&mut self, items: Vec<Item<T>>) {
        let before = self.key_of();
        self.items = items;
        let visible = self.visible();
        let same = |i: &usize| {
            before.as_ref().is_some_and(|(value, group)| {
                self.items[*i].value == *value && self.items[*i].group == *group
            })
        };
        let found = visible.iter().position(same);
        self.index = found.unwrap_or_else(|| self.index.min(visible.len().saturating_sub(1)));
    }

    pub fn select(&mut self, is: impl Fn(&T) -> bool) {
        self.index = self
            .visible()
            .iter()
            .position(|i| is(&self.items[*i].value))
            .unwrap_or(0);
    }

    pub fn paste(&mut self, text: &str) {
        self.filter.insert(text);
        self.index = 0;
    }

    pub fn key(&mut self, key: &Key) -> Picked<T> {
        let visible = self.visible();
        let count = visible.len();
        let page = self.rows.get().max(1);
        match key.name.as_str() {
            "enter" => return self.current().cloned().map_or(Picked::Moved, Picked::Chosen),
            "up" | "ctrl+p" if count > 0 => self.index = (self.index + count - 1) % count,
            "down" | "ctrl+n" if count > 0 => self.index = (self.index + 1) % count,
            "pageup" => self.index = self.index.saturating_sub(page),
            "pagedown" => self.index = (self.index + page).min(count.saturating_sub(1)),
            "left" | "right" if self.jumps && self.filter.is_empty() => {
                let group = |i: usize| &self.items[visible[i]].group;
                let starts: Vec<usize> = (0..count)
                    .filter(|i| *i == 0 || group(*i) != group(i - 1))
                    .collect();
                let here = starts.iter().rposition(|s| *s <= self.index).unwrap_or(0);
                let to = if key.is("right") {
                    here + 1
                } else {
                    here.wrapping_sub(1)
                };
                self.index = starts.get(to).copied().unwrap_or(self.index);
            }
            "up" | "down" | "ctrl+p" | "ctrl+n" => {}
            _ => {
                let before = self.filter.text().to_owned();
                if !self.filter.key(key) {
                    return Picked::No;
                }
                if self.filter.text() != before {
                    self.index = 0;
                }
            }
        }
        Picked::Moved
    }

    /// `rows`: of the list itself, under the filter and a blank row.
    pub fn draw(&self, cells: usize, rows: usize) -> List {
        self.rows.set(rows);
        let visible = self.visible();
        let filter = self.filter.draw(cells.saturating_sub(2), 1, fg(theme::TX), &[]);
        let mut first = vec![Span::styled("/ ", fg(theme::TX3))];
        if self.filter.is_empty() {
            first.push(Span::styled(self.placeholder, fg(theme::TX3)));
        } else {
            first.extend(filter.lines.into_iter().flatten());
        }
        let mut lines = vec![Line::from(first), Line::default()];
        if visible.is_empty() {
            lines.push(Line::styled("Không có kết quả.", fg(theme::TX3)));
        }
        enum Row {
            Group(String),
            Item(usize),
        }
        let mut all = Vec::new();
        for (n, i) in visible.iter().enumerate() {
            let group = &self.items[*i].group;
            let new = n == 0 || self.items[visible[n - 1]].group != *group;
            if self.filter.is_empty() && !group.is_empty() && new {
                all.push(Row::Group(group.clone()));
            }
            all.push(Row::Item(n));
        }
        let label_cells = self
            .items
            .iter()
            .map(|i| width(&i.label))
            .max()
            .unwrap_or(0)
            .min((cells * 2 / 5).max(12));
        let right_cells = self.items.iter().map(|i| width(&i.right)).max().unwrap_or(0);
        let right_cells = if right_cells > 0 { right_cells + 2 } else { 0 };
        let hint_cells = cells.saturating_sub(4 + label_cells + 2 + right_cells);
        let at = all
            .iter()
            .position(|r| matches!(r, Row::Item(n) if *n == self.index))
            .unwrap_or(0);
        // One row less when the count has to show.
        let room = if all.len() > rows {
            rows.saturating_sub(1).max(1)
        } else {
            rows
        };
        let start = at.saturating_sub(room / 2).min(all.len().saturating_sub(room));
        for row in all.iter().skip(start).take(room) {
            let n = match row {
                Row::Group(name) => {
                    let rest = cells.saturating_sub(width(name) + 5);
                    lines.push(Line::from(vec![
                        Span::styled(format!("  {name} "), bold(theme::TX2)),
                        Span::styled("─".repeat(rest), fg(theme::RULE)),
                    ]));
                    continue;
                }
                Row::Item(n) => *n,
            };
            let (item, on) = (&self.items[visible[n]], n == self.index);
            let hint = truncate(&item.hint, hint_cells);
            let gap = hint_cells.saturating_sub(width(&hint));
            let mut spans = vec![
                Span::styled(if on { "› " } else { "  " }, bold(theme::ACCENT)),
                Span::styled(pad(item.mark, 2), fg(item.mark_color)),
                Span::styled(
                    pad(&item.label, label_cells),
                    if on { bold(theme::TX) } else { fg(theme::TX2) },
                ),
                Span::styled(format!("  {hint}"), fg(if on { theme::TX2 } else { theme::TX3 })),
            ];
            if right_cells > 0 {
                spans.push(Span::raw(" ".repeat(gap + 2)));
                spans.push(Span::styled(
                    pad(&item.right, right_cells - 2),
                    fg(item.right_color),
                ));
            }
            let line = Line::from(spans);
            lines.push(if on { picked(line, cells) } else { line });
        }
        if all.len() > rows {
            lines.push(Line::styled(
                format!("  {}/{}", self.index + 1, visible.len()),
                fg(theme::TX3),
            ));
        }
        List {
            lines,
            cursor: 2 + filter.cursor.0,
        }
    }
}

/// The row under the cursor, lit to the edge.
pub fn picked(mut line: Line<'static>, cells: usize) -> Line<'static> {
    let left = cells.saturating_sub(line.width());
    line.push_span(Span::raw(" ".repeat(left)));
    line.patch_style(ratatui::style::Style::new().bg(theme::RAISED))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Item<u8>> {
        vec![
            Item {
                shortcut: true,
                ..Item::new("Gemini", 2).group("Gần đây")
            },
            Item::new("Claude", 1).hint("Anthropic · 200k").group("Anthropic"),
            Item::new("Gemini", 2)
                .hint("Google · 1M")
                .group("Google")
                .right("[ghi]", theme::THAM),
            Item::new("Gemma", 3).group("Google"),
        ]
    }

    fn text(picker: &Picker<u8>, rows: usize) -> Vec<String> {
        picker
            .draw(60, rows)
            .lines
            .iter()
            .map(|l| l.to_string().trim_end().to_owned())
            .collect()
    }

    #[test]
    fn choosing() {
        let mut p = Picker::new(items());
        p.jumps = true;
        p.key(&Key::named("right"));
        p.key(&Key::named("right"));
        assert_eq!(p.current(), Some(&2));
        assert!(text(&p, 20)[2].starts_with("  Gần đây ──"));
        assert_eq!(
            text(&p, 20)[7],
            "›   Gemini  Google · 1M                                [ghi]"
        );
        p.set(items());
        assert_eq!(p.key_of().map(|k| k.1).as_deref(), Some("Google"));
        // A search lists each once.
        p.paste("gem");
        assert_eq!(text(&p, 20)[2..].len(), 2);
        assert!(matches!(p.key(&Key::named("enter")), Picked::Chosen(2 | 3)));
        p.key(&Key::named("z"));
        assert_eq!(text(&p, 20)[2], "Không có kết quả.");
        assert!(matches!(p.key(&Key::named("enter")), Picked::Moved));
        assert!(matches!(p.key(&Key::named("ctrl+o")), Picked::No));
    }

    #[test]
    fn a_long_list_shows_a_window() {
        let mut p = Picker::new((0..40).map(|i| Item::new(format!("mục {i}"), i)).collect());
        for _ in 0..3 {
            p.key(&Key::named("pagedown"));
        }
        p.key(&Key::named("up"));
        let rows = text(&p, 6);
        assert_eq!(
            (rows.len(), rows.last().map(String::as_str)),
            (8, Some("  30/40"))
        );
        assert!(rows.iter().any(|r| r.starts_with("›   mục 29")));
        p.key(&Key::named("pageup"));
        assert_eq!(p.current(), Some(&23));
    }
}
