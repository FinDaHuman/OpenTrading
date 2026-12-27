//! Keys, pastes and the mouse: who gets them, and what they do.

use crate::app::{App, DOUBLE};
use crate::commands::{self, Command};
use crate::dialogs::agents::TasksPane;
use crate::dialogs::desk::DeskPane;
use crate::dialogs::{Ask, Flow, choice, help};
use crate::notify::Level;
use crate::panel::is_run;
use crate::prompt::{self, Part};
use crate::ui::clock::TYPING;
use crate::ui::key::Key;
use crate::ui::text::truncate;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ot_core::permission::mode::Mode;
use ot_core::tools::def::Image;
use ratatui::layout::{Position, Rect};

/// Where a drag began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Chat,
    Prompt,
}

/// The wheel's last notch, and how much faster it scrolls now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Wheel {
    at: i64,
    speed: f64,
}

/// How long "đang đọc ảnh" may stay.
const READING: i64 = 15_000;

/// Something typed, a digit among it.
fn is_letter(key: &Key) -> bool {
    key.name.chars().count() == 1 || key.is("space") || key.is("backspace")
}

impl App {
    /// Keys that arrived together: a paste, when nobody types that fast.
    pub fn keys(&mut self, keys: &[Key]) {
        if let Some(text) = prompt::burst::pasted(keys) {
            self.paste(&text);
            return;
        }
        for key in keys {
            self.key(key);
        }
    }

    pub fn key(&mut self, key: &Key) {
        // Typing is not being away.
        self.idle_since = self.now();
        if is_letter(key) {
            // While something typed or pasted is not sent, a letter is part of it, however long the rest before it.
            let part = self.typing && self.asks.values().next().is_some_and(|c| c.strict());
            let last = if part { self.now() } else { self.typed.1 };
            self.typed = (last, self.now());
            (self.typing, self.alone) = (true, false);
        }
        if key.is("ctrl+c") || key.is("ctrl+d") {
            self.quit_key(key);
        } else if key.is("ctrl+o") {
            self.chat.keep_place();
            self.expand = !self.expand;
        } else if self.is_asked() {
            self.ask_key(key);
        } else if self.pane.is_some() {
            self.pane_key(key);
        } else if self.prompt.search.is_some() {
            self.search_key(key);
        } else if self.panel.is_some() {
            self.panel_key(key);
        } else {
            self.prompt_key(key);
        }
    }

    fn ask_key(&mut self, key: &Key) {
        let Some((ask, mut card)) = self.asks.pop_first() else {
            return;
        };
        card.refresh(self);
        // Typing the next question must never answer what comes up over it: the first enter after it only says so,
        // however long the hands have rested. A digit counts when no letter came just before it.
        let now = self.now();
        let close = |at: i64| now - at < TYPING;
        let mut held = false;
        if !card.writes() {
            if key.is("enter") && !self.alone && (self.typing || close(self.typed.1)) {
                if std::mem::take(&mut self.typing) {
                    self.typed.1 = now;
                }
                self.warn("Vừa gõ chữ nên enter chưa tính. Bấm lại để xác nhận.");
                held = true;
            } else if is_letter(key) && close(self.typed.0) {
                card.typed_over();
                card.refuse(key);
                held = true;
            } else if !self.typing && ["up", "down", "left", "right", "tab"].iter().any(|k| key.is(k)) {
                // Not when they may be moving through text that is not sent.
                self.alone = true;
            }
        }
        if key.is("enter") && !held {
            self.typing = false;
        }
        if held {
            self.asks.entry(ask).or_insert(card);
            return;
        }
        if card.key(self, key) == Flow::Stay {
            self.asks.entry(ask).or_insert(card);
        } else {
            card.closing();
            // Meant for this card, not for the next.
            self.alone = false;
            if !self.is_asked() {
                self.deliver_results();
            }
        }
    }

    fn pane_key(&mut self, key: &Key) {
        let Some(mut pane) = self.pane.take() else {
            return;
        };
        // Keys can come faster than frames.
        pane.refresh(self);
        let flow = pane.key(self, key);
        // A panel it opened itself takes its place.
        if flow == Flow::Stay && self.pane.is_none() {
            self.pane = Some(pane);
        } else {
            pane.closing();
        }
    }

