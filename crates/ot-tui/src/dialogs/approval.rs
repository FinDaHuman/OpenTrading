//! The card before a tool changes something: what it is about, the call or its diff, and how far a yes goes.

use super::{Flow, Pane, Panel, Scroll};
use crate::app::App;
use crate::chat::Item;
use crate::ui::clock::{ENTER_GRACE, TYPING};
use crate::ui::editor::Editor;
use crate::ui::key::Key;
use crate::ui::text::{cut_lines, keep_end, paragraph, truncate, truncate_columns, width};
use crate::ui::theme::{self, bold, fg};
use ot_base::js;
use ot_core::diff::DiffKind;
use ot_core::permission::mode::Mode;
use ot_core::permission::{ApprovalRequest, Choice};
use ot_core::tools::def::Effect;
use ratatui::text::{Line, Span};
use serde_json::Value;
use std::cell::Cell;

pub struct Approval {
    request: ApprovalRequest,
    at: usize,
    /// Where the choice stood before a letter moved it.
    base: usize,
    /// "No, because …".
    note: Option<Editor>,
    shown: i64,
    /// How far down the content is read.
    scroll: Scroll,
    /// Some of the content was on the screen in the last frame: nothing is approved unseen.
    seen: Cell<bool>,
}

/// Characters of one argument; far more than anyone reads, but a book does not stall the screen.
const ARGUMENT: usize = 50_000;

fn label(choice: Choice) -> &'static str {
    match choice {
        Choice::Once => "Cho phép",
        Choice::Session => "Cho phép cả phiên",
        Choice::Always => "Luôn cho phép",
        Choice::Mode => "Chuyển sang Sửa có hỏi",
        Choice::Deny => "Không",
    }
}

