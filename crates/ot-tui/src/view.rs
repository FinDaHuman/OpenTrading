//! One frame: the conversation, and under it whatever the user can do now.

use crate::app::{App, DOUBLE};
use crate::cache;
use crate::dialogs::{self, Ask, Panel};
use crate::home;
use crate::panel::{self, Choices};
use crate::ui::bar::progress;
use crate::ui::clock::vietnam;
use crate::ui::text::{paragraph, truncate, width};
use crate::ui::theme::{self, bold, fg, gradient, mix};
use ot_core::compact::MAX_AUTO_FAILURES;
use ot_core::desk::keyword::keyword_range;
use ot_core::desk::settings::Settings;
use ot_core::mcp::ServerState;
use ot_core::permission::mode::Mode;
use ot_core::prompt::clock::ClockState;
use ot_core::subagents::result::short_tokens;
use ot_llm::effort::effective_effort;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

/// Where things stand on the screen, for the mouse.
#[derive(Clone, Copy, Debug, Default)]
pub struct Areas {
    pub chat: Rect,
    pub prompt: Rect,
    pub pane: Rect,
    pub agents: Rect,
    /// "↓ có nội dung mới".
    pub down: Rect,
}

/// Wider than this the text is centred: nobody reads a line of 200 letters.
const WIDEST: u16 = 148;
/// The status bar warns when this much is left before a compaction.
const CONTEXT_WARN: f64 = 0.15;

pub fn mode_color(mode: Mode) -> Color {
    match mode {
        Mode::ReadOnly => theme::SAN,
        Mode::Ask => theme::THAM,
        Mode::Auto => theme::TANG,
        Mode::Bypass => theme::GIAM,
    }
}

fn mode_of(app: &App) -> Mode {
    ot_core::tools::run::Gate::mode(app.rt.permissions.as_ref())
}

fn put(buffer: &mut Buffer, area: Rect, lines: &[Line<'static>]) {
    for (i, line) in lines.iter().enumerate().take(usize::from(area.height)) {
        buffer.set_line(area.x, area.y + i as u16, line, area.width);
    }
}

fn fill(buffer: &mut Buffer, area: Rect, color: Color) {
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            buffer[(x, y)].reset();
            buffer[(x, y)].set_bg(color);
        }
    }
}

/// Parts at the two ends of a row; the right one goes first when there is no room for both.
fn ends(buffer: &mut Buffer, area: Rect, left: Vec<Span<'static>>, right: Vec<Span<'static>>) {
    let wide = right.iter().map(Span::width).sum::<usize>() as u16;
    let room = area.width.saturating_sub(wide + 1);
    buffer.set_line(
        area.x,
        area.y,
        &Line::from(crate::ui::chart::clip(left, usize::from(room))),
        room,
    );
    if wide <= area.width {
        buffer.set_line(area.right() - wide, area.y, &Line::from(right), wide);
    }
}

