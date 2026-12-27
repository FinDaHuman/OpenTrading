//! Everything that takes the prompt's place: cards that ask something, and the panels of commands. Each says
//! what it shows as lines; one frame draws them all.

pub mod agents;
pub mod approval;
pub mod choice;
pub mod config;
pub mod connect;
pub mod context;
pub mod desk;
pub mod desk_ask;
pub mod effort;
pub mod help;
pub mod mcp;
pub mod memory;
pub mod model;
pub mod notebook;
pub mod permissions;
pub mod question;
pub mod sessions;
pub mod tools;
pub mod watchlist;

use crate::app::App;
use crate::ui::key::Key;
use crate::ui::picker::List;
use crate::ui::text::{paragraph, truncate, width};
use crate::ui::theme::{self, bold, fg};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use std::any::Any;
use std::cell::Cell;

/// Cards that must be answered before anything else, the most urgent first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ask {
    Yolo,
    Approval,
    Question,
    Trust,
    Auto,
    Desk,
    Hold,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Flow {
    Stay,
    Close,
}

pub trait Pane: Any {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow;

    /// Before every frame: what it lists may have changed.
    fn refresh(&mut self, _app: &App) {}

    /// `size`: columns and rows its body may take.
    fn draw(&self, app: &App, size: (usize, usize)) -> Panel;

    fn paste(&mut self, _app: &mut App, _text: &str) {}

    /// It takes the whole window, as a conversation does.
    fn is_full(&self) -> bool {
        false
    }

    /// A second letter shows that the first was part of a word: what it did is taken back.
    fn typed_over(&mut self) {}

    /// Unsent text makes every further letter part of it.
    fn strict(&self) -> bool {
        true
    }

    /// A letter that says no may always say so.
    fn refuse(&mut self, _key: &Key) {}

    /// The keys go into a field of its own now.
    fn writes(&self) -> bool {
        false
    }

    /// Ctrl+C on what the user typed here asks before it is lost. False: it may close.
    fn keeps(&mut self) -> bool {
        false
    }

    /// It is about to close, however that came about.
    fn closing(&mut self) {}
}

/// What a card or a panel shows.
#[derive(Default)]
pub struct Panel {
    pub title: String,
    /// At the right end of the title's row.
    pub right: String,
    /// Tabs in place of the title's rest, and the one open.
    pub tabs: Option<(Vec<String>, usize)>,
    pub accent: Option<Color>,
    pub body: Vec<Line<'static>>,
    /// The row that must stay in view.
    pub focus: Option<usize>,
    pub cursor: Option<(usize, usize)>,
    /// Always in view, under the body.
    pub foot: Vec<Line<'static>>,
    pub hint: String,
}

impl Panel {
    pub fn new(title: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            hint: hint.into(),
            ..Self::default()
        }
    }

    pub fn accent(mut self, color: Color) -> Self {
        self.accent = Some(color);
        self
    }

    pub fn line(&mut self, line: impl Into<Line<'static>>) {
        self.body.push(line.into());
    }

    pub fn blank(&mut self) {
        self.body.push(Line::default());
    }

    /// Text over as many rows as it takes.
    pub fn text(&mut self, text: &str, cells: usize, style: Style) {
        self.body.extend(paragraph(text, cells, style));
    }

    /// A list under what is there already.
    pub fn list(&mut self, list: List) {
        let at = self.body.len();
        self.cursor = Some((usize::from(list.cursor), at));
        let picked = list
            .lines
            .iter()
            .skip(1)
            .position(|l| l.spans.first().is_some_and(|s| s.content.starts_with('›')))
            .map(|p| p + 1);
        self.focus = picked.map(|p| at + p);
        self.body.extend(list.lines);
    }
}

/// How far down a long text is read.
#[derive(Debug, Default)]
pub struct Scroll {
    top: Cell<usize>,
    page: Cell<usize>,
}

impl Scroll {
    /// True when the key was for it.
    pub fn key(&self, key: &Key) -> bool {
        let (top, page) = (self.top.get(), self.page.get().max(2) - 1);
        self.top.set(match key.name.as_str() {
            "up" => top.saturating_sub(1),
            "down" => top + 1,
            "pageup" => top.saturating_sub(page),
            "pagedown" | " " => top + page,
            "home" => 0,
            "end" => usize::MAX / 2,
            _ => return false,
        });
        true
    }

    /// The first of `total` lines to show in `room`.
    pub fn window(&self, total: usize, room: usize) -> usize {
        let top = self.top.get().min(total.saturating_sub(room));
        self.top.set(top);
        self.page.set(room);
        top
    }

