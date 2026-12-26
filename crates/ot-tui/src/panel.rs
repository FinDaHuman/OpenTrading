//! What stands around the prompt: the list of things to do, the agents at work, and the lists that help typing.

use crate::app::{App, LINGER};
use crate::ui::bar::progress;
use crate::ui::clock::{elapsed, spinner};
use crate::ui::picker::picked;
use crate::ui::text::{pad, truncate, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::desk::{RunStatus, RunView};
use ot_core::subagents::result::short_tokens;
use ot_core::subagents::{Status, Tokens, View};
use ot_core::tools::todos::{Todo, TodoStatus, has_open_todos, todo_progress};
use ratatui::text::{Line, Span};

/// Rows for agents; the rest are counted.
pub const AGENT_ROWS: usize = 5;
const TODO_ROWS: usize = 6;
const LIST_ROWS: usize = 8;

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
        kind: "ultradesk".into(),
        description: format!("{} · {place}{note} · {} req", run.playbook, sum.requests),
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
        rows.sort_by_key(|v| v.created_at);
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

/// The panel's lines; the first agent's place in it is row 1.
pub fn agents(app: &App, rows: &[View], room: usize, cells: usize) -> Vec<Line<'static>> {
    if rows.is_empty() || room < 2 {
        return Vec::new();
    }
    let now = app.now();
    let busy = app.is_busy();
    let mut lines = vec![Line::from(vec![
        Span::styled(
            format!("{} ", if busy { spinner(now) } else { "●" }),
            fg(if busy { theme::THAM } else { theme::TX3 }),
        ),
        Span::styled("main", bold(theme::TX)),
    ])];
    let names = rows
        .iter()
        .map(|r| width(&r.kind))
        .max()
        .unwrap_or(4)
        .clamp(4, 14);
    let shown = window(rows.len(), app.panel, room - 1);
    for (i, row) in rows.iter().enumerate().take(shown.end).skip(shown.start) {
        let on = app.panel == Some(i);
        let took = elapsed(row.ended_at.unwrap_or(now) - row.started_at.unwrap_or(row.created_at));
        let tokens = if row.tokens.output > 0 {
            format!(" · ↓ {} token", short_tokens(row.tokens.output))
        } else {
            String::new()
        };
        let (glyph, color, right, right_color) = match row.status {
            Status::Queued => (
                "◌",
                theme::TX3,
                format!("chờ slot ({}/{})", app.slots().0, app.slots().1),
                theme::TX3,
            ),
            Status::Running => match &row.retry {
                Some(retry) => {
                    let left = ((retry.until - now as f64) / 1000.0).ceil().max(0.0);
                    (
                        "△",
                        theme::THAM,
                        format!("△ thử lại sau {left}s (lần {}/{})", retry.attempt, retry.max),
                        theme::THAM,
                    )
                }
                None => (
                    spinner(now),
                    theme::around(&theme::WORK, now as f64 / 3000.0 + i as f64 * 0.2),
                    format!("{took}{tokens}"),
                    theme::TX3,
                ),
            },
            Status::Completed => ("✓", theme::TANG, format!("xong · {took}{tokens}"), theme::TX3),
            Status::Failed => ("✘", theme::GIAM, format!("lỗi · {took}"), theme::GIAM),
            Status::Stopped => ("■", theme::TX3, format!("đã dừng · {took}"), theme::TX3),
        };
        let doing = row
            .tools
            .iter()
            .rfind(|t| t.ok.is_none())
            .or(row.tools.last())
            .filter(|_| row.status == Status::Running);
        let about = doing.map_or_else(
            || row.description.clone(),
            |t| format!("{} · {}", row.description, t.label),
        );
        let room = cells.saturating_sub(names + width(&right) + 6);
        let line = Line::from(vec![
            Span::styled(
                if on { "❯ ".into() } else { format!("{glyph} ") },
                fg(if on { theme::TANG } else { color }),
            ),
            Span::styled(
                pad(&truncate(&row.kind, names), names),
                if on { bold(theme::TX) } else { fg(theme::TX2) },
            ),
            Span::styled(
                format!("  {}", pad(&truncate(&about, room), room)),
                fg(theme::TX2),
            ),
            Span::styled(format!("  {right}"), fg(right_color)),
        ]);
        lines.push(if on { picked(line, cells) } else { line });
    }
    let hidden = rows.len() - shown.len();
    if hidden > 0 {
        lines.push(Line::styled(format!("  … +{hidden} agent"), fg(theme::TX3)));
    }
    lines
}

/// The agent under a row of the panel.
pub fn agent_at(app: &App, rows: usize, row: usize, room: usize) -> Option<usize> {
    let shown = window(rows, app.panel, room.checked_sub(1)?);
    shown.clone().nth(row.checked_sub(1)?)
}

