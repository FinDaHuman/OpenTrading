//! Subagents: the types there are, and those of this session. And the skills.

use super::{Flow, Pane, Panel, Scroll, label_value};
use crate::app::App;
use crate::ui::clock::elapsed;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::text::truncate;
use crate::ui::theme::{self, bold, fg};
use ot_core::skills::loader::Problem;
use ot_core::skills::schema::{Activation, Source};
use ot_core::subagents::result::short_tokens;
use ot_core::subagents::{AgentType, Status, View, child_tools};
use ratatui::style::Color;
use ratatui::text::Line;
use std::collections::HashMap;

fn source(source: Source) -> &'static str {
    match source {
        Source::Bundled => "Có sẵn",
        Source::User => "Người dùng",
        Source::Project => "Dự án",
    }
}

fn problems(panel: &mut Panel, app: &App, kind: &str, cells: usize) {
    let own: Vec<&Problem> = app
        .problems
        .iter()
        .filter(|p| p.file.components().any(|c| c.as_os_str() == kind))
        .collect();
    if own.is_empty() {
        return;
    }
    panel.foot.push(Line::styled(
        format!("Lỗi file ({}):", own.len()),
        fg(theme::GIAM),
    ));
    for problem in own.iter().take(4) {
        panel.foot.extend(crate::ui::text::paragraph(
            &format!("  {}: {}", problem.file.display(), problem.error),
            cells,
            fg(theme::TX3),
        ));
    }
}

fn left_out(panel: &mut Panel, count: usize, what: &str, cells: usize) {
    if count > 0 {
        let text = format!(
            "{count} {what} của thư mục (.opentrading) chưa nạp. Thư mục chưa được tin cậy; mở lại OpenTrading ở đây để được hỏi lại."
        );
        panel
            .foot
            .extend(crate::ui::text::paragraph(&text, cells, fg(theme::THAM)));
    }
}

// ---- types

pub struct AgentsPane {
    list: Picker<String>,
    open: Option<(String, Scroll)>,
    made: bool,
}

impl AgentsPane {
    pub fn new() -> Self {
        Self {
            list: Picker::new(Vec::new()),
            open: None,
            made: false,
        }
    }
}

fn model_of(app: &App, agent: &AgentType) -> String {
    match (&agent.provider, &agent.model) {
        (Some(p), Some(m)) => format!("{} · {m}", app.provider_name(p)),
        (None, Some(m)) => m.clone(),
        (Some(p), None) => app.provider_name(p),
        _ => "model mặc định".into(),
    }
}

/// Why a type's own model would not be used: the run then takes the session's.
fn model_problem(app: &App, agent: &AgentType) -> Option<String> {
    let model = agent.model.as_ref()?;
    let provider = agent.provider.as_ref().or(app.provider.as_ref());
    let Some(provider) = provider.filter(|p| app.connected.contains(p)) else {
        return Some(format!(
            "provider \"{}\" chưa kết nối",
            provider.map_or("?", String::as_str)
        ));
    };
    let known = app.catalog.get(provider)?.models.get(model);
    match known {
        None => Some(format!(
            "không có model \"{model}\" ở {}",
            app.provider_name(provider)
        )),
        Some(m) if m.tool_call == Some(false) => Some(format!("model \"{model}\" không gọi được tool")),
        _ => None,
    }
}

