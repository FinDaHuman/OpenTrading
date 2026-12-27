//! Enter, and what every command does.

use crate::app::{App, set_path};
use crate::commands;
use crate::dialogs::{agents, config, connect, context, help, memory, model, permissions, sessions, tools};
use crate::notify::Level;
use crate::turn::{Outgoing, Trigger};
use crate::ui::text::{one_line, truncate};
use ot_core::agent::accepts_images;
use ot_core::desk::keyword::OptIn;
use ot_core::fs::scratch::{KEEP_DAYS, TreeSize, format_size};
use serde_json::{Value, json};

/// Their arguments are private: they never reach the history's file.
pub fn is_notebook(name: &str) -> bool {
    matches!(name, "nho" | "luandiem" | "baihoc" | "quyetdinh")
}

/// More than this a terminal may choke on as one escape sequence.
const MAX_OSC52: usize = 100_000;

impl App {
    /// Enter in the prompt. With a list open it takes the row under the cursor.
    pub fn submit(&mut self) {
        let list = self.command_list();
        if let Some(command) = list.get(self.prompt.picked) {
            if command.needs_args {
                self.fill(&command.name.clone());
                return;
            }
            let name = command.name.clone();
            self.prompt.set(&crate::prompt::Draft::plain(&format!("/{name}")));
            self.remember();
            self.prompt.clear();
            self.amend_off();
            self.run_command(&name.to_lowercase(), "");
            self.prompt.bring_back();
            return;
        }
        if !self.matching_files().is_empty() {
            self.pick_file(false);
            return;
        }
        let draft = self.prompt.draft();
        let shown = draft.shown().trim().to_owned();
        let all = self.all_commands();
        // "/resume" runs as "/sessions" before anything reads the name.
        let text = commands::canonical(draft.sent().trim(), &all);
        let images = draft.pictures();
        self.prompt.history.reset();
        if text.is_empty() && images.is_empty() {
            self.prompt.clear();
            // Nothing left of it: it is not sent at all.
            if let Some(at) = self.amended.take().filter(|at| *at < self.queue.len()) {
                self.queue.remove(at);
                self.send_waiting();
                self.deliver_results();
            }
            return;
        }
        let Some((name, args)) = commands::parse(&text) else {
            if text.starts_with('/') {
                self.prompt.clear();
                self.amend_off();
                return;
            }
            self.remember();
            if !images.is_empty() && self.target().is_some_and(|t| !accepts_images(&t)) {
                // Kept, for another model or without the picture.
                let what = if images.len() > 1 { "các ảnh" } else { "ảnh" };
                self.fail(format!("Model {} không đọc được ảnh. Đổi model bằng /model, hoặc xoá {what} khỏi ô nhập rồi gửi lại.", self.model.as_deref().unwrap_or_default()));
                return;
            }
            let desk = self.keyword().map(|_| OptIn::Keyword);
            self.prompt.clear();
            self.prompt.bring_back();
            self.chat.go_to_end();
            self.amend_to(Outgoing {
                text,
                display: shown,
                images,
                desk,
                draft,
                ..Outgoing::default()
            });
            return;
        };
        self.remember();
        if is_notebook(&name) {
            // Not opened: what was typed is saved nowhere, so it stays.
            if self.notebook_command(&name, &args) {
                self.amend_off();
                self.prompt.clear();
                self.prompt.bring_back();
            }
            return;
        }
        if commands::find(&name, &all).is_none() {
            let near = commands::closest(&name, &all)
                .map(|c| format!(" Có phải /{}?", c.name))
                .unwrap_or_default();
            self.fail(format!("Không có lệnh /{name}.{near} Gõ /help để xem các lệnh."));
            return;
        }
        self.prompt.clear();
        self.amend_off();
        self.run_command(&name, &args);
        self.prompt.bring_back();
    }

    /// Runs a line as if it had been typed.
    pub fn enter(&mut self, line: &str) {
        let all = self.all_commands();
        let Some((name, args)) = commands::parse(line) else {
            return;
        };
        if commands::find(&name, &all).is_some_and(|c| c.needs_args) && args.is_empty() {
            self.fill(&name);
        } else {
            self.run_command(&name, &args);
        }
    }

