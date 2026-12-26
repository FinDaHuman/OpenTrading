//! The card before a tool changes something: what it is about, the call or its diff, and how far a yes goes.

use super::{Flow, Pane, Panel, option};
use crate::app::App;
use crate::chat::Item;
use crate::ui::clock::ENTER_GRACE;
use crate::ui::editor::Editor;
use crate::ui::key::Key;
use crate::ui::text::{keep_end, truncate, truncate_columns, width};
use crate::ui::theme::{self, bold, fg, mix};
use ot_base::js;
use ot_core::diff::DiffKind;
use ot_core::permission::mode::Mode;
use ot_core::permission::{ApprovalRequest, Choice};
use ot_core::tools::def::Effect;
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use serde_json::Value;

pub struct Approval {
    request: ApprovalRequest,
    at: usize,
    /// "No, because …".
    note: Option<Editor>,
    shown: i64,
}

fn label(choice: Choice) -> &'static str {
    match choice {
        Choice::Once => "Có",
        Choice::Session => "Có, cả phiên này",
        Choice::Always => "Luôn cho phép",
        Choice::Mode => "Có, và chuyển sang ▸ sửa có hỏi",
        Choice::Deny => "Không",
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
        return "đang ở chế độ ‖ chỉ đọc".into();
    } else if r.notice.is_some() {
        return "auto mode chuyển cho bạn duyệt".into();
    } else if destructive(r) {
        return "thay đổi không hoàn tác được".into();
    } else if let Some(domain) = scope.strip_prefix("domain:") {
        return format!("đọc trang từ domain mới: {domain}");
    }
    match r.effect {
        Some(Effect::File) => "ghi file",
        Some(Effect::Shell) => "chạy lệnh",
        None => "tool ghi",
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
        Choice::Once => "chạy lần này".into(),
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
        Choice::Deny => "model nhận thông báo bị từ chối · tab để kèm lời nhắn".into(),
    }
}

fn record(choice: Choice) -> &'static str {
    match choice {
        Choice::Once => "lần này",
        Choice::Session => "cho cả phiên",
        Choice::Always => "luôn luôn",
        Choice::Mode => "lần này, chuyển sang ▸ sửa có hỏi",
        Choice::Deny => "",
    }
}