impl Pane for AgentsPane {
    fn refresh(&mut self, app: &App) {
        if self.made {
            return;
        }
        self.made = true;
        let agents = app.rt.subagents.agents();
        let mut sorted: Vec<&AgentType> = agents.iter().collect();
        sorted.sort_by_key(|a| match a.source {
            Source::Bundled => 0,
            Source::User => 1,
            Source::Project => 2,
        });
        let item = |a: &&AgentType| {
            let over = a
                .overrides
                .map(|o| format!("ghi đè {} · ", source(o).to_lowercase()))
                .unwrap_or_default();
            let bad = if model_problem(app, a).is_some() {
                " (△ không dùng được)"
            } else {
                ""
            };
            let hint = format!(
                "{over}{}{bad} · tool: {} · {} bước · {}",
                model_of(app, a),
                a.tool_summary(false),
                a.max_steps.unwrap_or(8),
                a.description
            );
            Item::new(&a.name, a.name.clone())
                .hint(hint)
                .mark("●")
                .group(source(a.source))
        };
        self.list.set(sorted.iter().map(item).collect());
    }

    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if let Some((_, scroll)) = &self.open {
            if !scroll.key(key) && key.is("esc") {
                self.open = None;
            }
            return Flow::Stay;
        }
        match key.name.as_str() {
            "esc" => return Flow::Close,
            "ctrl+r" => {
                app.reload();
                self.made = false;
                app.done(format!(
                    "Đã nạp lại {} loại subagent.",
                    app.rt.subagents.agents().len()
                ));
                return Flow::Stay;
            }
            _ => {}
        }
        if let Picked::Chosen(name) = self.list.key(key) {
            self.open = Some((name, Scroll::default()));
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        self.list.paste(text);
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        if let Some((agent, scroll)) = self
            .open
            .as_ref()
            .and_then(|(n, s)| Some((app.rt.subagents.agent_type(n)?, s)))
        {
            let mut panel = Panel::new(format!("Subagent · {}", agent.name), "↑↓ cuộn · esc quay lại");
            panel.text(&agent.description, cells, fg(theme::TX));
            panel.blank();
            let mut row =
                |label: &str, value: &str| panel.body.extend(label_value(label, value, cells, theme::TX2));
            let over = agent
                .overrides
                .map(|o| format!(" (ghi đè bản {})", source(o).to_lowercase()))
                .unwrap_or_default();
            row("Nguồn", &format!("{}{over}", source(agent.source)));
            row("File", &agent.file.display().to_string());
            row(
                "Model",
                &format!(
                    "{} · tối đa {} bước",
                    model_of(app, &agent),
                    agent.max_steps.unwrap_or(8)
                ),
            );
            if let Some(why) = model_problem(app, &agent) {
                row(
                    "",
                    &format!("△ {why}: subagent loại này sẽ dùng model của phiên."),
                );
            }
            row("Tool khai báo", &agent.tool_summary(false));
            let all = app.rt.registry.list();
            let tools: Vec<String> = child_tools(all.clone(), Some(&agent), false)
                .into_iter()
                .map(|t| {
                    if all.iter().any(|a| std::sync::Arc::ptr_eq(a, &t)) {
                        t.name.clone()
                    } else {
                        format!("{} (chỉ tính toán)", t.name)
                    }
                })
                .collect();
            let names = if tools.is_empty() {
                "không có — subagent loại này sẽ không chạy được".into()
            } else {
                tools.join(", ")
            };
            row(&format!("Tool có ({})", tools.len()), &names);
            if !agent.body.is_empty() {
                panel.blank();
                panel.line(Line::styled("Chỉ dẫn riêng", bold(theme::THAM)));
                panel.text(&agent.body, cells, fg(theme::TX3));
            }
            scroll.apply(&mut panel, rows);
            return panel;
        }
        let mut panel = Panel::new(
            format!("Subagent · {} loại", app.rt.subagents.agents().len()),
            "enter xem chi tiết · ctrl+r nạp lại · esc đóng",
        );
        panel.list(self.list.draw(cells, rows.saturating_sub(7).clamp(4, 12)));
        let text = "Thêm loại mới: file .opentrading/agents/<tên>.md (dự án) hoặc ~/.opentrading/agents/<tên>.md, frontmatter name, description, tools, model, maxSteps; phần thân là chỉ dẫn riêng.";
        panel.foot = crate::ui::text::paragraph(text, cells, fg(theme::TX3));
        left_out(
            &mut panel,
            app.left_out.as_ref().map_or(0, |l| l.agents),
            "agent",
            cells,
        );
        problems(&mut panel, app, "agents", cells);
        panel
    }
}

// ---- this session's

pub struct TasksPane {
    list: Picker<String>,
    open: Option<(String, Scroll)>,
    /// Agents of an earlier run of this session, read from its folder.
    stored: Vec<View>,
}

fn state(status: Status) -> (&'static str, Color) {
    match status {
        Status::Queued => ("chờ slot", theme::TX3),
        Status::Running => ("đang chạy", theme::THAM),
        Status::Completed => ("xong", theme::TANG),
        Status::Failed => ("lỗi", theme::GIAM),
        Status::Stopped => ("đã dừng", theme::TX3),
    }
}

