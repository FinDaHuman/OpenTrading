//! What stands around the prompt: the list of things to do, the agents at work, and the lists that help typing.

use crate::app::{App, LINGER};
use crate::chat::steps;
use crate::ui::picker::picked;
use crate::ui::text::{pad, truncate};
use crate::ui::theme::{self, bold, fg};
use ot_core::desk::{RunStatus, RunView};
use ot_core::subagents::{Status, Tokens, View};
use ot_core::tools::todos::{Todo, TodoStatus};
use ratatui::text::{Line, Span};

/// Rows for agents; the rest are counted.
pub const AGENT_ROWS: usize = 5;
const LIST_ROWS: usize = 9;

/// A desk run is one row, not one per agent.
fn run_row(run: &RunView, agents: &indexmap::IndexMap<String, View>) -> View {
    let sum = crate::chat::so_far(run, agents);
    let open = run
        .phases
        .iter()
        .find(|p| p.total > 0 && p.done + p.failed < p.total);
    let phase = open.or_else(|| run.phases.iter().rfind(|p| p.total > 0));
    let place = phase.map_or_else(
        || "bắt đầu".into(),
        |p| format!("{} {}/{}", p.title, p.done, p.total),
    );
    let note = match run.status {
        RunStatus::Paused => " · tạm dừng",
        RunStatus::Partial => " · một phần",
        _ => "",
    };
    View {
        id: run.id.clone(),
        kind: "Ultradesk".into(),
        description: format!(
            "{} · {place}{note} · {} req",
            crate::chat::playbook_name(&run.playbook),
            sum.requests
        ),
        background: true,
        status: match run.status {
            s if s.is_live() => Status::Running,
            RunStatus::Failed => Status::Failed,
            RunStatus::Stopped => Status::Stopped,
            _ => Status::Completed,
        },
        created_at: run.created_at,
        started_at: Some(run.created_at),
        ended_at: run.ended_at,
        tokens: Tokens {
            input: sum.tokens.input,
            output: sum.tokens.output,
        },
        ..View::default()
    }
}

pub fn is_run(id: &str) -> bool {
    id.starts_with("dk-")
}

impl App {
    /// Agents and runs at work, and those that just ended, oldest first.
    pub fn panel_rows(&self) -> Vec<View> {
        let now = self.now();
        let own = self.agents.values().filter(|a| a.desk_run.is_none()).cloned();
        let here = |v: &View| v.status.is_active() || v.ended_at.is_some_and(|end| now - end < LINGER);
        let mut rows: Vec<View> = own
            .chain(self.runs.values().map(|run| run_row(run, &self.agents)))
            .filter(here)
            .collect();
        // The agents under each other, then the runs.
        rows.sort_by_key(|v| (is_run(&v.id), v.created_at));
        rows
    }
}

/// The rows shown of `count`, the chosen one among them.
fn window(count: usize, at: Option<usize>, rows: usize) -> std::ops::Range<usize> {
    if count <= rows {
        return 0..count;
    }
    // One row says how many more there are.
    let shown = rows.saturating_sub(1).max(1);
    let start = at.map_or(0, |at| at.saturating_sub(shown / 2).min(count - shown));
    start..start + shown
}