impl Approval {
    pub fn new(request: ApprovalRequest, now: i64) -> Self {
        Self {
            request,
            at: 0,
            note: None,
            shown: now,
        }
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

    fn call(&self, panel: &mut Panel, (cells, rows): (usize, usize)) {
        let r = &self.request;
        let mut head = Vec::new();
        if let Some(agent) = &r.agent {
            head.push(Span::styled(format!("{} › ", agent.kind), fg(theme::THAM)));
        }
        let badge = if destructive(r) {
            "  [không hoàn tác]"
        } else {
            ""
        };
        match &r.preview {
            Some(preview) => {
                let room = cells.saturating_sub(width(&r.tool) + 4);
                head.push(Span::styled(format!("{}  ", r.tool), bold(theme::TX)));
                head.push(Span::styled(keep_end(&preview.title, room), fg(theme::SAN)));
            }
            None => head.push(Span::styled(
                truncate(&r.label, cells.saturating_sub(width(badge) + 12)),
                bold(theme::TX),
            )),
        }
        head.push(Span::styled(badge, fg(theme::GIAM)));
        if r.annotations.as_ref().and_then(|a| a.open_world) == Some(true) {
            head.push(Span::styled("  [ra ngoài]", fg(theme::TX3)));
        }
        panel.line(head);
        match &r.preview {
            Some(preview) => {
                let room = rows.saturating_sub(r.choices.len() + 7).clamp(3, 18);
                let number = |n: Option<usize>| n.map_or_else(|| "    ".to_owned(), |n| format!("{n:>4}"));
                for line in preview.diff.iter().take(room) {
                    let (mark, color, back) = match line.kind {
                        DiffKind::Added => ("+", theme::TANG, Some(mix(theme::PANEL, theme::TANG, 0.14))),
                        DiffKind::Removed => ("-", theme::GIAM, Some(mix(theme::PANEL, theme::GIAM, 0.14))),
                        DiffKind::Same => (" ", theme::TX3, None),
                        DiffKind::Gap => ("…", theme::TX3, None),
                    };
                    let text = truncate_columns(&line.text, cells.saturating_sub(7));
                    let gap = " ".repeat(cells.saturating_sub(7 + width(&text)));
                    let mut line = Line::from(vec![
                        Span::styled(format!("{} {mark} ", number(line.n)), fg(theme::TX3)),
                        Span::styled(text + &gap, fg(color)),
                    ]);
                    if let Some(back) = back {
                        line = line.patch_style(ratatui::style::Style::new().bg(back));
                    }
                    panel.line(line);
                }
                if preview.diff.len() > room {
                    let text = format!(
                        "… còn {} dòng (+{} −{})",
                        preview.diff.len() - room,
                        preview.added,
                        preview.removed
                    );
                    panel.line(Line::styled(text, fg(theme::TX3)));
                }
            }
            None => {
                let args = r.input.as_object();
                for (key, value) in args.into_iter().flatten().take(3) {
                    let text = if let Value::String(text) = value {
                        text.clone()
                    } else {
                        js::stringify(value)
                    };
                    let text = truncate(text.trim(), cells.saturating_sub(width(key) + 3).min(300));
                    panel.line(vec![
                        Span::styled(format!("{key}: "), fg(theme::TX3)),
                        Span::styled(text, fg(theme::TX2)),
                    ]);
                }
                if let Some(more) = args.map(|a| a.len()).filter(|n| *n > 3) {
                    panel.line(Line::styled(
                        format!("+{} tham số khác", more - 3),
                        fg(theme::TX3),
                    ));
                }
            }
        }
        if let Some(notice) = &r.notice {
            panel.text(&format!("▸▸ {notice}"), cells, fg(theme::THAM));
        }
        if r.preview.is_none() {
            for line in r.description.lines().filter(|l| !l.is_empty()).take(2) {
                panel.line(Line::styled(truncate(line, cells), fg(theme::TX3)));
            }
        }
    }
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
        // A subagent's card can come while the user types: keys meant for the prompt must not approve it.
        let sudden = self.request.agent.is_some();
        match key.name.as_str() {
            "up" => self.at = (self.at + count - 1) % count,
            "down" => self.at = (self.at + 1) % count,
            "enter" if !sudden || app.now() - self.shown >= ENTER_GRACE => {
                return self.answer(app, self.at, None);
            }
            "esc" => return self.answer(app, deny, None),
            "tab" => {
                self.at = deny;
                self.note = Some(Editor::line(""));
            }
            _ => {
                if let Some(d) = key.digit().filter(|d| *d <= count && !sudden) {
                    return self.answer(app, d - 1, None);
                }
            }
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        if let Some(note) = &mut self.note {
            note.insert(text);
        }
    }

    fn draw(&self, _app: &App, size: (usize, usize)) -> Panel {
        let r = &self.request;
        let danger = destructive(r)
            || ["secret:", "unc:", "odd:", "protected:", "outside:"]
                .iter()
                .any(|k| scope(r).starts_with(k));
        let accent: Color = if danger { theme::GIAM } else { theme::THAM };
        let who = r
            .agent
            .as_ref()
            .map(|a| format!(" · subagent {} ({})", a.kind, truncate(&a.description, 30)))
            .unwrap_or_default();
        let keys = if self.note.is_some() {
            "enter từ chối kèm lời nhắn · esc quay lại".into()
        } else if r.agent.is_some() {
            "↑↓ chọn · enter xác nhận · tab từ chối kèm lời nhắn · esc từ chối".into()
        } else {
            format!(
                "↑↓ chọn · enter xác nhận · 1-{} chọn nhanh · tab từ chối kèm lời nhắn · esc từ chối",
                r.choices.len()
            )
        };
        let mut panel = Panel::new(format!("△ Cần xác nhận · {}{who}", kind(r)), keys).accent(accent);
        self.call(&mut panel, size);
        let cells = size.0;
        if let Some(note) = &self.note {
            let label = "Lời nhắn cho model: ";
            let drawn = note.draw(cells.saturating_sub(width(label)), 1, fg(theme::TX), &[]);
            panel.blank();
            panel.focus = Some(panel.body.len());
            panel.cursor = Some((width(label) + usize::from(drawn.cursor.0), panel.body.len()));
            let mut line = vec![Span::styled(label, fg(theme::THAM))];
            if note.is_empty() {
                line.push(Span::styled("ví dụ: dùng repo khác", fg(theme::TX3)));
            }
            line.extend(drawn.lines.into_iter().flatten());
            panel.line(line);
        }
        let names = r.choices.iter().map(|c| width(label(*c))).max().unwrap_or(0);
        panel.foot = vec![Line::styled("Cho phép chạy?", bold(theme::TX))];
        panel.foot.extend(r.choices.iter().enumerate().map(|(i, c)| {
            let color = if *c == Choice::Deny {
                theme::GIAM
            } else {
                theme::TANG
            };
            option(i, i == self.at, label(*c), names, &hint(*c, r), color, cells)
        }));
        panel
    }
}
