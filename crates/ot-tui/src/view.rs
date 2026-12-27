//! One frame: the conversation, and under it whatever the user can do now.

use crate::app::{App, DOUBLE};
use crate::cache;
use crate::dialogs::{self, Air, Ask, Panel};
use crate::home;
use crate::panel::{self, Choices};
use crate::rail;
use crate::ui::clock::vietnam;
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

/// Wider than this the text is centred: nobody reads a line of 200 letters.
const WIDEST: u16 = 120;
/// The status bar warns when this much is left before a compaction.
const CONTEXT_WARN: f64 = 0.15;

pub fn mode_color(mode: Mode) -> Color {
    if mode == Mode::Bypass {
        theme::GIAM
    } else {
        theme::XANH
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
            .map_or(WIDEST, |n| n.clamp(60.0, 400.0) as u16);
        // A wide window has a column of its own beside the conversation.
        let beside = if area.width >= rail::FROM {
            rail::GAP + rail::WIDE
        } else {
            0
        };
        let chat = (area.width - beside).min(widest);
        let wide = chat + beside;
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
        let agents = if self.panel.is_some() {
            self.panel_rows()
        } else {
            Vec::new()
        };
        let room = if free {
            (usize::from(area.height) / 4).clamp(2, panel::AGENT_ROWS + 1)
        } else {
            0
        };
        let lines = panel::agents(self, &agents, room, cells);
        if !lines.is_empty() {
            self.areas.agents = inner(take(lines.len()));
            put(buffer, self.areas.agents, &lines);
        }
        for (left, right) in self.status(cells).into_iter().rev() {
            let place = take(1);
            if place.height > 0 {
                ends(buffer, inner(place), left, right);
            }
        }
        let cursor;
        if free {
            let place = take(self.prompt_rows(cells));
            cursor = self.draw_prompt(place, buffer).filter(|_| self.panel.is_none());
            for (lines, color) in self.helpers(cells) {
                let place = take(lines.len());
                fill(buffer, place, color);
                put(buffer, inner(place), &lines);
            }
        } else {
            let air = Air::of(area.height);
            // The header, a blank row and one of the conversation stay.
            let most = usize::from(area.height).saturating_sub(4).max(4);
            let panel = self.card((cells, most.saturating_sub(air.rows()).max(1)));
            let place = take(dialogs::height(&panel, air).min(most));
            self.areas.pane = place;
            cursor = dialogs::draw(panel, place, air, buffer);
        }
        if let Some(work) = self.work.as_ref().filter(|w| w.compacting && free) {
            let place = take(2);
            let head = work.live(Vec::new(), false, self.now()).head(cells);
            put(buffer, inner(Rect { height: 1, ..place }), &[head.line]);
        }
        let rest = Rect {
            height: bottom - area.y,
            ..column
        };
        if self.chat.is_empty() {
            if rest.height >= 6 {
                home::draw(self, rest, buffer);
            }
        } else if rest.height > 2 {
            self.header(inner(Rect { height: 1, ..rest }), buffer);
            let place = Rect {
                y: rest.y + 2,
                height: rest.height - 3,
                ..rest
            };
            self.draw_chat(inner(Rect { width: chat, ..place }), buffer);
            if beside > 0 {
                let place = Rect {
                    x: place.x + chat + rail::GAP,
                    width: rail::WIDE,
                    ..place
                };
                self.draw_rail(place, buffer);
            }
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
                    // On the empty row under the conversation: over it, it would hide words.
                    y: area.bottom(),
                    width: wide,
                    height: 1,
                };
                let style = if news {
                    bold(theme::BG).bg(theme::XANH)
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

    /// The brand, once; the session's name, and what the exchange is doing.
    fn header(&self, area: Rect, buffer: &mut Buffer) {
        let right = self.market();
        let used: usize = right.iter().map(Span::width).sum();
        let title = truncate(
            &self.session.title(),
            usize::from(area.width).saturating_sub(used + 16),
        );
        let left = vec![
            Span::styled("OpenTrading", bold(theme::TX)),
            Span::styled(format!("  {title}"), fg(theme::TX2)),
        ];
        ends(buffer, area, left, right);
    }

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
        let text = format!("bộ nhớ {}%", share.round());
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
        let mut left = vec![Span::styled(mode_name(shown), fg(mode_color(shown)))];
        let quiet = |text: String| Span::styled(text, fg(theme::TX3));
        let paused = self.rt.permissions.auto.as_ref().filter(|_| mode == Mode::Auto);
        if waits.is_some() {
            left.push(quiet(" chờ xác nhận".into()));
        } else if let Some(until) = paused.and_then(|a| a.status().paused) {
            let until = vietnam(until.as_millisecond()).strftime("%H:%M");
            left.push(quiet(format!(" hỏi tay tới {until}")));
        } else if cells >= 90 {
            left.push(quiet(" shift+tab".into()));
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
        if let Some((text, color)) = self.memory() {
            left.push(Span::styled(format!("   {text}"), fg(color)));
        }
        if !self.sticky.is_empty() {
            left.push(quiet(format!("   {}", truncate(&self.sticky.join(", "), 30))));
        }
        let used: usize = left.iter().map(Span::width).sum();
        match self.news() {
            Some((text, color)) if used + width(&text) + 3 <= cells && !text.contains('\n') => {
                vec![(left, vec![Span::styled(text, fg(color))])]
            }
            Some((text, color)) => {
                let rows = paragraph(&text, cells, fg(color))
                    .into_iter()
                    .map(|l| (l.spans, Vec::new()));
                rows.chain([(left, Vec::new())]).collect()
            }
            None => vec![(left, self.beside())],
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
            return vec![quiet("↑↓ chọn · enter xem · x ×2 dừng · esc về ô nhập")];
        }
        if self.keyword().is_some() {
            return vec![Span::styled("Được chạy ultradesk", fg(theme::XANH))];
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
            out.push(Span::styled(text, fg(theme::XANH)));
            out.push(quiet(" · ↓ mở"));
        } else if self.is_busy() {
            // Scrolled away from the steps, their time is still in view.
            if let Some(work) = self.work.as_ref().filter(|_| self.chat.away().is_some()) {
                let took = crate::ui::clock::spoken(work.worked(self.now()));
                out.push(Span::styled(format!("Đang làm {took} · "), fg(theme::XANH)));
            }
            if self.is_connecting() {
                out.push(quiet("Đang nối nguồn dữ liệu · "));
            }
            out.push(quiet("esc dừng"));
        } else {
            if self.desk_on {
                out.push(Span::styled("Ultradesk bật · ", fg(theme::XANH)));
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
                    format!("{count} nguồn dữ liệu lỗi · /mcp · "),
                    fg(theme::THAM),
                ));
            }
            if self.is_connecting() {
                out.push(quiet("Đang nối nguồn dữ liệu · "));
            }
            out.push(quiet("? phím tắt"));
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

    fn prompt_rows(&self, cells: usize) -> usize {
        self.prompt
            .editor
            .draw(cells.saturating_sub(3), 8, Style::new(), &[])
            .lines
            .len()
            .max(1)
            + 2
    }

    fn draw_prompt(&mut self, area: Rect, buffer: &mut Buffer) -> Option<(u16, u16)> {
        if area.height < 3 {
            return None;
        }
        fill(buffer, area, theme::PANEL);
        let field = Rect {
            x: area.x + 4,
            y: area.y + 1,
            width: area.width - 7,
            height: area.height - 2,
        };
        self.areas.prompt = field;
        let sign = if self.prompt.search.is_some() {
            "⌕"
        } else {
            "›"
        };
        buffer.set_string(area.x + 2, field.y, sign, bold(theme::XANH).bg(theme::PANEL));
        let marks: Vec<_> = self
            .keyword()
            .map(|range| (range, bold(theme::XANH)))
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
                "Gõ câu tiếp theo để xếp hàng"
            } else if self.runs.values().any(|r| r.status.is_live()) {
                "Hỏi tiếp trong lúc chờ"
            } else if self.chat.is_empty() {
                "Hỏi về một mã, một ngành, hoặc gõ / để xem lệnh"
            } else {
                "Hỏi tiếp, hoặc gõ / để xem lệnh"
            };
            buffer.set_string(
                field.x,
                field.y,
                truncate(text, usize::from(field.width)),
                fg(theme::TX3).bg(theme::PANEL),
            );
        }
        put(buffer, field, &drawn.lines);
        if drawn.total > usize::from(field.height) {
            let text = format!("{} dòng", drawn.total);
            buffer.set_string(
                area.right() - width(&text) as u16 - 2,
                area.y,
                text,
                fg(theme::TX3).bg(theme::PANEL),
            );
        }
        Some((field.x + drawn.cursor.0, field.y + drawn.cursor.1))
    }

    /// Rows right above the prompt, the nearest first.
    fn helpers(&mut self, cells: usize) -> Vec<(Vec<Line<'static>>, Color)> {
        let inner = cells;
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
                    Span::styled(search.query.clone(), bold(theme::XANH)),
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
                    Span::styled(format!("/{} ", command.name), fg(theme::XANH)),
                    Span::styled(command.args.clone(), fg(theme::THAM)),
                    Span::styled(format!("  {}", truncate(&command.about, 60)), fg(theme::TX3)),
                ])],
                theme::BG,
            ));
        }
        if !self.queue.is_empty() {
            let head = crate::chat::steps::ends(
                vec![Span::styled("Câu tiếp theo, tự gửi khi xong", fg(theme::TX3))],
                "↑ sửa".into(),
                inner,
            );
            let mut lines = vec![head.line];
            lines.extend(self.queue.iter().take(4).map(|m| {
                let text = m.display.lines().next().unwrap_or_default();
                Line::styled(truncate(text, inner), fg(theme::TX))
            }));
            if self.queue.len() > 4 {
                lines.push(Line::styled(
                    format!("và {} câu nữa", self.queue.len() - 4),
                    fg(theme::TX3),
                ));
            }
            out.push((vec![Line::default()], theme::BG));
            out.push((lines, theme::PANEL));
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