    /// Ctrl+C and Ctrl+D: the nearest useful thing first; a second press leaves.
    fn quit_key(&mut self, key: &Key) {
        let copy = key.is("ctrl+c");
        if copy && self.copy_marked() {
            return;
        }
        if !copy && (!self.prompt.is_empty() || self.is_asked() || self.pane.is_some()) {
            return;
        }
        let name = if copy { "Ctrl+C" } else { "Ctrl+D" };
        let now = self.now();
        if self
            .exit_armed
            .is_some_and(|(armed, at)| armed == name && now - at <= DOUBLE)
        {
            self.quit();
            return;
        }
        if copy {
            if self.is_asked() {
                self.ask_key(key);
            } else if let Some(mut pane) = self.pane.take() {
                if pane.keeps() {
                    self.pane = Some(pane);
                } else {
                    pane.closing();
                }
            } else if self.prompt.search.is_some() {
                self.prompt.end_search(false);
            } else if !self.prompt.is_empty() {
                self.clear_prompt();
            } else if self.is_busy() {
                self.stop();
            }
        }
        self.exit_armed = Some((name, now));
    }

    /// Cleared, not lost: ↑ brings it back.
    fn clear_prompt(&mut self) {
        self.remember();
        self.prompt.history.reset();
        self.prompt.clear();
        self.amend_off();
    }

    /// The arguments of a notebook command (a private thesis, a pasted key) never reach the history's file.
    pub fn remember(&mut self) {
        let text = self.prompt.draft().sent();
        let name = commands::parse(&commands::canonical(text.trim(), &self.commands)).map(|c| c.0);
        let private = name.filter(|n| crate::run::is_notebook(n));
        let now = self.now();
        self.prompt.remember(private.as_deref(), now);
    }

    fn search_key(&mut self, key: &Key) {
        match key.name.as_str() {
            "ctrl+r" => self.prompt.search_older(),
            "enter" => {
                self.prompt.end_search(true);
                self.submit();
            }
            "backspace" => self.prompt.search_back(),
            _ => match key.types {
                Some(c) => self.prompt.search_type(c),
                // Anything else keeps what was found, to be edited.
                None => self.prompt.end_search(true),
            },
        }
    }

    /// Keys on the agents under the prompt. Stopping one asks twice: a stray ↓ and a word that starts with x
    /// must not throw an agent's work away.
    fn panel_key(&mut self, key: &Key) {
        let rows = self.panel_rows();
        let at = self.panel.unwrap_or(0).min(rows.len().saturating_sub(1));
        let Some(row) = rows.get(at) else {
            self.panel = None;
            return;
        };
        let armed = self.stop_armed.take();
        match key.name.as_str() {
            "up" => self.panel = at.checked_sub(1),
            "down" => self.panel = Some((at + 1).min(rows.len() - 1)),
            "esc" => self.panel = None,
            "enter" => self.open_row(&row.id.clone()),
            "x" | "ctrl+x" => {
                if !row.status.is_active() {
                    return;
                }
                let name = format!("{} ({})", row.kind, truncate(&row.description, 40));
                let now = self.now();
                let sure =
                    key.is("ctrl+x") || armed.is_some_and(|(id, at)| id == row.id && now - at <= 2 * DOUBLE);
                if !sure {
                    self.stop_armed = Some((row.id.clone(), now));
                    self.say_for(
                        Level::Warning,
                        format!("Nhấn x lần nữa để dừng {name}"),
                        2 * DOUBLE,
                    );
                } else if is_run(&row.id) {
                    if self.rt.desk.stop(&row.id) {
                        self.done(format!("Đã dừng run ultradesk {}", row.id));
                    }
                } else if self.rt.subagents.stop(&row.id) {
                    self.done(format!("Đã dừng subagent {name}"));
                }
            }
            _ => {
                self.panel = None;
                self.prompt_key(key);
            }
        }
    }