    /// `rows`: what the panel may take for its body and foot.
    pub fn apply(&self, panel: &mut Panel, rows: usize) {
        let foot = if panel.foot.is_empty() {
            0
        } else {
            panel.foot.len()
        };
        let room = rows.saturating_sub(foot).max(1);
        let last = panel.body.len().saturating_sub(room);
        self.top.set(self.top.get().min(last));
        self.page.set(room);
        panel.focus = (last > 0).then(|| self.top.get() + room - 1);
    }
}

/// "› 1. Có        chạy lần này".
pub fn option(
    at: usize,
    on: bool,
    label: &str,
    cells: usize,
    hint: &str,
    color: Color,
    max: usize,
) -> Line<'static> {
    let line = Line::from(vec![
        Span::styled(if on { "› " } else { "  " }, bold(color)),
        Span::styled(format!("{}. ", at + 1), fg(theme::TX3)),
        Span::styled(
            crate::ui::text::pad(label, cells),
            if on { bold(color) } else { fg(theme::TX) },
        ),
        Span::styled(
            format!("  {}", truncate(hint, max.saturating_sub(cells + 7))),
            fg(theme::TX3),
        ),
    ]);
    if on {
        crate::ui::picker::picked(line, max)
    } else {
        line
    }
}

pub fn label_value(label: &str, value: &str, cells: usize, color: Color) -> Vec<Line<'static>> {
    let mut lines = paragraph(value, cells.saturating_sub(15), fg(color));
    for (i, line) in lines.iter_mut().enumerate() {
        line.spans.insert(
            0,
            Span::styled(
                crate::ui::text::pad(if i == 0 { label } else { "" }, 14) + " ",
                bold(theme::TX2),
            ),
        );
    }
    lines
}

/// Rows around the body: with air between them, or as few as they can be in a low window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Air {
    Roomy,
    Tight,
}

impl Air {
    pub fn of(rows: u16) -> Self {
        if rows >= 26 { Self::Roomy } else { Self::Tight }
    }
}

/// Where a panel stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// The lower part of the screen from edge to edge: every menu.
    Tray,
    /// In place of the input box, framed: what waits for an answer.
    Card,
}

impl Shape {
    /// Above the body, and under it: the edge, the title, the keys.
    fn around(self, air: Air, hint: bool) -> (usize, usize) {
        let edge = usize::from(self == Self::Card);
        match air {
            Air::Roomy => (3, edge + if hint { 2 } else { 1 }),
            Air::Tight => (2, edge + usize::from(hint)),
        }
    }

    pub fn rows(self, air: Air) -> usize {
        let (above, under) = self.around(air, true);
        above + under
    }

    /// Cells at each side of the text.
    pub fn margin(self) -> u16 {
        if self == Self::Tray { 3 } else { 2 }
    }
}

fn foot_rows(panel: &Panel, air: Air) -> usize {
    match panel.foot.len() {
        0 => 0,
        n => n + usize::from(air == Air::Roomy),
    }
}

/// The rows a panel wants.
pub fn height(panel: &Panel, shape: Shape, air: Air) -> usize {
    let (above, under) = shape.around(air, !panel.hint.is_empty());
    panel.body.len() + foot_rows(panel, air) + above + under
}

/// The ground of a tray, under a line from edge to edge.
pub fn tray(area: Rect, buffer: &mut Buffer) {
    let line = theme::mix(theme::BG, theme::ACCENT, 0.7);
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            buffer[(x, y)].reset();
            if y == area.y {
                buffer[(x, y)].set_symbol("─").set_fg(line).set_bg(theme::BG);
            } else {
                buffer[(x, y)].set_bg(theme::PANEL);
            }
        }
    }
}

/// A box with round corners.
pub fn frame(area: Rect, line: Color, ground: Color, buffer: &mut Buffer) {
    if area.width < 2 || area.height < 2 {
        return;
    }
    let (right, bottom) = (area.right() - 1, area.bottom() - 1);
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let symbol = match (x == area.x, x == right, y == area.y, y == bottom) {
                (true, _, true, _) => "╭",
                (_, true, true, _) => "╮",
                (true, _, _, true) => "╰",
                (_, true, _, true) => "╯",
                (_, _, true, _) | (_, _, _, true) => "─",
                (true, ..) | (_, true, ..) => "│",
                _ => " ",
            };
            buffer[(x, y)].reset();
            let edge = x == area.x || x == right || y == area.y || y == bottom;
            // The line is thin: ground under it would show outside of it.
            let under = if edge { theme::BG } else { ground };
            buffer[(x, y)].set_symbol(symbol).set_fg(line).set_bg(under);
        }
    }
}