    fn run_command(&mut self, name: &str, args: &str) {
        if let Some((server, prompt)) = name.split_once(':') {
            self.run_prompt(server, prompt, args);
            return;
        }
        if self.rt.desk.playbooks().iter().any(|p| p.meta().name == name) {
            if args.is_empty() {
                self.fail(format!("Dùng: /{name} <yêu cầu>"));
                return;
            }
            self.chat.go_to_end();
            self.send(Outgoing {
                text: format!("Run the ultradesk playbook {name} for the request below (call desk_run with arguments matching its schema): {args}"),
                // The start of a long one; the model gets it all.
                display: format!("/{name} {}", truncate(&one_line(args), 200)),
                desk: Some(OptIn::Command),
                draft: crate::prompt::Draft::plain(&format!("/{name} {args}")),
                ..Outgoing::default()
            });
            return;
        }
        match name {
            "desk" => self.desk_command(args),
            "effort" => self.effort_command(args),
            "connect" => self.open(connect::Connect::new(self)),
            "model" => model::ModelPane::open(self, args),
            "skills" => self.open(agents::SkillsPane::new()),
            "skill" if args.is_empty() => self.open(agents::SkillsPane::new()),
            "skill" => self.toggle_skill(args),
            "agents" => self.open(agents::AgentsPane::new()),
            "tasks" => agents::TasksPane::open(self, None),
            "help" => self.open(help::Help::new(self)),
            "tools" => tools::ToolsPane::open(self),
            "context" => context::ContextPane::open(self),
            "sessions" if args.is_empty() => sessions::SessionsPane::open(self),
            "sessions" => self.resume(args.to_owned()),
            "permissions" => self.open(permissions::PermissionsPane::new(self)),
            "memory" => memory::MemoryPane::open(self, None),
            "config" => self.open(config::ConfigPane::new(self)),
            "nho" | "luandiem" | "baihoc" | "quyetdinh" => {
                self.notebook_command(name, args);
            }
            "profile" => self.profile_command(),
            "mcp" => self.mcp_command(args),
            "watchlist" => self.watchlist_command(args),
            "new" => self.new_session(),
            "compact" if self.is_busy() => self.warn("Đang trả lời; chờ xong rồi nén."),
            "compact" => self.compact(Trigger::Manual, Some(args.to_owned()).filter(|a| !a.is_empty())),
            "save" => self.save_command(),
            "export" => self.export(args),
            "add-dir" => self.add_dir_command(args),
            "undo" => self.undo_command(args),
            "scratch" => self.scratch_command(args),
            "exit" => self.quit(),
            _ => self.fail(format!("Không có lệnh /{name}. Gõ /help để xem các lệnh.")),
        }
    }

    /// A server's prompt, filled in and sent as the user's message, shown in full.
    fn run_prompt(&mut self, server: &str, name: &str, args: &str) {
        if self.is_busy() {
            self.warn("Đang trả lời; chờ xong rồi chạy prompt.");
            return;
        }
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        let found = self.mcp.iter().filter(|s| same(&s.name, server)).find_map(|s| {
            Some((
                s.name.clone(),
                s.prompts.iter().find(|p| same(&p.name, name))?.clone(),
            ))
        });
        let Some((server, info)) = found else {
            self.fail(format!("Không còn prompt /{server}:{name}."));
            return;
        };
        let line = format!("/{server}:{}", info.name);
        let values = match commands::prompt_args(&info.arguments, args) {
            Ok(values) => values,
            Err(error) => {
                self.fail(format!("{line}: {error}"));
                return;
            }
        };
        let (rt, ui, args, epoch) = (self.rt.clone(), self.ui.clone(), args.to_owned(), self.epoch);
        tokio::spawn(async move {
            let text = rt.mcp.prompt(&server, &info.name, &values).await;
            ui.tell(move |app| {
                if app.epoch != epoch {
                    return;
                }
                let text = match text {
                    Ok(text) if text.trim().is_empty() => Err(format!("Prompt {line} không có nội dung.")),
                    Ok(text) => Ok(text),
                    Err(error) => Err(format!("{line}: {error}")),
                };
                let text = match text {
                    Ok(text) => text,
                    Err(error) => {
                        app.fail(error);
                        return;
                    }
                };
                app.info(format!("Prompt {line} của server {server}:"));
                // The reviewer reads what the user typed as theirs, and the server's text as not.
                if let Some(auto) = &app.rt.permissions.auto {
                    let mut log = auto.log();
                    log.turn(format!("{line} {args}").trim(), None);
                    log.mark_harness(&text);
                }
                app.note_harness(&text);
                app.chat.go_to_end();
                app.send(Outgoing {
                    display: text.clone(),
                    draft: crate::prompt::Draft::plain(&text),
                    text,
                    ..Outgoing::default()
                });
            });
        });
    }