    fn open_row(&mut self, id: &str) {
        self.panel = None;
        if is_run(id) {
            DeskPane::open(self, Some(id.to_owned()));
        } else {
            TasksPane::open(self, Some(id.to_owned()));
        }
    }

    // ---- the prompt

    /// The commands of the open "/" list.
    pub fn command_list(&self) -> Vec<Command> {
        let Some(query) = self.prompt.command() else {
            return Vec::new();
        };
        let all = self.all_commands();
        commands::matching(&all, query)
            .into_iter()
            .map(|i| all[i].clone())
            .collect()
    }

    /// After "/name ": what the command takes.
    pub fn argument_hint(&self) -> Option<Command> {
        let name = self.prompt.editor.text().strip_prefix('/')?.strip_suffix(' ')?;
        if name.is_empty() || name.contains(char::is_whitespace) {
            return None;
        }
        commands::find(name, &self.all_commands())
            .filter(|c| !c.args.is_empty())
            .cloned()
    }

    fn prompt_key(&mut self, key: &Key) {
        // What was typed is on its way.
        self.typing &= !key.is("enter");
        if self.home_key(key) {
            return;
        }
        let commands = self.command_list();
        let files = if commands.is_empty() {
            self.matching_files()
        } else {
            Vec::new()
        };
        let rows = commands.len().max(files.len());
        let step = |at: usize, down: bool| {
            if down {
                (at + 1) % rows
            } else {
                (at.min(rows - 1) + rows - 1) % rows
            }
        };
        match key.name.as_str() {
            "esc" => self.escape(rows > 0),
            "up" | "ctrl+p" if rows > 0 => self.prompt.picked = step(self.prompt.picked, false),
            "down" | "ctrl+n" if rows > 0 => self.prompt.picked = step(self.prompt.picked, true),
            "tab" if !files.is_empty() => self.pick_file(true),
            "tab" => {
                if let Some(command) = commands.get(self.prompt.picked) {
                    self.fill(&command.name);
                }
            }
            "enter" => {
                let before = self.prompt.editor.cursor();
                // "\" then Enter breaks the line, for terminals that send Shift+Enter as Enter.
                if rows == 0 && self.prompt.editor.text()[..before].ends_with('\\') {
                    self.prompt.editor.delete(before - 1..before);
                    self.prompt.editor.insert("\n");
                    self.prompt.changed();
                } else {
                    self.submit();
                }
            }
            "?" if self.prompt.is_empty() => self.open(help::Shortcuts),
            "shift+tab" | "alt+m" => self.next_mode(),
            "alt+v" | "ctrl+v" => self.paste_picture(),
            "ctrl+t" => self.next_effort(),
            // Another text in the box would take the place of the message that is being changed.
            "ctrl+r" | "ctrl+s" if self.amended.is_some() => {
                self.warn("Đang sửa tin chờ gửi · enter để lưu, esc để giữ như cũ");
            }
            "ctrl+r" => self.prompt.start_search(),
            "ctrl+s" => {
                if self.prompt.toggle_aside() {
                    self.say_for(Level::Success, "Đã cất bản nháp · ctrl+s để lấy lại", 3000);
                }
            }
            "ctrl+g" => self.editing = true,
            "pageup" => self.chat.page(false),
            "pagedown" => self.chat.page(true),
            "ctrl+up" => self.chat.next_question(false),
            "ctrl+down" => self.chat.next_question(true),
            "ctrl+home" => self.chat.go_to_start(),
            "ctrl+end" => self.chat.go_to_end(),
            "up" | "ctrl+p" => self.past(false),
            "down" | "ctrl+n" => self.past(true),
            _ => {
                let before = self.prompt.editor.text().to_owned();
                self.prompt.editor.key(key);
                if self.prompt.editor.text() != before {
                    self.prompt.changed();
                } else if rows > 0 {
                    self.prompt.picked = 0;
                }
            }
        }
    }

