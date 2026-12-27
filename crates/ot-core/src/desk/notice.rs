//! A finished run reaches the main agent as one message, whatever the number of its agents.

use super::sanitize::clean_text;
use super::{AgentStatus, Cut, RunStatus, RunView};
use crate::notices::DESK_TAG;
use ot_base::js;
use ot_llm::retry::group_digits;

/// One run cannot flood the main context.
const MAX_RESULT_CHARS: usize = 20_000;
const MAX_GAPS_CHARS: usize = 1000;

fn result_text(view: &RunView) -> String {
    let Some(result) = &view.result else {
        return view
            .error
            .as_ref()
            .map_or("(no result)".into(), |e| format!("Error: {e}"));
    };
    let text = clean_text(result);
    let len = js::len(&text);
    if len <= MAX_RESULT_CHARS {
        return text;
    }
    format!(
        "{}\n… ({} characters cut)",
        js::head(&text, MAX_RESULT_CHARS),
        group_digits((len - MAX_RESULT_CHARS) as f64)
    )
}

/// Agents that answered without some of their sources. A typed answer looks complete whatever is missing, so
/// the main agent is told what to say.
fn gaps_text(view: &RunView) -> Option<String> {
    let answered = view
        .agents
        .iter()
        .filter(|a| matches!(a.status, AgentStatus::Done | AgentStatus::Cached));
    let gapped: Vec<String> = answered
        .filter(|a| !a.data_gaps.is_empty())
        .map(|a| format!("{} ({})", a.label, a.data_gaps.join(", ")))
        .collect();
    let mut list = gapped.join("; ");
    if js::len(&list) > MAX_GAPS_CHARS {
        list = format!(
            "{}… ({} agents in all)",
            js::head(&list, MAX_GAPS_CHARS),
            gapped.len()
        );
    }
    let n = gapped.len();
    (n > 0).then(|| format!("Missing data: {n} agents answered without some sources because those tools failed, so the parts built on them are incomplete — say so, do not fill them in: {list}."))
}

pub fn desk_notice(view: &RunView) -> String {
    let status = match view.status {
        RunStatus::Partial => "partly done",
        other => other.as_str(),
    };
    let count = |status| view.agents.iter().filter(|a| a.status == status).count();
    let (failed, skipped) = (count(AgentStatus::Failed), count(AgentStatus::Skipped));
    let cut = view
        .cut
        .filter(|c| *c != Cut::Stop)
        .map(|cut| format!("Cut short: {} Continue: /desk resume {}", cut.text(), view.id));
    let lost = (failed + skipped > 0).then(|| format!("{failed} agents failed, {skipped} agents did not run (their results are \"unverified\", not \"wrong\")."));
    let c = view.counters;
    let seconds = ((view.ended_at.unwrap_or(view.created_at) - view.created_at) as f64 / 1000.0).round();
    let lines = [
        Some(format!("<{DESK_TAG}>")),
        Some(format!(
            "run_id: {} · playbook: {} · size: {} · status: {status}",
            view.id,
            view.playbook,
            view.size.as_str()
        )),
        cut,
        lost,
        gaps_text(view),
        Some(format!("<ket_qua>\n{}\n</ket_qua>", result_text(view))),
        Some(format!(
            "{} agents ({} reused from the journal) · {} request · {} token · {seconds}s",
            c.agents,
            c.cached,
            group_digits(f64::from(c.requests)),
            group_digits(c.tokens.total() as f64)
        )),
        Some(format!("</{DESK_TAG}>")),
    ];
    lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::{Counters, DeskAgent, Size};
    use super::*;
    use crate::subagents::Tokens;
    use ot_golden::plain;
    use serde_json::Value;

    #[test]
    fn as_before() {
        for case in ot_golden::calls("core/desk/notification", "deskNotification") {
            let v = plain(&case.args[0]);
            // Results were anything once; every playbook returns text.
            if v.get("result").is_some_and(|r| !r.is_string()) || v["endedAt"].is_null() {
                continue;
            }
            let text = |v: &Value, key: &str| v[key].as_str().map(str::to_owned);
            let agent = |a: &Value| DeskAgent {
                label: text(a, "label").unwrap(),
                status: match a["status"].as_str().unwrap() {
                    "done" => AgentStatus::Done,
                    "cached" => AgentStatus::Cached,
                    "failed" => AgentStatus::Failed,
                    "skipped" => AgentStatus::Skipped,
                    _ => AgentStatus::Queued,
                },
                data_gaps: serde_json::from_value(a.get("dataGaps").cloned().unwrap_or(Value::Array(vec![])))
                    .unwrap(),
                ..DeskAgent::default()
            };
            let count = |key: &str| v["counters"][key].as_u64().unwrap();
            let statuses = [
                RunStatus::Running,
                RunStatus::Paused,
                RunStatus::Done,
                RunStatus::Partial,
                RunStatus::Failed,
                RunStatus::Stopped,
            ];
            let view = RunView {
                id: text(&v, "id").unwrap(),
                playbook: text(&v, "playbook").unwrap(),
                size: Size::parse(v["size"].as_str().unwrap()).unwrap(),
                status: statuses.into_iter().find(|s| s.as_str() == v["status"]).unwrap(),
                cut: [Cut::Quota, Cut::Rate, Cut::Agents, Cut::Requests, Cut::Stop]
                    .into_iter()
                    .find(|c| v["cut"] == c.as_str()),
                agents: v["agents"].as_array().unwrap().iter().map(agent).collect(),
                created_at: v["createdAt"].as_i64().unwrap(),
                ended_at: v["endedAt"].as_i64(),
                counters: Counters {
                    agents: count("agents") as u32,
                    cached: count("cached") as u32,
                    requests: count("requests") as u32,
                    tokens: Tokens {
                        input: count("input"),
                        output: count("output"),
                    },
                },
                result: text(&v, "result"),
                error: text(&v, "error"),
                ..RunView::default()
            };
            assert_eq!(desk_notice(&view), case.outcome.unwrap().as_str().unwrap());
        }
    }
}