/// Draws a panel; the cursor's place on the screen, if it has one.
pub fn draw(panel: Panel, area: Rect, shape: Shape, air: Air, buffer: &mut Buffer) -> Option<(u16, u16)> {
    let rows = usize::from(area.height);
    if area.width < 12 || rows < 3 {
        return None;
    }
    let accent = panel.accent.unwrap_or(theme::ACCENT);
    let ground = match shape {
        Shape::Tray => {
            tray(area, buffer);
            theme::PANEL
        }
        Shape::Card => {
            let ground = theme::mix(theme::BG2, accent, 0.04);
            frame(area, theme::mix(theme::BG, accent, 0.7), ground, buffer);
            ground
        }
    };
    let margin = shape.margin();
    let (left, inner) = (area.x + margin, area.width - 2 * margin);
    let cells = usize::from(inner);
    let (above, under) = shape.around(air, !panel.hint.is_empty());
    let foot = foot_rows(&panel, air);
    let room = rows.saturating_sub(above + under + foot).max(1);
    let total = panel.body.len();
    // The focused row stays in view, with what stands above it when it is near the top.
    let top = panel
        .focus
        .map_or(0, |f| if f < room { 0 } else { f + 1 - room })
        .min(total.saturating_sub(room));
    let right = if total > room {
        format!("{}–{}/{total}", top + 1, top + room)
    } else {
        panel.right.clone()
    };
    let title = truncate(&panel.title, cells.saturating_sub(width(&right) + 2));
    let mut head = vec![Span::styled(title, bold(accent))];
    if let Some((tabs, on)) = &panel.tabs {
        head.push(Span::raw("  "));
        for (i, tab) in tabs.iter().enumerate() {
            let style = if i == *on {
                bold(theme::BG).bg(accent)
            } else {
                fg(theme::TX2)
            };
            head.push(Span::styled(format!(" {tab} "), style));
            head.push(Span::raw(" "));
        }
    }
    let head = crate::chat::steps::ends(crate::ui::chart::clip(head, cells), right, cells);
    buffer.set_line(left, area.y + 1, &head.line, inner);
    let end = area.bottom().saturating_sub(under as u16);
    let first = area.y + above as u16;
    for (i, line) in panel.body.iter().skip(top).take(room).enumerate() {
        let y = first + i as u16;
        if y < end.max(first + 1) {
            buffer.set_line(left, y, line, inner);
        }
    }
    for (i, line) in panel.foot.iter().enumerate() {
        let y = end.saturating_sub((panel.foot.len() - i) as u16);
        if y > area.y + 1 {
            buffer.set_line(left, y, line, inner);
        }
    }
    if !panel.hint.is_empty() {
        let y = area.bottom() - 1 - u16::from(shape == Shape::Card);
        if y > area.y + 1 {
            buffer.set_string(left, y, truncate(&panel.hint, cells), fg(theme::TX3).bg(ground));
        }
    }
    let (x, y) = panel.cursor?;
    let y = y.checked_sub(top).filter(|y| *y < room)?;
    Some((left + (x as u16).min(inner - 1), first + y as u16))
}

impl App {
    pub fn open(&mut self, pane: impl Pane) {
        if let Some(mut old) = self.pane.take() {
            old.closing();
        }
        self.panel = None;
        self.pane = Some(Box::new(pane));
    }

    pub fn close(&mut self) {
        if let Some(mut old) = self.pane.take() {
            old.closing();
        }
    }

    /// The open panel, when it is still the one that asked.
    pub fn pane_as<T: Pane>(&mut self) -> Option<&mut T> {
        let pane: &mut dyn Any = self.pane.as_mut()?.as_mut();
        pane.downcast_mut()
    }
}

/// A field to type in, with its cursor.
pub fn field(panel: &mut Panel, editor: &crate::ui::editor::Editor, cells: usize, placeholder: &str) {
    let drawn = editor.draw(cells.saturating_sub(2), 1, fg(theme::TX), &[]);
    let mut line = vec![Span::styled("› ", bold(theme::ACCENT))];
    if editor.is_empty() {
        line.push(Span::styled(placeholder.to_owned(), fg(theme::TX3)));
    }
    line.extend(drawn.lines.into_iter().flatten());
    let left = cells.saturating_sub(line.iter().map(Span::width).sum());
    line.push(Span::raw(" ".repeat(left)));
    panel.cursor = Some((2 + usize::from(drawn.cursor.0), panel.body.len()));
    panel.focus = Some(panel.body.len());
    panel.line(Line::from(line).patch_style(Style::new().bg(theme::RAISED)));
}