impl App {
    /// Draws everything; the cursor's place, if one shows.
    pub fn draw(&mut self, area: Rect, buffer: &mut Buffer) -> Option<(u16, u16)> {
        fill(buffer, area, theme::BG);
        self.areas = Areas::default();
        if area.width < 20 || area.height < 6 {
            buffer.set_string(
                area.x,
                area.y,
                truncate("Cửa sổ quá nhỏ", usize::from(area.width)),
                fg(theme::THAM),
            );
            return None;
        }
        let column = Rect {
            width: area.width.min(WIDEST),
            x: area.x + (area.width - area.width.min(WIDEST)) / 2,
            ..area
        };
        let mut bottom = area.bottom() - 1;
        self.status_bar(
            Rect {
                y: bottom,
                height: 1,
                ..area
            },
            buffer,
        );
        // Rows taken from the bottom up.
        let mut take = |rows: usize| {
            let rows = (rows as u16).min(bottom.saturating_sub(area.y));
            bottom -= rows;
            Rect {
                x: column.x + 2,
                width: column.width - 4,
                y: bottom,
                height: rows,
            }
        };
        let cells = usize::from(column.width) - 4;
        let free = !self.is_asked() && self.pane.is_none();

        let agents = self.panel_rows();
        let room = if free {
            (usize::from(area.height) / 4).clamp(2, panel::AGENT_ROWS + 1)
        } else {
            0
        };
        let lines = panel::agents(self, &agents, room, cells - 2);
        if !lines.is_empty() {
            let place = take(lines.len());
            self.areas.agents = Rect {
                x: place.x + 1,
                width: place.width - 1,
                ..place
            };
            put(buffer, self.areas.agents, &lines);
        }
        let mode = self.mode_line(cells);
        let place = take(mode.len());
        for (i, (left, right)) in mode.into_iter().enumerate().take(usize::from(place.height)) {
            ends(
                buffer,
                Rect {
                    x: place.x + 1,
                    width: place.width - 2,
                    y: place.y + i as u16,
                    height: 1,
                },
                left,
                right,
            );
        }

        let cursor;
        if free {
            let place = take(self.prompt_rows(cells));
            cursor = self.draw_prompt(place, buffer).filter(|_| self.panel.is_none());
            let helpers = self.helpers(cells);
            for (lines, color) in helpers {
                let place = take(lines.len());
                fill(buffer, place, color);
                put(
                    buffer,
                    Rect {
                        x: place.x + 1,
                        width: place.width.saturating_sub(2),
                        ..place
                    },
                    &lines,
                );
            }
        } else {
            let most = usize::from(area.height) - 5;
            let panel = self.card((cells - 4, most - 2));
            let place = take(dialogs::height(&panel).min(most));
            self.areas.pane = place;
            cursor = dialogs::draw(panel, place, buffer);
        }
        if free {
            let todos = self.todos();
            let lines = panel::todos(&todos, cells - 2);
            if !lines.is_empty() {
                let place = take(lines.len() + 1);
                put(
                    buffer,
                    Rect {
                        x: place.x + 1,
                        y: place.y + 1,
                        height: place.height.saturating_sub(1),
                        width: place.width - 1,
                    },
                    &lines,
                );
            }
            if self.work.is_some() {
                let look = self.look(cells - 2).with(self);
                let tips = self.config.flag("ui.tips") != Some(false);
                let lines = self
                    .work
                    .as_ref()
                    .map(|w| w.draw(&todos, tips, &look))
                    .unwrap_or_default();
                let place = take(lines.len() + 1);
                put(
                    buffer,
                    Rect {
                        x: place.x + 1,
                        y: place.y + 1,
                        height: place.height.saturating_sub(1),
                        width: place.width - 1,
                    },
                    &lines,
                );
            }
        }
        let rest = Rect {
            height: bottom - area.y,
            ..area
        };
        if self.chat.is_empty() {
            if rest.height >= 6 {
                home::draw(self, rest, buffer);
            }
        } else if rest.height > 2 {
            self.header(
                Rect {
                    x: column.x + 2,
                    width: column.width - 4,
                    height: 1,
                    ..rest
                },
                buffer,
            );
            let place = Rect {
                x: column.x + 2,
                width: column.width - 4,
                y: rest.y + 2,
                height: rest.height - 2,
            };
            self.draw_chat(place, buffer);
        }
        self.toasts(
            Rect {
                height: bottom - area.y,
                ..area
            },
            buffer,
        );
        cursor
    }

    fn draw_chat(&mut self, area: Rect, buffer: &mut Buffer) {
        let parts = self.look(usize::from(area.width));
        let mut chat = std::mem::take(&mut self.chat);
        chat.draw(&parts.with(self), area, buffer);
        self.chat = chat;
        self.areas.chat = area;
        if let Some(news) = self.chat.away() {
            let text = if news {
                " ↓ Có nội dung mới · ctrl+end "
            } else {
                " ↓ Về cuối · ctrl+end "
            };
            let wide = width(text) as u16;
            if area.width > wide && area.height > 2 {
                let place = Rect {
                    x: area.x + (area.width - wide) / 2,
                    y: area.bottom() - 1,
                    width: wide,
                    height: 1,
                };
                let style = if news {
                    bold(theme::BG).bg(theme::TANG)
                } else {
                    fg(theme::TX2).bg(theme::PICKED)
                };
                buffer.set_string(place.x, place.y, text, style);
                self.areas.down = place;
            }
        }
    }

