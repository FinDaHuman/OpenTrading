//! /memory: suggestions still waiting, the notebook, and its switches.

use super::notebook::{FormPane, FormRequest};
use super::{Flow, Pane, Panel, Scroll};
use crate::app::App;
use crate::notify::Level;
use crate::ui::clock::ENTER_GRACE;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker, picked};
use crate::ui::text::{truncate, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::memory::binding::still_apply_line;
use ot_core::memory::cards::{CardDraft, CardKind, CardState};
use ot_core::memory::notebook::admin::{Entry, FailureKind, Group};
use ot_core::memory::render::{card_kind_label, format_date, state_label};
use ot_core::memory::settings::{cards_auto_save, cards_on};
use ot_memory::types::ThesisState;
use ratatui::text::{Line, Span};

// ---- the switches, here and in /config

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Off,
    Notebook,
    Cards,
    AutoSave,
}

pub fn settings_items(app: &App) -> Vec<Item<Setting>> {
    let on = app.rt.memory().is_some();
    let radio = |yes: bool| if yes { "●" } else { " " };
    let mut items = vec![
        Item::new("Tắt", Setting::Off)
            .hint("không dùng memory")
            .mark(radio(!on)),
        Item::new("Sổ ghi nhớ", Setting::Notebook)
            .hint("ràng buộc, luận điểm, bài học trong memory.db; xem, xoá bằng /memory")
            .mark(radio(on)),
    ];
    if on {
        let cards = cards_on(&app.config);
        let hint = if cards {
            "bật · model đề xuất lưu, bạn xác nhận trong form · enter để tắt"
        } else {
            "tắt · enter để bật"
        };
        items.push(
            Item::new("Cho phép thẻ gợi ý", Setting::Cards)
                .hint(hint)
                .on(cards),
        );
        if cards {
            let auto = cards_auto_save(&app.config);
            let hint = if auto {
                "bật · thẻ có nội dung đúng nguyên văn lời bạn được lưu ngay, thẻ khác chờ xác nhận · enter để tắt"
            } else {
                "tắt · mọi thẻ chờ bạn xác nhận · enter để bật"
            };
            items.push(
                Item::new("Tự lưu thẻ ràng buộc và cách trình bày", Setting::AutoSave)
                    .hint(hint)
                    .on(auto),
            );
        }
    }
    items
}

pub fn change(app: &mut App, setting: Setting) {
    match setting {
        Setting::Off | Setting::Notebook => {
            let on = setting == Setting::Notebook;
            let was = app.rt.memory();
            if !app.save(
                "memory.provider",
                Some(if on { "notebook" } else { "none" }.into()),
            ) {
                return;
            }
            // One that works is kept: another would forget what this session already sent.
            if was.is_some() == on && was.is_none_or(|m| m.problem().is_none()) {
                app.say(
                    Level::Info,
                    format!(
                        "Đang chọn «{}»; không đổi gì.",
                        if on { "Sổ ghi nhớ" } else { "Tắt" }
                    ),
                );
                return;
            }
            app.rt.set_memory(on);
            match app.rt.memory().and_then(|m| m.problem()) {
                Some(problem) => app.say_for(Level::Error, problem, 15_000),
                None if on => app.say_for(Level::Success, "Đã bật sổ ghi nhớ (memory.db trong thư mục dữ liệu). Xem, xoá bằng /memory; model đọc bằng memory_read.", 8000),
                None => app.say_for(Level::Success, "Đã tắt memory. Dữ liệu đã lưu vẫn còn trên đĩa và sẽ dùng lại khi bật.", 8000),
            }
        }
        Setting::Cards => {
            let on = !cards_on(&app.config);
            if app.save("memory.cards", Some(on.into())) {
                let text = if on {
                    "Đã bật thẻ gợi ý: model có thể đề xuất lưu một ràng buộc, cách trình bày hay bài học; chỉ lưu khi bạn xác nhận trong form."
                } else {
                    "Đã tắt thẻ gợi ý. Sổ ghi nhớ vẫn dùng như cũ."
                };
                app.say_for(Level::Success, text, 8000);
            }
        }
        Setting::AutoSave => {
            let on = !cards_auto_save(&app.config);
            if app.save("memory.cardsAutoSave", Some(on.into())) {
                let text = if on {
                    "Đã bật tự lưu thẻ gợi ý: ràng buộc hay cách trình bày có nội dung đúng nguyên văn lời bạn gõ ở tin nhắn đó được lưu ngay; thẻ model diễn đạt lại và bài học vẫn chờ bạn xác nhận. Xoá bằng /memory."
                } else {
                    "Đã tắt tự lưu thẻ gợi ý: mọi thẻ chờ bạn xác nhận trong form."
                };
                app.say_for(Level::Success, text, 8000);
            }
        }
    }
}

