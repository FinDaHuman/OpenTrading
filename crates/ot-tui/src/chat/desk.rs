//! An ultradesk run as a card: how far it is, each phase, and what its agents do right now.

use super::agents::doing;
use crate::ui::bar::progress;
use crate::ui::clock::{elapsed, spinner};
use crate::ui::text::{pad, truncate, width};
use crate::ui::theme::{self, bold, fg};
use indexmap::IndexMap;
use ot_core::desk::{AgentStatus, Counters, Cut, DeskAgent, Playbook, RunStatus, RunView};
use ot_core::subagents::result::short_tokens;
use ot_core::subagents::{Status, View};
use ot_llm::retry::group_digits;
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use std::sync::Arc;

/// The run a `desk_run` result started.
pub fn run_id_of(output: &str) -> Option<&str> {
    ot_base::re!(r"\bdk-[A-Za-z0-9]+")
        .find(output)
        .map(|m| m.as_str())
}

pub fn status_text(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Running => "đang chạy",
        RunStatus::Paused => "tạm dừng",
        RunStatus::Done => "xong",
        RunStatus::Partial => "xong một phần",
        RunStatus::Failed => "lỗi",
        RunStatus::Stopped => "đã dừng",
    }
}

fn status_color(status: RunStatus) -> Color {
    match status {
        RunStatus::Running => theme::THAM,
        RunStatus::Done => theme::TANG,
        RunStatus::Failed => theme::GIAM,
        _ => theme::TX2,
    }
}

fn cut_text(run: &RunView) -> String {
    run.cut
        .filter(|c| *c != Cut::Stop)
        .map(|c| format!(" ({})", c.as_str()))
        .unwrap_or_default()
}

/// The run's numbers, with those of the agents still at work: the run itself counts an agent once it ended.
pub fn so_far(run: &RunView, agents: &IndexMap<String, View>) -> Counters {
    let mut sum = run.counters;
    let working = run.agents.iter().filter(|a| a.status == AgentStatus::Running);
    for view in working.filter_map(|a| agents.get(a.agent_id.as_ref()?)) {
        sum.requests += view.requests;
        sum.tokens.input += view.tokens.input;
        sum.tokens.output += view.tokens.output;
    }
    sum
}

pub fn run_summary(run: &RunView, now: i64) -> String {
    let c = &run.counters;
    format!(
        "ultradesk {} · {}{} · {} agent · {} request · {} token · {}",
        run.playbook,
        status_text(run.status),
        cut_text(run),
        c.agents,
        group_digits(f64::from(c.requests)),
        short_tokens(c.tokens.total()),
        elapsed(run.ended_at.unwrap_or(now) - run.created_at)
    )
}

fn is_over(agent: &DeskAgent) -> bool {
    !matches!(agent.status, AgentStatus::Queued | AgentStatus::Running)
}

pub struct Card<'a> {
    pub run: &'a RunView,
    pub agents: &'a IndexMap<String, View>,
    pub playbooks: &'a [Arc<dyn Playbook>],
    /// Agents shown at most.
    pub rows: usize,
    pub now: i64,
    pub footer: Option<String>,
}

type Spans = Vec<Span<'static>>;