    /// A list first, then a selection, the answer, and last the draft, which takes two.
    fn escape(&mut self, list: bool) {
        let now = self.now();
        if self.chat.unmark() || self.prompt.editor.selection().is_some() {
            self.prompt.editor.unselect();
        } else if list {
            self.prompt.dismiss();
        } else if self.amended.is_some() {
            self.prompt.clear();
            self.prompt.bring_back();
            self.amend_off();
        } else if self.is_busy() {
            self.stop();
        } else if self.prompt.is_empty() {
            self.esc_armed = 0;
        } else if now - self.esc_armed <= DOUBLE {
            self.esc_armed = 0;
            self.clear_prompt();
        } else {
            self.esc_armed = now;
            self.say_for(Level::Info, "Esc lần nữa để xoá ô nhập", DOUBLE);
        }
    }

    /// ↑ goes up a row first, then to earlier prompts; ↓ past the newest goes on to the agents.
    fn past(&mut self, down: bool) {
        if !down && self.amend() {
            return;
        }
        if self.prompt.editor.vertical(down, false) {
            return;
        }
        if self.amended.is_none() && self.prompt.recall(down) {
            return;
        }
        if down && !self.panel_rows().is_empty() {
            self.panel = Some(0);
        }
    }

    pub fn fill(&mut self, name: &str) {
        self.prompt.set(&prompt::Draft::plain(&format!("/{name} ")));
    }

    /// The chosen path in place of the `@word`; Tab on a folder goes on inside it.
    pub fn pick_file(&mut self, open: bool) {
        let files = self.matching_files();
        if let Some(file) = files.get(self.prompt.picked.min(files.len().saturating_sub(1))) {
            self.prompt
                .mention_with(&file.rel, open && file.rel.ends_with('/'));
        }
    }

    fn next_mode(&mut self) {
        let gate = self.rt.permissions.clone();
        let from = ot_core::tools::run::Gate::mode(gate.as_ref());
        let next = from.next(true, gate.bypass_available());
        if next == Mode::Auto && !self.knows_auto() {
            // The first time waits for a yes; the gate keeps its mode.
            self.asks.insert(Ask::Auto, Box::new(choice::auto(from)));
        } else {
            gate.set_mode(next);
        }
    }

    // ---- pastes

    pub fn paste(&mut self, text: &str) {
        self.idle_since = self.now();
        // The next question can be pasted as well as typed: the enter after it is no answer to a card either.
        self.typed.1 = self.now();
        (self.typing, self.alone) = (true, false);
        if let Some((ask, mut card)) = self.asks.pop_first() {
            if !card.writes() {
                card.typed_over();
            }
            card.paste(self, &prompt::normalize(text));
            self.asks.entry(ask).or_insert(card);
            return;
        }
        if let Some(mut pane) = self.pane.take() {
            pane.paste(self, &prompt::normalize(text));
            self.pane.get_or_insert(pane);
            return;
        }
        self.panel = None;
        if self.prompt.search.is_some() {
            self.prompt.end_search(true);
        }
        if text.trim().is_empty() {
            // What Windows Terminal sends when only a picture is copied.
            self.paste_picture();
            return;
        }
        let Some(path) = prompt::image::path_in(text, cfg!(windows)) else {
            self.prompt.paste(text);
            return;
        };
        let (ui, text) = (self.ui.clone(), text.to_owned());
        tokio::spawn(async move {
            let image = prompt::image::from_file(&path).await;
            ui.tell(move |app| match image {
                Some(image) => app.attach(image),
                None => app.prompt.paste(&text),
            });
        });
    }

    fn paste_picture(&mut self) {
        self.say_for(Level::Info, "Đang đọc ảnh từ clipboard…", READING);
        let ui = self.ui.clone();
        tokio::spawn(async move {
            let image = prompt::image::from_clipboard().await;
            ui.tell(move |app| match image {
                Some(image) => app.attach(image),
                None => {
                    let key = if cfg!(windows) { "alt+v" } else { "ctrl+v" };
                    app.say_for(
                        Level::Warning,
                        format!("Không có ảnh trong clipboard · {key} để dán ảnh"),
                        3000,
                    );
                }
            });
        });
    }

