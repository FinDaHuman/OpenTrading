//! Ultradesk runs of this session: a run's card and agents, one agent, and pause, stop, resume. Those keys
//! come with ctrl, as the lists filter while one types.

use super::agents::view_body;
use super::{Flow, Pane, Panel, Scroll};
use crate::app::App;
use crate::chat::{playbook_name, status_text};
use crate::ui::clock::elapsed;
use crate::ui::key::Key;
use crate::ui::picker::{Item, Picked, Picker};
use crate::ui::text::truncate;
use crate::ui::theme::{self, fg};
use ot_core::desk::journal::{Recorded, is_unfinished, recorded_runs};
use ot_core::desk::{AgentStatus, Cut, DeskAgent, RunStatus, RunView};
use ot_core::subagents::result::short_tokens;
use ot_llm::retry::group_digits;
use ratatui::style::Color;
use ratatui::text::Line;

pub struct DeskPane {
    runs: Picker<String>,
    /// Those of an earlier time this session was open: enough to resume them.
    recorded: Vec<Recorded>,
    open: Option<String>,
    agents: Picker<usize>,
    agent: Option<(usize, Scroll)>,
}

fn state(status: AgentStatus) -> (&'static str, Color, &'static str) {
    match status {
        AgentStatus::Queued => ("◌", theme::TX3, "chờ"),
        AgentStatus::Running => ("✻", theme::ACCENT, "đang chạy"),
        AgentStatus::Done => ("✓", theme::TANG, "xong"),
        AgentStatus::Cached => ("↺", theme::ACCENT, "từ journal"),
        AgentStatus::Failed => ("✘", theme::GIAM, "lỗi"),
        AgentStatus::Skipped => ("○", theme::TX3, "bỏ qua"),
    }
}

/// "6 agent · 21 request · 48k token · 1m 12s".
fn stats(run: &RunView, app: &App) -> String {
    let (c, now) = (crate::chat::so_far(run, &app.agents), app.now());
    let cached = if c.cached > 0 {
        format!(" (+{} từ journal)", c.cached)
    } else {
        String::new()
    };
    let took = elapsed(run.ended_at.unwrap_or(now) - run.created_at);
    format!(
        "{} agent{cached} · {} request · {} token · {took}",
        c.agents,
        group_digits(f64::from(c.requests)),
        short_tokens(c.tokens.total())
    )
}

impl App {
    pub fn resume_run(&mut self, id: &str) {
        let caller = std::sync::Arc::new(ot_core::tools::def::Caller {
            conversation: Some(self.session.id.clone()),
            ..Default::default()
        });
        match self.rt.desk.resume(id, caller) {
            Ok(_) => self.done(format!("Đang chạy tiếp run {id}")),
            Err(error) => self.fail(error),
        }
    }

    pub fn desk_command(&mut self, args: &str) {
        let mut words = args.split_whitespace();
        match (words.next(), words.next()) {
            (None, _) | (Some("resume"), None) => DeskPane::open(self, None),
            (Some("on"), _) => {
                self.desk_on = true;
                self.done("Ultradesk bật cho cả phiên: yêu cầu nghiên cứu lớn có thể chạy playbook (vẫn duyệt trước khi chạy)");
            }
            (Some("off"), _) => {
                self.desk_on = false;
                self.done("Đã tắt ultradesk cho phiên này");
            }
            (Some("resume"), Some(id)) => self.resume_run(id),
            _ => self.fail("Dùng: /desk, /desk on, /desk off, /desk resume <run>"),
        }
    }
}

impl DeskPane {
    pub fn open(app: &mut App, run: Option<String>) {
        let one = || app.runs.keys().next().filter(|_| app.runs.len() == 1).cloned();
        let open = run.or_else(one);
        app.open(Self {
            runs: Picker::new(Vec::new()),
            recorded: Vec::new(),
            open,
            agents: Picker::new(Vec::new()),
            agent: None,
        });
        let (dir, ui) = (app.session.dir(), app.ui.clone());
        tokio::task::spawn_blocking(move || {
            let recorded = recorded_runs(&dir);
            ui.tell(move |app| {
                if let Some(pane) = app.pane_as::<Self>() {
                    pane.recorded = recorded;
                }
            });
        });
    }