/// What works, one line each above the input box; the agents under each other. With every line, the row of
/// [`App::panel_rows`] it stands for.
pub type Dock = Vec<(Line<'static>, Option<usize>)>;

impl App {
    /// Whether that list shows: when the keys are in it, or when what works has no place at the end of the
    /// conversation, because there is more than one kind or it runs behind.
    pub fn is_docked(&self) -> bool {
        if self.panel.is_some() {
            return true;
        }
        let rows = self.panel_rows();
        let (runs, agents): (Vec<&View>, Vec<&View>) = rows.iter().partition(|r| is_run(&r.id));
        let runs = runs.iter().filter(|r| r.status.is_active());
        let older = runs.clone().next().is_some() && self.chat.left_desk();
        let plans = self.is_busy() && !self.todos().is_empty();
        let kinds = [
            runs.count() > 0,
            agents.iter().any(|a| a.status.is_active()),
            plans,
        ];
        older || agents.iter().any(|a| a.background) || kinds.iter().filter(|k| **k).count() > 1
    }

    pub fn dock(&self, room: usize, cells: usize) -> Dock {
        if room < 3 || !self.is_docked() {
            return Vec::new();
        }
        let now = self.now();
        let rows = self.panel_rows();
        let split = rows.iter().position(|r| is_run(&r.id)).unwrap_or(rows.len());
        let (agents, runs) = rows.split_at(split);
        let quiet = |text: String| Span::styled(text, fg(theme::TX3));
        let named = |name: &str, open: bool| {
            vec![
                Span::styled(
                    if open { " ▾ " } else { " ▸ " },
                    fg(if open { theme::ACCENT } else { theme::TX3 }),
                ),
                Span::styled(pad(name, 11), if open { bold(theme::TX) } else { fg(theme::TX2) }),
            ]
        };
        let mut out: Dock = vec![(Line::styled("─".repeat(cells), fg(theme::RULE)), None)];
        let todos = self.todos();
        let plans = self.is_busy() && !todos.is_empty();
        if let Some(live) = self.live() {
            out.push((live.head(cells, now).line, None));
        }
        let below = runs.len() + usize::from(plans);
        if !agents.is_empty() {
            let done = agents.iter().filter(|a| !a.status.is_active()).count();
            let mut head = named("Subagent", true);
            head.push(Span::styled(
                format!("{done}/{} xong", agents.len()),
                fg(theme::TX2),
            ));
            let hint = if self.panel.is_some() {
                "enter mở · x x dừng"
            } else {
                "↓ chọn"
            };
            let head = steps::ends(head, hint.into(), cells).line;
            out.push((
                if self.panel.is_none() {
                    picked(head, cells)
                } else {
                    head
                },
                None,
            ));
            let views: Vec<&View> = agents.iter().collect();
            let names = steps::agent_names(&views, cells);
            let left = room.saturating_sub(out.len() + below).max(1);
            let shown = window(
                agents.len(),
                self.panel.filter(|at| *at < split),
                left.min(AGENT_ROWS),
            );
            for (i, view) in agents.iter().enumerate().take(shown.end).skip(shown.start) {
                let line = steps::agent_line(view, names, now, cells).line;
                out.push((
                    if self.panel == Some(i) {
                        picked(line, cells)
                    } else {
                        line
                    },
                    Some(i),
                ));
            }
            let hidden = agents.len() - shown.len();
            if hidden > 0 {
                out.push((Line::from(quiet(format!("     và {hidden} subagent nữa"))), None));
            }
        }
        if plans {
            let next: Vec<&Todo> = todos.iter().filter(|t| t.status == TodoStatus::Pending).collect();
            let text = next.first().map_or_else(
                || "đang làm việc cuối".into(),
                |t| format!("tiếp theo: {}", t.content),
            );
            let mut line = named("Việc", false);
            line.push(Span::styled(
                truncate(&text, cells.saturating_sub(32)),
                fg(theme::TX2),
            ));
            let left = if next.is_empty() {
                String::new()
            } else {
                format!("còn {} việc", next.len())
            };
            out.push((steps::ends(line, left, cells).line, None));
        }
        for (i, view) in runs.iter().enumerate() {
            let on = self.panel == Some(split + i);
            let mut line = named("Ultradesk", on);
            let run = self.runs.get(&view.id);
            let name = run.map_or_else(String::new, |r| {
                crate::chat::playbook_name(&r.playbook).to_owned()
            });
            line.push(Span::styled(format!("{name}  "), fg(theme::TX2)));
            let mut place = String::new();
            for phase in run.iter().flat_map(|r| &r.phases) {
                let over = phase.done + phase.failed;
                line.extend(crate::ui::bar::progress(
                    f64::from(over),
                    f64::from(phase.total.max(1)),
                    8,
                    theme::ACCENT,
                ));
                line.push(Span::raw(" "));
                if phase.total > 0 {
                    place = format!("{} {over}/{}", phase.title, phase.total);
                }
            }
            if !view.status.is_active() {
                place = run.map_or_else(String::new, |r| crate::chat::status_text(r.status).to_owned());
            }
            let line = steps::ends(crate::ui::chart::clip(line, cells), place, cells).line;
            out.push((if on { picked(line, cells) } else { line }, Some(split + i)));
        }
        out.truncate(room);
        out
    }
}

/// A list above the prompt: names, what they are, and the keys.
pub struct Choices<'a> {
    pub items: &'a [(String, String)],
    pub at: usize,
    /// As wide as the longest of all, so that it stands still while filtering.
    pub names: usize,
    pub noun: &'a str,
    pub note: Option<String>,
    pub hint: &'a str,
    /// Rows there are for the items.
    pub rows: usize,
}

impl Choices<'_> {
    pub fn draw(&self, cells: usize) -> Vec<Line<'static>> {
        let count = self.items.len();
        let most = self.rows.clamp(1, LIST_ROWS);
        let start = self.at.saturating_sub(most / 2).min(count.saturating_sub(most));
        let mut lines = Vec::new();
        for (i, (name, about)) in self.items.iter().enumerate().skip(start).take(most) {
            let on = i == self.at;
            let line = Line::from(vec![
                Span::styled(if on { "› " } else { "  " }, bold(theme::ACCENT)),
                Span::styled(
                    pad(&truncate(name, self.names), self.names + 2),
                    if on { bold(theme::TX) } else { fg(theme::NAME) },
                ),
                Span::styled(
                    truncate(about, cells.saturating_sub(self.names + 4)),
                    fg(if on { theme::TX } else { theme::TX2 }),
                ),
            ]);
            lines.push(if on { picked(line, cells) } else { line });
        }
        if let Some(note) = &self.note {
            lines.push(Line::styled(
                truncate(&format!("  {note}"), cells),
                fg(theme::TX3),
            ));
        }
        lines.push(Line::default());
        let below = count.saturating_sub(start + most);
        let more = if below > 0 {
            format!(" · còn {below} {}", self.noun)
        } else {
            String::new()
        };
        let place = if count > most {
            format!("{}/{count}{more}", self.at + 1)
        } else {
            String::new()
        };
        let hint = truncate(&format!("  {}", self.hint), cells);
        lines.push(steps::ends(vec![Span::styled(hint, fg(theme::TX3))], place, cells).line);
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_agent_stays_in_view() {
        assert_eq!(window(4, None, 5), 0..4);
        assert_eq!(window(12, None, 5), 0..4);
        assert_eq!(window(12, Some(11), 5), 8..12);
        assert_eq!(window(12, Some(6), 5), 4..8);
    }
}
