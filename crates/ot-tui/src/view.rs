//! One frame: the conversation, and under it whatever the user can do now.

use crate::app::{App, DOUBLE, PARTS};
use crate::cache;
use crate::dialogs::{self, Air, Ask, Panel, Shape};
use crate::home;
use crate::panel::Choices;
use crate::ui::clock::vietnam;
use crate::ui::drift;
use crate::ui::text::{paragraph, truncate, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::compact::MAX_AUTO_FAILURES;
use ot_core::desk::keyword::keyword_range;
use ot_core::desk::settings::Settings;
use ot_core::mcp::ServerState;
use ot_core::permission::mode::Mode;
use ot_core::prompt::clock::ClockState;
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

/// The column of the conversation takes the window but for this much at each side, where the lines are. In a window
/// that has no room for both it takes it all.
const SIDE: u16 = 16;
const NARROW: u16 = 88;
/// The status bar warns when this much is left before a compaction.
const CONTEXT_WARN: f64 = 0.15;

pub fn mode_color(mode: Mode) -> Color {
    if mode == Mode::Bypass {
        theme::GIAM
    } else {
        theme::BLUE
    }
}

pub fn mode_name(mode: Mode) -> &'static str {
    match mode {
        Mode::ReadOnly => "Chỉ đọc",
        Mode::Ask => "Sửa có hỏi",
        Mode::Auto => "Tự động",
        Mode::Bypass => "Bỏ qua quyền",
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
        let widest = self
            .config
            .number("ui.width")
            .map_or(area.width.saturating_sub(2 * SIDE).max(NARROW), |n| {
                n.clamp(60.0, 400.0) as u16
            });
        let wide = area.width.min(widest);
        let column = Rect {
            width: wide,
            x: area.x + (area.width - wide) / 2,
            ..area
        };
        let inner = |row: Rect| Rect {
            x: row.x + 2,
            width: row.width - 4,
            ..row
        };
        let cells = usize::from(column.width) - 4;
        let free = !self.is_asked() && self.pane.is_none();
        if !self.is_asked() && self.pane.as_ref().is_some_and(|p| p.is_full()) {
            self.draw_full(area, column, buffer);
            return None;
        }
        let menu = if free { self.menu() } else { None };
        // A menu takes the lower part of the screen from edge to edge, its status row with it.
        if menu.is_some() || (!free && !self.is_asked()) {
            let margin = Shape::Tray.margin();
            let across = Rect {
                x: area.x + margin,
                width: area.width - 2 * margin,
                ..area
            };
            let air = Air::of(area.height);
            let cells = usize::from(across.width);
            let status = self.status(cells);
            let under = status.len() + usize::from(air == Air::Roomy);
            // Some of the conversation stays.
            let most = usize::from(area.height).saturating_sub(5).max(5);
            let place = |rows: usize| {
                let rows = rows.min(most) as u16;
                Rect {
                    y: area.bottom() - rows,
                    height: rows,
                    ..area
                }
            };
            let (tray, cursor);
            if let Some(menu) = menu {
                // The edge, what is typed, the keys.
                let head = 2 + usize::from(air == Air::Roomy);
                let list = Choices {
                    rows: most.saturating_sub(head + under + 2),
                    ..menu.choices()
                };
                let lines = list.draw(cells);
                tray = place(head + lines.len() + under);
                dialogs::tray(tray, buffer);
                let field = Rect {
                    y: tray.y + 1,
                    height: 1,
                    ..across
                };
                cursor = self.draw_field(field, theme::PANEL, buffer);
                let body = Rect {
                    y: tray.y + head as u16,
                    height: tray.height.saturating_sub((head + under) as u16),
                    ..across
                };
                put(buffer, body, &lines);
            } else {
                let room = most.saturating_sub(Shape::Tray.rows(air) + under).max(1);
                let panel = self.card((cells, room));
                tray = place(dialogs::height(&panel, Shape::Tray, air) + under);
                dialogs::tray(tray, buffer);
                let inside = Rect {
                    height: tray.height.saturating_sub(under as u16),
                    ..tray
                };
                self.areas.pane = tray;
                cursor = dialogs::draw(panel, inside, Shape::Tray, air, buffer);
            }
            for (i, (left, right)) in status.into_iter().rev().enumerate() {
                let y = area.bottom().saturating_sub(1 + i as u16);
                if y > tray.y + 1 {
                    ends(
                        buffer,
                        Rect {
                            y,
                            height: 1,
                            ..across
                        },
                        left,
                        right,
                    );
                }
            }
            let rest = Rect {
                height: tray.y - area.y,
                ..area
            };
            self.draw_talk(rest, column, buffer);
            self.toasts(rest, buffer);
            return cursor;
        }
        // Rows taken from the bottom up.
        let mut bottom = area.bottom();
        let mut take = |rows: usize| {
            let rows = (rows as u16).min(bottom.saturating_sub(area.y));
            bottom -= rows;
            Rect {
                y: bottom,
                height: rows,
                ..column
            }
        };
        if area.height >= 30 {
            take(1);
        }
        for (left, right) in self.status(cells).into_iter().rev() {
            let place = take(1);
            if place.height > 0 {
                ends(buffer, inner(place), left, right);
            }
        }
        if area.height >= 20 {
            take(1);
        }
        if free && self.chat.is_empty() {
            let rest = Rect {
                height: bottom - area.y,
                ..area
            };
            let cursor = home::draw(self, rest, buffer);
            self.toasts(rest, buffer);
            return cursor;
        }
        let cursor;
        if free {
            let place = take(self.prompt_rows(cells));
            cursor = self.draw_prompt(place, buffer).filter(|_| self.panel.is_none());
            for lines in self.helpers(cells) {
                let place = take(lines.len());
                put(buffer, inner(place), &lines);
            }
            // At most a third of the screen: the conversation keeps the rest.
            let dock = self.dock((usize::from(area.height) / 3).max(4), cells);
            if !dock.is_empty() {
                if area.height >= 30 {
                    take(1);
                }
                let lines: Vec<Line> = dock.into_iter().map(|l| l.0).collect();
                self.areas.agents = inner(take(lines.len()));
                put(buffer, self.areas.agents, &lines);
            }
        } else {
            let air = Air::of(area.height);
            let most = usize::from(area.height).saturating_sub(5).max(5);
            let panel = self.card((cells, most.saturating_sub(Shape::Card.rows(air)).max(1)));
            let place = take(dialogs::height(&panel, Shape::Card, air).min(most));
            self.areas.pane = place;
            cursor = dialogs::draw(panel, place, Shape::Card, air, buffer);
        }
        if let Some(work) = self.work.as_ref().filter(|w| w.compacting && free) {
            let now = self.now();
            let head = work.live(Vec::new(), false, now).head(cells, now);
            let place = take(2);
            put(buffer, inner(Rect { height: 1, ..place }), &[head.line]);
        }
        let rest = Rect {
            height: bottom - area.y,
            ..area
        };
        self.draw_talk(rest, column, buffer);
        self.toasts(rest, buffer);
        cursor
    }

    /// A panel as a conversation of its own: where it belongs, its text, what else there is, the keys.
    fn draw_full(&mut self, area: Rect, column: Rect, buffer: &mut Buffer) {
        let inside = Rect {
            x: column.x + 2,
            width: column.width - 4,
            ..area
        };
        let cells = usize::from(inside.width);
        let under = 3 + usize::from(area.height >= 20);
        let room = usize::from(area.height).saturating_sub(4 + under + 1).max(1);
        let clear = Rect {
            x: column.x.saturating_sub(1),
            width: (column.width + 2).min(area.width),
            ..area
        };
        drift::draw(area, clear, self.drifted.0, buffer);
        let panel = self.card((cells, room));
        self.areas.pane = area;
        let mut head = vec![
            Span::styled("‹ ", bold(theme::ACCENT)),
            Span::styled(truncate(&panel.title, cells / 4), fg(theme::TX2)),
        ];
        for tab in panel.tabs.iter().flat_map(|t| &t.0) {
            head.push(Span::styled("  /  ", fg(theme::TX3)));
            let room = cells.saturating_sub(head.iter().map(Span::width).sum::<usize>());
            head.push(Span::styled(truncate(tab, room), bold(theme::TX)));
        }
        let rule = || Line::styled("─".repeat(cells), fg(theme::RULE));
        let head = crate::chat::steps::ends(crate::ui::chart::clip(head, cells), panel.right, cells);
        put(
            buffer,
            Rect {
                y: area.y + u16::from(area.height >= 20),
                height: 2,
                ..inside
            },
            &[head.line, rule()],
        );
        let top = panel.focus.map_or(0, |f| (f + 1).saturating_sub(room));
        let body: Vec<Line> = panel.body.into_iter().skip(top).take(room).collect();
        put(
            buffer,
            Rect {
                y: area.y + 3,
                height: room as u16,
                ..inside
            },
            &body,
        );
        let foot = Rect {
            y: area.bottom().saturating_sub(under as u16 + 1),
            height: 3,
            ..inside
        };
        let hint = Line::styled(truncate(&panel.hint, cells), fg(theme::TX3));
        put(
            buffer,
            foot,
            &[panel.foot.into_iter().next().unwrap_or_default(), rule(), hint],
        );
    }

    /// The conversation over `rest`, in its column, with the lines at both sides.
    fn draw_talk(&mut self, rest: Rect, column: Rect, buffer: &mut Buffer) {
        if rest.height < 3 {
            return;
        }
        let column = Rect {
            y: rest.y,
            height: rest.height,
            ..column
        };
        let clear = Rect {
            x: column.x.saturating_sub(1),
            width: (column.width + 2).min(rest.width),
            ..column
        };
        let now = self.now();
        let clear = match self.parted {
            Some(at) if now - at < PARTS => {
                drift::between(home::block(rest), clear, (now - at) as f64 / PARTS as f64)
            }
            None => home::block(rest),
            _ => clear,
        };
        drift::draw(rest, clear, self.drifted.0, buffer);
        if self.chat.is_empty() {
            home::greet(self, rest, buffer);
            return;
        }
        let place = Rect {
            x: column.x + 2,
            y: column.y + 1,
            width: column.width - 4,
            height: column.height - 2,
        };
        self.margin = usize::from(place.x.saturating_sub(rest.x + 2));
        self.draw_chat(place, buffer);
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
                    // On the empty row under the conversation: over it, it would hide words.
                    y: area.bottom(),
                    width: wide,
                    height: 1,
                };
                let style = if news {
                    bold(theme::BG).bg(theme::ACCENT)
                } else {
                    fg(theme::TX2).bg(theme::RAISED)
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

    pub fn market(&self) -> Vec<Span<'static>> {
        let now = self.now();
        let calendar = &self.rt.harness.calendar;
        let at = |ms: i64| {
            let state = ClockState::at(jiff::Timestamp::from_millisecond(ms).ok()?, calendar);
            // Past the years the calendar knows, nothing is claimed.
            let range = calendar.holiday_range.as_ref()?;
            (range.from <= state.date && state.date <= range.to).then_some(state)
        };
        let clock = vietnam(now).strftime("%H:%M").to_string();
        let Some((state, exchange)) = at(now).and_then(|s| Some((s.clone(), s.exchanges.first()?.clone())))
        else {
            return vec![Span::styled(clock, fg(theme::TX3))];
        };
        // The next day the exchange opens: weekends and holidays are skipped.
        let next = || {
            const DAY: i64 = 86_400_000;
            let days = (1..=15).find(|d| at(now + d * DAY).is_some_and(|s| s.trading_day))?;
            Some(match days {
                1 => "ngày mai".to_owned(),
                2..=6 => match at(now + days * DAY)?.weekday {
                    "Monday" => "thứ Hai",
                    "Tuesday" => "thứ Ba",
                    "Wednesday" => "thứ Tư",
                    "Thursday" => "thứ Năm",
                    _ => "thứ Sáu",
                }
                .to_owned(),
                _ => vietnam(now + days * DAY).strftime("%d/%m").to_string(),
            })
        };
        let word = match exchange.phase.as_str() {
            "ATO" => "phiên ATO",
            "continuous" => "đang khớp lệnh",
            "break" => "nghỉ trưa",
            "ATC" => "phiên ATC",
            "put-through" => "thoả thuận",
            "post-close" => "phiên PLO",
            "pre-open" => "chưa mở cửa",
            _ => {
                let word = if state.trading_day {
                    "đã đóng cửa"
                } else {
                    "nghỉ"
                };
                let next = next().map(|day| format!(" · mở lại {day}")).unwrap_or_default();
                return vec![Span::styled(
                    format!("{} {word}{next}", exchange.name),
                    fg(theme::TX3),
                )];
            }
        };
        vec![Span::styled(
            format!("{} {word} · {clock}", exchange.name),
            fg(theme::TX3),
        )]
    }

    /// How full the model's window is, and what to do about it once that matters.
    fn memory(&self) -> Option<(String, Color)> {
        let limits = self.limits()?;
        let Some(tokens) = self.context.tokens else {
            return Some(("bộ nhớ trống".into(), theme::TX3));
        };
        let share = (tokens / limits.window).min(1.0) * 100.0;
        let left = (limits.threshold - tokens) / limits.threshold;
        let short = |n: f64| crate::ui::bar::short(n).replace('.', ",");
        let text = format!(
            "bộ nhớ {}% · {}/{}",
            share.round(),
            short(tokens),
            short(limits.window)
        );
        // Nothing compacts by itself: only the user can.
        let manual = !self.compacts_itself()
            || self.context.failures >= MAX_AUTO_FAILURES
            || self.context.floor.is_some()
            || left <= 0.0;
        Some(match (left <= CONTEXT_WARN, manual) {
            (false, _) => (text, theme::TX3),
            (true, true) => (text + " · nên /compact", theme::THAM),
            (true, false) => (text + " · sắp tự nén", theme::TX2),
        })
    }

    /// The row under the prompt: the mode, who answers, how full its memory is; at the right what matters now.
    /// News too long for what is left gets rows of its own: a message cut off is worse than none.
    fn status(&self, cells: usize) -> Vec<(Vec<Span<'static>>, Vec<Span<'static>>)> {
        let mode = mode_of(self);
        let waits = if self.asks.contains_key(&Ask::Yolo) {
            Some(Mode::Bypass)
        } else {
            self.asks.contains_key(&Ask::Auto).then_some(Mode::Auto)
        };
        let shown = waits.unwrap_or(mode);
        let brand = if self.is_asked() {
            theme::THAM
        } else {
            theme::ACCENT
        };
        let mut left = vec![
            Span::styled(if cells >= 76 { "▲ OpenTrading   " } else { "▲ " }, bold(brand)),
            Span::styled(mode_name(shown), fg(mode_color(shown))),
        ];
        let quiet = |text: String| Span::styled(text, fg(theme::TX3));
        let paused = self.rt.permissions.auto.as_ref().filter(|_| mode == Mode::Auto);
        if waits.is_some() {
            left.push(quiet(" chờ xác nhận".into()));
        } else if let Some(until) = paused.and_then(|a| a.status().paused) {
            let until = vietnam(until.as_millisecond()).strftime("%H:%M");
            left.push(quiet(format!(" hỏi tay tới {until}")));
        }
        let who = match (&self.provider, &self.model) {
            (None, _) => "Chưa kết nối model".into(),
            (Some(_), None) => "Chưa chọn model".into(),
            (Some(_), Some(m)) => self
                .target()
                .and_then(|t| t.info().map(|i| i.name.clone()))
                .unwrap_or_else(|| m.clone()),
        };
        left.push(Span::styled(format!("   {who}"), fg(theme::TX2)));
        if let Some(effort) = self.target().and_then(|t| effective_effort(&t, self.effort())) {
            left.push(quiet(format!(" {}", effort.as_str())));
        }
        // Those the user switched off are not missing.
        let used = self.mcp.iter().filter(|s| s.state != ServerState::Disabled);
        let (ready, all) = used.fold((0, 0), |(ready, all), s| {
            (ready + usize::from(s.state == ServerState::Connected), all + 1)
        });
        if all > 0 && cells >= 76 {
            let color = if ready == all || self.is_connecting() {
                theme::TX3
            } else {
                theme::THAM
            };
            left.push(Span::styled(format!("   MCP {ready}/{all}"), fg(color)));
        }
        let memory = self.memory();
        // At the right while nothing else is there; what needs a hand stays.
        let mut right = self.beside();
        match memory {
            Some((text, color)) if color != theme::TX3 || !right.is_empty() || self.chat.is_empty() => {
                if color != theme::TX3 || cells >= 76 {
                    left.push(Span::styled(format!("   {text}"), fg(color)));
                }
            }
            Some((text, color)) => right.push(Span::styled(text, fg(color))),
            None => {}
        }
        if !self.sticky.is_empty() {
            left.push(quiet(format!("   {}", truncate(&self.sticky.join(", "), 30))));
        }
        let wide = |spans: &[Span]| spans.iter().map(Span::width).sum::<usize>();
        // Without room for all, how full the memory is goes first, then all but the last part.
        if wide(&left) + wide(&right) + 2 > cells
            && left.last().is_some_and(|s| s.content.starts_with("   bộ nhớ"))
        {
            left.pop();
        }
        if wide(&left) + wide(&right) + 2 > cells {
            right.drain(..right.len().saturating_sub(1));
        }
        let used = wide(&left);
        match self.news() {
            Some((text, color)) if used + width(&text) + 3 <= cells && !text.contains('\n') => {
                vec![(left, vec![Span::styled(text, fg(color))])]
            }
            Some((text, color)) => {
                // A long error must not push a card that waits out of view.
                let mut lines = paragraph(&text, cells, fg(color));
                if lines.len() > 3 {
                    lines.truncate(2);
                    lines.push(Line::styled("… (còn nữa)", fg(color)));
                }
                let rows = lines.into_iter().map(|l| (l.spans, Vec::new()));
                rows.chain([(left, Vec::new())]).collect()
            }
            None => vec![(left, right)],
        }
    }

    /// A data source is on its way: asked now, the model would not find its tools.
    pub fn is_connecting(&self) -> bool {
        self.mcp.iter().any(|s| s.state == ServerState::Connecting)
    }

    /// What runs behind the conversation, or the key that helps now.
    fn beside(&self) -> Vec<Span<'static>> {
        let quiet = |text: &str| Span::styled(text.to_owned(), fg(theme::TX3));
        if self.is_asked() || self.pane.is_some() {
            return Vec::new();
        }
        if self.panel.is_some() {
            return vec![quiet("↑↓ chọn · enter xem · x x dừng · esc về")];
        }
        if self.keyword().is_some() {
            return vec![Span::styled("Được chạy ultradesk", fg(theme::ACCENT))];
        }
        let mut out = Vec::new();
        let runs: Vec<_> = self.runs.values().filter(|r| r.status.is_live()).collect();
        let own = |a: &&ot_core::subagents::View| a.desk_run.is_none() && a.status.is_active();
        let agents = self.agents.values().filter(own).count();
        let working = match runs.as_slice() {
            [] if agents > 0 => Some(format!("{agents} subagent")),
            [] => None,
            [one] => {
                let (done, all) = crate::chat::progress_of(one, self.rt.desk.playbooks());
                Some(format!("Ultradesk {done}/{all}"))
            }
            many => Some(format!("{} ultradesk", many.len())),
        };
        if let Some(text) = working {
            out.push(Span::styled(text, fg(theme::ACCENT)));
            out.push(quiet(" · "));
            out.push(quiet("↓ mở"));
        } else if self.is_busy() {
            // Scrolled away from the steps, their time is still in view.
            if let Some(work) = self.work.as_ref().filter(|_| self.chat.away().is_some()) {
                let took = crate::ui::clock::spoken(work.worked(self.now()));
                out.push(Span::styled(format!("Đang làm {took} · "), fg(theme::ACCENT)));
            }
            if self.is_connecting() {
                out.push(quiet("Đang nối nguồn dữ liệu · "));
            }
            out.push(quiet("esc dừng"));
        } else {
            if self.desk_on {
                out.push(Span::styled("Ultradesk bật   ", fg(theme::ACCENT)));
            }
            let trouble = |s: &&ot_core::mcp::Status| {
                matches!(
                    s.state,
                    ServerState::Failed | ServerState::Untrusted | ServerState::NeedsAuth
                )
            };
            let count = self.mcp.iter().filter(trouble).count();
            if count > 0 {
                out.push(Span::styled(
                    format!("{count} nguồn dữ liệu lỗi · /mcp   "),
                    fg(theme::THAM),
                ));
            }
            if self.is_connecting() {
                out.push(quiet("Đang nối nguồn dữ liệu   "));
            }
            if self.chat.is_empty() {
                out.extend(self.market());
                out.extend([quiet(" · "), quiet("? phím tắt")]);
            }
        }
        out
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

    pub fn prompt_rows(&self, cells: usize) -> usize {
        self.prompt
            .editor
            .draw(cells.saturating_sub(3), 8, Style::new(), &[])
            .lines
            .len()
            .max(1)
            + 2
    }

    /// The input box: a frame, which is what shows where to type.
    pub fn draw_prompt(&mut self, area: Rect, buffer: &mut Buffer) -> Option<(u16, u16)> {
        if area.height < 3 {
            return None;
        }
        dialogs::frame(
            area,
            theme::mix(theme::BG, theme::ACCENT, 0.62),
            theme::BG2,
            buffer,
        );
        let field = Rect {
            x: area.x + 2,
            y: area.y + 1,
            width: area.width - 4,
            height: area.height - 2,
        };
        if self.amended.is_some() {
            let hint = "enter lưu · esc giữ như cũ";
            let wide = width(hint) as u16;
            if self.prompt_rows(usize::from(area.width) - 4) == 3 && field.width > wide + 40 {
                buffer.set_string(field.right() - wide, field.y, hint, fg(theme::TX3).bg(theme::BG2));
            }
        }
        self.draw_field(field, theme::BG2, buffer)
    }

    /// What is typed, after its sign.
    fn draw_field(&mut self, area: Rect, ground: Color, buffer: &mut Buffer) -> Option<(u16, u16)> {
        let field = Rect {
            x: area.x + 2,
            width: area.width.saturating_sub(3),
            ..area
        };
        self.areas.prompt = field;
        let sign = if self.prompt.search.is_some() {
            "⌕"
        } else {
            "›"
        };
        buffer.set_string(area.x, field.y, sign, bold(theme::ACCENT).bg(ground));
        let marks: Vec<_> = self
            .keyword()
            .map(|range| (range, bold(theme::ACCENT)))
            .into_iter()
            .collect();
        let drawn = self.prompt.editor.draw(
            usize::from(field.width),
            usize::from(field.height),
            fg(theme::TX),
            &marks,
        );
        if self.prompt.is_empty() {
            let text = if self.is_busy() {
                "Gõ tiếp, mình đọc ngay khi xong câu này"
            } else if self.runs.values().any(|r| r.status.is_live()) {
                "Hỏi tiếp trong lúc chờ"
            } else if self.chat.is_empty() {
                "Hỏi bất cứ điều gì, hoặc gõ / để xem lệnh"
            } else {
                "Hỏi tiếp, hoặc gõ / để xem lệnh"
            };
            buffer.set_string(
                field.x,
                field.y,
                truncate(text, usize::from(field.width)),
                fg(theme::TX3).bg(ground),
            );
        }
        put(buffer, field, &drawn.lines);
        if drawn.total > usize::from(field.height) {
            let text = format!(" {} dòng ", drawn.total);
            buffer.set_string(
                area.right().saturating_sub(width(&text) as u16 + 1),
                area.y.saturating_sub(1),
                text,
                fg(theme::TX3).bg(theme::BG),
            );
        }
        Some((field.x + drawn.cursor.0, field.y + drawn.cursor.1))
    }

    /// The commands or files that fit what is typed.
    fn menu(&mut self) -> Option<Menu> {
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
            let names = self.all_commands().iter().map(|c| width(&label(c))).max();
            let about = |c: &crate::commands::Command| {
                let via = crate::commands::alias_matched(c, &query)
                    .map(|a| format!("(/{a}) "))
                    .unwrap_or_default();
                format!("{via}{}", c.about)
            };
            return Some(Menu {
                items: commands.iter().map(|c| (label(c), about(c))).collect(),
                at: self.prompt.picked,
                names: names.unwrap_or(0).min(36),
                noun: "lệnh",
                note: None,
                hint: "↑↓ chọn · enter chạy · tab điền · esc đóng",
            });
        }
        let files = self.matching_files();
        if files.is_empty() {
            return None;
        }
        let what = |rel: &str| {
            if rel.ends_with('/') {
                "thư mục".into()
            } else {
                String::new()
            }
        };
        let items: Vec<(String, String)> = files
            .iter()
            .map(|f| (format!("@{}", f.rel), what(&f.rel)))
            .collect();
        let workspace = &self.rt.workspace;
        Some(Menu {
            names: items.iter().map(|i| width(&i.0)).max().unwrap_or(0).min(70),
            items,
            at: self.prompt.picked,
            noun: "mục",
            note: workspace
                .fallback
                .map(|why| format!("tìm trong {} (mở OpenTrading ở {why})", workspace.primary)),
            hint: "↑↓ chọn · enter gắn file · tab điền (mở thư mục) · esc đóng",
        })
    }

    /// Rows right above the prompt, the nearest first.
    pub fn helpers(&self, cells: usize) -> Vec<Vec<Line<'static>>> {
        let mut out = Vec::new();
        if let Some(search) = &self.prompt.search {
            let found = self.prompt.found();
            let head = if found > 0 {
                "tìm trong lịch sử"
            } else {
                "không thấy prompt nào khớp"
            };
            let line = Line::from(vec![
                Span::styled(format!("{head}: "), fg(theme::TX2)),
                Span::styled(search.query.clone(), bold(theme::ACCENT)),
                Span::styled(
                    "   ctrl+r cũ hơn · enter gửi · tab/esc sửa · ctrl+c huỷ",
                    fg(theme::TX3),
                ),
            ]);
            out.push(vec![line]);
        }
        if let Some(command) = self.argument_hint() {
            let about = truncate(&command.about, cells.saturating_sub(width(&command.args) + 24));
            out.push(vec![Line::from(vec![
                Span::styled(format!("/{} ", command.name), fg(theme::ACCENT)),
                Span::styled(command.args.clone(), fg(theme::THAM)),
                Span::styled(format!("  {about}"), fg(theme::TX3)),
            ])]);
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

/// A list that opens while something is typed.
struct Menu {
    items: Vec<(String, String)>,
    at: usize,
    names: usize,
    noun: &'static str,
    note: Option<String>,
    hint: &'static str,
}

impl Menu {
    fn choices(&self) -> Choices<'_> {
        Choices {
            items: &self.items,
            at: self.at.min(self.items.len().saturating_sub(1)),
            names: self.names,
            noun: self.noun,
            note: self.note.clone(),
            hint: self.hint,
            rows: usize::MAX,
        }
    }
}