pub fn settings_panel(app: &App, picker: &Picker<Setting>, cells: usize, hint: &str) -> Panel {
    let mut panel = Panel::new("Memory", hint);
    panel.text(
        "Có hiệu lực ngay, không cần mở lại OpenTrading. Dữ liệu của lựa chọn khác vẫn giữ nguyên trên đĩa.",
        cells,
        fg(theme::TX3),
    );
    if let Some(problem) = app.rt.memory().and_then(|m| m.problem()) {
        panel.text(&problem, cells, fg(theme::THAM));
    }
    if app.rt.memory().is_none()
        && let Some(count) = app.constraints_off.filter(|n| *n > 0)
    {
        panel.text(&still_apply_line(count), cells, fg(theme::THAM));
    }
    panel.list(picker.draw(cells, 6));
    panel
}

// ---- the panel

const STATES: [ThesisState; 3] = [ThesisState::Watching, ThesisState::Refuted, ThesisState::Closed];

/// What an open entry asks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asking {
    Nothing,
    Remove,
    State,
    Change(ThesisState),
}

pub struct MemoryPane {
    tab: usize,
    card: usize,
    entries: Vec<Entry>,
    problem: Option<String>,
    list: Picker<(Group, i64)>,
    open: Option<(Group, i64)>,
    asking: Asking,
    settings: Picker<Setting>,
    scroll: Scroll,
    shown: i64,
}

fn label(entry: &Entry) -> String {
    if matches!(entry.group, Group::Thesis | Group::Decision) {
        entry.title.clone()
    } else {
        format!("#{} {}", entry.id, entry.title)
    }
}

pub fn card_text(card: &CardDraft) -> String {
    let text = |t: &Option<String>| t.clone().unwrap_or_default();
    if card.kind == CardKind::Lesson {
        format!("{}: {}", text(&card.title), text(&card.summary))
    } else {
        text(&card.text)
    }
}

impl MemoryPane {
    /// `tab`: None opens where something waits.
    pub fn open(app: &mut App, tab: Option<usize>) {
        let tab = tab.unwrap_or(usize::from(app.pending_cards().is_empty()));
        let mut pane = Self {
            tab,
            card: 0,
            entries: Vec::new(),
            problem: None,
            list: Picker::new(Vec::new()),
            open: None,
            asking: Asking::Nothing,
            settings: Picker::new(settings_items(app)),
            scroll: Scroll::default(),
            shown: app.now(),
        };
        pane.read(app);
        app.open(pane);
        app.count_constraints();
    }

