//! Subagents in the conversation: those started together stand as one block. Folded it is one line, since the
//! panel under the prompt shows what each does right now; a failure always says so.

use super::rows::{NEXT, RESULT, seconds, split_name};
use super::{Call, CallState, Look};
use crate::ui::Row;
use crate::ui::clock::spinner;
use crate::ui::text::{truncate, truncate_columns, width};
use crate::ui::theme::{self, bold, fg};
use ot_core::subagents::result::{parse_trailer, short_time, short_tokens, strip_trailer};
use ot_core::subagents::{Status, ToolView, View};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

struct Info {
    kind: String,
    about: String,
    status: Status,
    tools: Option<u32>,
    tokens: Option<u64>,
    millis: Option<i64>,
    error: Option<String>,
    notice: Option<String>,
    doing: Option<String>,
    asks: bool,
    prompt: String,
    calls: Vec<ToolView>,
    report: Option<String>,
    background: bool,
}

/// What an agent does now: the call that runs, or the last one.
pub fn doing(view: &View) -> Option<String> {
    let running = view.tools.iter().rev().find(|t| t.ok.is_none());
    running
        .or(view.tools.last())
        .map(|t| split_name(&t.label).0.to_owned())
}

fn info(call: &Call, look: &Look) -> Info {
    let failed = call.state == CallState::Failed;
    let report = Some(strip_trailer(&call.output)).filter(|r| call.state == CallState::Ok && !r.is_empty());
    if let Some(view) = look
        .agents
        .values()
        .find(|a| a.parent_call.as_deref() == Some(&call.id))
    {
        return Info {
            kind: view.kind.clone(),
            about: view.description.clone(),
            status: view.status,
            tools: Some(view.tool_count),
            tokens: Some(view.tokens.total()),
            millis: view
                .ended_at
                .map(|end| end - view.started_at.unwrap_or(view.created_at)),
            error: view.error.clone().or_else(|| failed.then(|| call.output.clone())),
            notice: view.notice.clone(),
            doing: doing(view),
            asks: look.asking.contains(&view.id),
            prompt: view.prompt.clone(),
            calls: view.tools.clone(),
            // A background call's own output only says that it started.
            report: if view.background {
                Some(view.text.clone()).filter(|t| !t.is_empty())
            } else {
                report
            },
            background: view.background,
        };
    }
    // A session opened again, or a call that never started.
    let trailer = parse_trailer(&call.output);
    let named = ot_base::re!(r"(?s)^([a-z0-9-]+)\((.*)\)$").captures(&call.label);
    let status = match call.state {
        CallState::Running => Status::Running,
        CallState::Failed => Status::Failed,
        CallState::Ok => match trailer.as_ref().map(|t| t.status.as_str()) {
            Some("failed" | "lỗi") => Status::Failed,
            Some("stopped" | "đã dừng") => Status::Stopped,
            _ => Status::Completed,
        },
    };
    Info {
        kind: trailer
            .as_ref()
            .map(|t| t.kind.clone())
            .or_else(|| named.as_ref().map(|m| m[1].to_owned()))
            .unwrap_or_else(|| "subagent".into()),
        about: named.map_or_else(|| call.label.clone(), |m| m[2].to_owned()),
        status,
        tools: trailer.as_ref().map(|t| t.tools),
        tokens: trailer.as_ref().map(|t| t.tokens),
        millis: trailer
            .map(|t| t.seconds as i64 * 1000)
            .or(call.millis.map(|m| m as i64)),
        error: failed.then(|| call.output.clone()),
        notice: None,
        doing: None,
        asks: false,
        prompt: String::new(),
        calls: Vec::new(),
        report,
        background: false,
    }
}

impl Info {
    fn name(&self) -> String {
        format!("{} ({})", self.kind, self.about)
    }

