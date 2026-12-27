//! What the turn that runs is at. It claims only what the app knows: the todo in progress, the tool that runs,
//! whether the model thinks or writes.

use crate::chat::Call;
use crate::chat::steps::{self, Live};
use crate::ui::clock::spoken;
use indexmap::IndexMap;
use ot_core::agent::Event;
use ot_core::subagents::result::short_tokens;
use ot_core::subagents::tools::SPAWN_SUBAGENT;
use ot_core::tools::todos::{Todo, TodoStatus};
use ot_llm::retry::RetryNotice;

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
    tools: IndexMap<String, Call>,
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

/// Nothing heard for this long is said.
const STALL: i64 = 8000;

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
                call_id,
                name,
                label,
                input,
                ..
            } => {
                let call = Call {
                    name: name.clone(),
                    label: label.clone(),
                    ..Call::default()
                };
                self.tools.insert(call_id.clone(), call);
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

    fn verb(&self) -> String {
        if self.compacting {
            return "Đang nén hội thoại".into();
        }
        if let Some(call) = self.tools.values().next() {
            let agents = self.tools.values().filter(|c| c.name == SPAWN_SUBAGENT).count();
            if agents > 1 && agents == self.tools.len() {
                return format!("Đang chờ {agents} subagent");
            }
            let more = if self.tools.len() > 1 {
                format!(" và {} việc khác", self.tools.len() - 1)
            } else {
                String::new()
            };
            return steps::doing(call) + &more;
        }
        match self.phase {
            Some(Phase::Thinking) => "Đang suy luận".into(),
            Some(Phase::Writing) => "Đang viết câu trả lời".into(),
            None => "Đang làm việc".into(),
        }
    }

    pub fn live(&self, todos: Vec<Todo>, tips: bool, now: i64) -> Live {
        let trouble = self.retry.as_ref().map(|retry| {
            let left = ((retry.until - now as f64) / 1000.0).ceil().max(0.0);
            let wait = if left > 0.0 {
                format!("thử lại sau {left} giây")
            } else {
                "đang thử lại".into()
            };
            format!(
                "{} · {wait} (lần {}/{}) · esc dừng",
                crate::app::capitalized(&retry.label),
                retry.attempt,
                retry.max
            )
        });
        let doing = todos.iter().find(|t| t.status == TodoStatus::InProgress);
        let out = (self.billed + self.coming).round() as u64;
        // A handful at the start is noise.
        let tokens = if out >= 100 {
            format!(" · {} token", short_tokens(out))
        } else {
            String::new()
        };
        // Silence is worth a word: the request may hang.
        let silent = self.tools.is_empty() && self.paused_at.is_none() && now - self.last_sign >= STALL;
        let quiet = if silent {
            format!(" · im {}", spoken(now - self.last_sign))
        } else {
            String::new()
        };
        Live {
            doing: doing.map_or_else(|| self.verb(), |t| t.content.clone()),
            stats: format!("{}{tokens}{quiet} · esc dừng", spoken(self.worked(now))),
            trouble,
            todos,
            tip: (tips && self.worked(now) >= 10_000).then_some(self.tip),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_only_what_is_known() {
        let mut work = Work::new(0);
        assert_eq!(work.verb(), "Đang làm việc");
        let call = |id: &str, name: &str| Event::ToolStart {
            call_id: id.into(),
            name: name.into(),
            label: String::new(),
            input: serde_json::Value::Null,
            step: 1,
        };
        let start = |id: &str| call(id, "mcp__opentrading__valuation_run");
        let mut waits = Work::new(0);
        waits.heard(&call("a", SPAWN_SUBAGENT), 1);
        assert_eq!(waits.verb(), "Đang chờ subagent");
        waits.heard(&call("b", SPAWN_SUBAGENT), 1);
        assert_eq!(waits.verb(), "Đang chờ 2 subagent");
        work.heard(&start("a"), 1);
        work.heard(&start("b"), 2);
        assert_eq!(work.verb(), "Đang lấy định giá và 1 việc khác");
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
        assert_eq!(work.verb(), "Đang làm việc");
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
