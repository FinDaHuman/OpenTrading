//! An answer's Markdown as rows. Figures that say up or down take the price board's colours; the words stay
//! exactly as the model wrote them.

use super::Row;
use super::highlight::Highlighter;
use super::links;
use super::text::{self, Wrapped, wrap};
use super::theme::{self, bold, fg};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// The model's reasoning: grey, so that it never reads as the answer.
    pub muted: bool,
    /// The terminal opens links itself; without it the address is written out.
    pub links: bool,
    /// Cells free at each side of the column, for a table that needs them.
    pub margin: usize,
}

struct Prefix {
    /// Drawn once, on the first row: a bullet.
    first: Option<Vec<Span<'static>>>,
    rest: Vec<Span<'static>>,
}

#[derive(Default)]
struct Table {
    align: Vec<Alignment>,
    rows: Vec<Vec<Vec<Span<'static>>>>,
}

struct Renderer<'a> {
    width: usize,
    look: Look,
    highlighter: &'a mut Highlighter,
    out: Vec<Row>,
    prefixes: Vec<Prefix>,
    /// The number of the next item, per open list.
    lists: Vec<Option<u64>>,
    inline: Vec<Span<'static>>,
    styles: Vec<Style>,
    heading: Option<HeadingLevel>,
    code: Option<(String, String)>,
    table: Option<Table>,
    link: Option<(String, usize)>,
    /// A blank row belongs before the next block.
    gap: bool,
}

pub fn render(source: &str, width: usize, look: Look, highlighter: &mut Highlighter) -> Vec<Row> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut r = Renderer {
        width: width.max(8),
        look,
        highlighter,
        out: Vec::new(),
        prefixes: Vec::new(),
        lists: Vec::new(),
        inline: Vec::new(),
        styles: vec![fg(if look.muted { theme::TX3 } else { theme::TX })],
        heading: None,
        code: None,
        table: None,
        link: None,
        gap: false,
    };
    for event in Parser::new_ext(source, options) {
        r.event(event);
    }
    r.flush();
    r.out
}

/// The numbers of sources, "[1]", in the colour of links.
fn sources(spans: Vec<Span<'static>>) -> Vec<Span<'static>> {
    let mark = ot_base::re!(r"\[[0-9]{1,2}\]");
    // The parser hands "[", "1" and "]" over one by one.
    let mut joined: Vec<Span<'static>> = Vec::with_capacity(spans.len());
    for span in spans {
        match joined.last_mut().filter(|l| l.style == span.style) {
            Some(last) => last.content.to_mut().push_str(&span.content),
            None => joined.push(span),
        }
    }
    let mut out = Vec::with_capacity(joined.len());
    for span in joined {
        let mut from = 0;
        // Code keeps its own colours, and so do links.
        let found = mark
            .find_iter(&span.content)
            .filter(|_| span.style.bg.is_none() && span.style.fg != Some(theme::ACCENT));
        for m in found {
            out.push(Span::styled(span.content[from..m.start()].to_owned(), span.style));
            out.push(Span::styled(m.as_str().to_owned(), span.style.fg(theme::ACCENT)));
            from = m.end();
        }
        if from == 0 {
            out.push(span);
        } else if from < span.content.len() {
            out.push(Span::styled(span.content[from..].to_owned(), span.style));
        }
    }
    out.retain(|s| !s.content.is_empty());
    out
}

/// "+2,4%" green, "−1,3%" red. Elsewhere in prose a minus is a range ("5-7%"), so it needs a space before it.
fn board(spans: Vec<Span<'static>>) -> Vec<Span<'static>> {
    let figure = ot_base::re!(r"(^|[\s(\[])(([+▲])|([-−–▼]))\s?[0-9][0-9.,]*\s?%");
    let mut out = Vec::with_capacity(spans.len());
    for span in spans {
        let (source, mut from) = (span.content.as_ref(), 0);
        for m in figure.captures_iter(source) {
            let start = m.get(2).map_or(0, |g| g.start());
            let end = m.get(0).map_or(0, |g| g.end());
            let color = if m.get(3).is_some() {
                theme::TANG
            } else {
                theme::GIAM
            };
            if start > from {
                out.push(Span::styled(source[from..start].to_owned(), span.style));
            }
            out.push(Span::styled(source[start..end].to_owned(), span.style.fg(color)));
            from = end;
        }
        if from == 0 {
            out.push(span);
        } else if from < source.len() {
            out.push(Span::styled(source[from..].to_owned(), span.style));
        }
    }
    out
}

fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.content.as_ref()).collect()
}