    /// The card or panel that has the keys.
    fn card(&mut self, size: (usize, usize)) -> Panel {
        if let Some((ask, mut card)) = self.asks.pop_first() {
            card.refresh(self);
            let panel = card.draw(self, size);
            self.asks.insert(ask, card);
            return panel;
        }
        let Some(mut pane) = self.pane.take() else {
            return Panel::default();
        };
        pane.refresh(self);
        let panel = pane.draw(self, size);
        self.pane = Some(pane);
        panel
    }

    // ---- top and bottom

    /// The session's name, and what the exchange is doing.
    fn header(&self, area: Rect, buffer: &mut Buffer) {
        let mut left = gradient("▲ OpenTrading", &theme::BRAND, bold(theme::TANG));
        let title = self.session.title();
        if !title.is_empty() {
            left.push(Span::styled("  ", fg(theme::RULE)));
            left.push(Span::styled(
                truncate(&title, usize::from(area.width) / 2),
                fg(theme::TX2),
            ));
        }
        ends(buffer, area, left, self.market());
        // A rule that fades out towards the right.
        let wide = f64::from(area.width);
        for i in 0..area.width {
            let color = mix(
                theme::along(&theme::BRAND, f64::from(i) / wide),
                theme::BG,
                0.55 + 0.4 * f64::from(i) / wide,
            );
            buffer[(area.x + i, area.y + 1)].set_symbol("─").set_fg(color);
        }
    }