fn stats(view: &View, now: i64) -> String {
    let back = if view.background { " · nền" } else { "" };
    let took = elapsed(view.ended_at.unwrap_or(now) - view.started_at.unwrap_or(view.created_at));
    format!(
        "{}{back} · {} tool · {} token · {took} · {}",
        state(view.status).0,
        view.tool_count,
        short_tokens(view.tokens.total()),
        view.id
    )
}

impl TasksPane {
    pub fn open(app: &mut App, agent: Option<String>) {
        app.open(Self {
            list: Picker::new(Vec::new()),
            open: agent.map(|id| (id, Scroll::default())),
            stored: Vec::new(),
        });
        let (dir, ui) = (app.session.dir(), app.ui.clone());
        tokio::task::spawn_blocking(move || {
            let stored = ot_core::subagents::stored_views(&dir);
            ui.tell(move |app| {
                if let Some(pane) = app.pane_as::<Self>() {
                    pane.stored = stored;
                }
            });
        });
    }

    fn views<'a>(&'a self, app: &'a App) -> HashMap<&'a str, &'a View> {
        // Desk agents belong to their run: /desk.
        let live = app.agents.values().filter(|a| a.desk_run.is_none());
        self.stored
            .iter()
            .chain(live)
            .map(|v| (v.id.as_str(), v))
            .collect()
    }
}

impl Pane for TasksPane {
    fn refresh(&mut self, app: &App) {
        let now = app.now();
        let views = self.views(app);
        let mut sorted: Vec<&View> = views.into_values().collect();
        sorted.sort_by_key(|v| (!v.status.is_active(), -v.created_at));
        let item = |v: &&View| {
            let (mark, color) = match v.status {
                Status::Completed => ("●", theme::TANG),
                s if s.is_active() => ("◆", theme::THAM),
                _ => ("✘", theme::GIAM),
            };
            let group = if v.status.is_active() {
                "Đang chạy"
            } else {
                "Đã xong"
            };
            Item::new(
                format!("{} ({})", v.kind, truncate(&v.description, 30)),
                v.id.clone(),
            )
            .hint(stats(v, now))
            .marked(mark, color)
            .group(group)
        };
        let items = sorted.iter().map(item).collect();
        self.list.set(items);
    }

    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if key.is("ctrl+x") {
            let id = self
                .open
                .as_ref()
                .map(|o| o.0.clone())
                .or_else(|| self.list.current().cloned());
            if let Some(id) = id.filter(|id| app.rt.subagents.stop(id)) {
                app.done(format!("Đã dừng subagent {id}"));
            }
            return Flow::Stay;
        }
        if let Some((_, scroll)) = &self.open {
            if !scroll.key(key) && key.is("esc") {
                self.open = None;
            }
            return Flow::Stay;
        }
        if key.is("esc") {
            return Flow::Close;
        }
        if let Picked::Chosen(id) = self.list.key(key) {
            self.open = Some((id, Scroll::default()));
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        self.list.paste(text);
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        let views = self.views(app);
        if let Some((view, scroll)) = self
            .open
            .as_ref()
            .and_then(|(id, s)| Some((*views.get(id.as_str())?, s)))
        {
            let hint = if view.status.is_active() {
                "↑↓ cuộn · ctrl+x dừng · esc quay lại"
            } else {
                "↑↓ cuộn · esc quay lại"
            };
            let mut panel =
                Panel::new(format!("Subagent · {}", view.kind), hint).accent(state(view.status).1);
            panel.text(&view.description, cells, bold(theme::TX));
            let model = if view.model.is_empty() {
                String::new()
            } else {
                format!(" · {}", view.model)
            };
            panel.text(
                &format!("{}{model}", stats(view, app.now())),
                cells,
                fg(theme::TX3),
            );
            if let Some(error) = &view.error {
                panel.text(&format!("Lỗi: {error}"), cells, fg(theme::GIAM));
            }
            view_body(&mut panel, view, cells);
            if view.prompt.is_empty() {
                panel.blank();
                panel.text(
                    &format!(
                        "Từ phiên trước: chi tiết trong {}",
                        app.session.dir().join("subagents").display()
                    ),
                    cells,
                    fg(theme::TX3),
                );
            }
            scroll.apply(&mut panel, rows);
            return panel;
        }
        let mut panel = Panel::new(
            format!("Subagent của phiên · {}", views.len()),
            "enter xem · ctrl+x dừng subagent đang chạy · esc đóng",
        );
        if views.is_empty() {
            panel.line(Line::styled(
                "Chưa có subagent nào trong phiên này.",
                fg(theme::TX3),
            ));
        } else {
            panel.list(self.list.draw(cells, rows.saturating_sub(2).min(12)));
        }
        panel
    }
}