    fn read(&mut self, app: &App) {
        // A store that cannot be read must say so, never look like an empty notebook.
        (self.entries, self.problem) = match app.rt.memory().map(|m| m.entries()) {
            Some(Ok(entries)) => (entries, None),
            Some(Err(problem)) => (Vec::new(), Some(problem)),
            None => Default::default(),
        };
        let mut items = Vec::new();
        for group in Group::ALL {
            let own: Vec<&Entry> = self.entries.iter().filter(|e| e.group == group).collect();
            items.extend(own.iter().map(|e| {
                let hint = if group == Group::Decision {
                    format_date(&e.created_at)
                } else {
                    let version = e.version.map(|v| format!("bản {v}"));
                    [version, e.state.clone()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · ")
                };
                Item::new(label(e), (e.group, e.id))
                    .hint(hint)
                    .mark("●")
                    .group(format!("{} ({})", group.name(), own.len()))
            }));
        }
        self.list.set(items);
    }

    fn entry(&self) -> Option<&Entry> {
        let open = self.open?;
        self.entries.iter().find(|e| (e.group, e.id) == open)
    }

    fn entry_key(&mut self, app: &mut App, entry: &Entry, key: &Key) -> Flow {
        let Some(memory) = app.rt.memory() else {
            return Flow::Close;
        };
        match self.asking {
            Asking::Remove if key.is("enter") => {
                match memory.remove(entry) {
                    Ok(text) => {
                        app.say_for(Level::Success, text, 12_000);
                        // The open conversation is masked now, not at the next turn.
                        if matches!(entry.group, Group::Lesson | Group::Thesis) {
                            app.redact_open();
                        }
                        self.open = None;
                    }
                    Err(failure) => {
                        if failure.kind == FailureKind::Deleted {
                            self.open = None;
                        }
                        app.fail(failure.message);
                    }
                }
                self.asking = Asking::Nothing;
                self.read(app);
            }
            Asking::Change(state) if key.is("enter") => {
                match memory.set_thesis_state(entry.id, entry.version.unwrap_or(0), state) {
                    Ok(done) => {
                        app.done(done.message);
                        self.open = None;
                    }
                    Err(failure) => app.fail(failure.message),
                }
                self.asking = Asking::Nothing;
                self.read(app);
            }
            Asking::State if key.digit().is_some() => {
                if let Some(state) = key.digit().and_then(|d| STATES.get(d - 1)) {
                    self.asking = Asking::Change(*state);
                }
            }
            Asking::Nothing if self.scroll.key(key) => {}
            _ if key.is("esc") => {
                if self.asking == Asking::Nothing {
                    self.open = None;
                }
                self.asking = Asking::Nothing;
            }
            Asking::Nothing => match key.name.as_str() {
                "d" => self.asking = Asking::Remove,
                "t" if entry.group == Group::Thesis => self.asking = Asking::State,
                "s" => {
                    let request = match entry.group {
                        Group::Constraint | Group::Style => FormRequest::EditConstraint(entry.id),
                        Group::Thesis => FormRequest::Thesis(entry.title.clone()),
                        Group::Lesson => FormRequest::EditLesson(entry.id),
                        // Decisions are only ever added.
                        Group::Decision => return Flow::Stay,
                    };
                    FormPane::open(app, request, true);
                    return Flow::Close;
                }
                _ => {}
            },
            _ => {}
        }
        Flow::Stay
    }

    fn cards(&mut self, app: &mut App, key: &Key) -> Flow {
        let cards = app.pending_cards();
        self.card = self.card.min(cards.len().saturating_sub(1));
        let Some((id, card)) = cards.get(self.card) else {
            return Flow::Stay;
        };
        match key.name.as_str() {
            "up" => self.card = (self.card + cards.len() - 1) % cards.len(),
            "down" => self.card = (self.card + 1) % cards.len(),
            // Right after /memory was typed it belongs to the prompt.
            "enter" if app.now() - self.shown >= ENTER_GRACE => {
                FormPane::open(app, FormRequest::Card(id.clone(), card.clone()), true);
                return Flow::Close;
            }
            "x" => app.set_card(id, CardState::Dismissed, None),
            _ => {}
        }
        Flow::Stay
    }

    fn draw_entry(&self, entry: &Entry, (cells, rows): (usize, usize)) -> Panel {
        let hint = match (self.asking, entry.group) {
            (Asking::Remove | Asking::Change(_), _) => "enter xác nhận · esc huỷ",
            (Asking::State, _) => "số để chọn · esc huỷ",
            (_, Group::Decision) => "↑↓ cuộn · d xoá · esc quay lại",
            (_, Group::Thesis) => "↑↓ cuộn · s sửa · t đổi trạng thái · d xoá · esc quay lại",
            _ => "↑↓ cuộn · s sửa · d xoá · esc quay lại",
        };
        let mut panel = Panel::new(
            format!(
                "Sổ ghi nhớ · {} · {}",
                entry.group.name().to_lowercase(),
                truncate(&label(entry), cells.saturating_sub(40).max(20))
            ),
            hint,
        );
        panel.text(&entry.detail, cells, fg(theme::TX));
        let version = entry.version.unwrap_or(0);
        let ask = match self.asking {
            Asking::Nothing => None,
            Asking::Remove if entry.version.is_none() => Some(format!(
                "Xoá {} này khỏi ứng dụng?",
                entry.group.name().to_lowercase()
            )),
            Asking::Remove => Some(format!(
                "Xoá {} này (đang xem bản {version})? Nếu nơi khác vừa lưu bản mới hơn thì không xoá.",
                entry.group.name().to_lowercase()
            )),
            Asking::State => {
                let options: Vec<String> = STATES
                    .iter()
                    .enumerate()
                    .map(|(i, s)| format!("[{}] {}", i + 1, state_label(s.as_str())))
                    .collect();
                Some(format!(
                    "Đổi trạng thái luận điểm {} (đang xem bản {version}): {}",
                    entry.title,
                    options.join("   ")
                ))
            }
            Asking::Change(to) => Some(format!(
                "Đổi trạng thái sang «{}»? Không tạo bản mới. Nếu nơi khác vừa lưu bản mới hơn thì không đổi.",
                state_label(to.as_str())
            )),
        };
        if let Some(ask) = ask {
            panel.foot = crate::ui::text::paragraph(&ask, cells, fg(theme::THAM));
        }
        self.scroll.apply(&mut panel, rows);
        panel
    }
}

impl Pane for MemoryPane {
    fn refresh(&mut self, app: &App) {
        self.settings.set(settings_items(app));
    }

    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if let Some(entry) = self.entry().cloned() {
            return self.entry_key(app, &entry, key);
        }
        match key.name.as_str() {
            "esc" => return Flow::Close,
            "right" | "tab" => {
                self.tab = (self.tab + 1) % 3;
                return Flow::Stay;
            }
            "left" | "shift+tab" => {
                self.tab = (self.tab + 2) % 3;
                return Flow::Stay;
            }
            _ => {}
        }
        match self.tab {
            0 => return self.cards(app, key),
            1 if app.rt.memory().is_some() => {
                if key.is("ctrl+x") {
                    FormPane::open(app, FormRequest::Export, true);
                    return Flow::Close;
                }
                if let Picked::Chosen(entry) = self.list.key(key) {
                    (self.open, self.asking, self.scroll) = (Some(entry), Asking::Nothing, Scroll::default());
                }
            }
            1 => {}
            _ => {
                if let Picked::Chosen(setting) = self.settings.key(key) {
                    change(app, setting);
                    self.read(app);
                    app.count_constraints();
                }
            }
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        if self.tab == 1 && self.open.is_none() {
            self.list.paste(text);
        }
    }