fn is_figure(text: &str) -> bool {
    let text = text.trim();
    matches!(text, "" | "-" | "–" | "—" | "n/a" | "N/A")
        || ot_base::re!(r"^[~≈<>]?\s?[+\-−▲▼]?\s?[0-9][0-9.,\s]*\s?(%|x|[%\p{L}/₫đ.]{0,8})$").is_match(text)
}

impl Renderer<'_> {
    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or_default()
    }

    fn push_style(&mut self, change: impl FnOnce(Style) -> Style) {
        self.styles.push(change(self.style()));
    }

    fn room(&self) -> usize {
        let used: usize = self
            .prefixes
            .iter()
            .map(|p| p.rest.iter().map(Span::width).sum::<usize>())
            .sum();
        self.width.saturating_sub(used).max(8)
    }

    /// One row under the open lists and quotes.
    fn row(&mut self, spans: Vec<Span<'static>>, gutter: usize, joins: Option<&'static str>) {
        let mut line: Vec<Span<'static>> = Vec::new();
        for prefix in &mut self.prefixes {
            line.extend(prefix.first.take().unwrap_or_else(|| prefix.rest.clone()));
        }
        // A bullet is text of the answer; the space it leaves on the next rows is not.
        let used: usize = line.iter().map(Span::width).sum();
        let indent = if joins.is_some() || line.iter().all(|s| s.content.trim().is_empty()) {
            used
        } else {
            0
        };
        line.extend(spans);
        self.out.push(Row {
            ground: None,
            shift: 0,
            line: Line::from(line),
            gutter: if gutter > 0 { used + gutter } else { indent },
            joins,
        });
    }

    fn block(&mut self) {
        self.flush();
        if std::mem::take(&mut self.gap) && !self.out.is_empty() {
            let bars: Vec<Span<'static>> = self
                .prefixes
                .iter()
                .filter(|p| p.first.is_none())
                .flat_map(|p| p.rest.clone())
                .collect();
            let gutter = bars.iter().map(Span::width).sum();
            self.out.push(Row {
                line: Line::from(bars),
                gutter,
                joins: None,
                ground: None,
                shift: 0,
            });
        }
    }

    fn wrapped(&mut self, spans: Vec<Span<'static>>) {
        for Wrapped { spans, joins } in wrap(&spans, self.room()) {
            self.row(spans, 0, joins);
        }
    }

    fn flush(&mut self) {
        if self.inline.is_empty() {
            return;
        }
        let mut spans = std::mem::take(&mut self.inline);
        if !self.look.muted {
            spans = board(sources(spans));
        }
        self.wrapped(spans);
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => {
                if let Some((_, code)) = &mut self.code {
                    *code += &t;
                } else {
                    self.word(&t, self.style());
                }
            }
            Event::Code(t) => {
                let style = if self.look.muted {
                    self.style().fg(theme::TX2)
                } else {
                    self.style().bg(theme::PANEL)
                };
                self.word(&t, style);
            }
            Event::SoftBreak => self.word(" ", self.style()),
            Event::HardBreak => self.word("\n", self.style()),
            Event::Rule => {
                self.block();
                let cells = self.room();
                let shade = |i: usize| {
                    Span::styled(
                        "─",
                        fg(theme::mix(theme::TX3, theme::BG, i as f64 / cells as f64)),
                    )
                };
                self.row((0..cells).map(shade).collect(), cells, None);
                self.gap = true;
            }
            Event::TaskListMarker(done) => {
                let mark = if done {
                    ("✓ ", theme::TANG)
                } else {
                    ("○ ", theme::TX3)
                };
                self.word(mark.0, fg(mark.1));
            }
            Event::InlineHtml(t) | Event::Html(t) => {
                let line_break = ot_base::re!(r"(?i)^<br\s*/?>$").is_match(t.trim());
                self.word(if line_break { "\n" } else { &t }, self.style());
            }
            _ => {}
        }
    }

    fn word(&mut self, text: &str, style: Style) {
        // A cell cannot hold rows of its own source.
        let text = if self.table.is_some() {
            text.replace('\n', " ")
        } else {
            text.to_owned()
        };
        self.inline.push(Span::styled(text, style));
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => self.block(),
            Tag::Heading { level, .. } => {
                self.block();
                self.heading = Some(level);
                let muted = self.look.muted;
                let color = match level {
                    _ if muted => theme::TX2,
                    HeadingLevel::H1 | HeadingLevel::H2 | HeadingLevel::H3 => theme::TX,
                    _ => theme::TX2,
                };
                self.push_style(|_| bold(color));
            }
            Tag::BlockQuote(_) => {
                self.block();
                let bar = vec![Span::styled("▎ ", fg(theme::RULE))];
                self.prefixes.push(Prefix {
                    first: None,
                    rest: bar,
                });
                self.push_style(|s| s.fg(theme::TX2).add_modifier(Modifier::ITALIC));
            }
            Tag::CodeBlock(kind) => {
                self.block();
                let lang = if let CodeBlockKind::Fenced(lang) = kind {
                    lang.to_string()
                } else {
                    String::new()
                };
                self.code = Some((lang, String::new()));
            }
            Tag::List(first) => {
                if self.lists.is_empty() {
                    self.block();
                } else {
                    self.flush();
                    self.gap = false;
                }
                self.lists.push(first);
            }
            Tag::Item => {
                self.flush();
                let deep = self.lists.len();
                let mark = if let Some(Some(n)) = self.lists.last_mut() {
                    *n += 1;
                    format!("{}. ", *n - 1)
                } else {
                    ["• ", "◦ ", "▪ "][(deep.max(1) - 1).min(2)].to_owned()
                };
                if std::mem::take(&mut self.gap) && deep == 1 {
                    self.gap = true;
                    self.block();
                }
                let cells = text::width(&mark);
                self.prefixes.push(Prefix {
                    first: Some(vec![Span::styled(mark, fg(theme::TX3))]),
                    rest: vec![Span::raw(" ".repeat(cells))],
                });
            }
            Tag::Table(align) => {
                self.block();
                self.table = Some(Table {
                    align,
                    rows: Vec::new(),
                });
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.rows.push(Vec::new());
                }
            }
            Tag::Emphasis => self.push_style(|s| s.add_modifier(Modifier::ITALIC)),
            Tag::Strong => {
                let color = if self.look.muted { theme::TX2 } else { theme::TX };
                let heading = self.heading.is_some();
                self.push_style(|s| if heading { s } else { s.fg(color) }.add_modifier(Modifier::BOLD));
            }
            Tag::Strikethrough => self.push_style(|s| s.add_modifier(Modifier::CROSSED_OUT)),
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                let address = dest_url.to_string();
                let muted = self.look.muted;
                let opens = self.look.links && address.contains("://");
                self.push_style(|s| {
                    let s = if muted { s } else { s.fg(theme::ACCENT) };
                    if opens {
                        links::style(s, &address)
                    } else {
                        s.add_modifier(Modifier::UNDERLINED)
                    }
                });
                self.link = Some((address, self.inline.len()));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph => {
                self.flush();
                self.gap = true;
            }
            TagEnd::Heading(level) => {
                let spans = std::mem::take(&mut self.inline);
                self.styles.pop();
                self.heading = None;
                self.wrapped(spans);
                self.gap = level != HeadingLevel::H1;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.prefixes.pop();
                self.styles.pop();
                self.gap = true;
            }
            TagEnd::CodeBlock => {
                if let Some((lang, code)) = self.code.take() {
                    self.code_block(&lang, &code);
                }
                self.gap = true;
            }
            TagEnd::List(_) => {
                self.lists.pop();
                self.gap = self.lists.is_empty();
            }
            TagEnd::Item => {
                self.flush();
                if self.prefixes.last().is_some_and(|p| p.first.is_some()) {
                    self.row(Vec::new(), 0, None);
                }
                self.prefixes.pop();
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.inline);
                if let Some(row) = self.table.as_mut().and_then(|t| t.rows.last_mut()) {
                    row.push(cell);
                }
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    self.table(table);
                }
                self.gap = true;
            }
            TagEnd::Link | TagEnd::Image => {
                self.styles.pop();
                if let Some((address, from)) = self.link.take()
                    && !self.look.links
                    && plain(&self.inline[from.min(self.inline.len())..]) != address
                {
                    self.word(&format!(" ({address})"), fg(theme::TX3));
                }
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough => {
                self.styles.pop();
            }
            _ => {}
        }
    }

    fn code_block(&mut self, lang: &str, code: &str) {
        let frame = fg(theme::RULE);
        let cells = self.room();
        let name = lang.split_whitespace().next().unwrap_or("code").to_owned();
        let name = if name.is_empty() { "code".to_owned() } else { name };
        let rest = cells.saturating_sub(text::width(&name) + 5);
        self.row(
            vec![
                Span::styled("╭─ ", frame),
                Span::styled(name, fg(theme::TX3)),
                Span::styled(format!(" {}", "─".repeat(rest)), frame),
            ],
            cells,
            None,
        );
        let lines = self.highlighter.lines(lang, code.trim_end_matches('\n'));
        for line in lines.iter() {
            let line = if self.look.muted {
                line.iter()
                    .map(|s| Span::styled(s.content.clone(), fg(theme::TX2)))
                    .collect()
            } else {
                line.clone()
            };
            for (n, part) in cut(line, cells.saturating_sub(2)).into_iter().enumerate() {
                let mut spans = vec![Span::styled("│ ", frame)];
                spans.extend(part);
                self.row(spans, 2, (n > 0).then_some(""));
            }
        }
        self.row(
            vec![Span::styled(format!("╰{}", "─".repeat(cells - 1)), frame)],
            cells,
            None,
        );
    }

    fn table(&mut self, table: Table) {
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let cell = |row: usize, c: usize| table.rows[row].get(c).map(|s| plain(s)).unwrap_or_default();
        let body = 1..table.rows.len();
        // Columns of figures line up at the right unless the model said otherwise.
        let figures: Vec<bool> = (0..columns)
            .map(|c| !body.is_empty() && body.clone().all(|r| is_figure(&cell(r, c))))
            .collect();
        let natural: Vec<usize> = (0..columns)
            .map(|c| {
                (0..table.rows.len())
                    .map(|r| text::width(&cell(r, c)))
                    .max()
                    .unwrap_or(0)
                    .max(1)
            })
            .collect();
        // Space between the columns and one line under the head: no box around it.
        const BETWEEN: usize = 3;
        let gaps = BETWEEN * (columns - 1);
        let longest = |row: usize, c: usize| {
            cell(row, c)
                .split_whitespace()
                .map(text::width)
                .max()
                .unwrap_or(0)
        };
        let columns_of = |f: &dyn Fn(usize) -> usize| (0..columns).map(f).collect::<Vec<usize>>();
        // What stands under the head, and the widest word: nothing is cut inside one as long as there is room.
        let under = columns_of(&|c| body.clone().map(|r| text::width(&cell(r, c))).max().unwrap_or(0));
        let words = columns_of(&|c| {
            (0..table.rows.len())
                .map(|r| longest(r, c))
                .max()
                .unwrap_or(1)
                .max(1)
        });
        let whole = natural.iter().sum::<usize>() + gaps;
        let column = self.room();
        let room = if whole > column && column == self.width {
            column + 2 * self.look.margin
        } else {
            column
        };
        let widths = fit(
            &natural,
            &under,
            &words,
            &figures,
            room.saturating_sub(gaps).max(columns),
        );
        let total: usize = widths.iter().sum::<usize>() + gaps;
        let shift = total.saturating_sub(column).div_ceil(2).min(self.look.margin);
        let first = self.out.len();
        let rule = || vec![Span::styled("─".repeat(total), fg(theme::RULE))];
        let tall = widths.iter().zip(&under).any(|(w, n)| w < n);
        for (r, row) in table.rows.iter().enumerate() {
            let head = r == 0;
            let cells: Vec<Vec<Wrapped>> = (0..columns)
                .map(|c| {
                    let mut spans = row.get(c).cloned().unwrap_or_default();
                    if head {
                        spans.iter_mut().for_each(|s| s.style = s.style.fg(theme::TX2));
                    } else if !self.look.muted {
                        spans = board(sources(spans));
                    }
                    wrap(&spans, widths[c])
                })
                .collect();
            for n in 0..cells.iter().map(Vec::len).max().unwrap_or(1) {
                let mut line = Vec::new();
                for c in 0..columns {
                    let spans = cells[c].get(n).map(|w| w.spans.clone()).unwrap_or_default();
                    let left = widths[c].saturating_sub(spans.iter().map(Span::width).sum());
                    let before = match table.align.get(c) {
                        Some(Alignment::Right) => left,
                        Some(Alignment::Center) => left / 2,
                        Some(Alignment::None) | None if figures[c] => left,
                        _ => 0,
                    };
                    let between = if c > 0 { BETWEEN } else { 0 };
                    line.push(Span::raw(" ".repeat(between + before)));
                    line.extend(spans);
                    line.push(Span::raw(" ".repeat(left - before)));
                }
                self.row(line, 0, None);
            }
            if head && table.rows.len() > 1 {
                self.row(rule(), total, None);
            } else if tall && r + 1 < table.rows.len() {
                self.row(Vec::new(), 0, None);
            }
        }
        self.out.iter_mut().skip(first).for_each(|row| row.shift = shift);
    }
}

