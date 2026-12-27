//! A background subagent's result, or a finished desk run, reaches the main agent as a user-role message:
//! queued while an answer runs, sent on its own when idle, or put in front of the user's next message.

use crate::subagents::{Status, View};
use ot_base::re;
use ot_llm::retry::group_digits;

pub const AGENT_TAG: &str = "thong_bao_subagent";
pub const DESK_TAG: &str = "thong_bao_desk";
pub const AGENT_NOTE: &str = "This is the harness's automatic notice that a background subagent finished, not the user's words. The user has not seen this result: if it relates to what they are asking, summarise it for them (keeping sources and times).";
pub const DESK_NOTE: &str = "This is the harness's automatic notice that an ultradesk run finished, not the user's words. The user has not seen the result: present it to them, keeping data sources and times, and say clearly which parts are unverified or cut.";
/// Kept for sessions saved before the runtime text moved to English.
const LEGACY_AGENT_NOTE: &str = "Đây là thông báo tự động của harness khi một subagent chạy nền kết thúc, không phải lời người dùng. Người dùng chưa thấy kết quả này: nếu liên quan tới việc họ đang hỏi thì tóm tắt cho họ (giữ nguồn và thời điểm).";
const LEGACY_DESK_NOTE: &str = "Đây là thông báo tự động của harness khi một run ultradesk kết thúc, không phải lời người dùng. Người dùng chưa thấy kết quả: trình bày cho họ, giữ nguồn và thời điểm dữ liệu, và nói rõ phần chưa kiểm chứng hoặc bị cắt.";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub agent_id: String,
    pub kind: String,
    pub description: String,
    pub status: String,
    pub stats: String,
}

/// A finished background subagent.
pub fn agent_notice(view: &View) -> String {
    let empty = |text: &str, instead: &str| {
        if text.is_empty() {
            instead.to_owned()
        } else {
            text.to_owned()
        }
    };
    let result = if view.status == Status::Completed {
        empty(&view.text, "(the subagent gave no answer)")
    } else {
        let error = view.error.as_ref().map(|e| format!("Error: {e}"));
        let parts: Vec<String> = error
            .into_iter()
            .chain(Some(view.text.clone()).filter(|t| !t.is_empty()))
            .collect();
        empty(&parts.join("\n\n"), "(no result)")
    };
    let millis = view.ended_at.unwrap_or_default() - view.started_at.unwrap_or(view.created_at);
    format!(
        "<{AGENT_TAG}>\nagent_id: {} · type: {} · description: {} · status: {}\n<ket_qua>\n{result}\n</ket_qua>\n{} tool · {} token · {}s\n</{AGENT_TAG}>",
        view.id,
        view.kind,
        view.description,
        view.status.as_str(),
        view.tool_count,
        group_digits(view.tokens.total() as f64),
        (millis as f64 / 1000.0).round()
    )
}

/// Several notifications (and the note once) as one message.
pub fn notices_message(texts: &[String]) -> String {
    format!("{}\n{AGENT_NOTE}", texts.join("\n\n"))
}

/// A stored user message split into its notifications and what the user typed.
pub fn split_notices(text: &str) -> (Vec<Notice>, String) {
    let mut notices = Vec::new();
    let agent = re!(concat!(
        r"(?s)<thong_bao_subagent>\nagent_id: (\S+) · (?:type|loại): (\S+) · (?:description|mô tả): ([^\n]*?)",
        r" · (?:status|trạng thái): ([^\n]+)\n.*?\n([^\n]*)\n</thong_bao_subagent>"
    ));
    let rest = agent.replace_all(text, |m: &ot_base::Captures| {
        notices.push(Notice {
            agent_id: m[1].into(),
            kind: m[2].into(),
            description: m[3].into(),
            status: m[4].into(),
            stats: m[5].into(),
        });
        String::new()
    });
    let desk = re!(concat!(
        r"(?s)<thong_bao_desk>\nrun_id: (\S+) · playbook: (\S+) · (?:size|quy mô): \S+",
        r" · (?:status|trạng thái): ([^\n]+)\n.*?\n([^\n]*)\n</thong_bao_desk>"
    ));
    let mut rest = desk
        .replace_all(&rest, |m: &ot_base::Captures| {
            notices.push(Notice {
                agent_id: m[1].into(),
                kind: "ultradesk".into(),
                description: m[2].into(),
                status: m[3].into(),
                stats: m[4].into(),
            });
            String::new()
        })
        .into_owned();
    if !notices.is_empty() {
        for note in [DESK_NOTE, LEGACY_DESK_NOTE] {
            rest = rest.replace(note, "");
        }
        for note in [AGENT_NOTE, LEGACY_AGENT_NOTE] {
            rest = rest.replacen(note, "", 1);
        }
    }
    (notices, rest.trim().to_owned())
}

/// The user's own words, without notifications.
pub fn typed_text(query: &str) -> String {
    split_notices(query).1
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain};
    use serde_json::{Value, json};

    #[test]
    fn as_before() {
        let module = "core/subagents/notification";
        // Without an end it counted to the clock.
        let ended = calls(module, "notificationText")
            .into_iter()
            .filter(|c| c.args[0]["endedAt"].is_i64());
        for case in ended {
            let v = &case.args[0];
            let text = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
            let got = agent_notice(&View {
                id: text("id"),
                kind: text("type"),
                description: text("description"),
                status: Status::parse(&text("status")).unwrap(),
                created_at: v["createdAt"].as_i64().unwrap(),
                started_at: v["startedAt"].as_i64(),
                ended_at: v["endedAt"].as_i64(),
                tool_count: v["toolCount"].as_u64().unwrap() as u32,
                tokens: crate::subagents::Tokens {
                    input: v["usage"]["input"].as_u64().unwrap(),
                    output: v["usage"]["output"].as_u64().unwrap(),
                },
                text: text("text"),
                error: v["error"].as_str().map(str::to_owned),
                ..View::default()
            });
            assert_eq!(got, case.outcome.unwrap().as_str().unwrap());
        }
        check_plain(module, "noticesMessage", |a| {
            notices_message(&serde_json::from_value::<Vec<String>>(a[0].clone()).unwrap()).into()
        });
        check_plain(module, "splitNotices", |a| {
            let (notices, rest) = split_notices(a[0].as_str().unwrap());
            let list: Value = notices.iter().map(|n| {
                json!({ "agentId": n.agent_id, "type": n.kind, "description": n.description, "status": n.status, "stats": n.stats })
            }).collect();
            json!({ "notices": list, "rest": rest })
        });
        check_plain("core/memory/notebook/topics", "typedText", |a| {
            let (notices, rest) = split_notices(a[0].as_str().unwrap());
            json!({ "noticeOnly": !notices.is_empty() && rest.is_empty(), "text": rest })
        });
    }
}
