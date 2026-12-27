//! What the failed calls of a turn add up to, read from the turn's messages: they are the same in a running
//! step, at the end of the turn, and in a saved session.
//!
//! Seeing a failure is not enough for a model to report it, so the turn keeps a list of the data it did not
//! get: the UI shows it whatever the model writes, and the model is reminded.

use crate::messages::{calls, output_text, results};
use crate::permission::denial::{AUTO_BLOCK_PREFIXES, RULE_DENY_PREFIXES, USER_DENY_PREFIXES};
use crate::reminder::remind;
use crate::tools::loaded::loaded_prefix_of;
use crate::tools::loop_guard::call_key;
use crate::tools::outcome::{SOURCE_FAILED_PREFIX, notice_alternatives, short_name};
use indexmap::{IndexMap, IndexSet};
use ot_base::re;
use ot_llm::message::{Message, Role};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolOutcome {
    Ok,
    SourceUnavailable,
    Deferred,
    InvalidCall,
    Denied,
    Aborted,
    Timeout,
    RateLimited,
    Quota,
    Transport,
    ToolError,
}

impl ToolOutcome {
    /// Neither a success nor a failure of the call itself.
    fn is_neutral(self) -> bool {
        matches!(self, Self::Deferred | Self::Denied | Self::Aborted)
    }

    /// The call could have brought data and did not.
    fn lost_data(self) -> bool {
        matches!(
            self,
            Self::SourceUnavailable | Self::Timeout | Self::RateLimited | Self::Quota | Self::Transport
        )
    }
}

/// Steps in a row with nothing but failures before the model is told to change course.
pub const FAILURE_STREAK_NUDGE: u32 = 4;
/// Then tools are switched off for a step, so the turn ends with an answer.
pub const FAILURE_STREAK_STOP: u32 = 8;

// English first, then the Vietnamese texts of sessions saved before 20/11/2026.
const DENIED: [&str; 8] = [
    "The user stopped a loop",
    "The tool call was cancelled",
    "Could not run",
    "This call needs the user's confirmation",
    "Người dùng dừng vòng lặp",
    "Lời gọi tool đã bị huỷ",
    "Không chạy được",
    "Lời gọi này cần người dùng xác nhận",
];

/// The kind of a tool result, from what the harness wrote in it.
pub fn classify_outcome(ok: bool, text: &str) -> ToolOutcome {
    if ok {
        let failed = text.starts_with(SOURCE_FAILED_PREFIX);
        return if failed {
            ToolOutcome::SourceUnavailable
        } else {
            ToolOutcome::Ok
        };
    }
    let deferred = re!("chưa (được nạp|có trong bước)|was not in this step|could not be sent with this step");
    let denied = [
        &AUTO_BLOCK_PREFIXES[..],
        &USER_DENY_PREFIXES,
        &RULE_DENY_PREFIXES,
        &DENIED,
    ]
    .concat();
    let invalid = re!(
        r#"^(Tham số (không hợp lệ|của )|Invalid arguments|The arguments of|Không có tool|No tool "|Model tried to call)"#
    );
    // `did not reconnect` and `[HTTP 5xx` are the MCP client's own lines for a server still down after the
    // wait for a reconnect, and for a 5xx it does not retry.
    let transport = re!(
        r"lỗi tạm thời|đang lỗi kết nối|chưa kết nối|temporary error|failing to connect|is not connected|did not reconnect|\[HTTP 5[0-9][0-9][,\]]|Connection closed|Streamable HTTP|fetch failed|ECONN"
    );
    if loaded_prefix_of(text).is_some() || deferred.is_match(text) {
        ToolOutcome::Deferred
    } else if denied.iter().any(|prefix| text.starts_with(prefix)) {
        ToolOutcome::Denied
    } else if invalid.is_match(text) {
        ToolOutcome::InvalidCall
    } else if re!(r"^Đã huỷ|^Cancelled\.|^Stopped\.|^Tool bị ngắt|^Tool interrupted").is_match(text) {
        ToolOutcome::Aborted
    } else if re!("hết quota|quota is exhausted").is_match(text) {
        ToolOutcome::Quota
    } else if re!("(?i)giới hạn tốc độ|rate-limit|Server yêu cầu chờ|asks to wait").is_match(text)
    {
        ToolOutcome::RateLimited
    } else if re!("(?i)quá thời gian|timed out|stopped after [0-9]+s|Hết thời gian").is_match(text) {
        ToolOutcome::Timeout
    } else if transport.is_match(text) {
        ToolOutcome::Transport
    } else {
        ToolOutcome::ToolError
    }
}

