//! The data servers: where each is configured and how it stands, its tools, signing in, and adding one from
//! the shipped list or by hand.

use super::connect::{dots, secret};
use super::tools::{LEGEND, badge, detail, short};
use super::{Flow, Pane, Panel, Scroll, label_value, option};
use crate::app::App;
use crate::ui::editor::Editor;
use crate::ui::key::Key;
use crate::ui::picker::picked;
use crate::ui::text::{pad, paragraph, truncate, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::mcp::{ServerState, Status};
use ot_core::tools::ToolDef;
use ot_mcp::catalog::{Auth, CATALOG, CatalogEntry};
use ot_mcp::config::{Scope, is_server_name};
use ot_mcp::errors::clean;
use ot_mcp::oauth::SignedIn;
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Do {
    Trust,
    Enable,
    Tools,
    SignIn,
    SignOut,
    Restart,
    Disable,
    Remove,
}

enum Screen {
    List,
    Server(String),
    Tools(String),
    Tool(String, String, Scroll),
    SignIn(String, Option<String>),
    Shipped(&'static CatalogEntry, String, Editor),
    Custom(Editor, Editor, bool),
    Remove(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    Heading(String),
    Server(String),
    Shipped(usize),
    Custom,
}

pub struct McpPane {
    screen: Screen,
    at: usize,
    /// What is being done: one thing at a time.
    busy: Option<&'static str>,
    error: Option<String>,
    login: Option<CancellationToken>,
    copied: bool,
}

pub fn state(state: ServerState) -> (&'static str, Color, &'static str) {
    match state {
        ServerState::Connected => ("✓", theme::TANG, "đã kết nối"),
        ServerState::Connecting => ("◌", theme::THAM, "đang kết nối…"),
        ServerState::Failed => ("✘", theme::GIAM, "lỗi"),
        ServerState::NeedsAuth => ("△", theme::THAM, "cần đăng nhập"),
        ServerState::Disabled => ("○", theme::TX3, "đã tắt"),
        ServerState::Untrusted => ("?", theme::THAM, "chờ cho phép"),
    }
}

fn state_text(s: &Status) -> String {
    match s.state {
        ServerState::Connecting => s.error.clone().unwrap_or_else(|| state(s.state).2.into()),
        ServerState::Connected => {
            let hidden = if s.hidden_tools > 0 {
                format!(" (ẩn {})", s.hidden_tools)
            } else {
                String::new()
            };
            format!("đã kết nối · {} tool{hidden}", s.tools.len())
        }
        other => state(other).2.into(),
    }
}

fn needs(entry: &CatalogEntry) -> String {
    if let Some(missing) = entry.install_hint() {
        return missing.split(':').next().unwrap_or(missing).to_owned();
    }
    match entry.auth {
        Auth::OAuth => "đăng nhập OAuth",
        Auth::Token { .. } => "cần token",
        Auth::None if entry.folder.is_some() => "chọn thư mục",
        Auth::None => "không cần đăng nhập",
    }
    .into()
}

impl App {
    /// `/mcp enable|disable|reconnect <name>`, without the panel.
    pub fn mcp_command(&mut self, args: &str) {
        let words: Vec<String> = args.split_whitespace().map(str::to_owned).collect();
        let [action, name] = words.as_slice() else {
            if words.is_empty() {
                self.open(McpPane::new());
            } else {
                self.error(
                    "Dùng: /mcp enable|disable|reconnect <tên server> (hoặc /mcp để mở bảng quản lý).",
                );
            }
            return;
        };
        if !matches!(action.as_str(), "enable" | "disable" | "reconnect")
            || !self.mcp.iter().any(|s| s.name == *name)
        {
            self.error("Dùng: /mcp enable|disable|reconnect <tên server> (hoặc /mcp để mở bảng quản lý).");
            return;
        }
        let (rt, ui, action, name) = (self.rt.clone(), self.ui.clone(), action.clone(), name.clone());
        tokio::spawn(async move {
            let result = if action == "reconnect" {
                rt.mcp.restart(&name).await;
                Ok(())
            } else {
                rt.mcp.set_enabled(&name, action == "enable").await
            };
            ui.tell(move |app| match (result, app.rt.mcp.status_of(&name)) {
                (Err(error), _) => app.fail(format!("/mcp {action} {name}: {error}")),
                (Ok(()), Some(s)) if s.state == ServerState::Failed => {
                    app.fail(format!("MCP \"{name}\": lỗi — {}", s.error.unwrap_or_default()))
                }
                (Ok(()), s) => app.done(format!("MCP \"{name}\": {}", s.map_or("?", |s| state(s.state).2))),
            });
        });
    }
}

impl McpPane {
    pub fn new() -> Self {
        Self {
            screen: Screen::List,
            at: 0,
            busy: None,
            error: None,
            login: None,
            copied: false,
        }
    }

    fn go(&mut self, screen: Screen, at: usize) {
        (self.screen, self.at, self.error, self.copied) = (screen, at, None, false);
    }

    fn rows(app: &App) -> Vec<Row> {
        let mut out = Vec::new();
        for (scope, title) in [(Scope::Project, "Project"), (Scope::Global, "Của bạn")] {
            let mut own: Vec<&Status> = app.mcp.iter().filter(|s| s.scope == scope).collect();
            own.sort_by_key(|s| &s.name);
            if let Some(first) = own.first() {
                out.push(Row::Heading(format!(
                    "{title} ({})",
                    super::sessions::short_path(&first.file.display().to_string())
                )));
            }
            out.extend(own.iter().map(|s| Row::Server(s.name.clone())));
        }
        let shipped: Vec<usize> = (0..CATALOG.len())
            .filter(|i| !app.mcp.iter().any(|s| s.name == CATALOG[*i].id))
            .collect();
        if !shipped.is_empty() {
            out.push(Row::Heading("Có sẵn (đang tắt — enter để bật)".into()));
            out.extend(shipped.into_iter().map(Row::Shipped));
        }
        out.push(Row::Custom);
        out
    }

    fn choices(app: &App) -> Vec<Row> {
        Self::rows(app)
            .into_iter()
            .filter(|r| !matches!(r, Row::Heading(_)))
            .collect()
    }

    fn menu(app: &App, name: &str) -> Vec<(Do, &'static str)> {
        let Some(s) = app.mcp.iter().find(|s| s.name == name) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let runs = !matches!(s.state, ServerState::Disabled | ServerState::Untrusted);
        if s.state == ServerState::Untrusted {
            out.push((Do::Trust, "Cho phép chạy server này"));
        }
        if s.state == ServerState::Disabled {
            out.push((Do::Enable, "Bật"));
        }
        if s.state == ServerState::Connected && !s.tools.is_empty() {
            out.push((Do::Tools, "Xem tool"));
        }
        if s.oauth && runs {
            if app.rt.mcp.signed_in(name) == SignedIn::Yes {
                out.extend([(Do::SignIn, "Đăng nhập lại"), (Do::SignOut, "Đăng xuất")]);
            } else {
                out.push((Do::SignIn, "Đăng nhập"));
            }
        }
        if runs {
            out.extend([(Do::Restart, "Kết nối lại"), (Do::Disable, "Tắt")]);
        }
        // A project's file is shared, and often tracked by git: that one is edited by hand.
        if s.scope == Scope::Global {
            out.push((Do::Remove, "Xoá khỏi cấu hình…"));
        }
        out
    }

    fn tools(app: &App, name: &str) -> Vec<Arc<ToolDef>> {
        let source = format!("mcp:{name}");
        app.rt
            .registry
            .list()
            .into_iter()
            .filter(|t| t.source.as_deref() == Some(&source))
            .collect()
    }

    /// Runs one thing; `then` hears how it went, with the pane still open.
    fn run<F>(
        &mut self,
        app: &App,
        label: &'static str,
        work: F,
        then: impl FnOnce(&mut App) + Send + 'static,
    ) where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        if self.busy.is_some() {
            return;
        }
        (self.busy, self.error) = (Some(label), None);
        let ui = app.ui.clone();
        tokio::spawn(async move {
            let result = work.await;
            ui.tell(move |app| {
                if let Some(pane) = app.pane_as::<Self>() {
                    pane.busy = None;
                    pane.error = result.as_ref().err().map(|e| clean(e));
                }
                if result.is_ok() {
                    then(app);
                }
            });
        });
    }

    fn act(&mut self, app: &App, name: String, what: Do) {
        let mcp = app.rt.mcp.clone();
        match what {
            Do::Trust => {
                let own = name.clone();
                self.run(
                    app,
                    "đang kết nối…",
                    async move { mcp.trust(&own).await },
                    move |app| app.done(format!("Đã cho phép MCP server \"{name}\".")),
                );
            }
            Do::Enable | Do::Disable => {
                let on = what == Do::Enable;
                self.run(
                    app,
                    if on { "đang bật…" } else { "đang tắt…" },
                    async move { mcp.set_enabled(&name, on).await },
                    |_| {},
                );
            }
            Do::Restart => self.run(
                app,
                "đang kết nối lại…",
                async move {
                    mcp.restart(&name).await;
                    Ok(())
                },
                |_| {},
            ),
            Do::SignOut => self.run(
                app,
                "đang đăng xuất…",
                async move { mcp.logout(&name).await },
                |_| {},
            ),
            Do::SignIn => self.sign_in(app, name),
            Do::Tools => self.go(Screen::Tools(name), 0),
            Do::Remove => self.go(Screen::Remove(name), 1),
        }
    }

    fn sign_in(&mut self, app: &App, name: String) {
        if self.login.is_some() {
            return;
        }
        let cancel = CancellationToken::new();
        self.login = Some(cancel.clone());
        self.go(Screen::SignIn(name.clone(), None), 0);
        let (mcp, ui) = (app.rt.mcp.clone(), app.ui.clone());
        tokio::spawn(async move {
            let shown = ui.clone();
            let on_url = move |url: &str| {
                let url = url.to_owned();
                shown.tell(move |app| {
                    if let Some(Self {
                        screen: Screen::SignIn(_, at),
                        ..
                    }) = app.pane_as::<Self>()
                    {
                        *at = Some(url);
                    }
                });
            };
            let result = mcp.login_in_browser(&name, on_url, &cancel).await;
            ui.tell(move |app| {
                if let Some(pane) = app.pane_as::<Self>() {
                    pane.login = None;
                    if matches!(pane.screen, Screen::SignIn(..)) {
                        pane.go(Screen::Server(name.clone()), 0);
                    }
                    pane.error = result.as_ref().err().map(|e| clean(e));
                }
                if result.is_ok() {
                    app.done(format!("Đã đăng nhập MCP server \"{name}\"."));
                }
            });
        });
    }

    /// Adds a server, then goes to it, and on to signing in when it wants that.
    fn add(&mut self, app: &App, name: String, config: Value, secrets: Vec<(String, String)>) {
        let (mcp, own) = (app.rt.mcp.clone(), name.clone());
        self.run(
            app,
            "đang thêm và kết nối…",
            async move { mcp.add(&own, &config, &secrets).await },
            move |app| {
                app.done(format!("Đã thêm MCP server \"{name}\"."));
                let wants = app
                    .rt
                    .mcp
                    .status_of(&name)
                    .is_some_and(|s| s.state == ServerState::NeedsAuth);
                let Some(mut pane) = app.pane.take() else {
                    return;
                };
                if let Some(own) = (pane.as_mut() as &mut dyn std::any::Any).downcast_mut::<Self>() {
                    own.go(Screen::Server(name.clone()), 0);
                    if wants {
                        own.sign_in(app, name);
                    }
                }
                app.pane = Some(pane);
            },
        );
    }

    fn submit(&mut self, app: &App) {
        let (name, config, secrets) = match &self.screen {
            Screen::Shipped(entry, token, folder) => {
                if let Some(missing) = entry.install_hint() {
                    self.error = Some(missing.to_owned());
                    return;
                }
                let mut secrets = Vec::new();
                if let Auth::Token { var, label, .. } = entry.auth {
                    if token.is_empty() {
                        self.error = Some(format!("Dán {label} trước."));
                        return;
                    }
                    secrets.push((var.to_owned(), token.clone()));
                }
                let folder = Some(folder.text().trim()).filter(|f| !f.is_empty());
                (entry.id.to_owned(), entry.config(folder), secrets)
            }
            Screen::Custom(name, target, _) => {
                let (name, target) = (name.text().trim().to_owned(), target.text().trim());
                let wrong = if !is_server_name(&name) {
                    Some("Tên chỉ dùng chữ, số, \"_\" và \"-\".".to_owned())
                } else if target.is_empty() {
                    Some("Nhập URL (https://…) hoặc lệnh chạy server.".into())
                } else if app.mcp.iter().any(|s| s.name == name) {
                    Some(format!("Đã có server \"{name}\"."))
                } else {
                    None
                };
                if wrong.is_some() {
                    self.error = wrong;
                    return;
                }
                let lower = target.to_lowercase();
                let config = if lower.starts_with("http://") || lower.starts_with("https://") {
                    json!({ "type": "http", "url": target })
                } else {
                    let mut words = target.split_whitespace();
                    json!({ "command": words.next(), "args": words.collect::<Vec<_>>() })
                };
                (name, config, Vec::new())
            }
            _ => return,
        };
        self.add(app, name, config, secrets);
    }

    fn back(&mut self, app: &App) -> Flow {
        match &self.screen {
            Screen::List => return Flow::Close,
            Screen::SignIn(name, _) => match &self.login {
                // Its end goes back to the server.
                Some(login) => login.cancel(),
                None => self.go(Screen::Server(name.clone()), 0),
            },
            Screen::Tool(server, tool, _) => {
                let at = Self::tools(app, server)
                    .iter()
                    .position(|t| t.name == *tool)
                    .unwrap_or(0);
                self.go(Screen::Tools(server.clone()), at);
            }
            Screen::Tools(name) | Screen::Remove(name) => self.go(Screen::Server(name.clone()), 0),
            Screen::Server(_) | Screen::Shipped(..) | Screen::Custom(..) => {
                let is = |r: &Row| match (&self.screen, r) {
                    (Screen::Server(name), Row::Server(own)) => name == own,
                    (Screen::Shipped(entry, ..), Row::Shipped(i)) => CATALOG[*i].id == entry.id,
                    (Screen::Custom(..), Row::Custom) => true,
                    _ => false,
                };
                let at = Self::choices(app).iter().position(is).unwrap_or(0);
                self.go(Screen::List, at);
            }
        }
        Flow::Stay
    }

    fn enter(&mut self, app: &App) {
        match &self.screen {
            Screen::List => match Self::choices(app).get(self.at) {
                Some(Row::Server(name)) => self.go(Screen::Server(name.clone()), 0),
                Some(Row::Shipped(i)) => {
                    let folder = Editor::line(&app.rt.cwd.to_string_lossy());
                    self.go(Screen::Shipped(&CATALOG[*i], String::new(), folder), 0);
                }
                Some(Row::Custom) => self.go(Screen::Custom(Editor::line(""), Editor::line(""), false), 0),
                _ => {}
            },
            Screen::Server(name) => {
                let name = name.clone();
                if let Some((what, _)) = Self::menu(app, &name).get(self.at) {
                    self.act(app, name, *what);
                }
            }
            Screen::Tools(name) => {
                if let Some(tool) = Self::tools(app, name).get(self.at) {
                    let screen = Screen::Tool(name.clone(), tool.name.clone(), Scroll::default());
                    self.go(screen, 0);
                }
            }
            Screen::Remove(name) => {
                let name = name.clone();
                if self.at == 1 {
                    self.go(Screen::Server(name), 0);
                    return;
                }
                let (mcp, own) = (app.rt.mcp.clone(), name.clone());
                self.run(
                    app,
                    "đang xoá…",
                    async move { mcp.remove(&own).await },
                    move |app| {
                        app.done(format!("Đã xoá MCP server \"{name}\" khỏi cấu hình."));
                        if let Some(pane) = app.pane_as::<Self>() {
                            pane.go(Screen::List, 0);
                        }
                    },
                );
            }
            _ => {}
        }
    }

    /// Space in the list: on or off.
    fn toggle(&mut self, app: &App) {
        if let Some(Row::Server(name)) = Self::choices(app).get(self.at) {
            match app.mcp.iter().find(|s| s.name == *name).map(|s| s.state) {
                Some(ServerState::Untrusted) | None => {}
                Some(ServerState::Disabled) => self.act(app, name.clone(), Do::Enable),
                Some(_) => self.act(app, name.clone(), Do::Disable),
            }
        } else {
            self.enter(app);
        }
    }

    fn draw_list(&self, app: &App, cells: usize) -> Panel {
        let live = app
            .mcp
            .iter()
            .filter(|s| s.state == ServerState::Connected)
            .count();
        let about = if app.mcp.is_empty() {
            "chưa cấu hình server nào".into()
        } else {
            format!("{} server · {live} đang kết nối", app.mcp.len())
        };
        let mut panel = Panel::new(
            format!("MCP · {about}"),
            "↑↓ chọn · enter mở · space bật/tắt · r kết nối lại · esc đóng",
        );
        let mut n = 0;
        for (i, row) in Self::rows(app).into_iter().enumerate() {
            if let Row::Heading(text) = &row {
                if i > 0 {
                    panel.blank();
                }
                panel.line(Line::styled(
                    truncate(&format!("  {text}"), cells),
                    bold(theme::TX2),
                ));
                continue;
            }
            let on = n == self.at;
            n += 1;
            let main = if on { bold(theme::TX) } else { fg(theme::TX2) };
            let mut spans = vec![Span::styled(if on { "❯ " } else { "  " }, bold(theme::TANG))];
            match &row {
                Row::Server(name) => {
                    if let Some(s) = app.mcp.iter().find(|s| s.name == *name) {
                        let (glyph, color, _) = state(s.state);
                        spans.extend([
                            Span::styled(format!("{glyph} "), fg(color)),
                            Span::styled(pad(name, 20), main),
                            Span::styled(
                                truncate(&state_text(s), cells.saturating_sub(26)),
                                fg(if s.state == ServerState::Failed {
                                    theme::GIAM
                                } else {
                                    theme::TX3
                                }),
                            ),
                        ]);
                    }
                }
                Row::Shipped(i) => {
                    let entry = &CATALOG[*i];
                    spans.extend([
                        Span::styled("○ ", fg(theme::TX3)),
                        Span::styled(pad(entry.id, 20), main),
                        Span::styled(
                            truncate(
                                &format!("{} · {}", needs(entry), entry.description),
                                cells.saturating_sub(26),
                            ),
                            fg(theme::TX3),
                        ),
                    ]);
                }
                _ => {
                    panel.blank();
                    spans.push(Span::styled("+ Thêm server tuỳ chỉnh (URL hoặc lệnh)…", main));
                }
            }
            if on {
                panel.focus = Some(panel.body.len());
            }
            let line = Line::from(spans);
            panel.line(if on { picked(line, cells) } else { line });
        }
        if app.mcp.iter().any(|s| s.state == ServerState::Failed) {
            panel.foot.push(Line::styled(
                "※ Server lỗi: chọn để xem chi tiết, hoặc chạy opentrading mcp debug <tên>",
                fg(theme::TX3),
            ));
        }
        panel.foot.push(Line::styled(
            "Hướng dẫn: docs/mcp.md · thêm từ dòng lệnh: opentrading mcp add",
            fg(theme::TX3),
        ));
        panel
    }

    fn draw_server(&self, app: &App, s: &Status, cells: usize) -> Panel {
        let (glyph, color, _) = state(s.state);
        let mut panel = Panel::new(
            format!("MCP · {}", s.name),
            "↑↓ chọn · enter chọn · 1-9 chọn nhanh · esc quay lại",
        );
        let mut row = |label: &str, value: &str, color: Color| {
            panel.body.extend(label_value(label, value, cells, color))
        };
        row("Trạng thái", &format!("{glyph} {}", state_text(s)), color);
        if s.oauth {
            let (text, color) = match app.rt.mcp.signed_in(&s.name) {
                SignedIn::Yes => ("✓ đã đăng nhập", theme::TANG),
                SignedIn::Expired => ("△ hết hạn", theme::THAM),
                SignedIn::No => ("✘ chưa đăng nhập", theme::TX3),
            };
            row("Đăng nhập", text, color);
        }
        let how = if s.transport == "stdio" {
            String::new()
        } else {
            format!(" ({})", s.transport)
        };
        row(
            if s.transport == "stdio" { "Lệnh" } else { "URL" },
            &format!("{}{how}", s.target),
            theme::TX2,
        );
        row(
            "Cấu hình",
            &super::sessions::short_path(&s.file.display().to_string()),
            theme::TX2,
        );
        if s.state == ServerState::Connected {
            let hidden = if s.hidden_tools > 0 {
                format!(" (ẩn {} bằng enabledTools/disabledTools)", s.hidden_tools)
            } else {
                String::new()
            };
            let capped = if s.tools_capped {
                " (server trả quá nhiều tool, đã cắt bớt)"
            } else {
                ""
            };
            row("Tool", &format!("{}{hidden}{capped}", s.tools.len()), theme::TX2);
            if s.resources {
                row("Tài nguyên", "có (đọc bằng tool)", theme::TX2);
            }
            if !s.prompts.is_empty() {
                let shown: Vec<String> = s
                    .prompts
                    .iter()
                    .take(8)
                    .map(|p| format!("/{}:{}", s.name, p.name))
                    .collect();
                let more = if s.prompts.len() > 8 {
                    format!("  … +{}", s.prompts.len() - 8)
                } else {
                    String::new()
                };
                row("Prompt", &format!("{}{more}", shown.join("  ")), theme::TX2);
            }
        }
        if let Some(error) = s.error.as_ref().filter(|_| s.state != ServerState::Connecting) {
            panel.blank();
            // A page of HTML must not push the menu off the screen.
            panel.text(
                &truncate(&format!("Lỗi: {}", clean(error)), cells * 4),
                cells,
                fg(theme::GIAM),
            );
        }
        if s.state == ServerState::Untrusted {
            panel.blank();
            panel.text(
                "Server này khai báo trong .mcp.json của project. Chỉ cho phép nếu bạn tin lệnh/URL ở trên.",
                cells,
                fg(theme::THAM),
            );
            if !s.exposure.vars.is_empty() {
                let text = format!(
                    "Sẽ gửi giá trị của {} (biến môi trường hoặc secret đã lưu) tới server này.",
                    s.exposure.vars.join(", ")
                );
                panel.text(&text, cells, fg(theme::GIAM));
            }
        }
        let menu = Self::menu(app, &s.name);
        let names = menu.iter().map(|m| width(m.1)).max().unwrap_or(0);
        panel.foot = menu
            .iter()
            .enumerate()
            .map(|(i, (what, label))| {
                option(
                    i,
                    i == self.at,
                    label,
                    names,
                    "",
                    if *what == Do::Remove {
                        theme::GIAM
                    } else {
                        theme::TANG
                    },
                    cells,
                )
            })
            .collect();
        panel
    }
}

impl Pane for McpPane {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if key.is("esc") {
            return self.back(app);
        }
        if let Screen::SignIn(_, url) = &self.screen {
            if let Some(url) = url.clone().filter(|_| key.is("c")) {
                app.copy(url);
                self.copied = true;
            }
            return Flow::Stay;
        }
        if self.busy.is_some() && !matches!(key.name.as_str(), "up" | "down") {
            return Flow::Stay;
        }
        match &mut self.screen {
            Screen::Tool(_, _, scroll) => {
                scroll.key(key);
                return Flow::Stay;
            }
            Screen::Shipped(entry, token, folder) => {
                if key.is("enter") {
                    self.submit(app);
                } else if matches!(entry.auth, Auth::Token { .. }) {
                    match key.name.as_str() {
                        "backspace" => {
                            token.pop();
                        }
                        "ctrl+u" => token.clear(),
                        _ => token.extend(key.types.filter(|c| !c.is_whitespace())),
                    }
                } else if entry.folder.is_some() {
                    folder.key(key);
                }
                return Flow::Stay;
            }
            Screen::Custom(name, target, second) => {
                match key.name.as_str() {
                    "tab" | "shift+tab" | "up" | "down" => *second = !*second,
                    "enter" if *second => self.submit(app),
                    "enter" => *second = true,
                    _ => {
                        if *second {
                            target.key(key)
                        } else {
                            name.key(key)
                        };
                    }
                }
                return Flow::Stay;
            }
            _ => {}
        }
        let count = match &self.screen {
            Screen::List => Self::choices(app).len(),
            Screen::Server(name) => Self::menu(app, name).len(),
            Screen::Tools(name) => Self::tools(app, name).len(),
            _ => 2,
        }
        .max(1);
        self.at = self.at.min(count - 1);
        match key.name.as_str() {
            "up" => self.at = (self.at + count - 1) % count,
            "down" => self.at = (self.at + 1) % count,
            "enter" => self.enter(app),
            " " if matches!(self.screen, Screen::List) => self.toggle(app),
            "r" => {
                if let (Screen::List, Some(Row::Server(name))) =
                    (&self.screen, Self::choices(app).get(self.at))
                {
                    self.act(app, name.clone(), Do::Restart);
                }
            }
            _ => {
                if let Some(d) = key
                    .digit()
                    .filter(|d| *d <= count && matches!(self.screen, Screen::Server(_) | Screen::Remove(_)))
                {
                    self.at = d - 1;
                    self.enter(app);
                }
            }
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        match &mut self.screen {
            Screen::Shipped(entry, token, folder) => {
                if matches!(entry.auth, Auth::Token { .. }) {
                    *token += &secret(text);
                } else {
                    folder.insert(text);
                }
            }
            Screen::Custom(name, target, second) => (if *second { target } else { name }).insert(text),
            _ => {}
        }
    }

    fn closing(&mut self) {
        if let Some(login) = self.login.take() {
            login.cancel();
        }
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        let mut panel = match &self.screen {
            Screen::List => self.draw_list(app, cells),
            Screen::Server(name) => match app.mcp.iter().find(|s| s.name == *name) {
                Some(s) => self.draw_server(app, s, cells),
                None => Panel::new(format!("MCP · {name}"), "esc quay lại"),
            },
            Screen::Tools(name) => {
                let tools = Self::tools(app, name);
                let mut panel = Panel::new(
                    format!("Tool của {name} · {}", tools.len()),
                    "↑↓ chọn · enter xem chi tiết · esc quay lại",
                );
                panel.line(Line::styled(truncate(LEGEND, cells), fg(theme::TX3)));
                let names = tools
                    .iter()
                    .map(|t| width(&short(t)))
                    .max()
                    .unwrap_or(8)
                    .min(cells * 45 / 100);
                for (i, tool) in tools.iter().enumerate() {
                    let on = i == self.at;
                    let (mark, text, color) = badge(tool);
                    let line = Line::from(vec![
                        Span::styled(if on { "❯ " } else { "  " }, bold(theme::TANG)),
                        Span::styled(format!("{mark} "), fg(color)),
                        Span::styled(
                            pad(&short(tool), names),
                            if on { bold(theme::TX) } else { fg(theme::TX2) },
                        ),
                        Span::styled(format!("  {text}"), fg(color)),
                    ]);
                    if on {
                        panel.focus = Some(panel.body.len());
                    }
                    panel.line(if on { picked(line, cells) } else { line });
                }
                panel
            }
            Screen::Tool(server, name, scroll) => {
                let Some(tool) = app.rt.registry.get(name) else {
                    return Panel::new("Chi tiết tool", "esc quay lại");
                };
                let mut panel = detail(&tool, server, cells);
                scroll.apply(&mut panel, rows);
                panel
            }
            Screen::SignIn(name, url) => {
                let mut panel = Panel::new(
                    format!("Đang đăng nhập {name}…"),
                    "c copy link · esc huỷ đăng nhập",
                )
                .accent(theme::SAN);
                match url {
                    None => panel.line(theme::shimmer(
                        "Đang tìm máy chủ đăng nhập và đăng ký ứng dụng…",
                        theme::TX2,
                        theme::SAN,
                        app.now() as f64 / 1000.0,
                    )),
                    Some(url) => {
                        panel.line(Line::styled(
                            "◌ Trình duyệt sẽ mở trang đăng nhập.",
                            fg(theme::TX2),
                        ));
                        let copied = if self.copied { "đã copy" } else { "c để copy" };
                        panel.line(Line::styled(
                            format!("Nếu trình duyệt không tự mở, mở link này ({copied}):"),
                            fg(theme::TX3),
                        ));
                        for line in crate::ui::text::cut_lines(url, cells) {
                            panel.line(Line::styled(line, crate::ui::links::style(fg(theme::SAN), url)));
                        }
                        panel.text("Quay lại đây sau khi đăng nhập xong; OpenTrading tự nhận kết quả (tối đa 5 phút).", cells, fg(theme::TX3));
                    }
                }
                panel
            }
            Screen::Shipped(entry, token, folder) => {
                let mut panel = Panel::new(
                    format!("{} · có sẵn, đang tắt", entry.name),
                    "enter để bật · esc quay lại",
                );
                panel.text(entry.description, cells, fg(theme::TX2));
                panel.blank();
                let config = entry.config(None);
                let target = config["url"].as_str().map_or_else(
                    || {
                        let args = config["args"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str);
                        config["command"]
                            .as_str()
                            .into_iter()
                            .chain(args)
                            .collect::<Vec<_>>()
                            .join(" ")
                    },
                    str::to_owned,
                );
                let auth = match entry.auth {
                    Auth::OAuth => "OAuth — mở trình duyệt sau khi bật",
                    Auth::Token { .. } => "token (lưu vào mcp-auth.json)",
                    Auth::None => "không cần",
                };
                for (label, value) in [
                    ("Kết nối", target.as_str()),
                    ("Đăng nhập", auth),
                    ("Lưu vào", "~/.opentrading/mcp.json"),
                ] {
                    panel.body.extend(label_value(label, value, cells, theme::TX2));
                }
                if let Some(missing) = entry.install_hint() {
                    panel.text(&format!("Chưa cài: {missing}"), cells, fg(theme::GIAM));
                }
                panel.blank();
                if let Auth::Token { label, url, .. } = entry.auth {
                    if let Some(url) = url {
                        panel.line(Line::styled(format!("Lấy token: {url}"), fg(theme::TX3)));
                    }
                    panel.line(vec![
                        Span::styled(format!("{label}: "), fg(theme::THAM)),
                        dots(token, "dán token rồi enter (ctrl+u xoá)"),
                    ]);
                } else if let Some(label) = entry.folder {
                    panel.line(Line::styled(label, fg(theme::THAM)));
                    super::field(&mut panel, folder, cells, "");
                }
                panel
            }
            Screen::Custom(name, target, second) => {
                let mut panel = Panel::new(
                    "Thêm server tuỳ chỉnh",
                    "tab đổi ô · enter ở ô cuối để thêm · esc quay lại",
                );
                panel.text(
                    "URL (https://…/mcp) cho server remote, hoặc lệnh cho server chạy trên máy (ví dụ: npx -y @scope/server). Server có header/token: dùng opentrading mcp add.",
                    cells,
                    fg(theme::TX3),
                );
                let mut cursor = None;
                for (label, editor, placeholder, on) in [
                    ("Tên server", name, "ví dụ: my-data", !*second),
                    ("URL hoặc lệnh", target, "https://example.com/mcp", *second),
                ] {
                    panel.line(Line::styled(
                        label,
                        if on { bold(theme::TANG) } else { fg(theme::TX3) },
                    ));
                    super::field(&mut panel, editor, cells, placeholder);
                    if on {
                        cursor = panel.cursor;
                    }
                }
                panel.cursor = cursor;
                panel
            }
            Screen::Remove(name) => {
                let mut panel = Panel::new(
                    format!("Xoá \"{name}\" khỏi cấu hình?"),
                    "↑↓ chọn · enter chọn · esc quay lại",
                )
                .accent(theme::GIAM);
                panel.line(Line::styled(
                    "Thông tin đăng nhập OAuth của server này cũng bị xoá.",
                    fg(theme::TX3),
                ));
                panel.foot = ["Xoá", "Huỷ"]
                    .iter()
                    .enumerate()
                    .map(|(i, l)| {
                        option(
                            i,
                            i == self.at,
                            l,
                            4,
                            "",
                            if i == 0 { theme::GIAM } else { theme::TANG },
                            cells,
                        )
                    })
                    .collect();
                panel
            }
        };
        if let Some(busy) = self.busy {
            panel.foot.push(Line::from(theme::shimmer(
                &format!("◌ {busy}"),
                theme::TX3,
                theme::THAM,
                app.now() as f64 / 1000.0,
            )));
        }
        if let Some(error) = &self.error {
            panel
                .foot
                .extend(paragraph(&truncate(error, cells * 3), cells, fg(theme::GIAM)));
        }
        panel
    }
}
