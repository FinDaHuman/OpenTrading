//! What runs without asking: the mode, the workspace, every stored rule, and what auto mode blocked lately.

use super::choice::AUTO_TEXT;
use super::{Flow, Pane, Panel, label_value};
use crate::app::{App, set_path};
use crate::notify::Level;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::text::truncate;
use crate::ui::theme::{self, bold, fg};
use ot_core::permission::auto::Denial;
use ot_core::permission::mode::Mode;
use ratatui::text::Line;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Deny,
    Ask,
    Allow,
}

impl Kind {
    fn path(self) -> &'static str {
        match self {
            Self::Deny => "permissions.deny",
            Self::Ask => "permissions.ask",
            Self::Allow => "permissions.allow",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Deny => "chặn",
            Self::Ask => "luôn hỏi",
            Self::Allow => "luôn cho phép",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Rule(Kind, Value),
    Blocked(usize),
}

pub struct PermissionsPane {
    list: Picker<Row>,
    open: Option<Row>,
    /// As it was when the panel opened.
    denials: Vec<Denial>,
}

fn tool(rule: &Value) -> &str {
    rule["tool"].as_str().or(rule.as_str()).unwrap_or("*")
}

/// What a rule covers: a pattern, a server or a domain.
fn covers(rule: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(pattern) = rule["pattern"].as_str().filter(|p| !p.is_empty()) {
        parts.push(format!("mẫu {pattern}"));
    }
    if let Some(scope) = rule["scope"].as_str() {
        let (identity, part) = scope.split_once('#').map_or((scope, None), |(a, b)| (a, Some(b)));
        if let Some(domain) = part.and_then(|p| p.strip_prefix("domain:")) {
            parts.push(format!("domain {domain}"));
        } else if !identity.is_empty() && identity != "native" {
            parts.push(format!("server {}", truncate(identity, 40)));
        } else {
            parts.extend(part.map(str::to_owned));
        }
    }
    parts.join(" · ")
}

impl PermissionsPane {
    pub fn new(app: &App) -> Self {
        // Rules edited by hand apply from here on.
        app.rt.permissions.refresh_rules();
        let denials = app
            .rt
            .permissions
            .auto
            .as_ref()
            .map(|a| a.status().recent)
            .unwrap_or_default();
        let mut pane = Self {
            list: Picker::new(Vec::new()),
            open: None,
            denials,
        };
        pane.fill(app);
        pane
    }

    fn fill(&mut self, app: &App) {
        let mut items = Vec::new();
        for kind in [Kind::Deny, Kind::Ask, Kind::Allow] {
            for rule in app
                .config
                .get(kind.path())
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let (mark, color) = match kind {
                    Kind::Deny => ("✘", theme::GIAM),
                    Kind::Ask => ("?", theme::THAM),
                    Kind::Allow => ("✓", theme::TANG),
                };
                let hint = [kind.name().to_owned(), covers(rule)]
                    .into_iter()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                items.push(
                    Item::new(truncate(tool(rule), 50), Row::Rule(kind, rule.clone()))
                        .hint(hint)
                        .marked(mark, color)
                        .group("Quy tắc"),
                );
            }
        }
        items.extend(self.denials.iter().enumerate().map(|(i, d)| {
            let label = d
                .block
                .label
                .as_ref()
                .map(|l| format!("[{l}] "))
                .unwrap_or_default();
            Item::new(
                truncate(&format!("{} {}", d.tool, d.summary), 50),
                Row::Blocked(i),
            )
            .hint(format!("{label}{}", d.block.reason))
            .marked("▸", theme::THAM)
            .group("Auto mode chặn gần đây")
        }));
        self.list.set(items);
    }

    /// By value, from the rules as they are now: one added meanwhile stays.
    fn remove(&mut self, app: &mut App, kind: Kind, rule: &Value) {
        let mut rules = app
            .config
            .get(kind.path())
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let fresh = ot_base::config::Config::load(&app.rt.harness.home);
        if let Some(now) = fresh.get(kind.path()).and_then(Value::as_array) {
            rules.clone_from(now);
        }
        if let Some(at) = rules.iter().position(|r| r == rule) {
            rules.remove(at);
        }
        if app.update(|config| set_path(config, kind.path(), Some(Value::Array(rules)))) {
            app.rt.permissions.refresh_rules();
            let more = covers(rule);
            let more = if more.is_empty() {
                more
            } else {
                format!(" ({more})")
            };
            app.done(format!("Đã xoá quy tắc {}: {}{more}", kind.name(), tool(rule)));
        }
        self.open = None;
        self.fill(app);
    }
}