/// Data tools: an MCP tool, or a web read. A failed shell or file edit is not missing data.
fn brings_data(name: &str) -> bool {
    name.starts_with("mcp__") || name.starts_with("web_")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnFailures {
    /// Tools whose data the turn still lacks, by short name.
    pub gaps: Vec<String>,
    /// Steps in a row, up to the last one, where every call failed.
    pub streak: u32,
    /// A tool other than the harness's own (todo list, tool search, skills) returned something to answer from.
    pub usable: bool,
    /// A data tool returned data: with gaps and none of this, every source failed.
    pub fetched: bool,
    /// Data tools that returned an error of their own, by short name. Not gaps: the call may have been the
    /// model's mistake, but a turn where these are all it got has nothing to answer from.
    pub errored: Vec<String>,
}

/// Over the last turn in `messages` (from its user message).
pub fn turn_failures(messages: &[Message]) -> TurnFailures {
    let start = messages
        .iter()
        .rposition(|m| m.role == Role::User)
        .map_or(0, |i| i + 1);
    let mut inputs = HashMap::new();
    let mut missing: IndexMap<String, (&str, Vec<String>)> = IndexMap::new();
    let mut worked = HashSet::new();
    let mut errored = IndexSet::new();
    let mut out = TurnFailures::default();
    for message in &messages[start..] {
        inputs.extend(calls(message).map(|c| (c.tool_call_id.as_str(), &c.input)));
        if message.role != Role::Tool {
            continue;
        }
        let (mut failed, mut succeeded) = (false, false);
        for result in results(message) {
            let name = result.tool_name.as_str();
            let text = output_text(result.output.as_ref());
            // A refused call is no success, but nothing failed either.
            let outcome = classify_outcome(!result.output.as_ref().is_some_and(is_error), text);
            let key = call_key(name, inputs.get(result.tool_call_id.as_str()).copied());
            if outcome == ToolOutcome::Ok {
                succeeded = true;
                out.usable |= !matches!(name, "todo_write" | "tool_search" | "load_skill");
                out.fetched |= brings_data(name);
                missing.shift_remove(&key);
                worked.insert(short_name(name));
            } else if !outcome.is_neutral() {
                failed = true;
                if outcome == ToolOutcome::ToolError && brings_data(name) {
                    errored.insert(short_name(name).to_owned());
                }
                if outcome.lost_data() && brings_data(name) {
                    let other = outcome == ToolOutcome::SourceUnavailable;
                    let alternatives = if other {
                        notice_alternatives(text)
                    } else {
                        Vec::new()
                    };
                    missing.insert(key, (short_name(name), alternatives));
                }
            }
        }
        if succeeded {
            out.streak = 0;
        } else if failed {
            out.streak += 1;
        }
    }
    let gaps: IndexSet<&str> = missing
        .values()
        .filter(|(_, alternatives)| !alternatives.iter().any(|name| worked.contains(name.as_str())))
        .map(|(name, _)| *name)
        .collect();
    out.gaps = gaps.into_iter().map(str::to_owned).collect();
    out.errored = errored.into_iter().collect();
    out
}

fn is_error(output: &ot_llm::ToolOutput) -> bool {
    matches!(
        output,
        ot_llm::ToolOutput::ErrorText { .. } | ot_llm::ToolOutput::ErrorJson { .. }
    )
}

/// The answer the harness writes when the model gave none after every recovery and sources failed: it names
/// what is missing and states no figure. Tools that returned errors of their own are named too, without
/// calling them an outage.
pub fn gaps_answer(gaps: &[String], errored: &[String]) -> String {
    let names: IndexSet<&str> = gaps.iter().chain(errored).map(String::as_str).collect();
    let names = names.into_iter().collect::<Vec<_>>().join(", ");
    // An error of the tool's own may come from the question (a wrong ticker or period): no outage, no wait.
    let why = match (gaps.is_empty(), errored.is_empty()) {
        (true, _) => "tool báo lỗi",
        (false, false) => "tool báo lỗi, nguồn lỗi hoặc quá thời gian",
        (false, true) => "nguồn lỗi hoặc quá thời gian",
    };
    let next = if gaps.is_empty() {
        "Bạn kiểm tra lại mã hoặc kỳ trong câu hỏi rồi hỏi lại, hoặc hỏi phần dữ liệu khác."
    } else {
        "Bạn thử hỏi lại sau ít phút, hoặc hỏi phần dữ liệu khác."
    };
    format!(
        "Mình chưa trả lời được câu này vì chưa lấy được dữ liệu cần thiết: {names} ({why} trong lượt này).\n\nMình không đưa ra con số nào cho phần thiếu để tránh sai. {next}"
    )
}

/// Reminder for the next step, if the turn has one to give.
pub fn failure_nudge(gaps: &[String], streak: u32, threshold: u32) -> Option<String> {
    let mut lines = Vec::new();
    if !gaps.is_empty() {
        let gaps = gaps.join(", ");
        lines.push(format!("This turn has not got data from: {gaps}. When you answer, say plainly what is missing and do not fill in figures for it."));
    }
    if streak == threshold {
        lines.push(format!("{streak} steps in a row returned nothing but errors. Try another way, or answer with the data you have."));
    }
    (!lines.is_empty()).then(|| remind(&lines.join("\n")))
}

pub fn failure_streak_final() -> String {
    remind(
        "Too many steps in a row returned nothing but errors, so tools are off for this step. Answer with the data you have, say plainly what is missing, and do not fill in figures.",
    )
}

/// The line under the answer: from the harness, so it holds whatever the model wrote.
pub fn gaps_line(gaps: &[String]) -> String {
    format!(
        "! {} nguồn lỗi chưa khắc phục trong lượt này: {}",
        gaps.len(),
        gaps.join(", ")
    )
}

/// The same line under a subagent's result, which the main agent reads.
pub fn gaps_note(gaps: &[String]) -> String {
    format!(
        "! {} failed sources not recovered in this run: {}",
        gaps.len(),
        gaps.join(", ")
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    fn list(v: Option<&Value>) -> Vec<String> {
        v.map(|v| serde_json::from_value(v.clone()).unwrap_or_default())
            .unwrap_or_default()
    }

    fn name(outcome: ToolOutcome) -> &'static str {
        match outcome {
            ToolOutcome::Ok => "ok",
            ToolOutcome::SourceUnavailable => "source-unavailable",
            ToolOutcome::Deferred => "deferred",
            ToolOutcome::InvalidCall => "invalid-call",
            ToolOutcome::Denied => "denied",
            ToolOutcome::Aborted => "aborted",
            ToolOutcome::Timeout => "timeout",
            ToolOutcome::RateLimited => "rate-limited",
            ToolOutcome::Quota => "quota",
            ToolOutcome::Transport => "transport",
            ToolOutcome::ToolError => "tool-error",
        }
    }

    #[test]
    fn as_before() {
        let module = "core/loop/failures";
        check_plain(module, "classifyOutcome", |a| {
            name(classify_outcome(a[0].as_bool().unwrap(), a[1].as_str().unwrap())).into()
        });
        check_plain(module, "failureNudge", |a| {
            let threshold = a
                .get(1)
                .and_then(Value::as_u64)
                .map_or(FAILURE_STREAK_NUDGE, |n| n as u32);
            failure_nudge(
                &list(a[0].get("gaps")),
                a[0]["streak"].as_u64().unwrap() as u32,
                threshold,
            )
            .into()
        });
        check_plain(module, "gapsAnswer", |a| {
            gaps_answer(&list(a.first()), &list(a.get(1))).into()
        });
        check_plain(module, "gapsLine", |a| gaps_line(&list(a.first())).into());
        check_plain(module, "gapsNote", |a| gaps_note(&list(a.first())).into());
        check_plain(module, "turnFailures", |a| {
            let f = turn_failures(&serde_json::from_value::<Vec<Message>>(a[0].clone()).unwrap());
            json!({ "gaps": f.gaps, "streak": f.streak, "usable": f.usable, "fetched": f.fetched, "errored": f.errored })
        });
    }
}