    fn profile_command(&mut self) {
        match ot_core::profile::ensure_profile(&self.rt.harness.home) {
            Ok((file, true)) => self.info(format!(
                "Đã tạo hồ sơ nhà đầu tư mẫu: {}. Mở file để sửa; OpenTrading đọc lại ở mỗi lượt hỏi.",
                file.display()
            )),
            Ok((file, false)) => self.info(format!(
                "Hồ sơ nhà đầu tư: {}. Sửa file này; thay đổi có hiệu lực từ lượt hỏi tiếp theo.",
                file.display()
            )),
            Err(error) => self.fail(format!("Không tạo được hồ sơ nhà đầu tư: {error}")),
        }
    }

    /// /save: the whole conversation into the clipboard.
    fn save_command(&mut self) {
        self.transcript(|app, turns, text| {
            let size = format!("{turns} lượt, {} ký tự", text.chars().count());
            let sent = if text.len() <= MAX_OSC52 { crate::clipboard::osc52(&text) } else { None };
            let by_terminal = sent.is_some();
            app.raw.extend(sent.unwrap_or_default());
            let ui = app.ui.clone();
            tokio::spawn(async move {
                let done = crate::clipboard::copy(text).await;
                ui.tell(move |app| {
                    if done {
                        app.done(format!("Đã copy toàn bộ hội thoại vào clipboard ({size})."));
                    } else if by_terminal {
                        app.say_for(Level::Info, format!("Đã gửi hội thoại cho terminal copy (OSC52, {size}); nếu dán không ra, dùng /export."), 8000);
                    } else {
                        app.fail("Không copy được vào clipboard. Dùng /export để lưu ra file.");
                    }
                });
            });
        });
    }