    fn sums(&self) -> Vec<String> {
        [
            self.tools.map(|n| format!("{n} tool")),
            self.tokens.map(|n| format!("{} token", short_tokens(n))),
            self.millis.map(short_time),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn ended(&self) -> String {
        let word = match self.status {
            Status::Failed => "lỗi",
            Status::Stopped => "đã dừng",
            _ => "xong",
        };
        std::iter::once(word.to_owned())
            .chain(self.sums())
            .map(|p| format!(" · {p}"))
            .collect()
    }

    fn stats(&self, look: &Look) -> String {
        let back = if self.background { " · chạy nền" } else { "" };
        match self.status {
            Status::Queued => format!("{back} · đang chờ slot ({}/{})", look.slots.0, look.slots.1),
            Status::Running => format!(
                "{back} · {} tool · {} token",
                self.tools.unwrap_or(0),
                short_tokens(self.tokens.unwrap_or(0))
            ),
            _ => back.into(),
        }
    }

    fn state_line(&self) -> Option<(String, Color)> {
        Some(match self.status {
            Status::Queued => return None,
            Status::Running if self.asks => ("Đang chờ bạn xác nhận…".into(), theme::THAM),
            Status::Running => {
                let idle = if self.tokens.unwrap_or(0) > 0 {
                    "Đang suy nghĩ…"
                } else {
                    "Đang khởi động…"
                };
                (self.doing.clone().unwrap_or_else(|| idle.into()), theme::TX3)
            }
            Status::Completed => {
                let sums = self.sums();
                (
                    if sums.is_empty() {
                        "Xong".into()
                    } else {
                        format!("Xong ({})", sums.join(" · "))
                    },
                    theme::TX3,
                )
            }
            Status::Failed => (self.failure(), theme::GIAM),
            Status::Stopped => ("Đã dừng".into(), theme::TX3),
        })
    }

    fn failure(&self) -> String {
        format!("Lỗi: {}", self.error.as_deref().unwrap_or("không rõ"))
    }
}

fn row(before: &str, text: String, style: Style) -> Row {
    Row {
        line: Line::from(vec![
            Span::styled(before.to_owned(), fg(theme::RULE)),
            Span::styled(text, style),
        ]),
        gutter: width(before),
        joins: None,
        ground: None,
        shift: 0,
    }
}

fn details(info: &Info, before: &str, cells: usize, rows: &mut Vec<Row>) {
    let room = cells.saturating_sub(width(before)).max(10);
    let mut text = |head: &str, body: &str| {
        rows.push(row(before, head.into(), bold(theme::TX2)));
        rows.extend(
            body.trim_end()
                .lines()
                .map(|l| row(before, truncate_columns(l, room), fg(theme::TX3))),
        );
    };
    if !info.prompt.is_empty() {
        text("Yêu cầu:", &info.prompt);
    }
    for call in &info.calls {
        let bad = call.ok == Some(false);
        let label = format!(
            "{} {}{}",
            if bad { "✘" } else { "●" },
            split_name(&call.label).0,
            seconds(call.millis)
        );
        rows.push(row(
            before,
            truncate(&label, room),
            fg(if bad { theme::GIAM } else { theme::TX2 }),
        ));
        rows.extend(
            call.decision
                .iter()
                .map(|d| row(before, format!("  {d}"), fg(theme::TX3))),
        );
    }
    if let Some(report) = &info.report {
        rows.push(row(before, "Kết quả:".into(), bold(theme::TX2)));
        rows.extend(
            report
                .trim_end()
                .lines()
                .map(|l| row(before, truncate_columns(l, room), fg(theme::TX3))),
        );
    }
}

/// The rows of the `at`th call of a block.
pub(super) fn rows(calls: &[&Call], at: usize, open: bool, look: &Look) -> Vec<Row> {
    let infos: Vec<Info> = calls.iter().map(|c| info(c, look)).collect();
    let (own, single) = (&infos[at], calls.len() == 1);
    let last = at + 1 == calls.len();
    let running = infos.iter().any(|i| i.status.is_active());
    let mut out = Vec::new();
    if at == 0 {
        let color = if running {
            theme::THAM
        } else if infos.iter().any(|i| i.status == Status::Failed) {
            theme::GIAM
        } else {
            theme::TANG
        };
        let head = if single {
            own.name()
        } else if running {
            format!("Chạy {} subagent…", calls.len())
        } else {
            let failed = infos.iter().filter(|i| i.status == Status::Failed).count();
            format!(
                "{} subagent đã xong{}",
                calls.len(),
                if failed > 0 {
                    format!(" · {failed} lỗi")
                } else {
                    String::new()
                }
            )
        };
        let back = if infos.iter().any(|i| i.background) {
            " · chạy nền"
        } else {
            ""
        };
        let stats = match (open, single) {
            (true, true) => own.stats(look),
            (true, false) => String::new(),
            _ if running => format!("{back} · ↓ để quản lý"),
            (false, true) => format!("{back}{}", own.ended()),
            (false, false) => back.into(),
        };
        let glyph = if running { spinner(look.now) } else { "◆" };
        out.push(Row {
            line: Line::from(vec![
                Span::styled(format!("{glyph} "), bold(color)),
                Span::styled(
                    truncate(&head, look.width.saturating_sub(width(&stats) + 2).max(10)),
                    bold(theme::TX),
                ),
                Span::styled(stats, fg(theme::TX3)),
            ]),
            gutter: 2,
            joins: None,
            ground: None,
            shift: 0,
        });
    }
    let room = |before: &str| look.width.saturating_sub(width(before)).max(10);
    if !open {
        if own.status == Status::Failed {
            let who = if single {
                String::new()
            } else {
                format!("{}: ", own.name())
            };
            out.push(row(
                RESULT,
                truncate(&format!("{who}{}", own.failure()), room(RESULT)),
                fg(theme::GIAM),
            ));
        }
        out.extend(
            own.notice
                .iter()
                .map(|n| row(NEXT, truncate(&format!("△ {n}"), room(NEXT)), fg(theme::THAM))),
        );
        return out;
    }
    let (branch, under, inside) = match (single, last) {
        (true, _) => ("", RESULT, NEXT),
        (false, true) => ("  ╰─ ", "     ╰ ", "       "),
        (false, false) => ("  ├─ ", "  │  ╰ ", "  │    "),
    };
    if !single {
        let stats = own.stats(look);
        let mut head = row(
            branch,
            truncate(&own.name(), room(branch).saturating_sub(width(&stats)).max(10)),
            fg(theme::TX),
        );
        head.line.push_span(Span::styled(stats, fg(theme::TX3)));
        out.push(head);
    }
    if let Some((text, color)) = own.state_line() {
        out.push(row(under, truncate(&text, room(under)), fg(color)));
    }
    out.extend(
        own.notice
            .iter()
            .map(|n| row(inside, truncate(&format!("△ {n}"), room(inside)), fg(theme::THAM))),
    );
    details(own, inside, look.width, &mut out);
    out
}
