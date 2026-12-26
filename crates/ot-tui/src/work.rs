//! The row that says what is being worked on. It claims only what the app knows: the todo in progress, the
//! tool that runs, whether the model thinks or writes.

use crate::chat::Look;
use crate::ui::clock::elapsed;
use crate::ui::text::{truncate, width};
use crate::ui::theme::{self, bold, fg, mix};
use indexmap::IndexMap;
use ot_core::agent::Event;
use ot_core::subagents::result::short_tokens;
use ot_core::tools::todos::{Todo, TodoStatus};
use ot_llm::retry::RetryNotice;
use ratatui::text::{Line, Span};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Thinking,
    Writing,
}

#[derive(Clone, Debug)]
pub struct Work {
    pub compacting: bool,
    started: i64,
    /// Waiting for the user does not count.
    paused: i64,
    paused_at: Option<i64>,
    /// Output tokens of finished requests, and an estimate of this one.
    billed: f64,
    coming: f64,
    last_sign: i64,
    tools: IndexMap<String, String>,
    phase: Option<Phase>,
    retry: Option<RetryNotice>,
    tip: &'static str,
}

const TIPS: [&str; 14] = [
    "Gõ tiếp khi agent đang làm: tin được xếp hàng và gửi khi xong (↑ để sửa)",
    "ctrl+s cất bản nháp, hỏi câu khác, rồi ctrl+s lấy lại",
    "ctrl+o mở rộng suy luận của model, kết quả tool và báo cáo của subagent",
    "ctrl+r tìm lại một câu hỏi cũ",
    "/skill <tên> bật một skill cho cả phiên",
    "/compact nén hội thoại khi context gần đầy",
    "shift+tab đổi chế độ quyền: chỉ đọc → sửa có hỏi → tự động",
    "/tasks xem các subagent chạy nền",
    "/export lưu hội thoại ra file Markdown",
    if cfg!(windows) {
        "alt+v dán ảnh từ clipboard (biểu đồ, BCTC chụp màn hình)"
    } else {
        "ctrl+v dán ảnh từ clipboard (biểu đồ, BCTC chụp màn hình)"
    },
    "ctrl+g soạn câu hỏi dài trong trình soạn thảo",
    "/watchlist quản lý danh sách mã theo dõi",
    "/profile cho OpenTrading biết khẩu vị đầu tư của bạn",
    "/model đổi model: model rẻ cho câu hỏi nhanh, model mạnh cho phân tích sâu",
];

/// Nothing heard for this long turns the glyph red over the next two seconds.
const STALL: i64 = 3000;

impl Work {
    pub fn new(now: i64) -> Self {
        Self {
            compacting: false,
            started: now,
            paused: 0,
            paused_at: None,
            billed: 0.0,
            coming: 0.0,
            last_sign: now,
            tools: IndexMap::new(),
            phase: None,
            retry: None,
            tip: TIPS[rand::random_range(0..TIPS.len())],
        }
    }

    pub fn compacting(now: i64) -> Self {
        Self {
            compacting: true,
            ..Self::new(now)
        }
    }

    pub fn pause(&mut self, waits: bool, now: i64) {
        match (waits, self.paused_at) {
            (true, None) => self.paused_at = Some(now),
            (false, Some(at)) => {
                self.paused += now - at;
                self.paused_at = None;
                self.last_sign = now;
            }
            _ => {}
        }
    }

    pub fn worked(&self, now: i64) -> i64 {
        (self.paused_at.unwrap_or(now) - self.started - self.paused).max(0)
    }

    pub fn heard(&mut self, event: &Event, now: i64) {
        self.last_sign = now;
        if !matches!(event, Event::Retry(_)) {
            self.retry = None;
        }
        // Reasoning is billed as output too.
        let tokens = |text: &str| ot_base::js::len(text) as f64 / 4.0;
        match event {
            Event::Text(text) => {
                self.coming += tokens(text);
                self.phase = Some(Phase::Writing);
            }
            Event::ThoughtStart => self.phase = Some(Phase::Thinking),
            Event::Thought(text) => {
                self.coming += tokens(text);
                self.phase = Some(Phase::Thinking);
            }
            Event::ToolStart {
                call_id, name, input, ..
            } => {
                self.tools.insert(call_id.clone(), name.clone());
                self.coming += tokens(&input.to_string());
                self.phase = None;
            }
            Event::ToolEnd { call_id, .. } => {
                self.tools.shift_remove(call_id);
                self.phase = None;
            }
            Event::Step { usage, .. } => {
                if let Some(output) = usage.output {
                    self.billed += output as f64;
                    self.coming = 0.0;
                }
                self.phase = None;
            }
            Event::Retry(notice) => {
                self.retry = Some(notice.clone());
                // A request cut off never ends its calls.
                (self.tools, self.phase) = Default::default();
            }
            Event::Error { .. } | Event::ThoughtEnd => self.phase = None,
            _ => {}
        }
    }