/// Widths that fit. A long head wraps before anything under it does, words before figures, and a word is cut only
/// when nothing else is left.
fn fit(natural: &[usize], under: &[usize], words: &[usize], figures: &[bool], room: usize) -> Vec<usize> {
    let mut out = natural.to_vec();
    while out.iter().sum::<usize>() > room {
        let can = |i: &usize| {
            if out[*i] > under[*i].max(words[*i]) {
                (3, out[*i])
            } else if out[*i] > words[*i] {
                (2, out[*i])
            } else {
                (usize::from(!figures[*i] && out[*i] > 6), out[*i])
            }
        };
        let Some(next) = (0..out.len()).max_by_key(can).filter(|i| out[*i] > 1) else {
            break;
        };
        out[next] -= 1;
    }
    out
}

/// Code keeps its spaces, so it is cut at the edge instead of between words.
fn cut(spans: Vec<Span<'static>>, width: usize) -> Vec<Vec<Span<'static>>> {
    let mut rows = vec![Vec::new()];
    let mut used = 0;
    for span in spans {
        let mut part = String::new();
        for c in span.content.chars() {
            let size = text::cells(c.encode_utf8(&mut [0; 4]));
            if used + size > width.max(1) {
                if let Some(row) = rows.last_mut() {
                    row.push(Span::styled(std::mem::take(&mut part), span.style));
                }
                rows.push(Vec::new());
                used = 0;
            }
            used += size;
            part.push(c);
        }
        if let Some(row) = rows.last_mut().filter(|_| !part.is_empty()) {
            row.push(Span::styled(part, span.style));
        }
    }
    rows
}

/// The colour of a rise or a fall.
pub fn direction(up: bool) -> Color {
    if up { theme::TANG } else { theme::GIAM }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = Look {
        muted: false,
        links: false,
        margin: 0,
    };

    fn rows(source: &str, width: usize) -> Vec<Row> {
        render(source, width, LOOK, &mut Highlighter::default())
    }

    fn lines(source: &str, width: usize) -> Vec<String> {
        rows(source, width)
            .iter()
            .map(|r| r.line.to_string().trim_end().to_owned())
            .collect()
    }

    fn color_of(rows: &[Row], text: &str) -> Option<Color> {
        rows.iter()
            .flat_map(|r| r.line.spans.iter())
            .find(|s| s.content.contains(text))
            .and_then(|s| s.style.fg)
    }

    #[test]
    fn marks_of_sources_look_like_links() {
        let drawn = sources(["Giá tăng ", "[", "1", "]", ". `[2]`"].map(Span::raw).to_vec());
        let blue: Vec<_> = drawn
            .iter()
            .filter(|s| s.style.fg == Some(theme::ACCENT))
            .collect();
        assert_eq!(
            blue.iter().map(|s| s.content.as_ref()).collect::<Vec<_>>(),
            ["[1]", "[2]"]
        );
    }

    #[test]
    fn blocks() {
        let source = "# Tổng quan\n\nMột **đoạn** dài.\nTiếp.\n\n1. một\n2. hai\n   - con\n\n> trích\n\n---\n\n[nguồn](https://a.vn)";
        assert_eq!(
            lines(source, 40),
            [
                "Tổng quan",
                "Một đoạn dài. Tiếp.",
                "",
                "1. một",
                "2. hai",
                "   ◦ con",
                "",
                "▎ trích",
                "",
                &"─".repeat(40),
                "",
                "nguồn (https://a.vn)"
            ]
        );
    }

    #[test]
    fn wrapped_rows_copy_as_one_line() {
        let list = rows("- biên lãi gộp tăng nhẹ", 14);
        assert_eq!(
            list.iter()
                .map(|r| (r.line.to_string(), r.gutter, r.joins))
                .collect::<Vec<_>>(),
            [
                ("• biên lãi gộp".into(), 0, None),
                ("  tăng nhẹ".into(), 2, Some(" "))
            ]
        );
        let code = rows("```py\nabcdefgh\n```", 8);
        assert_eq!(
            code.iter().map(|r| r.line.to_string()).collect::<Vec<_>>(),
            ["╭─ py ─", "│ abcdef", "│ gh", "╰───────"]
        );
        assert_eq!((code[0].gutter, code[1].gutter, code[2].joins), (8, 2, Some("")));
    }

    #[test]
    fn tables() {
        let source = "| Mã | Giá | Đổi |\n|---|---|---|\n| FPT | 120,5 | +2,1% |\n| Hòa Phát | 27 | -1,3% |";
        assert_eq!(
            lines(source, 60),
            [
                "Mã           Giá     Đổi",
                "────────────────────────",
                "FPT        120,5   +2,1%",
                "Hòa Phát      27   -1,3%",
            ]
        );
        let shown = rows(source, 60);
        assert_eq!(
            (color_of(&shown, "+2,1%"), color_of(&shown, "-1,3%")),
            (Some(theme::TANG), Some(theme::GIAM))
        );
        // Too wide: the words wrap, the figures stay whole.
        let narrow = lines(
            "| Mã | Nhận định |\n|---|---|\n| 1.234.567 | rất dài và nhiều chữ |",
            24,
        );
        assert_eq!(narrow[2..4], ["1.234.567   rất dài và", "            nhiều chữ"]);
        assert!(narrow.iter().all(|l| text::width(l) <= 24));
        // Long heads wrap, what is under them does not; no word and no quarter is cut in two.
        let source = "| Quý | Doanh thu thuần (tỷ đồng) | So quý trước | LNST cổ đông mẹ (tỷ đồng) | So cùng kỳ LNST cổ đông mẹ |\n|---|---|---|---|---|\n| Q4/2025 | 20.225 | -38,3% | 2.503 | +14,4% |\n| Q1/2026 | 12.480 | +10,5% | 2.487 | +13,8% |";
        let shown = lines(source, 60);
        assert!(
            shown
                .iter()
                .any(|l| l.starts_with("Q4/2025") && l.ends_with("+14,4%")),
            "{shown:#?}"
        );
        assert!(
            shown.iter().filter(|l| l.contains("/202")).count() == 2
                && shown.iter().all(|l| text::width(l) <= 60)
        );
        // With free room beside the column it takes that before it wraps.
        let look = Look { margin: 40, ..LOOK };
        let wide = render(source, 60, look, &mut Highlighter::default());
        assert_eq!(wide.len(), 4);
        let cells = wide[0].line.width();
        assert!(cells > 60 && wide.iter().all(|r| r.shift == (cells - 60).div_ceil(2)));
    }

    #[test]
    fn figures_in_prose() {
        let shown = rows("tăng +5% trong khoảng 5-7%, giảm −3,2% `x`", 80);
        assert_eq!(
            (
                color_of(&shown, "+5%"),
                color_of(&shown, "−3,2%"),
                color_of(&shown, "5-7%")
            ),
            (Some(theme::TANG), Some(theme::GIAM), Some(theme::TX))
        );
        let muted = render(
            "**+5%**",
            80,
            Look {
                muted: true,
                links: false,
                margin: 0,
            },
            &mut Highlighter::default(),
        );
        assert_eq!(color_of(&muted, "+5%"), Some(theme::TX2));
    }
}