/// What an agent was asked, what it called, what it found.
pub fn view_body(panel: &mut Panel, view: &View, cells: usize) {
    let head = |panel: &mut Panel, text: String| {
        panel.blank();
        panel.line(Line::styled(text, bold(theme::THAM)));
    };
    if !view.prompt.is_empty() {
        head(panel, "Yêu cầu".into());
        panel.text(&view.prompt, cells, fg(theme::TX2));
    }
    if !view.tools.is_empty() {
        head(panel, format!("Tool ({})", view.tool_count));
        for call in view.tools.iter().rev().take(12).rev() {
            let (mark, color) = match call.ok {
                None => ("…", theme::THAM),
                Some(false) => ("✘", theme::GIAM),
                Some(true) => ("●", theme::TX3),
            };
            let decision = call
                .decision
                .as_ref()
                .map(|d| format!(" · {d}"))
                .unwrap_or_default();
            panel.line(Line::styled(
                truncate(&format!("{mark} {}{decision}", call.label), cells),
                fg(color),
            ));
        }
    }
    if !view.text.is_empty() {
        head(panel, "Kết quả".into());
        panel.text(&view.text, cells, fg(theme::TX2));
    }
}

// ---- skills

pub struct SkillsPane {
    list: Picker<String>,
}

impl App {
    /// Pins a skill for the session: its instructions go with every request until switched off.
    pub fn toggle_skill(&mut self, name: &str) {
        let skills = self.rt.skills();
        match skills.iter().find(|s| s.name == name) {
            None => self.fail(format!("Không có skill \"{name}\". Gõ /skills để xem danh sách.")),
            Some(skill) if skill.activation == Activation::Always => {
                self.say(Default::default(), format!("Skill {name} luôn bật sẵn."))
            }
            Some(_) => {
                let on = !self.sticky.iter().any(|s| s == name);
                if on {
                    self.sticky.push(name.to_owned());
                } else {
                    self.sticky.retain(|s| s != name);
                }
                self.done(format!(
                    "{} skill {name} cho cả phiên",
                    if on { "Đã bật" } else { "Đã tắt" }
                ));
            }
        }
    }
}

impl SkillsPane {
    pub fn new() -> Self {
        Self {
            list: Picker::new(Vec::new()),
        }
    }
}

impl Pane for SkillsPane {
    fn refresh(&mut self, app: &App) {
        let item = |s: &ot_core::skills::schema::Skill| {
            let how = match s.activation {
                Activation::Auto => "model tự chọn",
                Activation::Always => "luôn bật",
                Activation::Manual => "bật tay",
            };
            let on = s.activation == Activation::Always || app.sticky.contains(&s.name);
            Item::new(&s.name, s.name.clone())
                .hint(format!(
                    "{how} · {}",
                    s.match_text.as_ref().unwrap_or(&s.description)
                ))
                .on(on)
                .group(source(s.source))
        };
        self.list.set(app.rt.skills().iter().map(item).collect());
    }

    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if key.is("esc") {
            return Flow::Close;
        }
        if let Picked::Chosen(name) = self.list.key(key) {
            app.toggle_skill(&name);
        }
        Flow::Stay
    }

    fn paste(&mut self, _app: &mut App, text: &str) {
        self.list.paste(text);
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        let mut panel = Panel::new(
            format!("Skill · {}", app.rt.skills().len()),
            "gõ để lọc · enter bật/tắt cho cả phiên · esc đóng",
        );
        if self.list.is_empty() {
            panel.line(Line::styled("Chưa có skill nào.", fg(theme::TX3)));
        } else {
            panel.list(self.list.draw(cells, rows.saturating_sub(4).clamp(4, 14)));
        }
        left_out(
            &mut panel,
            app.left_out.as_ref().map_or(0, |l| l.skills),
            "skill",
            cells,
        );
        problems(&mut panel, app, "skills", cells);
        panel
    }
}
