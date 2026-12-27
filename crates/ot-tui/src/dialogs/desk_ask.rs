//! The card before an ultradesk run: what it will do, what it costs at each size, and both to change first.

use super::{Flow, Pane, Panel};
use crate::app::App;
use crate::ui::clock::ENTER_GRACE;
use crate::ui::key::Key;
use crate::ui::picker::picked;
use crate::ui::text::{pad, truncate};
use crate::ui::theme::{self, bold, fg};
use ot_base::js;
use ot_core::desk::approval::{Decision, DeskRequest};
use ot_core::desk::{Estimate, Size};
use ot_llm::effort::{Effort, step_effort};
use ot_llm::retry::group_digits;
use ratatui::text::{Line, Span};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Row {
    Size,
    Effort,
    Run,
    Remember,
    Args,
    No,
}

const ROWS: [Row; 6] = [
    Row::Size,
    Row::Effort,
    Row::Run,
    Row::Remember,
    Row::Args,
    Row::No,
];

pub struct DeskAsk {
    request: DeskRequest,
    size: Size,
    effort: Option<Effort>,
    at: usize,
    args: bool,
    shown: i64,
}

pub fn size_text(size: Size) -> &'static str {
    if size == Size::Unrestricted {
        "không giới hạn"
    } else {
        size.as_str()
    }
}

impl DeskAsk {
    pub fn new(request: DeskRequest, now: i64) -> Self {
        Self {
            size: request.size,
            effort: request.effort,
            request,
            at: 2,
            args: false,
            shown: now,
        }
    }

    fn estimate(&self) -> Estimate {
        let found = self.request.estimates.iter().find(|(s, _)| *s == self.size);
        found.map(|(_, e)| *e).unwrap_or_default()
    }

    fn answer(&self, app: &App, run: bool, remember: bool) -> Flow {
        app.rt.desk_approvals.answer(Decision {
            run,
            size: self.size,
            effort: self.effort,
            remember,
        });
        Flow::Close
    }

    fn change(&mut self, forward: bool) {
        match ROWS[self.at] {
            Row::Size => {
                let i = Size::ALL.iter().position(|s| *s == self.size).unwrap_or(0);
                self.size = Size::ALL[(i + if forward { 1 } else { 3 }) % 4];
            }
            Row::Effort => {
                // Every level when the model is only picked at run time.
                let levels = self
                    .request
                    .levels
                    .clone()
                    .unwrap_or_else(|| Effort::ALL.to_vec());
                let choices: Vec<Option<Effort>> = std::iter::once(None)
                    .chain(levels.into_iter().map(Some))
                    .collect();
                self.effort = step_effort(self.effort, &choices, forward);
            }
            _ => {}
        }
    }
}

impl Pane for DeskAsk {
    fn key(&mut self, app: &mut App, key: &Key) -> Flow {
        match key.name.as_str() {
            "up" => self.at = (self.at + ROWS.len() - 1) % ROWS.len(),
            "down" | "tab" => self.at = (self.at + 1) % ROWS.len(),
            "left" => self.change(false),
            "right" => self.change(true),
            "esc" | "ctrl+c" => return self.answer(app, false, false),
            "enter" if app.now() - self.shown >= ENTER_GRACE => match ROWS[self.at] {
                Row::No => return self.answer(app, false, false),
                Row::Args => self.args = !self.args,
                Row::Remember => return self.answer(app, true, true),
                _ => return self.answer(app, true, false),
            },
            _ => {}
        }
        Flow::Stay
    }

    fn draw(&self, _app: &App, (cells, _): (usize, usize)) -> Panel {
        let r = &self.request;
        let mut panel = Panel::new(
            format!("Chạy ultradesk {}?", crate::chat::playbook_name(&r.playbook)),
            "↑↓ chọn · ←→ đổi quy mô/effort · enter xác nhận · esc không chạy",
        )
        .accent(theme::THAM);
        panel.text(&r.summary, cells, bold(theme::TX));
        panel.text(&r.phases.join(" → "), cells, fg(theme::TX3));
        if !r.first_time {
            panel.text(
                "Model tự đề xuất chạy playbook này (bạn chưa gõ ultradesk hay bật /desk on).",
                cells,
                fg(theme::TX3),
            );
        }
        panel.blank();
        let cost = self.estimate();
        let over = cost.requests > r.warn_requests || r.max_requests.is_some_and(|max| cost.requests > max);
        let requests = group_digits(f64::from(cost.requests));
        for (i, row) in ROWS.iter().enumerate() {
            let on = i == self.at;
            let main = if on { bold(theme::TX) } else { fg(theme::TX) };
            let pair = |label: &str, value: &str| {
                vec![
                    Span::styled(pad(label, 9), main),
                    Span::styled("◂ ", fg(theme::TX3)),
                    Span::styled(pad(value, 15), main),
                    Span::styled("▸", fg(theme::TX3)),
                ]
            };
            let mut spans = vec![Span::styled(if on { "› " } else { "  " }, bold(theme::ACCENT))];
            match row {
                Row::Size => {
                    spans.extend(pair("Quy mô", size_text(self.size)));
                    spans.push(Span::styled(
                        format!("   {} agent · ~{requests} request", cost.agents),
                        fg(if over { theme::THAM } else { theme::TX3 }),
                    ));
                }
                Row::Effort => {
                    spans.extend(pair("Effort", self.effort.map_or("mặc định", Effort::as_str)));
                    spans.push(Span::styled(
                        format!("   model: {}", truncate(&r.model, 40)),
                        fg(theme::TX3),
                    ));
                }
                Row::Run => spans.push(Span::styled("Chạy", main)),
                Row::Remember => {
                    spans.push(Span::styled(format!("Chạy, không hỏi lại {}", r.playbook), main))
                }
                Row::Args => spans.push(Span::styled(
                    if self.args {
                        "Ẩn tham số"
                    } else {
                        "Xem tham số"
                    },
                    main,
                )),
                Row::No => spans.push(Span::styled("Không", main)),
            }
            if on {
                panel.focus = Some(panel.body.len());
            }
            let line = Line::from(spans);
            panel.line(if on { picked(line, cells) } else { line });
            if *row == Row::Effort {
                if over {
                    let limit = match r.max_requests {
                        Some(max) => format!("trần mỗi run: {}", group_digits(f64::from(max))),
                        None => format!("cảnh báo từ {}", group_digits(f64::from(r.warn_requests))),
                    };
                    panel.text(&format!("△ Run này có thể tốn tới ~{requests} request ({limit}). Gói miễn phí tính quota theo request mỗi ngày."), cells, fg(theme::THAM));
                }
                panel.blank();
            }
            if *row == Row::Args && self.args {
                for line in js::stringify_pretty(&r.args).lines().take(12) {
                    panel.line(Line::styled(
                        format!("    {}", truncate(line.trim_end(), cells.saturating_sub(4))),
                        fg(theme::TX3),
                    ));
                }
            }
        }
        panel
    }
}
