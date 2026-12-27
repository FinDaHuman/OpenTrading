//! An ultradesk run as a card: how far it is, each phase, and what its agents do right now.

use super::steps;
use crate::ui::Row;
use crate::ui::bar::progress;
use crate::ui::clock::{spinner, spoken};
use crate::ui::text::{pad, truncate, width};
use crate::ui::theme::{self, bold, fg};
use indexmap::IndexMap;
use ot_core::desk::{AgentStatus, Counters, Cut, DeskAgent, Playbook, RunStatus, RunView};
use ot_core::subagents::View;
use ot_core::subagents::result::short_tokens;
use ot_llm::retry::group_digits;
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
        "{} · {}{} · {} agent · {} request · {} token · {}",
        playbook_name(&run.playbook),
        status_text(run.status),
        cut_text(run),
        c.agents,
        group_digits(f64::from(c.requests)),
        short_tokens(c.tokens.total()),
        spoken(run.ended_at.unwrap_or(now) - run.created_at)
    )
}

/// "Cơ bản HPG" for "co-ban HPG".
fn label_of(agent: &DeskAgent) -> String {
    match agent.label.strip_prefix(agent.kind.as_str()) {
        Some(rest) => format!("{}{rest}", agent_name(&agent.kind)),
        None => crate::app::capitalized(&agent.label),
    }
}

fn is_over(agent: &DeskAgent) -> bool {
    !matches!(agent.status, AgentStatus::Queued | AgentStatus::Running)
}

/// Agents done, and as many as the playbook expects at this size, never fewer than have started.
pub fn progress_of(run: &RunView, playbooks: &[Arc<dyn Playbook>]) -> (u32, u32) {
    let started: u32 = run.phases.iter().map(|p| p.total).sum();
    let expected = playbooks
        .iter()
        .find(|p| p.meta().name == run.playbook)
        .filter(|_| run.status.is_live())
        .map_or(0, |p| p.estimate(&run.args, run.size).agents);
    let done = run.phases.iter().map(|p| p.done + p.failed).sum();
    (done, started.max(expected).max(1))
}

/// "Tranh biện", for "tranh-bien".
pub fn playbook_name(id: &str) -> &str {
    match id {
        "sang-loc" => "Sàng lọc",
        "kiem-chung" => "Kiểm chứng",
        "tranh-bien" => "Tranh biện",
        "nganh" => "Phân tích ngành",
        other => other,
    }
}

/// "Cơ bản", for "co-ban".
fn agent_name(kind: &str) -> &str {
    match kind {
        "co-ban" => "Cơ bản",
        "dinh-gia" => "Định giá",
        "tin-tuc" => "Tin tức",
        "ky-thuat" => "Kỹ thuật",
        "tra-cuu" => "Tra cứu",
        "nghien-cuu" => "Nghiên cứu",
        "tong-hop" => "Tổng hợp",
        "vi-mo" => "Vĩ mô",
        "nganh" => "Ngành",
        "phan-bien" => "Phản biện",
        "bull" => "Lạc quan",
        "bear" => "Thận trọng",
        other => other,
    }
}

/// The first thing a report says: its first line that is neither a heading nor a table.
pub(super) fn finding(text: &str) -> Option<String> {
    let plain = |l: &str| {
        l.trim()
            .trim_start_matches(['-', '*', '>', ' '])
            .replace(['*', '`'], "")
    };
    text.lines()
        .map(plain)
        .find(|l| l.chars().count() > 12 && !l.starts_with(['#', '|', '{', '[', '"', '}']))
}

pub struct Card<'a> {
    pub run: &'a RunView,
    pub agents: &'a IndexMap<String, View>,
    pub playbooks: &'a [Arc<dyn Playbook>],
    /// Agents shown at most.
    pub rows: usize,
    pub now: i64,
}

type Spans = Vec<Span<'static>>;