impl Pane for PermissionsPane {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        match self.open.clone() {
            Some(_) if key.is("esc") => self.open = None,
            Some(Row::Rule(kind, rule)) => {
                if key.is("d") {
                    self.remove(app, kind, &rule);
                }
            }
            Some(Row::Blocked(i)) => {
                if key.is("ctrl+r") {
                    let denial = &self.denials[i];
                    if let Some(auto) = &app.rt.permissions.auto {
                        auto.grant_retry(denial);
                    }
                    let text = format!(
                        "Đã cho phép thử lại một lần: {} {}. Nhắn model gọi lại (ví dụ \"thử lại đi\").",
                        denial.tool,
                        truncate(&denial.summary, 60)
                    );
                    app.say_for(Level::Success, text, 10_000);
                    self.open = None;
                }
            }
            None if key.is("esc") => return Flow::Close,
            None => {
                if let Picked::Chosen(row) = self.list.key(key) {
                    self.open = Some(row);
                }
            }
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        self.list.paste(text);
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        match &self.open {
            Some(Row::Blocked(i)) => {
                let d = &self.denials[*i];
                let label = d
                    .block
                    .label
                    .as_ref()
                    .map(|l| format!(" · {l}"))
                    .unwrap_or_default();
                let mut panel = Panel::new(
                    format!("Auto mode đã chặn{label}"),
                    "ctrl+r cho thử lại một lần · esc quay lại",
                )
                .accent(theme::THAM);
                panel.text(&format!("{}  {}", d.tool, d.summary), cells, bold(theme::TX));
                panel.blank();
                panel.text(&d.block.reason, cells, fg(theme::TX2));
                panel.blank();
                let text = if d.block.hard {
                    "Luật chặn tuyệt đối: nói rõ trong tin nhắn hay thêm autoMode.allow đều không gỡ được. ctrl+r: bạn tự cho đúng lời gọi này chạy một lần."
                } else {
                    "ctrl+r: lần sau model gọi đúng lời gọi này thì chạy luôn (một lần). Muốn cho phép lâu dài: nói rõ trong tin nhắn, hoặc thêm luật autoMode.allow trong config.json."
                };
                panel.text(text, cells, fg(theme::TX3));
                return panel;
            }
            Some(Row::Rule(kind, rule)) => {
                let mut panel = Panel::new(format!("Quy tắc · {}", kind.name()), "d xoá · esc quay lại");
                panel.text(tool(rule), cells, bold(theme::TX));
                let more = covers(rule);
                if !more.is_empty() {
                    panel.text(&more, cells, fg(theme::TX2));
                }
                panel.blank();
                let text = match kind {
                    Kind::Allow => {
                        "Tool này chạy không hỏi (trừ ở chế độ Chỉ đọc với ghi file/chạy lệnh). Xoá thì lần sau sẽ hỏi lại."
                    }
                    Kind::Deny => {
                        "Lời gọi khớp quy tắc này luôn bị chặn, kể cả khi bạn đã cho phép trước đó."
                    }
                    Kind::Ask => "Lời gọi khớp quy tắc này luôn hỏi bạn, kể cả khi đã có quy tắc cho phép.",
                };
                panel.text(text, cells, fg(theme::TX3));
                return panel;
            }
            None => {}
        }
        let mut panel = Panel::new("Quyền", "enter xem · esc đóng");
        let gate = &app.rt.permissions;
        let mode = ot_core::tools::run::Gate::mode(gate.as_ref());
        panel.body.extend(label_value(
            "Chế độ",
            &format!("{} (shift+tab để đổi)", crate::view::mode_name(mode).to_owned()),
            cells,
            theme::TX,
        ));
        panel.body.extend(label_value(
            "Workspace",
            &app.rt.workspace.roots().join(" · "),
            cells,
            theme::TX2,
        ));
        let judge = match (
            app.config.str("autoMode.model.provider"),
            app.config.str("autoMode.model.model"),
        ) {
            (provider, Some(model)) => format!("{} · {model}", provider.unwrap_or("?")),
            _ => "theo model của phiên".into(),
        };
        let requests = gate.auto.as_ref().map_or(0, |a| a.status().requests);
        panel.body.extend(label_value("Auto mode", &format!("model duyệt {judge} · {requests} request duyệt (/config để đổi model; luật trong config.json → autoMode)"), cells, theme::TX3));
        if mode == Mode::Auto {
            panel.blank();
            for text in AUTO_TEXT {
                panel.text(text, cells, fg(theme::TX3));
            }
        }
        panel.blank();
        if self.list.is_empty() {
            panel.text(
                "Chưa có quy tắc nào. \"Luôn cho phép\" trong hộp thoại xác nhận sẽ lưu ở đây; quy tắc chặn/luôn hỏi viết trong ~/.opentrading/config.json (permissions.deny, permissions.ask: {\"tool\": \"read_file\", \"pattern\": \"*rieng*\"}); sửa tay xong thì mở lại /permissions để áp dụng.",
                cells,
                fg(theme::TX3),
            );
        } else {
            let left = rows.saturating_sub(panel.body.len() + 2).clamp(4, 12);
            panel.list(self.list.draw(cells, left));
        }
        for problem in gate.rule_problems() {
            panel
                .foot
                .push(Line::styled(truncate(&problem, cells), fg(theme::THAM)));
        }
        panel
    }
}