impl Card<'_> {
    fn playbook(&self) -> Option<&Arc<dyn Playbook>> {
        self.playbooks.iter().find(|p| p.meta().name == self.run.playbook)
    }

    /// As many as the playbook expects at this size, never fewer than have started.
    fn planned(&self) -> u32 {
        let started: u32 = self.run.phases.iter().map(|p| p.total).sum();
        let expected = self
            .playbook()
            .filter(|_| self.run.status.is_live())
            .map_or(0, |p| p.estimate(&self.run.args, self.run.size).agents);
        started.max(expected).max(1)
    }

    fn live(&self, agent: &DeskAgent) -> Option<&View> {
        self.agents.get(agent.agent_id.as_ref()?)
    }

    fn span_of(&self, phase: &str) -> Option<i64> {
        let views: Vec<&View> = self
            .run
            .agents
            .iter()
            .filter(|a| a.phase == phase)
            .filter_map(|a| self.live(a))
            .collect();
        let start = views.iter().filter_map(|v| v.started_at).min()?;
        let end = if views.iter().any(|v| v.status == Status::Running) {
            self.now
        } else {
            views.iter().filter_map(|v| v.ended_at).max()?
        };
        Some(end - start)
    }

    /// Those at work, the ones waiting, then what has just ended.
    fn shown(&self) -> (Vec<&DeskAgent>, usize) {
        let of = |status: AgentStatus| self.run.agents.iter().filter(move |a| a.status == status);
        let active: Vec<&DeskAgent> = of(AgentStatus::Running).chain(of(AgentStatus::Queued)).collect();
        let mut over: Vec<(i64, usize, &DeskAgent)> = self
            .run
            .agents
            .iter()
            .enumerate()
            .filter(|(_, a)| is_over(a))
            .map(|(i, a)| (self.live(a).and_then(|v| v.ended_at).unwrap_or(0), i, a))
            .collect();
        over.sort_by_key(|(end, i, _)| std::cmp::Reverse((*end, *i)));
        let mut rows: Vec<&DeskAgent> = active.iter().take(self.rows).copied().collect();
        let left = self.rows - rows.len();
        let extra = if self.run.status.is_live() {
            left.min(2)
        } else {
            left
        };
        rows.extend(over.into_iter().take(extra).map(|o| o.2));
        (rows, active.len().saturating_sub(self.rows))
    }

    fn agent(&self, agent: &DeskAgent, names: usize, cells: usize) -> Spans {
        let live = self.live(agent);
        let running = agent.status == AgentStatus::Running;
        let (glyph, color) = match agent.status {
            AgentStatus::Running => (spinner(self.now), theme::THAM),
            AgentStatus::Queued => ("◌", theme::TX3),
            AgentStatus::Failed => ("✘", theme::GIAM),
            AgentStatus::Cached => ("↺", theme::SAN),
            AgentStatus::Skipped => ("○", theme::TX3),
            AgentStatus::Done => ("✓", theme::TANG),
        };
        let took = live.and_then(|v| Some(elapsed(v.ended_at.unwrap_or(self.now) - v.started_at?)));
        let out = live.map_or(agent.tokens.output, |v| v.tokens.output);
        let out = (out > 0).then(|| format!("↓{}", short_tokens(out)));
        let requests = (agent.requests > 0 && !running).then(|| format!("{} req", agent.requests));
        let (right, right_color) = match agent.status {
            AgentStatus::Queued => {
                let busy = self
                    .run
                    .agents
                    .iter()
                    .filter(|a| a.status == AgentStatus::Running)
                    .count();
                (format!("chờ lượt · {busy} đang chạy"), theme::TX3)
            }
            AgentStatus::Cached => ("từ journal".into(), theme::TX3),
            AgentStatus::Failed => {
                let why = truncate(agent.error.as_deref().unwrap_or_default(), 30);
                (
                    ["lỗi".to_owned(), why]
                        .into_iter()
                        .chain(took)
                        .filter(|p| !p.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                    theme::GIAM,
                )
            }
            _ => match live.and_then(|v| v.retry.as_ref()) {
                Some(retry) => (
                    format!(
                        "△ thử lại sau {}s",
                        ((retry.until - self.now as f64) / 1000.0).ceil().max(0.0)
                    ),
                    theme::THAM,
                ),
                None => (
                    requests
                        .into_iter()
                        .chain(took)
                        .chain(out)
                        .collect::<Vec<_>>()
                        .join(" · "),
                    theme::TX3,
                ),
            },
        };
        let doing = live
            .filter(|_| running)
            .and_then(doing)
            .map(|d| format!(" · {d}"))
            .unwrap_or_default();
        let room = cells.saturating_sub(4 + names + width(&right) + 2).max(8);
        vec![
            Span::styled(format!("{glyph} "), fg(color)),
            Span::styled(
                pad(&agent.kind, names),
                if running { bold(theme::TX) } else { fg(theme::TX2) },
            ),
            Span::styled(
                format!("  {}", pad(&format!("{}{doing}", agent.label), room)),
                fg(if running { theme::TX2 } else { theme::TX3 }),
            ),
            Span::styled(format!("  {right}"), fg(right_color)),
        ]
    }

    fn body(&self, cells: usize) -> Vec<Spans> {
        let run = self.run;
        let mut out: Vec<Spans> = Vec::new();
        let summary = self
            .playbook()
            .map(|p| p.summarize(&run.args))
            .unwrap_or_default();
        let effort = run
            .effort
            .map(|e| format!("effort {}", e.as_str()))
            .unwrap_or_default();
        let about = [run.size.as_str().to_owned(), effort, summary]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        out.push(vec![Span::styled(truncate(&about, cells), fg(theme::TX3))]);
        let (over, planned) = (run.agents.iter().filter(|a| is_over(a)).count(), self.planned());
        let share = f64::from(over as u32) / f64::from(planned);
        let mut line = progress(
            over as f64,
            f64::from(planned),
            (cells.saturating_sub(28)).clamp(10, 48),
            &theme::BRAND,
        );
        line.push(Span::styled(
            format!("  {over}/{planned} agent · {}%", (share * 100.0).round()),
            bold(theme::TX2),
        ));
        out.extend([Vec::new(), line]);
        let names = run
            .phases
            .iter()
            .map(|p| width(&p.title))
            .max()
            .unwrap_or(6)
            .clamp(6, 16);
        for phase in &run.phases {
            let active = phase.total > 0 && phase.done + phase.failed < phase.total;
            let works = run.status == RunStatus::Running
                && run
                    .agents
                    .iter()
                    .any(|a| a.phase == phase.title && a.status == AgentStatus::Running);
            let (glyph, color) = if phase.total == 0 {
                ("○", theme::TX3)
            } else if active {
                (if works { spinner(self.now) } else { "◌" }, theme::THAM)
            } else if phase.failed > 0 {
                ("△", theme::THAM)
            } else {
                ("✓", theme::TANG)
            };
            let name = if active {
                bold(theme::TX)
            } else {
                fg(if phase.total == 0 { theme::TX3 } else { theme::TX2 })
            };
            let failed = if phase.failed > 0 {
                format!(" · {} lỗi", phase.failed)
            } else {
                String::new()
            };
            let took = self
                .span_of(&phase.title)
                .filter(|_| !active)
                .map(|ms| format!(" · {}", elapsed(ms)))
                .unwrap_or_default();
            let mut line = vec![
                Span::styled(format!("{glyph} "), fg(color)),
                Span::styled(pad(&phase.title, names), name),
                Span::raw("  "),
            ];
            let stops: &[Color] = if phase.failed > 0 {
                &[theme::THAM, theme::THAM]
            } else {
                &theme::BRAND
            };
            line.extend(progress(
                f64::from(phase.done + phase.failed),
                f64::from(phase.total.max(1)),
                10,
                stops,
            ));
            line.push(Span::styled(
                format!("  {}/{}{failed}{took}", phase.done, phase.total),
                fg(theme::TX3),
            ));
            out.push(line);
        }
        let (rows, hidden) = self.shown();
        if !rows.is_empty() {
            out.push(Vec::new());
            let names = run
                .agents
                .iter()
                .map(|a| width(&a.kind))
                .max()
                .unwrap_or(4)
                .clamp(4, 12);
            out.extend(rows.into_iter().map(|a| self.agent(a, names, cells)));
        }
        if hidden > 0 {
            out.push(vec![Span::styled(
                format!("  … +{hidden} agent đang chạy/chờ"),
                fg(theme::TX3),
            )]);
        }
        out.extend(
            run.logs
                .last()
                .map(|l| vec![Span::styled(truncate(&format!("» {l}"), cells), fg(theme::TX3))]),
        );
        if let Some(error) = &run.error {
            out.extend(
                crate::ui::text::paragraph(&format!("Lỗi: {error}"), cells, fg(theme::GIAM))
                    .into_iter()
                    .map(|l| l.spans),
            );
        }
        out
    }

    pub fn draw(&self, cells: usize) -> Vec<Line<'static>> {
        let run = self.run;
        let cells = cells.clamp(34, 110);
        let live = run.status.is_live();
        let glyph = match run.status {
            RunStatus::Running => spinner(self.now),
            RunStatus::Done => "✓",
            RunStatus::Paused => "‖",
            _ => "△",
        };
        let state = format!(
            "{glyph} {}{} · {} ",
            status_text(run.status),
            cut_text(run),
            elapsed(run.ended_at.unwrap_or(self.now) - run.created_at)
        );
        let edge = |i: usize| {
            let t = i as f64 / cells as f64;
            fg(match run.status {
                // Light runs round a card at work.
                RunStatus::Running => theme::mix(
                    theme::RULE,
                    theme::around(&theme::WORK, t + self.now as f64 / 4000.0),
                    0.75,
                ),
                RunStatus::Done => theme::mix(theme::TANG, theme::RULE, t),
                _ => theme::mix(theme::THAM, theme::RULE, t),
            })
        };
        let name = truncate(
            &format!(" ◆ ultradesk · {} · {} ", run.playbook, run.id),
            cells.saturating_sub(width(&state) + 8),
        );
        let gap = cells.saturating_sub(width(&name) + width(&state) + 5);
        let mut head = vec![Span::styled("╭─", edge(0)), Span::styled(name, bold(theme::TRAN))];
        head.extend((0..gap).map(|i| Span::styled("─", edge(cells - gap + i))));
        head.extend([
            Span::raw(" "),
            Span::styled(state, fg(status_color(run.status))),
            Span::styled("─╮", edge(cells)),
        ]);
        let mut out = vec![Line::from(head)];
        for body in self.body(cells - 4) {
            let body = crate::ui::chart::clip(body, cells - 4);
            let used: usize = body.iter().map(Span::width).sum();
            let mut line = vec![Span::styled("│ ", edge(0))];
            line.extend(body);
            line.push(Span::raw(" ".repeat((cells - 4).saturating_sub(used) + 1)));
            line.push(Span::styled("│", edge(cells)));
            out.push(Line::from(line));
        }
        let c = so_far(run, self.agents);
        let footer = self.footer.clone().unwrap_or_else(|| {
            let keys = if live {
                " (ctrl+p tạm dừng · ctrl+x dừng)"
            } else {
                ""
            };
            format!(
                "{} request · ↑{} ↓{} token · /desk chi tiết{keys}",
                group_digits(f64::from(c.requests)),
                short_tokens(c.tokens.input),
                short_tokens(c.tokens.output)
            )
        });
        let footer = format!(" {} ", truncate(&footer, cells.saturating_sub(6)));
        let rest = cells.saturating_sub(width(&footer) + 3);
        let mut last = vec![Span::styled("╰─", edge(0)), Span::styled(footer, fg(theme::TX3))];
        last.extend((0..rest).map(|i| Span::styled("─", edge(cells - rest + i))));
        last.push(Span::styled("╯", edge(cells)));
        out.push(Line::from(last));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_is_straight_and_counts_who_is_at_work() {
        let agent = DeskAgent {
            label: "thẻ điểm FPT".into(),
            phase: "Thu thập".into(),
            kind: "co-ban".into(),
            status: AgentStatus::Running,
            agent_id: Some("ag-1".into()),
            ..DeskAgent::default()
        };
        let view = View {
            requests: 3,
            ..View::default()
        };
        let mut run = RunView {
            id: "dk-c88ef7".into(),
            playbook: "sang-loc".into(),
            agents: vec![agent],
            ..RunView::default()
        };
        let agents = IndexMap::from([("ag-1".to_owned(), view)]);
        for status in [
            RunStatus::Running,
            RunStatus::Paused,
            RunStatus::Done,
            RunStatus::Failed,
        ] {
            run.status = status;
            let card = Card {
                run: &run,
                agents: &agents,
                playbooks: &[],
                rows: 4,
                now: 8000,
                footer: None,
            };
            let lines = card.draw(80);
            for line in &lines {
                assert_eq!(line.width(), 80, "{line}");
            }
            assert!(lines.last().is_some_and(|l| l.to_string().contains("3 request")));
        }
    }
}