fn letter(choice: Choice) -> &'static str {
    match choice {
        Choice::Once => "y",
        Choice::Session => "a",
        Choice::Always => "l",
        Choice::Mode => "m",
        Choice::Deny => "n",
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// What a yes makes happen, as a question; and the word for that yes.
fn asks(r: &ApprovalRequest) -> (String, &'static str) {
    let named = |key: &str| r.input[key].as_str().unwrap_or_default();
    match r.tool.as_str() {
        "write_file" | "edit_file" => {
            let name = file_name(named("path"));
            let new = r
                .preview
                .as_ref()
                .is_some_and(|p| p.removed == 0 && p.diff.iter().all(|l| l.kind == DiffKind::Added));
            if new {
                (format!("Tạo file {name}?"), "Tạo file")
            } else {
                (format!("Sửa file {name}?"), "Sửa file")
            }
        }
        "shell" => ("Chạy lệnh này?".into(), "Chạy lệnh"),
        "web_fetch" => {
            let host = named("url")
                .split("://")
                .nth(1)
                .and_then(|u| u.split('/').next())
                .unwrap_or_default()
                .to_owned();
            (format!("Đọc trang {host}?"), "Đọc trang")
        }
        "read_file" => (format!("Đọc file {}?", file_name(named("path"))), "Đọc file"),
        name => match name.strip_prefix("mcp__").and_then(|n| n.split_once("__")) {
            Some((server, tool)) => (
                format!("Cho {server} chạy {}?", tool.replace(['_', '-'], " ")),
                "Cho phép",
            ),
            None => (format!("Cho chạy {}?", name.replace('_', " ")), "Cho phép"),
        },
    }
}

fn scope(request: &ApprovalRequest) -> &str {
    request.scope.as_deref().unwrap_or_default()
}

/// What the call is about.
fn kind(r: &ApprovalRequest) -> String {
    let scope = scope(r);
    let is = |kind: &str| scope.starts_with(kind);
    let shell = r.effect == Some(Effect::Shell);
    if is("secret:") {
        return if r.effect.is_some() {
            "ghi vào file chứa khoá/mật khẩu"
        } else {
            "đọc file chứa khoá/mật khẩu"
        }
        .into();
    } else if is("unc:") {
        return "đọc đường dẫn mạng".into();
    } else if is("odd:") {
        return "đường dẫn Windows dạng lạ".into();
    } else if is("protected:") {
        return if shell {
            "lệnh đụng tới file khoá, cấu hình hoặc tự chạy khi đăng nhập"
        } else {
            "ghi vào vùng được bảo vệ (cấu hình, dữ liệu OpenTrading)"
        }
        .into();
    } else if is("outside:") {
        return if shell {
            "chạy lệnh ngoài workspace"
        } else {
            "ghi ngoài workspace"
        }
        .into();
    } else if scope == "lap-lai" {
        return "model gọi lặp lại cùng một lời gọi".into();
    } else if r.mode == Mode::ReadOnly && r.effect.is_some() {
        return "đang ở chế độ chỉ đọc".into();
    } else if r.notice.is_some() {
        return "chế độ tự động chuyển cho bạn duyệt".into();
    } else if destructive(r) {
        return "thay đổi không hoàn tác được".into();
    } else if let Some(domain) = scope.strip_prefix("domain:") {
        return format!("đọc trang từ domain mới: {domain}");
    }
    match r.effect {
        Some(Effect::File) => "trong thư mục đang làm",
        Some(Effect::Shell) => "chạy trên máy của bạn",
        None => "có thể thay đổi dữ liệu",
    }
    .into()
}

fn destructive(r: &ApprovalRequest) -> bool {
    r.annotations.as_ref().and_then(|a| a.destructive) == Some(true)
}

fn hint(choice: Choice, r: &ApprovalRequest) -> String {
    let scope = scope(r);
    let command = scope.strip_prefix("cmd:").map(|c| truncate(c, 30));
    match choice {
        Choice::Once => "chỉ lần này".into(),
        Choice::Session => {
            let what = if ["secret:", "unc:", "odd:"].iter().any(|k| scope.starts_with(k)) {
                "đúng file này".into()
            } else if scope.starts_with("domain:") {
                "domain này".into()
            } else if let Some(command) = command {
                format!("lệnh `{command} …`")
            } else if scope.starts_with("cmd!") {
                "đúng lệnh này".into()
            } else if let Some(dir) = scope.strip_prefix("edit:") {
                format!("khi ghi file trong {} (cả thư mục con)", keep_end(dir, 40))
            } else if let Some(dir) = scope.strip_prefix("scratch:") {
                format!("khi ghi file thẳng trong {}", keep_end(dir, 40))
            } else {
                "tool này".into()
            };
            format!("không hỏi lại {what} tới khi thoát")
        }
        Choice::Always => match command {
            Some(command) => format!("lưu vào cấu hình: lệnh `{command} …`"),
            None if scope.starts_with("domain:") => "lưu vào cấu hình, cho domain này".into(),
            None => "lưu vào cấu hình, cho đúng server này".into(),
        },
        Choice::Mode => "các lần ghi sau vẫn hỏi; shift+tab để đổi lại".into(),
        Choice::Deny => "model được báo là bạn không cho phép".into(),
    }
}

fn record(choice: Choice) -> &'static str {
    match choice {
        Choice::Once => "lần này",
        Choice::Session => "cho cả phiên",
        Choice::Always => "luôn luôn",
        Choice::Mode => "lần này, chuyển sang Sửa có hỏi",
        Choice::Deny => "",
    }
}

impl Approval {
    pub fn new(request: ApprovalRequest, now: i64) -> Self {
        Self {
            request,
            at: 0,
            base: 0,
            note: None,
            shown: now,
            scroll: Scroll::default(),
            seen: Cell::new(true),
        }
    }

    /// Past the choices stands "no, and why".
    fn choose(&mut self, app: &mut App) -> Flow {
        let Some(choice) = self.request.choices.get(self.at) else {
            self.note = Some(Editor::line(""));
            return Flow::Stay;
        };
        // A yes only to what was on the screen.
        if *choice != Choice::Deny && !self.seen.get() {
            app.warn("Cửa sổ quá thấp để xem nội dung cần duyệt: kéo cao hơn rồi chọn lại.");
            return Flow::Stay;
        }
        self.answer(app, self.at, None)
    }

