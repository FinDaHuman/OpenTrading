//! The screen before the first question: a greeting, the input box, and under it where to go on, what to ask, and
//! what is still missing.

use crate::app::App;
use crate::dialogs::sessions::SessionsPane;
use crate::ui::clock::local;
use crate::ui::key::Key;
use crate::ui::text::{pad, truncate, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::mcp::ServerState;
use ot_core::session::{Summary, list_sessions};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

const EXAMPLES: [&str; 3] = [
    "Đọc báo cáo trong thư mục này và tóm tắt",
    "Phân tích FPT, vẽ biểu đồ giá",
    "Lọc cổ phiếu ngân hàng P/B dưới 1, ROE trên 15%",
];
/// Sessions offered.
const LAST: usize = 3;
/// The lines stop by themselves after this many ms: a window left open must not cost anything.
const MOVES: i64 = 60_000;
/// The text's column.
const WIDE: usize = 78;
/// Rows of the greeting with the empty one under it.
const HEAD: u16 = 4;

/// What the screen offers, and which of it is chosen.
#[derive(Default)]
pub struct Home {
    sessions: Vec<Summary>,
    total: usize,
    pub at: usize,
    /// The lines stand still from this moment on.
    still: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
enum Go {
    Resume(String),
    Sessions,
    Ask(&'static str),
}

impl Home {
    fn offers(&self, ready: bool) -> Vec<Go> {
        if !ready {
            return Vec::new();
        }
        let mut out: Vec<Go> = self.sessions.iter().map(|s| Go::Resume(s.id.clone())).collect();
        if self.total > self.sessions.len() {
            out.push(Go::Sessions);
        }
        out.extend(EXAMPLES.map(Go::Ask));
        out
    }
}

/// "hôm nay 00:34", "hôm qua 23:38", "25/12".
fn when(iso: &str, now: i64) -> String {
    let Ok(at) = iso.parse::<jiff::Timestamp>() else {
        return String::new();
    };
    let (at, today) = (local(at.as_millisecond()), local(now));
    let day = if at.date() == today.date() {
        "hôm nay"
    } else if today.yesterday().is_ok_and(|y| y.date() == at.date()) {
        "hôm qua"
    } else {
        return at.strftime("%d/%m").to_string();
    };
    format!("{day} {}", at.strftime("%H:%M"))
}

impl App {
    /// The sessions of this folder, read off the screen's thread.
    pub fn load_home(&mut self) {
        let (home, cwd, ui) = (self.rt.harness.home.clone(), self.rt.cwd.clone(), self.ui.clone());
        tokio::task::spawn_blocking(move || {
            let mut sessions = list_sessions(&home, Some(cwd.as_path()));
            let total = sessions.len();
            sessions.truncate(LAST);
            ui.tell(move |app| (app.home.sessions, app.home.total) = (sessions, total));
        });
    }

    /// A model answers: without one there is nothing to go on with yet.
    fn is_ready(&self) -> bool {
        self.provider.is_some() && self.model.is_some()
    }

    /// How long the line has been moving, in ms.
    fn home_moved(&self) -> i64 {
        if self.config.flag("ui.motion") == Some(false) {
            return 0;
        }
        (self.home.still.unwrap_or(self.now()) - self.started).clamp(0, MOVES)
    }

    /// The screen changes by itself.
    pub fn home_moves(&self) -> bool {
        self.home.still.is_none() && self.config.flag("ui.motion") != Some(false) && self.home_moved() < MOVES
    }

    /// Arrows and Enter while nothing is typed. True when the key was for this screen.
    pub fn home_key(&mut self, key: &Key) -> bool {
        self.home.still.get_or_insert(self.now());
        if !self.chat.is_empty() || !self.prompt.is_empty() || self.is_busy() {
            return false;
        }
        let offers = self.home.offers(self.is_ready());
        let at = self.home.at.min(offers.len().saturating_sub(1));
        match key.name.as_str() {
            "down" if at + 1 < offers.len() => self.home.at = at + 1,
            // From the first one ↑ goes on to earlier questions, as anywhere else.
            "up" if at > 0 => self.home.at = at - 1,
            "enter" => match offers.get(at) {
                Some(Go::Resume(id)) => self.resume(id.clone()),
                Some(Go::Sessions) => SessionsPane::open(self),
                // Into the box, not off to the model: it costs a request.
                Some(Go::Ask(text)) => self.prompt.set(&crate::prompt::Draft::plain(text)),
                None => return false,
            },
            _ => return false,
        }
        true
    }
}

/// The part of the screen with words, which the lines keep clear of.
pub fn block(area: Rect) -> Rect {
    let wide = area.width.min(WIDE as u16 + 8);
    let tall = area.height.min(24);
    Rect {
        x: area.x + (area.width - wide) / 2,
        y: area.y + (area.height - tall) / 3,
        width: wide,
        height: tall,
    }
}

fn good_day(now: i64) -> &'static str {
    match local(now).hour() {
        4..11 => "Chào buổi sáng.",
        11..13 => "Chào buổi trưa.",
        13..18 => "Chào buổi chiều.",
        _ => "Chào buổi tối.",
    }
}

/// The mark and the greeting; the row under them.
pub fn greet(app: &App, area: Rect, buffer: &mut Buffer) -> u16 {
    let cells = usize::from(area.width).saturating_sub(4).min(WIDE);
    let left = area.x + (area.width - cells as u16) / 2;
    let mut y = block(area).y + u16::from(area.height >= 18);
    let lines = [
        crate::chat::steps::ends(
            vec![
                Span::styled("▲ ", bold(theme::ACCENT)),
                Span::styled("Open", bold(theme::TX)),
                Span::styled("Trading", bold(theme::ACCENT)),
            ],
            ot_base::build::VERSION.to_owned(),
            cells,
        )
        .line,
        Line::default(),
        Line::styled(
            truncate(
                &format!("{} Mình giúp gì được cho bạn?", good_day(app.now())),
                cells,
            ),
            bold(theme::TX),
        ),
    ];
    for line in &lines {
        if y < area.bottom() {
            buffer.set_line(left, y, line, cells as u16);
        }
        y += 1;
    }
    y + 1
}

/// Everything of it, the input box too; the cursor's place.
pub fn draw(app: &mut App, area: Rect, buffer: &mut Buffer) -> Option<(u16, u16)> {
    crate::ui::drift::draw(area, block(area), app.drifted.0, buffer);
    let cells = usize::from(area.width).saturating_sub(4).min(WIDE);
    let left = area.x + (area.width - cells as u16) / 2;
    let lines = below(app, cells);
    let rows = app.prompt_rows(cells) as u16;
    // In a low window the box and what it offers matter more than the greeting.
    let mut y = if area.height >= rows + HEAD + 3 {
        greet(app, area, buffer)
    } else {
        area.y
    };
    let place = Rect {
        x: left.saturating_sub(2).max(area.x),
        y,
        width: (cells as u16 + 4).min(area.width),
        height: rows.min(area.bottom().saturating_sub(y)),
    };
    let cursor = app.draw_prompt(place, buffer).filter(|_| app.panel.is_none());
    y += place.height;
    let helpers = app.helpers(cells);
    let lines: Vec<Line> = helpers
        .into_iter()
        .flatten()
        .chain([Line::default()])
        .chain(lines)
        .collect();
    for line in &lines {
        if y >= area.bottom() {
            break;
        }
        buffer.set_line(left, y, line, cells as u16);
        y += 1;
    }
    cursor
}

/// What the screen offers under the box.
fn below(app: &App, cells: usize) -> Vec<Line<'static>> {
    let (home, now, quiet) = (&app.home, app.now(), fg(theme::TX3));
    let mut lines: Vec<Line<'static>> = Vec::new();
    let offers = home.offers(app.is_ready());
    // Its cursor shows only while the arrows are its own.
    let has_keys = app.prompt.is_empty();
    let at = home.at.min(offers.len().saturating_sub(1));
    let row = |i: usize, text: &str, right: &str, color| {
        let on = has_keys && i == at;
        let room = cells.saturating_sub(width(right) + 4);
        let line = Line::from(vec![
            Span::styled(if on { "› " } else { "  " }, bold(theme::ACCENT)),
            Span::styled(pad(text, room), if on { bold(theme::TX) } else { fg(color) }),
            Span::styled(format!("  {right}"), quiet),
        ]);
        if on {
            crate::ui::picker::picked(line, cells)
        } else {
            line
        }
    };
    if offers.is_empty() {
        let step = |n: usize, done: bool, what: &str, how: &str| {
            let sign = if done { "✓ ".to_owned() } else { format!("{n} ") };
            Line::from(vec![
                Span::styled(sign, fg(if done { theme::TANG } else { theme::THAM })),
                Span::styled(pad(what, 34), fg(if done { theme::TX3 } else { theme::TX })),
                Span::styled(how.to_owned(), fg(theme::ACCENT)),
            ])
        };
        lines.push(Line::styled("Bắt đầu", quiet));
        lines.push(step(
            1,
            app.provider.is_some(),
            "Kết nối model bằng API key",
            "/connect",
        ));
        lines.push(step(2, app.model.is_some(), "Chọn model", "/model"));
        lines.push(step(3, !app.mcp.is_empty(), "Kết nối nguồn dữ liệu", "/mcp"));
        return lines;
    }
    if !home.sessions.is_empty() {
        lines.push(Line::styled("Đang dở", quiet));
    }
    for (i, offer) in offers.iter().enumerate() {
        match offer {
            Go::Resume(_) => {
                let s = &home.sessions[i];
                let right = format!("{} lượt   {}", s.turns, when(&s.updated_at, now));
                lines.push(row(i, &s.title, &right, theme::TX2));
            }
            Go::Sessions => lines.push(row(i, &format!("Xem cả {} phiên", home.total), "", theme::ACCENT)),
            Go::Ask(text) => {
                if *text == EXAMPLES[0] {
                    if i > 0 {
                        lines.push(Line::default());
                    }
                    lines.push(Line::styled("Thử hỏi", quiet));
                }
                lines.push(row(i, text, "", theme::TX2));
            }
        }
    }
    // Only what is missing.
    let live = app.mcp.iter().any(|s| s.state == ServerState::Connected);
    if app.is_connecting() {
        lines.push(Line::default());
        lines.push(Line::styled("Đang nối nguồn dữ liệu…", quiet));
    } else if !live {
        lines.push(Line::default());
        let mut spans = vec![Span::styled("Chưa có nguồn dữ liệu.", fg(theme::THAM))];
        if cells >= 74 {
            spans.push(Span::styled(
                " Giá và báo cáo tài chính sẽ thiếu.",
                fg(theme::TX2),
            ));
        }
        spans.push(Span::styled("  Kết nối bằng /mcp", fg(theme::ACCENT)));
        lines.push(Line::from(spans));
    }
    lines.push(Line::default());
    lines.push(Line::styled("↑↓ chọn · enter mở · gõ để hỏi câu mới", quiet));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_in_words() {
        let now = 1_798_304_400_000;
        let iso = |ms: i64| {
            jiff::Timestamp::from_millisecond(ms)
                .unwrap_or_default()
                .to_string()
        };
        assert!(when(&iso(now), now).starts_with("hôm nay "));
        assert!(when(&iso(now - 86_400_000), now).starts_with("hôm qua "));
        assert!(when(&iso(now - 5 * 86_400_000), now).contains('/'));
        assert_eq!(when("x", now), "");
    }
}
