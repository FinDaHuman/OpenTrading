//! The screen before the first question: the wordmark on a drifting tape. The tape is decoration without a
//! number on it, so that nobody takes it for market data.

use crate::app::App;
use crate::ui::text::{truncate, width};
use crate::ui::theme::{self, bold, fg, gradient, mix};
use ot_core::mcp::ServerState;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

const OPEN: [&str; 3] = [
    "▟▀▀▙ █▀▀▙ █▀▀▀ █▀▀▙",
    "█  █ █▄▄▛ █▀▀  █  █",
    "▜▄▄▛ █    █▄▄▄ █  █",
];
const TRADING: [&str; 3] = [
    "▀█▀ █▀▀▙ ▟▀▀▙ █▀▀▙ ▀ █▀▀▙ ▟▀▀▀",
    " █  █▄▄▛ █▄▄█ █  █ █ █  █ █ ▀█",
    " █  █ ▝▙ █  █ █▄▄▛ █ █  █ ▜▄▄█",
];

const STARTS: [(&str, &str); 6] = [
    ("/connect", "nhập API key: Groq, Gemini, NVIDIA, OpenAI…"),
    ("/model", "chọn model"),
    ("/profile", "hồ sơ nhà đầu tư của bạn"),
    ("/mcp", "kết nối nguồn dữ liệu"),
    ("/skills", "skill phân tích"),
    ("/help", "mọi lệnh và phím tắt"),
];

struct Trace {
    color: Color,
    strength: f64,
    speed: f64,
    waves: [f64; 3],
    phase: f64,
    offset: f64,
}

const TRACES: [Trace; 3] = [
    Trace {
        color: theme::TRAN,
        strength: 0.35,
        speed: 4.8,
        waves: [0.029, 0.067, 0.013],
        phase: 4.4,
        offset: 0.3,
    },
    Trace {
        color: theme::SAN,
        strength: 0.45,
        speed: 7.2,
        waves: [0.037, 0.083, 0.017],
        phase: 2.1,
        offset: 0.12,
    },
    Trace {
        color: theme::TANG,
        strength: 0.65,
        speed: 10.8,
        waves: [0.045, 0.11, 0.023],
        phase: 0.0,
        offset: -0.18,
    },
];

impl Trace {
    /// Its height at a column, 0 to 1 from the top.
    fn at(&self, x: f64, t: f64) -> f64 {
        let u = x + t * self.speed;
        let wave = (u * self.waves[0] + self.phase).sin() * 0.5
            + (u * self.waves[1] + self.phase * 1.7).sin() * 0.22
            + (u * self.waves[2] + t * 0.3).sin() * 0.28;
        0.5 + self.offset + wave * 0.26
    }
}

/// `t` in seconds.
pub fn tape(area: Rect, buffer: &mut Buffer, t: f64) {
    let (w, h) = (f64::from(area.width), f64::from(area.height));
    let beam = (t * 9.0) % (w + 60.0) - 30.0;
    for x in 0..area.width {
        let near = (1.0 - (f64::from(x) - beam).abs() / 14.0).max(0.0);
        if near > 0.0 {
            let light = Style::new().bg(mix(theme::BG, theme::BG2, near * near));
            buffer.set_style(
                Rect {
                    x: area.x + x,
                    y: area.y,
                    width: 1,
                    height: area.height,
                },
                light,
            );
        }
    }
    for y in (1..area.height).step_by(3) {
        for x in (2..area.width).step_by(6) {
            buffer[(area.x + x, area.y + y)]
                .set_symbol("·")
                .set_fg(mix(theme::BG, theme::RULE, 0.9));
        }
    }
    // Quieter in the middle, where the words are.
    let edge = |x: f64, y: f64| {
        let (dx, dy) = ((x / w - 0.5) * 2.0, (y / h - 0.5) * 2.0);
        0.28 + 0.72 * (dx * dx * 0.8 + dy * dy * 1.4).sqrt().min(1.0)
    };
    for trace in &TRACES {
        for x in 0..area.width {
            // Two columns of dots to a cell, joined over what lies between them.
            let dot = |half: f64| (trace.at(f64::from(x) + half, t) * h * 4.0) as i64;
            let (left, right) = (dot(0.0), dot(0.5));
            let mut cells: Vec<(i64, u32)> = Vec::new();
            let mut set = |at: i64, column: usize| {
                const BITS: [[u32; 4]; 2] = [[1, 2, 4, 64], [8, 16, 32, 128]];
                let bit = BITS[column][at.rem_euclid(4) as usize];
                match cells.iter_mut().find(|c| c.0 == at.div_euclid(4)) {
                    Some(cell) => cell.1 |= bit,
                    None => cells.push((at.div_euclid(4), bit)),
                }
            };
            set(left, 0);
            let step = if right >= left { 1 } else { -1 };
            let mut at = left;
            while at != right {
                at += step;
                set(at, 1);
            }
            set(right, 1);
            for (row, bits) in cells {
                if row < 0 || row >= i64::from(area.height) {
                    continue;
                }
                let sweep = (f64::from(x) * 0.05 - t * 1.3).sin().powi(2);
                let light = trace.strength * edge(f64::from(x), row as f64) * (0.55 + 0.45 * sweep);
                let symbol = char::from_u32(0x2800 + bits).unwrap_or('·');
                buffer[(area.x + x, area.y + row as u16)]
                    .set_char(symbol)
                    .set_fg(mix(theme::BG, trace.color, light));
            }
        }
    }
}