    fn draw(&self, app: &App, size: (usize, usize)) -> Panel {
        if let Some(entry) = self.entry() {
            return self.draw_entry(entry, size);
        }
        let (cells, rows) = size;
        let cards = app.pending_cards();
        let tabs = vec![
            if cards.is_empty() {
                "Gợi ý".into()
            } else {
                format!("Gợi ý ({})", cards.len())
            },
            "Sổ ghi nhớ".into(),
            "Cài đặt".into(),
        ];
        let tail = "←/→ đổi tab · esc đóng";
        let mut panel = match self.tab {
            0 if cards.is_empty() => {
                let mut panel = Panel::new("Memory", tail);
                panel.text("Không có thẻ gợi ý nào đang chờ. Khi bạn nói một điều nên nhớ, model có thể đề xuất lưu; thẻ hiện dưới câu trả lời và ở đây.", cells, fg(theme::TX2));
                panel
            }
            0 => {
                let mut panel = Panel::new(
                    "Memory",
                    format!("↑↓ chọn · enter mở form để lưu · x bỏ qua · {tail}"),
                );
                for (i, (_, card)) in cards.iter().enumerate() {
                    let on = i == self.card.min(cards.len() - 1);
                    let by = if card.kind == CardKind::Lesson {
                        " (model đề xuất)"
                    } else {
                        ""
                    };
                    let kind = format!("{}{by} · ", crate::app::capitalized(card_kind_label(card.kind)));
                    let line = Line::from(vec![
                        Span::styled(if on { "› " } else { "  " }, bold(theme::ACCENT)),
                        Span::styled(kind.clone(), fg(theme::TX3)),
                        Span::styled(
                            truncate(&card_text(card), cells.saturating_sub(width(&kind) + 3)),
                            if on { bold(theme::TX) } else { fg(theme::TX2) },
                        ),
                    ]);
                    if on {
                        panel.focus = Some(panel.body.len());
                    }
                    panel.line(if on { picked(line, cells) } else { line });
                    if let Some(quote) = card.quote.as_ref().filter(|_| on) {
                        panel.text(&format!("    Bạn đã nói: \"{quote}\""), cells, fg(theme::TX3));
                    }
                }
                panel
            }
            1 if app.rt.memory().is_none() => {
                let mut panel = Panel::new("Memory", tail);
                panel.line(Line::styled("Memory đang tắt.", fg(theme::TX2)));
                panel.text(
                    "Bật Sổ ghi nhớ ở tab Cài đặt (→), có hiệu lực ngay, không cần mở lại OpenTrading.",
                    cells,
                    fg(theme::TX3),
                );
                panel
            }
            1 => {
                let mut panel = Panel::new("Memory", format!("enter xem · ctrl+x xuất Markdown · {tail}"));
                let cards = if cards_on(&app.config) { "bật" } else { "tắt" };
                panel.line(Line::styled(
                    format!(
                        "{} mục · thẻ gợi ý: {cards} · đổi ở tab Cài đặt",
                        self.entries.len()
                    ),
                    fg(theme::TX3),
                ));
                if let Some(problem) = &self.problem {
                    panel.text(&format!("△ {problem}"), cells, fg(theme::THAM));
                } else if self.entries.is_empty() {
                    panel.text("Sổ ghi nhớ còn trống. Ghi bằng /nho (ràng buộc, cách trình bày), /luandiem <mã>, /baihoc, /quyetdinh <mã>.", cells, fg(theme::TX2));
                } else {
                    panel.list(self.list.draw(cells, rows.saturating_sub(4).min(16)));
                }
                panel
            }
            _ => settings_panel(app, &self.settings, cells, &format!("enter chọn · {tail}")),
        };
        panel.tabs = Some((tabs, self.tab));
        panel
    }
}