/// What matters now is chosen, in the model's order.
fn shown_todos(todos: &[Todo], rows: usize) -> Vec<&Todo> {
    let rank = |t: &Todo| match t.status {
        TodoStatus::InProgress => 0,
        TodoStatus::Pending => 1,
        TodoStatus::Completed => 2,
        TodoStatus::Cancelled => 3,
    };
    if todos.len() <= rows {
        return todos.iter().collect();
    }
    let mut order: Vec<usize> = (0..todos.len()).collect();
    order.sort_by_key(|i| rank(&todos[*i]));
    order.truncate(rows - 1);
    order.sort_unstable();
    order.into_iter().map(|i| &todos[i]).collect()
}

/// The open list above the prompt; nothing once all is done.
pub fn todos(todos: &[Todo], cells: usize) -> Vec<Line<'static>> {
    if !has_open_todos(todos) {
        return Vec::new();
    }
    let (done, total) = todo_progress(todos);
    let mut head = vec![Span::styled("Việc cần làm ", bold(theme::TX2))];
    head.extend(progress(
        done as f64,
        total as f64,
        16.min(cells / 4),
        &theme::BRAND,
    ));
    head.push(Span::styled(format!(" {done}/{total}"), fg(theme::TX3)));
    let mut lines = vec![Line::from(head)];
    let shown = shown_todos(todos, TODO_ROWS);
    for todo in &shown {
        let (style, mark, glyph) = match todo.status {
            TodoStatus::InProgress => (bold(theme::THAM), theme::THAM, "▸"),
            TodoStatus::Pending => (fg(theme::TX), theme::TX3, "○"),
            TodoStatus::Completed => (fg(theme::TX3), theme::TANG, "✓"),
            TodoStatus::Cancelled => (fg(theme::TX3), theme::TX3, "✘"),
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{glyph} "), fg(mark)),
            Span::styled(truncate(&todo.content, cells.saturating_sub(2)), style),
        ]));
    }
    if shown.len() < todos.len() {
        lines.push(Line::styled(
            format!("… +{} việc", todos.len() - shown.len()),
            fg(theme::TX3),
        ));
    }
    lines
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
}

impl Choices<'_> {
    pub fn draw(&self, cells: usize) -> Vec<Line<'static>> {
        let count = self.items.len();
        let start = self
            .at
            .saturating_sub(LIST_ROWS / 2)
            .min(count.saturating_sub(LIST_ROWS));
        let mut lines = Vec::new();
        for (i, (name, about)) in self.items.iter().enumerate().skip(start).take(LIST_ROWS) {
            let on = i == self.at;
            let line = Line::from(vec![
                Span::styled(if on { "❯ " } else { "  " }, bold(theme::TANG)),
                Span::styled(
                    pad(&truncate(name, self.names), self.names + 2),
                    if on { bold(theme::TANG) } else { fg(theme::TX2) },
                ),
                Span::styled(
                    truncate(about, cells.saturating_sub(self.names + 4)),
                    fg(if on { theme::TX2 } else { theme::TX3 }),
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
        let mut hint = format!("  {}", self.hint);
        if count > LIST_ROWS {
            hint += &format!(" · {}/{count}", self.at + 1);
            let below = count.saturating_sub(start + LIST_ROWS);
            if below > 0 {
                hint += &format!(" · còn {below} {}", self.noun);
            }
        }
        lines.push(Line::styled(truncate(&hint, cells), fg(theme::TX3)));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(content: &str, status: TodoStatus) -> Todo {
        Todo {
            content: content.into(),
            status,
        }
    }

    #[test]
    fn what_matters_now_is_shown() {
        use TodoStatus::{Completed, InProgress, Pending};
        let mut list: Vec<Todo> = (0..5).map(|i| todo(&format!("xong {i}"), Completed)).collect();
        list.extend([
            todo("đang làm", InProgress),
            todo("chờ 1", Pending),
            todo("chờ 2", Pending),
        ]);
        let shown: Vec<&str> = shown_todos(&list, 6).iter().map(|t| t.content.as_str()).collect();
        assert_eq!(shown, ["xong 0", "xong 1", "đang làm", "chờ 1", "chờ 2"]);
        assert_eq!(todos(&list, 60).len(), 7);
        assert!(todos(&list[..5], 60).is_empty());
    }

    #[test]
    fn the_chosen_agent_stays_in_view() {
        assert_eq!(window(4, None, 5), 0..4);
        assert_eq!(window(12, None, 5), 0..4);
        assert_eq!(window(12, Some(11), 5), 8..12);
        assert_eq!(window(12, Some(6), 5), 4..8);
    }
}
