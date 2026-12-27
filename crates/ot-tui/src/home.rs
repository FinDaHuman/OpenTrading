//! The screen before the first question: where to go on, what to ask, and what is still missing. One line moves
//! above it until the first key; it carries no number, so that nobody takes it for market data.

use crate::app::App;
use crate::dialogs::sessions::SessionsPane;
use crate::ui::clock::local;
use crate::ui::key::Key;
use crate::ui::text::{pad, truncate, width};
use crate::ui::theme::{self, bold, fg, mix};
use ot_core::mcp::ServerState;
use ot_core::session::{Summary, list_sessions};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

const EXAMPLES: [&str; 3] = [
    "Phân tích cơ bản HPG, nêu 3 rủi ro lớn nhất",
    "Lọc cổ phiếu ngân hàng P/B dưới 1, ROE trên 15%",
    "Hôm nay khối ngoại mua bán gì?",
];
/// Sessions offered.
const LAST: usize = 3;
/// The line stops by itself after this many ms: a window left open must not cost anything.
const MOVES: i64 = 60_000;
/// The text's column.
const WIDE: usize = 78;

/// What the screen offers, and which of it is chosen.
#[derive(Default)]
pub struct Home {
    sessions: Vec<Summary>,
    total: usize,
    pub at: usize,
    /// The line stands still from this moment on.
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
        if !self.chat.is_empty() || !self.prompt.is_empty() {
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

/// One line of dots across `area`.
fn wave(area: Rect, buffer: &mut Buffer, t: f64) {
    let (dots, color) = (f64::from(area.height) * 4.0, mix(theme::BG, theme::XANH, 0.5));
    for x in 0..area.width {
        // Every other column of dots, so that it reads as dotted.
        let u = f64::from(x) + t * 6.0;
        let y = 0.5 + 0.28 * (u * 0.105).sin() + 0.12 * (u * 0.265 + 1.0).sin();
        let dot = (y * dots).clamp(0.0, dots - 1.0) as u32;
        let bit = [1u32, 2, 4, 64][(dot % 4) as usize];
        if let Some(symbol) = char::from_u32(0x2800 + bit) {
            buffer[(area.x + x, area.y + (dot / 4) as u16)]
                .set_char(symbol)
                .set_fg(color);
        }
    }
}

pub fn draw(app: &App, area: Rect, buffer: &mut Buffer) {
    let home = &app.home;
    let now = app.now();
    let cells = usize::from(area.width).saturating_sub(4).min(WIDE);
    let left = area.x + (area.width - cells as u16) / 2;
    let quiet = fg(theme::TX3);
    let mut lines: Vec<Line<'static>> = vec![
        Line::from(vec![
            Span::styled("OpenTrading", bold(theme::TX)),
            Span::styled(format!("  {}", ot_base::build::VERSION), quiet),
        ]),
        Line::styled(
            truncate(
                "Phân tích chứng khoán Việt Nam cùng AI. Không phải tư vấn đầu tư.",
                cells,
            ),
            fg(theme::TX2),
        ),
        Line::default(),
    ];
    let offers = home.offers(app.is_ready());
    // Its cursor shows only while the arrows are its own.
    let has_keys = app.pane.is_none() && !app.is_asked() && app.prompt.is_empty();
    let at = home.at.min(offers.len().saturating_sub(1));
    let row = |i: usize, text: &str, right: &str, color| {
        let on = has_keys && i == at;
        let room = cells.saturating_sub(width(right) + 4);
        let line = Line::from(vec![
            Span::styled(if on { "› " } else { "  " }, bold(theme::XANH)),
            Span::styled(pad(text, room), if on { bold(theme::TX) } else { fg(color) }),
            Span::styled(format!("  {right}"), quiet),
        ]);
        if on {
            crate::ui::picker::picked(line, cells)
        } else {
            line
        }
    };
    if !offers.is_empty() {
        if !home.sessions.is_empty() {
            lines.push(Line::styled("Tiếp tục", quiet));
        }
        for (i, offer) in offers.iter().enumerate() {
            match offer {
                Go::Resume(_) => {
                    let s = &home.sessions[i];
                    let right = format!("{} · {} lượt", when(&s.updated_at, now), s.turns);
                    lines.push(row(i, &s.title, &right, theme::TX));
                }
                Go::Sessions => lines.push(row(i, &format!("Xem cả {} phiên", home.total), "", theme::XANH)),
                Go::Ask(text) => {
                    if *text == EXAMPLES[0] {
                        if i > 0 {
                            lines.push(Line::default());
                        }
                        lines.push(Line::styled("Hỏi thử", quiet));
                    }
                    lines.push(row(i, text, "", theme::TX2));
                }
            }
        }
    } else {
        let step = |n: usize, done: bool, what: &str, how: &str| {
            let sign = if done { "✓ ".to_owned() } else { format!("{n} ") };
            Line::from(vec![
                Span::styled(sign, fg(if done { theme::TANG } else { theme::THAM })),
                Span::styled(pad(what, 34), fg(if done { theme::TX3 } else { theme::TX })),
                Span::styled(how.to_owned(), fg(theme::XANH)),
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
    }
    // Only what is missing.
    let live = app.mcp.iter().any(|s| s.state == ServerState::Connected);
    if app.is_ready() && app.is_connecting() {
        lines.push(Line::default());
        lines.push(Line::styled("Đang nối nguồn dữ liệu…", quiet));
    } else if app.is_ready() && !live {
        lines.push(Line::default());
        let mut spans = vec![Span::styled("Chưa có nguồn dữ liệu.", fg(theme::THAM))];
        if cells >= 74 {
            spans.push(Span::styled(
                " Giá và báo cáo tài chính sẽ thiếu.",
                fg(theme::TX2),
            ));
        }
        spans.push(Span::styled("  Kết nối bằng /mcp", fg(theme::XANH)));
        lines.push(Line::from(spans));
    }
    let rows = usize::from(area.height);
    let hint = usize::from(!offers.is_empty() && rows > lines.len() + 1);
    // The market at the top right, as over a conversation.
    let market = app.market();
    let wide = market.iter().map(Span::width).sum::<usize>() as u16;
    if wide + 4 < area.width {
        buffer.set_line(area.right() - 2 - wide, area.y, &Line::from(market), wide);
    }
    let free = rows.saturating_sub(lines.len() + hint + 1);
    let mut y = area.y + 1;
    if free >= 5 {
        let t = app.home_moved();
        wave(Rect { y, height: 4, ..area }, buffer, t as f64 / 1000.0);
        y += 5;
    }
    for line in lines.iter().take(rows.saturating_sub(1 + hint)) {
        buffer.set_line(left, y, line, cells as u16);
        y += 1;
        if y >= area.bottom() {
            return;
        }
    }
    if hint > 0 {
        let text = truncate("↑↓ chọn · enter mở · gõ để hỏi câu mới", cells);
        buffer.set_string(left, area.bottom() - 1, text, quiet.bg(theme::BG));
    }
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