    /// `/add-dir <folder> [--luu]`: for this session, and with --luu for later ones.
    fn add_dir_command(&mut self, args: &str) {
        let words = args.trim();
        let (raw, keep) = match words
            .strip_suffix("--luu")
            .filter(|rest| rest.is_empty() || rest.ends_with(char::is_whitespace))
        {
            Some(rest) => (rest.trim(), true),
            None => (words, false),
        };
        let workspace = self.rt.workspace.clone();
        if raw.is_empty() {
            let why = workspace
                .fallback
                .map(|f| format!(" (mở ở {f} nên dùng thư mục riêng)"))
                .unwrap_or_default();
            self.info(format!(
                "Workspace: {}{why}. Thêm thư mục: /add-dir <đường dẫn> [--luu]",
                workspace.roots().join(" · ")
            ));
            return;
        }
        let dir = match workspace.add(raw) {
            Ok(dir) => dir,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        self.chat.links.set_roots(workspace.roots());
        self.files = Default::default();
        if keep {
            let own = dir.clone();
            let saved = self.update(move |config| {
                let mut dirs: Vec<Value> = config
                    .get("workspace")
                    .and_then(|w| w["dirs"].as_array())
                    .cloned()
                    .unwrap_or_default();
                if !dirs.contains(&json!(own)) {
                    dirs.push(own.into());
                }
                set_path(config, "workspace.dirs", Some(dirs.into()));
            });
            if !saved {
                self.warn(format!(
                    "Đã thêm {dir} cho phiên này nhưng không lưu được cấu hình."
                ));
                return;
            }
        }
        let more = if keep {
            " (đã lưu cho các phiên sau)"
        } else {
            " cho phiên này (thêm --luu để giữ cho các phiên sau)"
        };
        self.say_for(
            Level::Success,
            format!("Đã thêm {dir} vào workspace{more}."),
            6000,
        );
    }

    /// `/undo` lists the files changed; `/undo <n> [--force]` puts one back.
    fn undo_command(&mut self, args: &str) {
        let history = self.rt.history.clone();
        let words: Vec<&str> = args.split_whitespace().collect();
        let (n, force) = match words.as_slice() {
            [] => {
                let changes = history.list();
                if changes.is_empty() {
                    self.info("Chưa có thay đổi file nào trong lần chạy này (chỉ write_file/edit_file mới hoàn tác được).");
                    return;
                }
                let mut lines = vec!["Thay đổi file (mới nhất trước) — /undo <số> để hoàn tác:".to_owned()];
                lines.extend(changes.iter().take(15).map(|c| {
                    let what = if c.created { "tạo" } else { "sửa" };
                    let undone = if c.undone { " (đã hoàn tác)" } else { "" };
                    format!(
                        "{}. {} {} {what} {}{undone}",
                        c.n,
                        c.at.get(11..19).unwrap_or(&c.at),
                        c.tool,
                        c.path.display()
                    )
                }));
                self.info(lines.join("\n"));
                return;
            }
            [n] => (n.parse::<usize>(), false),
            [n, "--force"] => (n.parse::<usize>(), true),
            _ => ("".parse::<usize>(), false),
        };
        let Ok(n) = n else {
            self.error("Dùng: /undo (xem danh sách) hoặc /undo <số> [--force].");
            return;
        };
        match history.undo(n, force) {
            Ok(text) => {
                // The model must read the file again before it edits it.
                if let Some(change) = history.list().iter().find(|c| c.n == n) {
                    self.rt.files.forget(&change.path);
                }
                self.say_for(Level::Success, text, 6000);
            }
            Err(error) => self.fail(error),
        }
    }

    /// `/scratch` says where the temp folder is and how big; `clear [all]` empties the others, or all.
    fn scratch_command(&mut self, args: &str) {
        let Some(pad) = self.rt.workspace.scratch.clone().filter(|p| p.usable()) else {
            self.info("Thư mục tạm của phiên đang tắt (/config → Thư mục tạm của phiên).");
            return;
        };
        let all = match args.split_whitespace().collect::<Vec<_>>().as_slice() {
            [] => None,
            ["clear"] => Some(false),
            ["clear", "all"] => Some(true),
            _ => {
                self.fail("Dùng: /scratch, /scratch clear hoặc /scratch clear all.");
                return;
            }
        };
        let days = self
            .config
            .number("scratchpad.keepDays")
            .map_or(KEEP_DAYS, |d| d as u64);
        let ui = self.ui.clone();
        tokio::task::spawn_blocking(move || {
            let text = if let Some(all) = all {
                let (removed, spared) = pad.clear(all);
                if all {
                    pad.ensure();
                }
                let kept = if spared > 0 {
                    format!(
                        " Giữ {spared} phiên vừa có thay đổi trong 1 giờ qua (có thể là cửa sổ OpenTrading khác)."
                    )
                } else {
                    String::new()
                };
                format!(
                    "Đã xoá {removed} thư mục phiên{}.{kept}",
                    if all { " (cả phiên này)" } else { "" }
                )
            } else {
                let usage = pad.usage();
                let size =
                    |s: TreeSize| format!("{}{}", if s.partial { "hơn " } else { "" }, format_size(s.bytes));
                let prune = if days > 0 {
                    format!(
                        "Phiên không đụng tới quá {days} ngày được xoá khi mở OpenTrading (scratchpad.keepDays)."
                    )
                } else {
                    "Không tự xoá phiên cũ (scratchpad.keepDays = 0).".into()
                };
                [
                    format!(
                        "Thư mục tạm của phiên: {}",
                        pad.dir()
                            .map_or_else(|| "(chưa có phiên)".into(), |d| d.display().to_string())
                    ),
                    format!(
                        "Phiên này: {} · {} file",
                        size(usage.session),
                        usage.session.files
                    ),
                    format!(
                        "Cả dự án: {} · {} phiên ({})",
                        size(usage.project),
                        usage.sessions,
                        pad.project.display()
                    ),
                    format!(
                        "{prune} /scratch clear xoá các phiên khác, /scratch clear all xoá cả phiên này."
                    ),
                ]
                .join("\n")
            };
            ui.tell(move |app| app.info(text));
        });
    }

    /// Stops everything; the loop then waits a moment for it to be saved.
    pub fn quit(&mut self) {
        if self.leaving {
            return;
        }
        self.leaving = true;
        self.close();
        self.cancel.cancel();
        // Runs first: cut as stopped, they start no new agent while theirs stop.
        self.rt.desk.stop_all();
        self.rt.subagents.stop_all();
    }
}