    fn agent_item(app: &App, run: &RunView, i: usize) -> Item<usize> {
        let agent: &DeskAgent = &run.agents[i];
        let (mark, color, word) = state(agent.status);
        let live = agent.agent_id.as_ref().and_then(|id| app.agents.get(id));
        let running = agent.status == AgentStatus::Running;
        let doing = live
            .filter(|_| running)
            .and_then(|v| v.tools.last())
            .map_or_else(|| word.to_owned(), |t| t.label.clone());
        let mut hint = vec![doing];
        if agent.requests > 0 {
            hint.push(format!("{} req", agent.requests));
        }
        hint.extend(live.and_then(|v| Some(elapsed(v.ended_at.unwrap_or(app.now()) - v.started_at?))));
        let out = live.map_or(agent.tokens.output, |v| v.tokens.output);
        if out > 0 {
            hint.push(format!("↓{}", short_tokens(out)));
        }
        if !agent.data_gaps.is_empty() {
            hint.push(format!("! {} nguồn lỗi", agent.data_gaps.len()));
        }
        hint.extend(agent.error.as_ref().map(|e| truncate(e, 40)));
        Item::new(format!("{} · {}", agent.kind, truncate(&agent.label, 40)), i)
            .hint(hint.join(" · "))
            .marked(mark, color)
            .group(&agent.phase)
    }

    fn run_key(&self, app: &mut App, key: &Key) -> bool {
        let id = self.open.clone().or_else(|| self.runs.current().cloned());
        let Some(id) = id.filter(|_| matches!(key.name.as_str(), "ctrl+p" | "ctrl+x" | "ctrl+r")) else {
            return false;
        };
        let live = app.runs.get(&id).map(|r| r.status);
        match (key.name.as_str(), live) {
            ("ctrl+p", Some(RunStatus::Paused)) => {
                app.rt.desk.pause(&id, false);
            }
            ("ctrl+p", Some(RunStatus::Running)) => {
                app.rt.desk.pause(&id, true);
            }
            ("ctrl+x", Some(status)) if status.is_live() && app.rt.desk.stop(&id) => {
                app.done(format!("Đã dừng run {id}"))
            }
            ("ctrl+r", status) if status.is_none_or(|s| !s.is_live() && s != RunStatus::Done) => {
                app.resume_run(&id)
            }
            _ => {}
        }
        true
    }
}

