//! What an OpenTrading data server's result says about its own data. A source that failed comes back as a
//! normal result (`availability: "unavailable"`), so without this the model and the UI read an outage as
//! data. Nothing here retries: the model decides, from a line that says what happened and what it can do.
//! A wait or an alternative tool is stated only when the server gave one.

use ot_base::{js, re};
use serde_json::Value;

/// First line of a result whose source failed; the UI and compaction recognise it.
pub const SOURCE_FAILED_PREFIX: &str = "[Source failed]";
const MAX_WARNING_CHARS: usize = 160;
const MAX_ENVELOPE_CHARS: usize = 5_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Unavailable,
    Partial,
    Stale,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceState {
    pub availability: Availability,
    pub reason: Option<String>,
    pub retryable: Option<bool>,
    pub retry_after_s: Option<f64>,
    pub alternatives: Vec<String>,
    pub warning: Option<String>,
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// The state of a result that is not plainly available; none for anything else, JSON or not.
pub fn read_source_state(text: &str) -> Option<SourceState> {
    if text.len() > MAX_ENVELOPE_CHARS || !text.contains("\"availability\"") {
        return None;
    }
    let env: Value = serde_json::from_str(text).ok()?;
    let availability = match env.get("availability")?.as_str()? {
        "unavailable" => Availability::Unavailable,
        "partial" => Availability::Partial,
        "stale" => Availability::Stale,
        _ => return None,
    };
    Some(SourceState {
        availability,
        reason: env["reason"].as_str().map(str::to_owned),
        retryable: env["retryable"].as_bool(),
        retry_after_s: env["retry_after_s"].as_f64().filter(|s| *s > 0.0).map(f64::ceil),
        alternatives: strings(&env["alternatives"]).map(str::to_owned).collect(),
        warning: strings(&env["warnings"])
            .next()
            .map(|w| js::head(w, MAX_WARNING_CHARS).to_owned()),
    })
}

/// The tool's name as the server has it: `mcp__server__tool` → `tool`.
pub fn short_name(name: &str) -> &str {
    re!("^mcp__.+?__").find(name).map_or(name, |m| &name[m.end()..])
}

/// An order naming the call: "có thể thử lại" got a repeat in 1 of 3 runs where one would have worked. A
/// model has no way to wait, so a wait is said as a fact about the source, after the step it can take now.
fn next_step(state: &SourceState) -> String {
    let after = state
        .retry_after_s
        .map(|s| format!("This source can be retried after {s}s."));
    if !state.alternatives.is_empty() {
        let later = after
            .filter(|_| state.retryable != Some(false))
            .map(|a| format!(" {a}"))
            .unwrap_or_default();
        return format!(
            "Call {} in the very next step.{later}",
            state.alternatives.join(", ")
        );
    }
    if state.retryable == Some(false) {
        return "Calling again will not help.".into();
    }
    after.unwrap_or_else(|| {
        "Repeat this exact call once in the next step before concluding the data is missing.".into()
    })
}

/// The tools a stored notice named. Read from the notice because it is always the first line: the
/// envelope below it is followed by the provenance line, so the text as a whole is not JSON.
pub fn notice_alternatives(text: &str) -> Vec<String> {
    let line = text.split('\n').next().unwrap_or_default();
    let named = re!("(?:Call (.+?) in the very next step|Gọi (.+?) ngay ở bước kế tiếp)");
    let Some(m) = named.captures(line) else {
        return Vec::new();
    };
    m.get(1)
        .or(m.get(2))
        .map(|m| m.as_str().split(", ").map(str::to_owned).collect())
        .unwrap_or_default()
}

/// The line put before the result, so it is read before the envelope.
pub fn source_notice(tool: &str, state: &SourceState) -> String {
    let detail = |fallback: &str| format!(": {}", state.warning.as_deref().unwrap_or(fallback));
    match state.availability {
        Availability::Partial => {
            let detail = detail("the result is incomplete");
            format!("[Partial data]{detail}. State this limit when using the figures.")
        }
        Availability::Stale => {
            let detail = detail("the result is not the latest");
            format!("[Stale data]{detail}. State the figures' date when using them.")
        }
        Availability::Unavailable => {
            let why = match state.reason.as_deref() {
                Some("upstream_timeout") => "the source timed out",
                Some("upstream_down") => "the source is down",
                Some("upstream_rate_limited") => "the source is rate-limiting",
                Some("not_configured") => "the source is not configured",
                Some("auth_missing") => "the source needs a login",
                Some("recent_failure") => "the source just failed",
                Some("busy") => "the server is overloaded",
                _ => state
                    .warning
                    .as_deref()
                    .unwrap_or("the source is temporarily unavailable"),
            };
            format!(
                "{SOURCE_FAILED_PREFIX} {}: {why}. {} If it is still missing, report what is missing; never fill in numbers yourself.",
                short_name(tool),
                next_step(state)
            )
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    fn to_json(s: &SourceState) -> Value {
        let mut out = json!({ "availability": match s.availability {
            Availability::Unavailable => "unavailable", Availability::Partial => "partial", Availability::Stale => "stale" },
            "alternatives": s.alternatives });
        let mut put = |key: &str, v: Value| {
            if !v.is_null() {
                out[key] = v
            }
        };
        put("reason", json!(s.reason));
        put("retryable", json!(s.retryable));
        put("retryAfterS", json!(s.retry_after_s));
        put("warning", json!(s.warning));
        out
    }

    #[test]
    fn as_before() {
        let module = "core/tools/outcome";
        check_plain(module, "readSourceState", |a| {
            read_source_state(a[0].as_str().unwrap()).map_or(Value::Null, |s| to_json(&s))
        });
        check_plain(module, "noticeAlternatives", |a| {
            json!(notice_alternatives(a[0].as_str().unwrap()))
        });
        check_plain(module, "sourceNotice", |a| {
            let mut env = a[1].clone();
            env["retry_after_s"] = env["retryAfterS"].take();
            env["warnings"] = json!([env["warning"].take()]);
            source_notice(
                a[0].as_str().unwrap(),
                &read_source_state(&env.to_string()).unwrap(),
            )
            .into()
        });
    }
}