pub fn draw(app: &App, area: Rect, buffer: &mut Buffer) {
    let t = (app.now() - app.started) as f64 / 1000.0;
    tape(area, buffer, t);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let cells = usize::from(area.width).saturating_sub(12);
    if cells >= 54 && area.height >= 18 {
        // Light runs over the word now and then.
        let gleam = (t * 0.22).fract() * 2.2 - 0.6;
        for row in 0..3 {
            let mut spans = vec![Span::styled(OPEN[row], bold(theme::TX)), Span::raw("  ")];
            let count = TRADING[row].chars().count() as f64;
            spans.extend(TRADING[row].chars().enumerate().map(|(i, c)| {
                let at = i as f64 / count;
                let light = (1.0 - (at - gleam).abs() * 5.0).max(0.0) * 0.7;
                Span::styled(
                    c.to_string(),
                    bold(mix(theme::along(&theme::BRAND, at), theme::TX, light)),
                )
            }));
            lines.push(Line::from(spans));
        }
    } else {
        let mut spans = vec![Span::styled("Open", bold(theme::TX))];
        spans.extend(gradient("Trading", &theme::BRAND, bold(theme::TX)));
        lines.push(Line::from(spans));
    }
    lines.push(Line::default());
    lines.push(Line::from(vec![
        Span::styled("▲ ", bold(theme::TANG)),
        Span::styled("Harness AI phân tích chứng khoán Việt Nam", fg(theme::TX2)),
    ]));
    let live = app
        .mcp
        .iter()
        .filter(|s| s.state == ServerState::Connected)
        .count();
    let data = if live > 0 {
        format!("{live} nguồn dữ liệu MCP đã kết nối")
    } else {
        "chưa kết nối nguồn dữ liệu — /mcp để thêm".into()
    };
    lines.push(Line::styled(
        truncate(&format!("{data} · không phải tư vấn đầu tư"), cells),
        fg(theme::TX3),
    ));
    let workspace = &app.rt.workspace;
    let why = workspace
        .fallback
        .map(|f| format!(" (mở ở {f} nên dùng thư mục riêng)"))
        .unwrap_or_default();
    let place = format!(
        "workspace {}{why}",
        crate::dialogs::sessions::short_path(&workspace.primary)
    );
    lines.push(Line::styled(truncate(&place, cells), fg(theme::TX3)));
    if area.height >= 16 {
        lines.push(Line::default());
        let (names, abouts) = (10, STARTS.iter().map(|s| width(s.1)).max().unwrap_or(0));
        for pair in STARTS.chunks(if area.height < 24 && cells >= 2 * (names + abouts) + 6 {
            2
        } else {
            1
        }) {
            let mut spans = Vec::new();
            for (i, (name, about)) in pair.iter().enumerate() {
                if i > 0 {
                    spans.push(Span::raw("   "));
                }
                spans.push(Span::styled(crate::ui::text::pad(name, names), bold(theme::TANG)));
                spans.push(Span::styled(
                    crate::ui::text::pad(about, abouts.min(cells - names)),
                    fg(theme::TX3),
                ));
            }
            lines.push(Line::from(spans));
        }
    }
    let missing = match (&app.provider, &app.model) {
        (None, _) => Some("Chưa kết nối provider — gõ /connect để bắt đầu"),
        (_, None) => Some("Chưa chọn model — gõ /model"),
        _ => None,
    };
    if let Some(missing) = missing {
        lines.push(Line::default());
        lines.push(Line::from(vec![
            Span::styled("● ", bold(theme::THAM)),
            Span::styled(missing, fg(theme::THAM)),
        ]));
    }
    // A solid card: the tape frames the words and never runs through them.
    let wide = (lines.iter().map(Line::width).max().unwrap_or(0) + 8).min(usize::from(area.width)) as u16;
    let tall = (lines.len() as u16 + 2).min(area.height);
    let card = Rect {
        x: area.x + (area.width - wide) / 2,
        y: area.y + (area.height - tall) / 2,
        width: wide,
        height: tall,
    };
    for y in card.y..card.bottom() {
        for x in card.x..card.right() {
            buffer[(x, y)].reset();
            buffer[(x, y)].set_bg(theme::BG);
        }
    }
    for (i, line) in lines.iter().enumerate().take(usize::from(tall.saturating_sub(1))) {
        let own = (line.width() as u16).min(wide);
        buffer.set_line(card.x + (wide - own) / 2, card.y + 1 + i as u16, line, own);
    }
}