    fn attach(&mut self, image: Image) {
        if image.data.len() > prompt::image::MAX_BASE64 {
            self.say_for(Level::Error, "Ảnh quá lớn để gửi (tối đa 5 MB)", 4000);
            return;
        }
        self.prompt.insert(Part::Picture(image));
        self.say_for(Level::Success, "Đã đính ảnh", 1500);
    }

    // ---- the mouse

    /// Copies what is marked, in the conversation or in the box.
    fn copy_marked(&mut self) -> bool {
        let text = self
            .chat
            .marked()
            .map(|t| crate::clipboard::clean(&t))
            .or_else(|| self.prompt.copied());
        self.chat.unmark();
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            return false;
        };
        self.say_for(
            Level::Success,
            format!("Đã copy {} ký tự", text.chars().count()),
            2000,
        );
        self.copy(text);
        true
    }

    fn wheel(&mut self, down: bool, at: Position) {
        if self.areas.pane.contains(at) {
            let key = Key::named(if down { "down" } else { "up" });
            if self.is_asked() {
                self.ask_key(&key)
            } else {
                self.pane_key(&key)
            }
            return;
        }
        let (rows, faster) = crate::dialogs::config::scroll_of(self);
        let now = self.now();
        // Notches close together scroll further each, up to four times.
        let quick = faster && now - self.wheel.at < 60;
        self.wheel = Wheel {
            at: now,
            speed: if quick {
                (self.wheel.speed * 1.25).min(4.0)
            } else {
                1.0
            },
        };
        let rows = (rows * self.wheel.speed).round().max(1.0) as isize;
        self.chat.scroll(if down { rows } else { -rows });
    }

    pub fn mouse(&mut self, event: MouseEvent) {
        let at = Position::new(event.column, event.row);
        let inside = |area: Rect| area.contains(at);
        match event.kind {
            MouseEventKind::ScrollUp => self.wheel(false, at),
            MouseEventKind::ScrollDown => self.wheel(true, at),
            MouseEventKind::Down(MouseButton::Left) => {
                self.chat.unmark();
                self.drag = None;
                if inside(self.areas.down) {
                    self.chat.go_to_end();
                } else if inside(self.areas.chat) {
                    self.chat.mark_from(at.x, at.y);
                    self.drag = Some(Drag::Chat);
                } else if inside(self.areas.prompt) {
                    let place = self.under(at);
                    self.prompt.editor.move_to(place);
                    self.panel = None;
                    self.drag = Some(Drag::Prompt);
                } else if inside(self.areas.agents) {
                    let (rows, area) = (self.panel_rows(), self.areas.agents);
                    let dock = self.dock(usize::from(area.height), usize::from(area.width));
                    let hit = dock.get(usize::from(at.y - area.y)).and_then(|line| line.1);
                    if let Some(view) = hit.and_then(|i| rows.get(i)) {
                        self.open_row(&view.id.clone());
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.drag {
                Some(Drag::Chat) => self.chat.mark_to(at.x, at.y),
                Some(Drag::Prompt) => {
                    let to = self.under(at);
                    self.prompt.editor.select_to(to);
                }
                None => {}
            },
            MouseEventKind::Up(MouseButton::Left) => match self.drag.take() {
                Some(Drag::Chat) => {
                    if self.chat.marked().is_some() {
                        self.copy_marked();
                    } else {
                        let look = self.look(usize::from(self.areas.chat.width));
                        let mut chat = std::mem::take(&mut self.chat);
                        chat.unmark();
                        chat.click(at.x, at.y, &look.with(self));
                        self.chat = chat;
                    }
                }
                Some(Drag::Prompt) if self.prompt.editor.selection().is_some() => {
                    // Marked text stays marked here, for typing over it.
                    self.copy_marked();
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn under(&self, at: Position) -> usize {
        let area = self.areas.prompt;
        let y = at.y.clamp(area.y, area.bottom().saturating_sub(1).max(area.y)) - area.y;
        self.prompt
            .editor
            .under(usize::from(at.x.saturating_sub(area.x)), usize::from(y))
    }
}