    fn market(&self) -> Vec<Span<'static>> {
        let now = self.now();
        let time = vietnam(now).strftime("%H:%M").to_string();
        let mut out = Vec::new();
        if let Ok(at) = jiff::Timestamp::from_millisecond(now) {
            let calendar = &self.rt.harness.calendar;
            let state = ClockState::at(at, calendar);
            if let Some(exchange) = state.exchanges.first().filter(|_| {
                calendar
                    .holiday_range
                    .as_ref()
                    .is_some_and(|r| r.from <= state.date && state.date <= r.to)
            }) {
                let (word, open) = match exchange.phase.as_str() {
                    "ATO" => ("phiên ATO", true),
                    "continuous" => ("đang khớp lệnh", true),
                    "break" => ("nghỉ trưa", false),
                    "ATC" => ("phiên ATC", true),
                    "put-through" => ("thoả thuận", true),
                    "post-close" => ("phiên PLO", true),
                    "pre-open" => ("chưa mở cửa", false),
                    "closed-day" => ("nghỉ giao dịch", false),
                    _ => ("đã đóng cửa", false),
                };
                let color = if open { theme::TANG } else { theme::TX3 };
                // It breathes while the market trades.
                let glow = if open {
                    mix(color, theme::BG, 0.25 + 0.25 * (now as f64 / 700.0).sin())
                } else {
                    color
                };
                out.push(Span::styled("● ", fg(glow)));
                out.push(Span::styled(
                    format!("{} {word} · ", exchange.name),
                    fg(theme::TX3),
                ));
            }
        }
        out.push(Span::styled(time, fg(theme::TX2)));
        out
    }

    /// Who answers, servers and skills; at the right how full the model's window is.
    fn status_bar(&self, area: Rect, buffer: &mut Buffer) {
        fill(buffer, area, theme::PANEL2);
        let on = |spans: Vec<Span<'static>>| -> Vec<Span<'static>> {
            spans
                .into_iter()
                .map(|s| {
                    if s.style.bg.is_none() {
                        s.patch_style(Style::new().bg(theme::PANEL2))
                    } else {
                        s
                    }
                })
                .collect()
        };
        let mut left = vec![Span::raw(" ")];
        let brand = " ▲ OpenTrading ";
        let count = brand.chars().count() as f64;
        left.extend(brand.chars().enumerate().map(|(i, c)| {
            Span::styled(
                c.to_string(),
                bold(theme::BG).bg(theme::along(&theme::BRAND, i as f64 / count)),
            )
        }));
        let who = match (&self.provider, &self.model) {
            (None, _) => "chưa kết nối".into(),
            (Some(p), None) => format!("{} · chưa chọn model", self.provider_name(p)),
            (Some(p), Some(m)) => format!("{} · {m}", self.provider_name(p)),
        };
        left.push(Span::styled(format!("  {who}"), fg(theme::TX)));
        if let Some(effort) = self.target().and_then(|t| effective_effort(&t, self.effort())) {
            left.push(Span::styled(
                format!("  {} {}", effort.symbol(), effort.as_str()),
                fg(theme::TRAN),
            ));
        }
        if !self.mcp.is_empty() {
            let ready = self
                .mcp
                .iter()
                .filter(|s| s.state == ServerState::Connected)
                .count();
            let trouble = self
                .mcp
                .iter()
                .any(|s| matches!(s.state, ServerState::Failed | ServerState::Untrusted));
            left.push(Span::styled(
                format!("  ⬡ MCP {ready}/{}", self.mcp.len()),
                fg(if trouble { theme::THAM } else { theme::SAN }),
            ));
        }
        if !self.sticky.is_empty() {
            left.push(Span::styled(
                format!("  ✦ {}", truncate(&self.sticky.join(", "), 30)),
                fg(theme::TRAN),
            ));
        }
        let mut right = self.context_gauge(area.width >= 100);
        right.push(Span::raw(" "));
        ends(buffer, area, on(left), on(right));
    }

    fn context_gauge(&self, wide: bool) -> Vec<Span<'static>> {
        let Some(limits) = self.limits() else {
            return Vec::new();
        };
        let window = short_tokens(limits.window as u64);
        let Some(tokens) = self.context.tokens else {
            return vec![Span::styled(format!("ctx –/{window}"), fg(theme::TX3))];
        };
        let share = (tokens / limits.window).min(1.0);
        let left = (limits.threshold - tokens) / limits.threshold;
        let text = format!(
            "ctx {}% · {}/{window}",
            (share * 100.0).round(),
            short_tokens(tokens as u64)
        );
        let near = left <= CONTEXT_WARN;
        // Nothing compacts by itself: only the user can.
        let manual = !self.compacts_itself()
            || self.context.failures >= MAX_AUTO_FAILURES
            || self.context.floor.is_some()
            || left <= 0.0;
        let (more, color) = match (near, manual) {
            (false, _) => (String::new(), theme::TX3),
            (true, true) => (" · /compact".into(), theme::GIAM),
            (true, false) => (
                format!(" · còn {}% tới tự nén", (left * 100.0).round()),
                if left <= 0.05 { theme::THAM } else { theme::TX2 },
            ),
        };
        let mut out = Vec::new();
        if wide {
            out.extend(progress(share, 1.0, 12, &[theme::TANG, theme::THAM, theme::GIAM]));
            out.push(Span::raw(" "));
        }
        out.push(Span::styled(text + &more, fg(color)));
        out
    }

    /// The row under the prompt: the mode, what runs behind, a key; at the right the news. News too long for
    /// what is left gets rows of its own: a message cut off is worse than none.
    fn mode_line(&self, cells: usize) -> Vec<(Vec<Span<'static>>, Vec<Span<'static>>)> {
        let mode = mode_of(self);
        let waits = if self.asks.contains_key(&Ask::Yolo) {
            Some(Mode::Bypass)
        } else {
            self.asks.contains_key(&Ask::Auto).then_some(Mode::Auto)
        };
        let shown = waits.unwrap_or(mode);
        let mut text = shown.label().to_owned();
        if waits.is_some() {
            text += " (chờ xác nhận)";
        } else if let Some(paused) = self
            .rt
            .permissions
            .auto
            .as_ref()
            .filter(|_| mode == Mode::Auto)
            .and_then(|a| a.status().paused)
        {
            text += &format!(
                " · tạm hỏi tay tới {}",
                vietnam(paused.as_millisecond()).strftime("%H:%M")
            );
        }
        let mut left = vec![Span::styled(text, fg(mode_color(shown)))];
        let pills = self.pills();
        if pills.is_empty() && waits.is_none() {
            left.push(Span::styled(" (shift+tab đổi)", fg(theme::TX3)));
        }
        left.extend(
            pills
                .iter()
                .map(|p| Span::styled(format!(" · {p}"), fg(theme::SAN))),
        );
        if let Some(hint) = self.key_hint() {
            left.push(Span::styled(format!(" · {hint}"), fg(theme::TX3)));
        }
        let news = self.news();
        let used: usize = left.iter().map(Span::width).sum();
        match news {
            None => vec![(left, Vec::new())],
            Some((text, color)) if used + width(&text) + 3 <= cells && !text.contains('\n') => {
                vec![(left, vec![Span::styled(text, fg(color))])]
            }
            Some((text, color)) => {
                let rows = paragraph(&text, cells - 2, fg(color))
                    .into_iter()
                    .map(|l| (l.spans, Vec::new()));
                [(left, Vec::new())].into_iter().chain(rows).collect()
            }
        }
    }

    /// What works behind the conversation: "2 subagent · 1 nền · ↓ quản lý".
    fn pills(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.desk_on {
            out.push("desk ●".to_owned());
        }
        let runs: Vec<_> = self.runs.values().filter(|r| r.status.is_live()).collect();
        match runs.as_slice() {
            [] => {}
            [one] => out.push(format!("desk {} {} agent", one.playbook, one.counters.agents)),
            many => out.push(format!("{} run desk", many.len())),
        }
        let agents: Vec<_> = self
            .agents
            .values()
            .filter(|a| a.desk_run.is_none() && a.status.is_active())
            .collect();
        if !agents.is_empty() {
            let behind = agents.iter().filter(|a| a.background).count();
            let more = if behind > 0 {
                format!(" · {behind} nền")
            } else {
                String::new()
            };
            out.push(format!("{} subagent{more}", agents.len()));
        }
        if (!agents.is_empty() || !runs.is_empty())
            && self.panel.is_none()
            && let Some(last) = out.last_mut()
        {
            *last += " · ↓ quản lý";
        }
        out
    }

    fn key_hint(&self) -> Option<&'static str> {
        if self.is_asked() || self.pane.is_some() {
            None
        } else if self.panel.is_some() {
            Some("↑↓ chọn · enter xem · x ×2 dừng · esc về ô nhập")
        } else if self.is_busy() {
            Some("esc dừng")
        } else if self.prompt.is_empty() {
            Some("? phím tắt · / lệnh")
        } else {
            self.keyword()
                .map(|_| "ultradesk: yêu cầu này được chạy playbook")
        }
    }

    fn news(&self) -> Option<(String, Color)> {
        let now = self.now();
        if self.leaving {
            return Some(("Đang thoát…".into(), theme::THAM));
        }
        if let Some((key, _)) = self.exit_armed.filter(|(_, at)| now - at <= DOUBLE) {
            return Some((format!("Nhấn {key} lần nữa để thoát"), theme::THAM));
        }
        if let Some(note) = self.notes.current() {
            return Some((note.line(), note.level.color()));
        }
        if self.is_busy() {
            return None;
        }
        let model = self.model.as_deref().unwrap_or_default();
        let npm = self
            .target()
            .and_then(|t| ot_llm::providers::sdk_of(&t.provider, &t.model).npm);
        cache::expiry(
            now,
            self.context.last.as_ref(),
            cache::lifetime(npm.as_deref(), model),
            self.context.tokens,
        )
        .map(|t| (t, theme::THAM))
    }

    /// The word that allows a playbook, where it stands in the box.
    pub fn keyword(&self) -> Option<std::ops::Range<usize>> {
        keyword_range(self.prompt.editor.text()).filter(|_| Settings::of(&self.config).keyword)
    }

    // ---- the prompt

    fn prompt_rows(&self, cells: usize) -> usize {
        self.prompt
            .editor
            .draw(cells.saturating_sub(5), 8, Style::new(), &[])
            .lines
            .len()
            .max(1)
            + 2
    }

    fn draw_prompt(&mut self, area: Rect, buffer: &mut Buffer) -> Option<(u16, u16)> {
        if area.height < 3 {
            return None;
        }
        fill(buffer, area, theme::PANEL2);
        let now = self.now() as f64 / 1000.0;
        let own = mode_color(mode_of(self));
        let around = f64::from(2 * (area.width + area.height));
        let busy = self.is_busy();
        // The frame carries the mode's colour; while the model works light runs around it.
        let color = |x: u16, y: u16| {
            let at = if y == 0 || x == area.width - 1 {
                f64::from(x + y)
            } else {
                around - f64::from(x + y)
            };
            if busy {
                mix(
                    theme::around(&theme::WORK, at / around - now * 0.35),
                    theme::BG,
                    0.25,
                )
            } else {
                mix(
                    own,
                    theme::RULE,
                    0.35 + 0.65 * f64::from(x) / f64::from(area.width),
                )
            }
        };
        let mut edge = |x: u16, y: u16, symbol: &str| {
            buffer[(area.x + x, area.y + y)]
                .set_symbol(symbol)
                .set_fg(color(x, y))
                .set_bg(theme::BG);
        };
        let (right, low) = (area.width - 1, area.height - 1);
        for x in 1..right {
            edge(x, 0, "─");
            edge(x, low, "─");
        }
        for y in 1..low {
            edge(0, y, "│");
            edge(right, y, "│");
        }
        for (x, y, symbol) in [(0, 0, "╭"), (right, 0, "╮"), (0, low, "╰"), (right, low, "╯")] {
            edge(x, y, symbol);
        }
        let field = Rect {
            x: area.x + 4,
            y: area.y + 1,
            width: area.width - 5,
            height: area.height - 2,
        };
        self.areas.prompt = field;
        buffer.set_string(
            area.x + 2,
            field.y,
            if self.prompt.search.is_some() {
                "⌕"
            } else {
                "›"
            },
            bold(if busy { theme::THAM } else { own }).bg(theme::PANEL2),
        );
        let marks: Vec<_> = self
            .keyword()
            .map(|range| (range, bold(theme::TRAN)))
            .into_iter()
            .collect();
        let drawn = self.prompt.editor.draw(
            usize::from(field.width),
            usize::from(field.height),
            fg(theme::TX),
            &marks,
        );
        if self.prompt.is_empty() {
            let text = if busy {
                "đang trả lời… esc để dừng · enter để xếp hàng tin tiếp"
            } else {
                "Hỏi về thị trường, hoặc gõ / để xem lệnh · ↑ lịch sử · ctrl+j xuống dòng"
            };
            buffer.set_string(
                field.x,
                field.y,
                truncate(text, usize::from(field.width)),
                fg(theme::TX3).bg(theme::PANEL2),
            );
        }
        put(buffer, field, &drawn.lines);
        if drawn.total > usize::from(field.height) {
            let text = format!(" {} dòng ", drawn.total);
            buffer.set_string(
                area.right() - width(&text) as u16 - 2,
                area.y,
                text,
                fg(theme::TX3).bg(theme::BG),
            );
        }
        Some((field.x + drawn.cursor.0, field.y + drawn.cursor.1))
    }

    /// Rows right above the prompt, the nearest first.
    fn helpers(&mut self, cells: usize) -> Vec<(Vec<Line<'static>>, Color)> {
        let inner = cells - 2;
        let mut out = Vec::new();
        let commands = self.command_list();
        if !commands.is_empty() {
            let query = self.prompt.command().unwrap_or_default().to_owned();
            let label = |c: &crate::commands::Command| {
                if c.args.is_empty() {
                    format!("/{}", c.name)
                } else {
                    format!("/{} {}", c.name, c.args)
                }
            };
            let names = self
                .all_commands()
                .iter()
                .map(|c| width(&label(c)))
                .max()
                .unwrap_or(0)
                .min(inner * 2 / 5);
            let items: Vec<(String, String)> = commands
                .iter()
                .map(|c| {
                    let via = crate::commands::alias_matched(c, &query)
                        .map(|a| format!("(/{a}) "))
                        .unwrap_or_default();
                    (label(c), format!("{via}{}", c.about))
                })
                .collect();
            let list = Choices {
                items: &items,
                at: self.prompt.picked.min(items.len() - 1),
                names,
                noun: "lệnh",
                note: None,
                hint: "↑↓ chọn · enter chạy · tab điền · esc đóng",
            };
            out.push((list.draw(inner), theme::PANEL));
        } else {
            let files = self.matching_files();
            if !files.is_empty() {
                let items: Vec<(String, String)> = files
                    .iter()
                    .map(|f| {
                        (
                            format!("@{}", f.rel),
                            if f.rel.ends_with('/') {
                                "thư mục".into()
                            } else {
                                String::new()
                            },
                        )
                    })
                    .collect();
                let workspace = &self.rt.workspace;
                let list = Choices {
                    items: &items,
                    at: self.prompt.picked.min(items.len() - 1),
                    names: items
                        .iter()
                        .map(|i| width(&i.0))
                        .max()
                        .unwrap_or(0)
                        .min(inner * 7 / 10),
                    noun: "mục",
                    note: workspace
                        .fallback
                        .map(|why| format!("tìm trong {} (mở OpenTrading ở {why})", workspace.primary)),
                    hint: "↑↓ chọn · enter gắn file · tab điền (mở thư mục) · esc đóng",
                };
                out.push((list.draw(inner), theme::PANEL));
            }
        }
        if let Some(search) = &self.prompt.search {
            let found = self.prompt.found();
            let head = if found > 0 {
                "tìm trong lịch sử"
            } else {
                "không thấy prompt nào khớp"
            };
            out.push((
                vec![Line::from(vec![
                    Span::styled(format!("{head}: "), fg(theme::TX2)),
                    Span::styled(search.query.clone(), bold(theme::SAN)),
                    Span::styled(
                        "   ctrl+r cũ hơn · enter gửi · tab/esc sửa · ctrl+c huỷ",
                        fg(theme::TX3),
                    ),
                ])],
                theme::BG,
            ));
        }
        if let Some(command) = self.argument_hint() {
            out.push((
                vec![Line::from(vec![
                    Span::styled(format!("/{} ", command.name), fg(theme::TANG)),
                    Span::styled(command.args.clone(), fg(theme::THAM)),
                    Span::styled(format!("  {}", truncate(&command.about, 60)), fg(theme::TX3)),
                ])],
                theme::BG,
            ));
        }
        if !self.queue.is_empty() {
            let row = |m: &crate::turn::Outgoing| {
                let text = m.display.lines().next().unwrap_or_default();
                Line::from(vec![
                    Span::styled("◷ chờ  ", fg(theme::THAM)),
                    Span::styled(truncate(text, inner.saturating_sub(8)), fg(theme::TX2)),
                ])
            };
            let mut lines = vec![Line::default()];
            lines.extend(self.queue.iter().take(4).map(row));
            let more = self.queue.len().saturating_sub(4);
            let more = if more > 0 {
                format!("+{more} tin nữa · ")
            } else {
                String::new()
            };
            lines.push(Line::styled(
                format!("  {more}gửi khi câu trả lời xong · ↑ để sửa"),
                fg(theme::TX3),
            ));
            out.push((lines, theme::BG));
        }
        out
    }

    // ---- toasts

    fn toasts(&self, area: Rect, buffer: &mut Buffer) {
        let mut y = area.y + 1;
        let cells = usize::from(area.width.saturating_sub(6)).min(56);
        if cells < 24 {
            return;
        }
        for toast in self.notes.toasts() {
            let color = toast.level.color();
            let mut lines = Vec::new();
            if let Some(title) = &toast.title {
                lines.extend(paragraph(title, cells - 4, bold(color)));
            }
            let text = if toast.title.is_some() {
                toast.text.clone()
            } else {
                toast.line()
            };
            lines.extend(paragraph(&text, cells - 4, fg(theme::TX2)));
            let tall = lines.len() as u16 + 2;
            if y + tall > area.bottom() {
                break;
            }
            let place = Rect {
                x: area.right() - cells as u16 - 2,
                y,
                width: cells as u16,
                height: tall,
            };
            fill(buffer, place, theme::PANEL);
            for row in place.y..place.bottom() {
                buffer[(place.x, row)].set_symbol("▌").set_fg(color);
            }
            put(
                buffer,
                Rect {
                    x: place.x + 2,
                    y: y + 1,
                    width: place.width - 3,
                    height: tall - 2,
                },
                &lines,
            );
            y += tall + 1;
        }
    }
}