impl Pane for DeskPane {
    fn refresh(&mut self, app: &App) {
        let mut items: Vec<(bool, i64, Item<String>)> = Vec::new();
        for run in app.runs.values() {
            let live = run.status.is_live();
            let cut = run
                .cut
                .filter(|c| *c != Cut::Stop)
                .map(|c| format!(" ({})", c.as_str()))
                .unwrap_or_default();
            let (mark, color) = match run.status {
                RunStatus::Done => ("●", theme::ACCENT),
                _ if live => ("◆", theme::ACCENT),
                _ => ("△", theme::THAM),
            };
            let item = Item::new(
                format!("{} · {}", playbook_name(&run.playbook), run.id),
                run.id.clone(),
            )
            .hint(format!("{}{cut} · {}", status_text(run.status), stats(run, app)))
            .marked(mark, color)
            .group(if live { "Đang chạy" } else { "Đã xong" });
            items.push((live, run.created_at, item));
        }
        for run in self.recorded.iter().filter(|r| !app.runs.contains_key(&r.id)) {
            let at = run
                .created_at
                .parse::<jiff::Timestamp>()
                .map_or(0, |t| t.as_millisecond());
            let word = if is_unfinished(&run.status) {
                "chưa xong · ctrl+r chạy tiếp"
            } else {
                "xong"
            };
            let hint = format!(
                "{word} · {} agent · {} request",
                run.counters.agents, run.counters.requests
            );
            items.push((
                false,
                at,
                Item::new(
                    format!("{} · {}", playbook_name(&run.playbook), run.id),
                    run.id.clone(),
                )
                .hint(hint)
                .mark("△")
                .group("Lần mở trước"),
            ));
        }
        items.sort_by_key(|(live, at, _)| (!live, -at));
        self.runs.set(items.into_iter().map(|i| i.2).collect());
        if let Some(run) = self.open.as_ref().and_then(|id| app.runs.get(id)) {
            let place = |i: &usize| {
                run.phases
                    .iter()
                    .position(|p| p.title == run.agents[*i].phase)
                    .unwrap_or(usize::MAX)
            };
            let mut order: Vec<usize> = (0..run.agents.len()).collect();
            order.sort_by_key(place);
            self.agents
                .set(order.into_iter().map(|i| Self::agent_item(app, run, i)).collect());
        }
    }

    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        if let Some((_, scroll)) = &self.agent {
            if !scroll.key(key) && key.is("esc") {
                self.agent = None;
            }
            return Flow::Stay;
        }
        if self.run_key(app, key) {
            return Flow::Stay;
        }
        if key.is("esc") {
            if self.open.is_some() && app.runs.len() + self.recorded.len() > 1 {
                self.open = None;
                return Flow::Stay;
            }
            return Flow::Close;
        }
        if self.open.is_none() {
            if let Picked::Chosen(id) = self.runs.key(key) {
                self.open = Some(id);
            }
        } else if let Picked::Chosen(i) = self.agents.key(key) {
            self.agent = Some((i, Scroll::default()));
        }
        Flow::Stay
    }

    fn draw(&self, app: &App, (cells, rows): (usize, usize)) -> Panel {
        let now = app.now();
        let Some(id) = &self.open else {
            let mut panel = Panel::new(
                "Ultradesk",
                "enter xem · ctrl+p tạm dừng · ctrl+x dừng · ctrl+r chạy tiếp · esc đóng",
            )
            .accent(theme::ACCENT);
            if self.runs.is_empty() {
                panel.text(
                    "Chưa có run ultradesk nào trong phiên này. Gõ ultradesk trong câu hỏi, hoặc /desk on.",
                    cells,
                    fg(theme::TX3),
                );
            } else {
                panel.list(self.runs.draw(cells, rows.saturating_sub(2).min(12)));
            }
            return panel;
        };
        let Some(run) = app.runs.get(id) else {
            let mut panel = Panel::new(
                format!("Ultradesk · {id}"),
                "ctrl+r chạy tiếp từ journal · esc quay lại",
            )
            .accent(theme::ACCENT);
            if let Some(run) = self.recorded.iter().find(|r| r.id == *id) {
                let text = format!(
                    "{} · {} · {} agent · {} request. Run của lần mở trước; ctrl+r để chạy tiếp từ journal.",
                    run.playbook, run.status, run.counters.agents, run.counters.requests
                );
                panel.text(&text, cells, fg(theme::TX2));
            }
            return panel;
        };
        if let Some((agent, scroll)) = self
            .agent
            .as_ref()
            .and_then(|(i, s)| Some((run.agents.get(*i)?, s)))
        {
            let (_, color, word) = state(agent.status);
            let mut panel = Panel::new(
                format!("{} · {}", agent.kind, truncate(&agent.label, 50)),
                "↑↓ cuộn · esc quay lại",
            )
            .accent(color);
            let live = agent.agent_id.as_ref().and_then(|id| app.agents.get(id));
            let took = live
                .and_then(|v| {
                    Some(format!(
                        " · {}",
                        elapsed(v.ended_at.unwrap_or(now) - v.started_at?)
                    ))
                })
                .unwrap_or_default();
            let text = format!(
                "{} · {word} · {} request · {} token{took}",
                agent.phase,
                agent.requests,
                short_tokens(agent.tokens.total())
            );
            panel.text(&text, cells, fg(theme::TX3));
            if let Some(error) = &agent.error {
                panel.text(&format!("Lỗi: {error}"), cells, fg(theme::GIAM));
            }
            if !agent.data_gaps.is_empty() {
                let text = format!(
                    "! {} nguồn lỗi, câu trả lời của agent thiếu dữ liệu từ: {}",
                    agent.data_gaps.len(),
                    agent.data_gaps.join(", ")
                );
                panel.text(&text, cells, fg(theme::THAM));
            }
            if let Some(view) = live {
                view_body(&mut panel, view, cells);
            }
            scroll.apply(&mut panel, rows);
            return panel;
        }
        let keys = match run.status {
            RunStatus::Running => "ctrl+p tạm dừng · ctrl+x dừng · ",
            RunStatus::Paused => "ctrl+p chạy tiếp · ctrl+x dừng · ",
            RunStatus::Done => "",
            _ => "ctrl+r chạy tiếp · ",
        };
        let mut panel = Panel::new(
            format!("{} · {id}", playbook_name(&run.playbook)),
            format!("↑↓ chọn agent · enter xem · {keys}esc"),
        )
        .accent(theme::ACCENT);
        panel.right = stats(run, app);
        if let Some(log) = run.logs.last() {
            panel.text(log, cells, fg(theme::TX3));
        }
        if let Some(error) = &run.error {
            panel.text(&format!("Lỗi: {error}"), cells, fg(theme::GIAM));
        }
        if !panel.body.is_empty() {
            panel.blank();
        }
        if run.agents.is_empty() {
            panel.line(Line::styled("Chưa có agent nào bắt đầu.", fg(theme::TX3)));
        } else {
            let left = rows.saturating_sub(panel.body.len() + 2).max(4);
            panel.list(self.agents.draw(cells, left));
        }
        panel
    }
}