    /// The answer belongs under its call; a refusal shows there already as the tool's error.
    fn answer(&self, app: &mut App, at: usize, note: Option<&str>) -> Flow {
        let r = &self.request;
        let Some(choice) = r.choices.get(at).copied() else {
            return Flow::Stay;
        };
        let why = note.map(|n| format!(" — \"{n}\"")).unwrap_or_default();
        let yes = choice != Choice::Deny;
        let text = if yes {
            format!("✓ Đã cho phép {}", record(choice))
        } else {
            format!("✘ Đã từ chối{why}")
        };
        if let Some(agent) = &r.agent {
            app.rt.subagents.record_decision(&agent.id, &r.call_id, &text);
        } else if !app
            .chat
            .edit_call(&r.call_id, |call| call.decision = yes.then_some(text))
        {
            let text = if yes {
                format!("Đã cho phép {} {}", r.label, record(choice))
            } else {
                format!("Đã từ chối {}{why}", r.label)
            };
            app.push(Item::Info(text));
        }
        app.rt.permissions.respond(r.id, choice, note);
        Flow::Close
    }

    /// The diff, the command or the arguments: all of it, wrapped rather than cut.
    fn content(&self, cells: usize) -> Vec<Line<'static>> {
        let r = &self.request;
        let mut out = Vec::new();
        if let Some(preview) = &r.preview {
            let digits = preview
                .diff
                .iter()
                .filter_map(|l| l.n)
                .max()
                .unwrap_or(1)
                .to_string()
                .len()
                .max(3);
            for line in &preview.diff {
                let (mark, color) = match line.kind {
                    DiffKind::Added => ("+", theme::TANG),
                    DiffKind::Removed => ("-", theme::GIAM),
                    DiffKind::Same => (" ", theme::TX2),
                    DiffKind::Gap => ("…", theme::TX3),
                };
                let text = truncate_columns(&line.text, usize::MAX);
                let mut parts = cut_lines(&text, cells.saturating_sub(digits + 4).max(8));
                if parts.is_empty() {
                    parts.push(String::new());
                }
                for (i, part) in parts.into_iter().enumerate() {
                    let number = line
                        .n
                        .filter(|_| i == 0)
                        .map_or_else(String::new, |n| n.to_string());
                    let mark = if i == 0 { mark } else { " " };
                    out.push(Line::from(vec![
                        Span::styled(format!("{number:>digits$}  "), fg(theme::TX3)),
                        Span::styled(format!("{mark} {part}"), fg(color)),
                    ]));
                }
            }
            return out;
        }
        if let Some(command) = r.input["command"]
            .as_str()
            .filter(|_| r.effect == Some(Effect::Shell))
        {
            out.extend(
                command
                    .lines()
                    .flat_map(|l| cut_lines(&truncate_columns(l, usize::MAX), cells))
                    .map(|l| Line::styled(l, fg(theme::TX))),
            );
        }
        for (key, value) in r.input.as_object().into_iter().flatten() {
            if key == "command" && !out.is_empty() {
                continue;
            }
            let text = if let Value::String(text) = value {
                text.clone()
            } else {
                js::stringify(value)
            };
            let text = text.trim();
            let head = js::head(text, ARGUMENT);
            out.extend(paragraph(&format!("{key}: {head}"), cells, fg(theme::TX2)));
            let left = js::len(text) - js::len(head);
            if left > 0 {
                out.push(Line::styled(
                    format!("({key}: còn {left} ký tự không hiện)"),
                    fg(theme::THAM),
                ));
            }
        }
        out
    }

    /// The choices, side by side when they fit; how far the chosen one goes under them.
    fn choices(&self, cells: usize) -> Vec<Line<'static>> {
        let r = &self.request;
        let yes = asks(r).1;
        let accent = if destructive(r) { theme::GIAM } else { theme::THAM };
        let one = |i: usize, c: Choice| {
            let text = if c == Choice::Once { yes } else { label(c) };
            let text = format!(" {}  {text} ", letter(c).to_uppercase());
            chip(&text, i == self.at, accent)
        };
        let mut all: Vec<Vec<Span<'static>>> =
            r.choices.iter().enumerate().map(|(i, c)| one(i, *c)).collect();
        all.push(chip(" S  Không, nói lý do ", self.at == r.choices.len(), accent));
        let mut lines = vec![Vec::new()];
        let mut used = 0;
        for chip in all {
            let wide = chip.iter().map(Span::width).sum::<usize>() + 1;
            if used + wide > cells && used > 0 {
                lines.push(Vec::new());
                used = 0;
            }
            if let Some(line) = lines.last_mut() {
                line.extend(chip);
                line.push(Span::raw(" "));
            }
            used += wide;
        }
        let mut lines: Vec<Line<'static>> = lines.into_iter().map(Line::from).collect();
        let about = r
            .choices
            .get(self.at)
            .map_or("model nhận được lý do của bạn".into(), |c| hint(*c, r));
        lines.push(Line::styled(
            truncate(&format!(" {}", crate::app::capitalized(&about)), cells),
            fg(theme::TX3),
        ));
        lines
    }
}