    fn verb(&self, doing: Option<&str>) -> String {
        if self.compacting {
            return "Đang nén hội thoại".into();
        }
        if let Some(doing) = doing {
            return doing.to_owned();
        }
        if let Some(name) = self.tools.values().next() {
            let more = if self.tools.len() > 1 {
                format!(" +{}", self.tools.len() - 1)
            } else {
                String::new()
            };
            return format!("Đang gọi {}{more}", ot_core::tools::outcome::short_name(name));
        }
        match self.phase {
            Some(Phase::Thinking) => "Đang suy luận".into(),
            Some(Phase::Writing) => "Đang viết câu trả lời".into(),
            None => "Đang làm việc".into(),
        }
    }

    pub fn draw(&self, todos: &[Todo], tips: bool, look: &Look) -> Vec<Line<'static>> {
        let (now, cells) = (look.now, look.width);
        if let Some(retry) = &self.retry {
            let left = ((retry.until - now as f64) / 1000.0).ceil().max(0.0);
            let wait = if left > 0.0 {
                format!("thử lại sau {left}s")
            } else {
                "đang thử lại…".into()
            };
            let text = format!(
                "{} · {wait} (lần {}/{}) · esc dừng",
                crate::app::capitalized(&retry.label),
                retry.attempt,
                retry.max
            );
            return vec![Line::from(vec![
                Span::styled("△ ", bold(theme::THAM)),
                Span::styled(truncate(&text, cells - 2), fg(theme::THAM)),
            ])];
        }
        let doing = todos.iter().position(|t| t.status == TodoStatus::InProgress);
        let verb = format!(
            "{}…",
            truncate(
                &self.verb(doing.map(|i| todos[i].content.as_str())),
                cells.saturating_sub(36).max(12)
            )
        );
        let quiet = !self.tools.is_empty() || self.paused_at.is_some();
        let stall = if quiet {
            0.0
        } else {
            ((now - self.last_sign - STALL) as f64 / 2000.0).clamp(0.0, 1.0)
        };
        let glyph = ["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"][(now / 110).rem_euclid(10) as usize];
        let color = mix(
            theme::around(&theme::WORK, now as f64 / 3000.0),
            theme::GIAM,
            stall,
        );
        let mut line = vec![Span::styled(format!("{glyph} "), bold(color))];
        line.extend(theme::shimmer(&verb, theme::TX, theme::THAM, now as f64 / 1000.0));
        let out = (self.billed + self.coming).round() as u64;
        // A handful at the start is noise.
        let tokens = if out >= 100 {
            format!(" · ↓ {} token", short_tokens(out))
        } else {
            String::new()
        };
        line.push(Span::styled(
            format!("  {}{tokens} · esc dừng", elapsed(self.worked(now))),
            fg(theme::TX3),
        ));
        let mut out = vec![Line::from(line)];
        let next = todos[doing.map_or(0, |i| i + 1)..]
            .iter()
            .find(|t| t.status == TodoStatus::Pending);
        let under = next
            .map(|t| format!("Tiếp: {}", t.content))
            .or_else(|| (tips && self.worked(now) >= 10_000).then(|| format!("Mẹo: {}", self.tip)));
        if let Some(under) = under {
            let text = truncate(&under, cells.saturating_sub(width("  ╰ ")));
            out.push(Line::from(vec![
                Span::styled("  ╰ ", fg(theme::RULE)),
                Span::styled(text, fg(theme::TX3)),
            ]));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_only_what_is_known() {
        let mut work = Work::new(0);
        assert_eq!(work.verb(None), "Đang làm việc");
        let start = |id: &str| Event::ToolStart {
            call_id: id.into(),
            name: "mcp__opentrading__valuation_run".into(),
            label: String::new(),
            input: serde_json::Value::Null,
            step: 1,
        };
        work.heard(&start("a"), 1);
        work.heard(&start("b"), 2);
        assert_eq!(work.verb(None), "Đang gọi valuation_run +1");
        assert_eq!(work.verb(Some("So P/E")), "So P/E");
        work.heard(&Event::Text("x".repeat(800)), 3);
        assert_eq!(work.coming.round(), 202.0);
        let retry = RetryNotice {
            attempt: 1,
            max: 4,
            delay_ms: 0.0,
            until: 5000.0,
            label: "quá tải".into(),
        };
        work.heard(&Event::Retry(retry), 4);
        assert_eq!(work.verb(None), "Đang làm việc");
        work.heard(&Event::Progress, 5);
        assert!(work.retry.is_none());
    }

    #[test]
    fn waiting_for_the_user_does_not_count() {
        let mut work = Work::new(0);
        work.pause(true, 1000);
        work.pause(true, 5000);
        assert_eq!(work.worked(9000), 1000);
        work.pause(false, 9000);
        assert_eq!(work.worked(10_000), 2000);
    }
}