impl Card<'_> {
    fn live(&self, agent: &DeskAgent) -> Option<&View> {
        self.agents.get(agent.agent_id.as_ref()?)
    }

    /// In the order they started; when they do not all fit, those at work and what ended last.
    fn shown(&self) -> (Vec<&DeskAgent>, usize) {
        let all = &self.run.agents;
        if all.len() <= self.rows {
            return (all.iter().collect(), 0);
        }
        let rank = |i: &usize| match all[*i].status {
            AgentStatus::Running => (0, *i as i64),
            _ if is_over(&all[*i]) => (1, -(*i as i64)),
            _ => (2, *i as i64),
        };
        let mut order: Vec<usize> = (0..all.len()).collect();
        order.sort_by_key(rank);
        order.truncate(self.rows);
        order.sort_unstable();
        (
            order.into_iter().map(|i| &all[i]).collect(),
            all.len() - self.rows,
        )
    }

    fn agent(&self, agent: &DeskAgent, names: usize, cells: usize) -> Row {
        let live = self.live(agent);
        let (sign, color) = match agent.status {
            AgentStatus::Running => (spinner(self.now), theme::ACCENT),
            AgentStatus::Queued | AgentStatus::Skipped => ("○", theme::TX3),
            AgentStatus::Failed => ("✘", theme::GIAM),
            AgentStatus::Cached => ("↺", theme::TX3),
            AgentStatus::Done => ("✓", theme::TANG),
        };
        let retry = live
            .and_then(|v| v.retry.as_ref())
            .filter(|_| agent.status == AgentStatus::Running);
        let doing = |v: &View| {
            v.tools
                .iter()
                .rfind(|t| t.ok.is_none())
                .or(v.tools.last())
                .map(|t| steps::doing(&steps::of_label(&t.label)))
        };
        let (about, about_color) = match agent.status {
            AgentStatus::Queued => ("chờ lượt".to_owned(), theme::TX3),
            AgentStatus::Skipped => ("bỏ qua".into(), theme::TX3),
            AgentStatus::Failed => (agent.error.clone().unwrap_or_else(|| "lỗi".into()), theme::GIAM),
            AgentStatus::Running => match retry {
                Some(retry) => {
                    let left = ((retry.until - self.now as f64) / 1000.0).ceil().max(0.0);
                    (format!("thử lại sau {left} giây"), theme::THAM)
                }
                None => (
                    live.and_then(doing).unwrap_or_else(|| "Đang suy luận".into()),
                    theme::TX2,
                ),
            },
            _ if !agent.data_gaps.is_empty() => (
                format!("thiếu dữ liệu từ {} nguồn", agent.data_gaps.len()),
                theme::THAM,
            ),
            _ => (
                live.and_then(|v| finding(&v.text))
                    .unwrap_or_else(|| agent_name(&agent.kind).to_owned()),
                theme::TX2,
            ),
        };
        let requests = live.map_or(agent.requests, |v| v.requests.max(agent.requests));
        let requests = (requests > 0).then(|| format!("{requests} request"));
        let took = live.and_then(|v| Some(spoken(v.ended_at.unwrap_or(self.now) - v.started_at?)));
        let right = if agent.status == AgentStatus::Cached {
            "từ lần trước".to_owned()
        } else {
            requests.into_iter().chain(took).collect::<Vec<_>>().join(" · ")
        };
        let name = truncate(&label_of(agent), names);
        let style = match agent.status {
            AgentStatus::Running => bold(theme::TX),
            AgentStatus::Queued | AgentStatus::Skipped => fg(theme::TX3),
            _ => fg(theme::TX),
        };
        let room = cells.saturating_sub(names + 6 + width(&right));
        steps::ends(
            vec![
                Span::styled(format!("{sign} "), fg(color)),
                Span::styled(pad(&name, names), style),
                Span::styled(format!("  {}", truncate(&about, room)), fg(about_color)),
            ],
            right,
            cells,
        )
    }

    /// The stages side by side: how far each is, over its bar.
    fn stages(&self, cells: usize) -> [Spans; 2] {
        let phases = &self.run.phases;
        let count = phases.len().max(1);
        let each = (cells.saturating_sub(2 * (count - 1)) / count).max(6);
        let (mut heads, mut bars) = (Vec::new(), Vec::new());
        for (i, phase) in phases.iter().enumerate() {
            let over = phase.done + phase.failed;
            let (word, color) = if phase.total == 0 {
                ("chờ".to_owned(), theme::TX3)
            } else if over < phase.total {
                (format!("{over}/{}", phase.total), theme::ACCENT)
            } else if phase.failed > 0 {
                (
                    format!("{}/{}, {} lỗi", phase.done, phase.total, phase.failed),
                    theme::THAM,
                )
            } else {
                (format!("xong {over}/{}", phase.total), theme::TANG)
            };
            let name = truncate(&phase.title, each.saturating_sub(width(&word) + 2));
            let style = if phase.total == 0 {
                fg(theme::TX3)
            } else {
                bold(theme::TX)
            };
            let used = width(&name) + 2 + width(&word);
            heads.push(Span::styled(name, style));
            heads.push(Span::styled(format!("  {word}"), fg(color)));
            bars.extend(progress(
                f64::from(over),
                f64::from(phase.total.max(1)),
                each,
                color,
            ));
            if i + 1 < count {
                heads.push(Span::raw(" ".repeat((each + 2).saturating_sub(used))));
                bars.push(Span::raw("  "));
            }
        }
        [heads, bars]
    }

    /// "8 agent · 1 phút 7 giây"
    fn stats(&self) -> String {
        let (_, planned) = progress_of(self.run, self.playbooks);
        let took = spoken(self.run.ended_at.unwrap_or(self.now) - self.run.created_at);
        format!("{planned} agent · {took}")
    }

    /// "Tranh biện HPG"
    fn name(&self) -> String {
        let run = self.run;
        let about = self
            .playbooks
            .iter()
            .find(|p| p.meta().name == run.playbook)
            .map(|p| p.summarize(&run.args))
            .unwrap_or_default();
        let about = about.split(" · ").next().unwrap_or_default();
        format!("{} {about}", playbook_name(&run.playbook))
            .trim()
            .to_owned()
    }

    /// The run in one line: once it is over, or while it is listed above the input box.
    pub fn line(&self, cells: usize) -> Row {
        let run = self.run;
        let state = match run.status {
            RunStatus::Running => " đang chạy".into(),
            RunStatus::Done => String::new(),
            other => format!(" · {}{}", status_text(other), cut_text(run)),
        };
        let color = if run.status == RunStatus::Done || run.status.is_live() {
            theme::TX3
        } else {
            theme::THAM
        };
        let text = format!(
            "Ultradesk{} {}{state} · {}",
            if run.status == RunStatus::Done {
                " đã xong:"
            } else {
                ":"
            },
            self.name(),
            self.stats()
        );
        let left = vec![
            Span::styled("▸ ", fg(theme::TX3)),
            Span::styled(truncate(&text, cells.saturating_sub(2)), fg(color)),
        ];
        Row {
            gutter: 2,
            ..steps::ends(left, "/desk xem từng báo cáo".into(), cells)
        }
    }

    /// Under the words of the answer, on no ground of its own.
    pub fn draw(&self, cells: usize) -> Vec<Row> {
        self.inside(cells.saturating_sub(2))
            .into_iter()
            .map(|mut row| {
                row.line.spans.insert(0, Span::raw("  "));
                Row {
                    gutter: 2,
                    ground: None,
                    ..row
                }
            })
            .collect()
    }

    fn inside(&self, cells: usize) -> Vec<Row> {
        let run = self.run;
        let state = match run.status {
            RunStatus::Running => String::new(),
            other => format!("  {}{}", status_text(other), cut_text(run)),
        };
        let head = vec![
            Span::styled("Ultradesk  ", bold(theme::ACCENT)),
            Span::styled(self.name(), bold(theme::TX)),
            Span::styled(state, fg(theme::THAM)),
        ];
        let mut out = vec![steps::ends(head, self.stats(), cells)];
        if !run.phases.is_empty() {
            out.push(Row::default());
            out.extend(
                self.stages(cells)
                    .map(|spans| Row::from(Line::from(crate::ui::chart::clip(spans, cells)))),
            );
        }
        let (rows, hidden) = self.shown();
        if !rows.is_empty() {
            out.push(Row::default());
            let names = rows
                .iter()
                .map(|a| width(&label_of(a)))
                .max()
                .unwrap_or(8)
                .clamp(8, (cells / 3).max(8));
            out.extend(rows.into_iter().map(|a| self.agent(a, names, cells)));
        }
        if hidden > 0 {
            out.push(Row::from(Line::styled(
                format!("  và {hidden} agent khác"),
                fg(theme::TX3),
            )));
        }
        if let Some(log) = run.logs.last() {
            out.push(Row::from(Line::styled(truncate(log, cells), fg(theme::TX3))));
        }
        if let Some(error) = &run.error {
            out.extend(
                crate::ui::text::paragraph(&format!("Lỗi: {error}"), cells, fg(theme::GIAM))
                    .into_iter()
                    .map(Row::from),
            );
        }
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
        run.phases = vec![
            ot_core::desk::Phase {
                title: "Thu thập".into(),
                total: 1,
                ..Default::default()
            },
            ot_core::desk::Phase {
                title: "Tổng hợp".into(),
                ..Default::default()
            },
        ];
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
            };
            for cells in [40, 80, 116] {
                let rows = card.draw(cells);
                assert!(rows.iter().all(|r| r.line.width() <= cells));
                let text: Vec<String> = rows.iter().map(|r| r.line.to_string()).collect();
                assert!(
                    text[0].contains("Ultradesk  ") && (cells < 80 || text[0].contains(" agent · ")),
                    "{text:#?}"
                );
                assert!(
                    text[2].contains("Thu thập  0/1") && text[2].contains("Tổng hợp  chờ"),
                    "{text:#?}"
                );
                assert!(text.iter().any(|l| l.contains("Thẻ điểm FPT")));
            }
        }
        assert_eq!(
            finding("## FPT\n\n- **Lợi nhuận** hồi phục mạnh.").as_deref(),
            Some("Lợi nhuận hồi phục mạnh.")
        );
        assert_eq!(finding("{\"ticker\": \"FPT\", \"x\": 1}"), None);
    }
}