/// " Y  Chạy một lần ": filled when chosen, else only its letter stands out.
fn chip(text: &str, on: bool, accent: ratatui::style::Color) -> Vec<Span<'static>> {
    if on {
        return vec![Span::styled(text.to_owned(), bold(theme::BG).bg(accent))];
    }
    let (letter, rest) = text.split_at(2);
    vec![
        Span::styled(letter.to_owned(), bold(accent)),
        Span::styled(rest.to_owned(), fg(theme::TX2)),
    ]
}

impl Pane for Approval {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        let count = self.request.choices.len();
        let deny = count - 1;
        if key.is("ctrl+c") {
            return self.answer(app, deny, None);
        }
        if let Some(note) = &mut self.note {
            match key.name.as_str() {
                "esc" => self.note = None,
                "enter" => {
                    let text = note.text().trim().to_owned();
                    return self.answer(app, deny, Some(text.as_str()).filter(|t| !t.is_empty()));
                }
                _ => {
                    note.key(key);
                }
            }
            return Flow::Stay;
        }
        let sudden = self.request.agent.is_some() || !app.prompt.is_empty();
        let age = app.now() - self.shown;
        // Letters and digits only move the choice, and only one by itself: a sentence for the prompt may start
        // with any of them.
        if key.name.chars().count() == 1 || key.is("space") || key.is("backspace") {
            let letters = self.request.choices.iter().map(|c| letter(*c)).chain(["s"]);
            let named = letters.into_iter().position(|l| key.is(l));
            let at = named.or(key.digit().map(|d| d - 1).filter(|at| *at < count));
            match at.filter(|_| age >= TYPING) {
                Some(at) => {
                    (self.base, self.at) = (self.at, at);
                    // It may still be the first of a word: only enter right after it is an answer.
                    app.alone = true;
                }
                None => self.at = self.base,
            }
            return Flow::Stay;
        }
        match key.name.as_str() {
            "up" | "left" => self.at = (self.at + count) % (count + 1),
            "down" | "right" => self.at = (self.at + 1) % (count + 1),
            "pageup" | "pagedown" => {
                self.scroll.key(key);
            }
            "enter" if !sudden || age >= ENTER_GRACE => return self.choose(app),
            "esc" => return self.answer(app, deny, None),
            "tab" => {
                self.at = count;
                self.note = Some(Editor::line(""));
            }
            _ => {}
        }
        self.base = self.at;
        Flow::Stay
    }

    fn typed_over(&mut self) {
        self.at = self.base;
    }

    fn refuse(&mut self, key: &Key) {
        // "No, because …" is the last one, after the choices.
        let choices = &self.request.choices;
        let letters = choices.iter().map(|c| letter(*c)).chain(["s"]);
        let named = letters.into_iter().position(|l| key.is(l));
        let at = named.or(key.digit().map(|d| d - 1).filter(|at| *at < choices.len()));
        if let Some(at) = at.filter(|at| choices.get(*at).is_none_or(|c| *c == Choice::Deny)) {
            self.at = at;
        }
    }

    fn writes(&self) -> bool {
        self.note.is_some()
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        if let Some(note) = &mut self.note {
            note.insert(text);
        }
    }

    fn draw(&self, _app: &App, (cells, rows): (usize, usize)) -> Panel {
        let r = &self.request;
        let danger = destructive(r)
            || ["secret:", "unc:", "odd:", "protected:", "outside:"]
                .iter()
                .any(|k| scope(r).starts_with(k));
        let keys = if self.note.is_some() {
            "enter từ chối kèm lời nhắn · esc quay lại"
        } else {
            "←→ hoặc chữ cái để chọn · enter xác nhận · esc = không"
        };
        let mut panel = Panel::new(asks(r).0, keys).accent(if danger { theme::GIAM } else { theme::THAM });
        let size = r.preview.as_ref().and_then(|p| match (p.added, p.removed) {
            (0, 0) => None,
            (added, 0) => Some(format!("{added} dòng mới · ")),
            (added, removed) => Some(format!("+{added} −{removed} dòng · ")),
        });
        panel.right = format!("{}{}", size.unwrap_or_default(), kind(r));
        panel.foot = if let Some(note) = &self.note {
            let label = "Lời nhắn cho model: ";
            let drawn = note.draw(cells.saturating_sub(width(label)), 1, fg(theme::TX), &[]);
            let mut line = vec![Span::styled(label, fg(theme::THAM))];
            if note.is_empty() {
                line.push(Span::styled("ví dụ: dùng repo khác", fg(theme::TX3)));
            }
            line.extend(drawn.lines.into_iter().flatten());
            vec![Line::from(line)]
        } else {
            self.choices(cells)
        };
        // Beside the content, only while there is room for it.
        let mut about = Vec::new();
        if let Some(agent) = &r.agent {
            about.push(Line::styled(
                truncate(&format!("Subagent: {}", agent.description), cells),
                fg(theme::THAM),
            ));
        }
        if danger && rows > 8 {
            about.push(Line::styled(
                truncate(&format!("Cẩn thận: {}", kind(r)), cells),
                fg(theme::GIAM),
            ));
        }
        if let Some(notice) = &r.notice {
            about.extend(paragraph(notice, cells, fg(theme::THAM)));
        }
        if let Some(preview) = &r.preview {
            about.push(Line::styled(keep_end(&preview.title, cells), fg(theme::TX3)));
        } else {
            let lines = r.description.lines().filter(|l| !l.is_empty()).take(2);
            about.extend(lines.map(|l| Line::styled(truncate(l, cells), fg(theme::TX3))));
        }
        let content = self.content(cells);
        let room = rows.saturating_sub(panel.foot.len() + 1);
        about.truncate(room.saturating_sub(content.len().min(3) + 1));
        if !about.is_empty() {
            about.push(Line::default());
        }
        let space = room.saturating_sub(about.len());
        // What does not fit is said, in the room there is.
        let hidden = content.len() > space;
        let shown = if hidden { space.saturating_sub(1) } else { space };
        self.seen.set(shown > 0 || content.is_empty());
        let top = self.scroll.window(content.len(), shown);
        let total = content.len();
        panel.body = about;
        panel.body.extend(content.into_iter().skip(top).take(shown));
        if hidden && space > 0 {
            let left = total - top - shown.min(total - top);
            let text = if left > 0 {
                format!("còn {left} dòng · pgdn xem tiếp")
            } else {
                format!("hết {total} dòng · pgup xem lại")
            };
            panel.body.push(Line::styled(text, fg(theme::THAM)));
        }
        panel
    }
}
