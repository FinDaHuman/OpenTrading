//! Conversation compaction:
//!
//! 1. Prune: old tool results (outside the last turns) become a one-line placeholder. Free — no request — and
//!    usually the bulk of the history.
//! 2. Summarize: if still too large (or the user asked), the model condenses everything but the last turns
//!    into a structured summary that keeps every sourced figure verbatim.
//!
//! The result replaces history: [compact marker (user), summary (assistant), …last turns]. The marker carries
//! what the harness derives from history, so it survives the head being dropped.

use crate::compact_marker::{compact_carry, compact_pair, is_compact_marker};
use crate::mentions::{clear_attachments, without_orphan_stubs};
use crate::messages::{calls, first_line, output_text};
use crate::tools::loaded::{loaded_prefix_of, loaded_tools};
use crate::tools::outcome::SOURCE_FAILED_PREFIX;
use crate::tools::todos::current_todos;
use indexmap::IndexSet;
use ot_base::{js, re};
use ot_llm::catalog::Limit;
use ot_llm::message::{Content, Message, Part, Role, ToolOutput, ToolResult};
use ot_llm::tokens;
use serde_json::Value;

/// Room kept free under the window for the answer and the summary request.
pub const SUMMARY_RESERVE: f64 = 20_000.0;
/// Default `autoCompactPercent`: compact at this share of (window − reserve).
pub const DEFAULT_COMPACT_PERCENT: f64 = 95.0;
pub const MIN_COMPACT_PERCENT: f64 = 50.0;
/// Above this there is no room left for one more turn of tool results before the hard limit.
pub const MAX_COMPACT_PERCENT: f64 = 95.0;
/// Smallest `compactWindow` cap accepted: the system prompt and tools alone take ~15k.
pub const MIN_COMPACT_WINDOW: f64 = 20_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContextLimits {
    /// Tokens a request may hold: the model's input limit (else its context), capped by `compactWindow`.
    pub window: f64,
    /// Kept free for the answer / summary.
    pub reserve: f64,
    /// Context size at which the next turn compacts first.
    pub threshold: f64,
    /// `compactWindow` lowered the model's window.
    pub capped: bool,
}

pub fn clamp_percent(percent: Option<f64>) -> f64 {
    percent
        .filter(|p| p.is_finite())
        .map_or(DEFAULT_COMPACT_PERCENT, |p| {
            (p + 0.5).floor().clamp(MIN_COMPACT_PERCENT, MAX_COMPACT_PERCENT)
        })
}

/// The whole window of the model by default. Some models accept less input than their context: the input
/// limit is what a request must fit. `cap` lowers it (Gemini's free tier allows 250k input tokens a minute,
/// so a larger request can never pass). None when the model's window is unknown.
pub fn context_limits(limit: Option<Limit>, cap: Option<f64>, percent: Option<f64>) -> Option<ContextLimits> {
    let limit = limit?;
    let some = |n: Option<f64>| n.filter(|n| *n > 0.0);
    let raw = some(limit.input).or(some(limit.context))?;
    let cap = some(cap).filter(|c| *c < raw);
    let window = cap.unwrap_or(raw);
    let reserve = some(limit.output)
        .unwrap_or(SUMMARY_RESERVE)
        .min(SUMMARY_RESERVE)
        .min((window / 4.0).floor());
    let threshold = ((window - reserve) * clamp_percent(percent) / 100.0).floor();
    Some(ContextLimits {
        window,
        reserve,
        threshold,
        capped: cap.is_some(),
    })
}

/// After a compaction that stays above the threshold, wait for this much growth.
const RECOMPACT_GROWTH_SHARE: f64 = 0.1;
/// Turns kept verbatim after the summary.
pub const KEEP_TURNS: usize = 2;
/// If the kept turns alone exceed this share of the window, keep one turn.
const TAIL_MAX_SHARE: f64 = 0.25;
/// Tool results shorter than this are not worth pruning.
const PRUNE_MIN_CHARS: usize = 500;
/// Old @-attachments are cleared before a request once this many tokens would be saved: each rewrite of old
/// history costs the provider's prefix cache, so it is done in batches.
pub const ATTACHMENT_PRUNE_TOKENS: u64 = 20_000;
/// Consecutive automatic failures before auto-compaction stops for the session.
pub const MAX_AUTO_FAILURES: u32 = 3;

pub const PRUNED_TEXT: &str =
    "(old result pruned to save context; call the tool again if you need these figures)";
/// For a data result, whose full text is in the session's evidence. A fresh fetch of market data differs from
/// the figures already cited, so the way back must not be calling the tool again.
fn pruned_evidence(id: &str) -> String {
    format!(
        "(old result pruned to save context; the exact copy as fetched: read_result id=\"{id}\". Call the tool again only for newer figures.)"
    )
}
/// How a pruned result starts; the second is the marker before 16/11/2026, still in saved sessions.
const PRUNED_PREFIXES: [&str; 2] = ["(old result pruned", "(đã dọn kết quả cũ"];
/// After the first line of a failed call: there was no data to fetch again.
pub const PRUNED_ERROR_TEXT: &str =
    "(this old call failed and its details were pruned; it returned no figures)";
const PRUNED_ERROR_HEAD_CHARS: usize = 200;
/// A kept turn's tool result longer than this is cut to its start and end when the kept turn alone is too
/// large.
pub const TAIL_RESULT_MAX_CHARS: usize = 8_000;
/// How a cut recent result starts its note; a result starting with it is never cut again.
const SHRUNK_PREFIX: &str = "(large result shortened";
/// Between the start and the end a cut result keeps.
const SHRUNK_GAP: &str = "\n[… middle cut …]\n";
/// Their results are small and carry state the harness or the model still needs.
const PROTECTED: [&str; 3] = ["todo_write", "load_skill", "ask_user"];

fn shrunk_note(id: Option<&str>, head: usize, tail: usize, total: usize) -> String {
    let rest = match id {
        Some(id) => format!("; the exact copy as fetched: read_result id=\"{id}\"."),
        None => "; the middle is no longer in context.".into(),
    };
    format!("{SHRUNK_PREFIX}: kept the first {head} and the last {tail} of {total} characters{rest})")
}

pub fn tokens_of(messages: &[Message]) -> u64 {
    tokens::tokens_of(&serde_json::to_value(messages).unwrap_or_default())
}

/// The head this large gets the lean summary variant (drops the analysis section).
pub const COMPACT_LEAN_TOKENS: u64 = 100_000;

/// Old results are pruned before the summary is asked for, so the figures of most calls are left only in
/// the answer of the same turn; a turn without a call has none to give.
const VERIFIED_FIGURES: &str = r#"Table: chỉ tiêu | giá trị | đơn vị | nguồn | thời điểm. Include only figures supported by a tool result with a source and time. Copy values and units verbatim, no rounding. When a result is pruned, enter every figure the answer of that same turn took from it, with its read_result id in the source column. The answer of a turn without a tool call supports no figure. Rows of an earlier summary's table that name a tool, a link or a read_result id stay as they are. Never enter user-provided, hypothetical or earlier-answer-only figures in this table; keep them under "Yêu cầu của người dùng" with their actual origin, never a tool name. If there are no supported figures, write (không có)."#;
/// Memory, the saved constraints and the investor profile are sent again with every request, so a summary
/// that copies them only keeps an old copy a later edit or delete cannot reach.
const MEMORY_LABELS: &str = r#"Do not copy the content of memory blocks ("[Memory · …]"), saved constraints or the investor profile: they are resent every turn. To refer to one, use its label, e.g. "bài học #7", "luận điểm HPG"."#;
const PREFERENCES: &str = "What the user said in this conversation about risk appetite, time horizon, tickers of interest and preferred presentation.";
const MISSING_DATA: &str = "Which tools or sources failed, how that was handled, and which figures are still missing. Never fill in numbers for the missing parts.";
/// The order and the answers let a resumed model say what came first.
const REQUEST_HISTORY: &str = "The overall goal. Then each user request on its own numbered line, in chronological order from the first, close to its original wording, followed by the answer that was given: one short sentence with its key figures as stated. Label figures the user provided or assumed as such; do not imply that an earlier answer was independently verified.";

/// Sent after the head when summarizing; the summary must stand in for everything above it. The model first
/// inventories the conversation in an <analysis> scratchpad, then writes the <summary>;
/// [`format_compact_summary`] keeps only the summary.
pub fn compact_prompt(instructions: Option<&str>, lean: bool) -> String {
    let mut sections = vec![
        "## Yêu cầu của người dùng",
        REQUEST_HISTORY,
        "## Ràng buộc và sở thích",
        PREFERENCES,
        "## Số liệu đã xác minh",
        VERIFIED_FIGURES,
    ];
    if !lean {
        sections.push("## Phân tích và kết luận đã đưa ra");
        sections.push("The main views, their assumptions, the risks raised.");
    }
    sections.extend([
        "## Lỗi và dữ liệu còn thiếu",
        MISSING_DATA,
        "## Việc đang dở và bước tiếp theo",
    ]);
    sections.push(if lean {
        "Unfinished work and what should be done next."
    } else {
        "Unfinished work and what to do next if the user wants."
    });
    let extra = instructions.map(str::trim).filter(|i| !i.is_empty());
    let extra = extra
        .map(|i| format!("\n\nThe user's extra instructions for the summary: {i}"))
        .unwrap_or_default();
    format!(
        "Summarise the whole conversation above so work can continue without rereading it. Reply in text only, no tool calls. Write in the conversation's language, keeping the section headings below as they are.\n\nFirst write a short <analysis> block as an inventory, no opinions: each tool called and how often; which tools failed and why; the data series fetched (ticker, period, source); each user question; skills loaded. This block is scratch and will be dropped.\nThen write the summary in a <summary> block with exactly these sections; write \"(không có)\" for an empty one:\n{MEMORY_LABELS}\n\n{}{extra}",
        sections.join("\n")
    )
}

/// The summary without the <analysis> scratchpad. A reply without the tags is taken whole; an <analysis> that
/// never closes means the reply was cut off (none).
pub fn format_compact_summary(text: &str) -> Option<String> {
    if let Some((_, rest)) = text.split_once("<analysis>")
        && !rest.contains("</analysis>")
    {
        return None;
    }
    let text = re!("(?s)<analysis>.*?</analysis>").replace_all(text, "");
    let body = match text.split_once("<summary>") {
        Some((_, rest)) => rest.split("</summary>").next().unwrap_or(rest),
        None => &text,
    };
    Some(body.trim().to_owned()).filter(|b| !b.is_empty())
}

/// Turns: each starts at a user message; tool calls and their results stay in one turn.
pub fn split_turns(messages: &[Message]) -> Vec<&[Message]> {
    let mut starts: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter(|(i, m)| *i == 0 || m.role == Role::User)
        .map(|(i, _)| i)
        .collect();
    starts.push(messages.len());
    starts.windows(2).map(|w| &messages[w[0]..w[1]]).collect()
}

/// How many messages come before the last `keep` turns.
fn old_messages(messages: &[Message], keep: usize) -> usize {
    let turns = split_turns(messages);
    turns
        .iter()
        .take(turns.len().saturating_sub(keep))
        .map(|t| t.len())
        .sum()
}

/// The first line of a result's text; none when it has none.
fn head_of(output: Option<&ToolOutput>) -> Option<&str> {
    let has_text = match output? {
        ToolOutput::Text { .. } | ToolOutput::ErrorText { .. } => true,
        ToolOutput::Json { value } | ToolOutput::ErrorJson { value } => value.is_string(),
        ToolOutput::Content { value } => value.iter().any(|p| p["type"] == "text" && p["text"].is_string()),
        _ => false,
    };
    has_text.then(|| first_line(output_text(output)))
}

/// The `<subagent_meta>` block of a spawn_subagent result, if any.
fn subagent_meta(output: Option<&ToolOutput>) -> Option<&str> {
    let Some(ToolOutput::Text { value } | ToolOutput::ErrorText { value }) = output else {
        return None;
    };
    re!("(?s)<subagent_meta>.*?</subagent_meta>")
        .find(value)
        .map(|m| m.as_str())
}

fn is_pruned(head: Option<&str>) -> bool {
    head.is_some_and(|h| PRUNED_PREFIXES.iter().any(|p| h.starts_with(p)))
}

/// Replaces a tool result's output where `change` gives one. Returns how many changed.
fn edit_results(messages: &mut [Message], change: impl Fn(&ToolResult) -> Option<ToolOutput>) -> usize {
    let mut changed = 0;
    for message in messages.iter_mut().filter(|m| m.role == Role::Tool) {
        let Content::Parts(parts) = &mut message.content else {
            continue;
        };
        for part in parts {
            if let Part::ToolResult(result) = part
                && !PROTECTED.contains(&result.tool_name.as_str())
                && let Some(output) = change(result)
            {
                result.output = Some(output);
                changed += 1;
            }
        }
    }
    changed
}

/// Replaces large tool results outside the last `keep` turns with a placeholder. Returns how many.
pub fn prune_tool_results(messages: &[Message], keep: usize) -> (Vec<Message>, usize) {
    let mut out = messages.to_vec();
    let old = old_messages(messages, keep);
    let pruned = edit_results(&mut out[..old], |result| {
        let output = result.output.as_ref();
        let head = head_of(output);
        let size = output.map_or(2, |o| {
            js::len(&js::stringify(&serde_json::to_value(o).unwrap_or_default()))
        });
        if size < PRUNE_MIN_CHARS || is_pruned(head) || output_text(output).ends_with(PRUNED_ERROR_TEXT) {
            return None;
        }
        let failed = matches!(
            output,
            Some(ToolOutput::ErrorText { .. } | ToolOutput::ErrorJson { .. })
        );
        // The loaded-tools line is how later turns know which deferred tools are callable; a subagent's
        // metadata block keeps its agent_id reachable for send_message.
        let value = if let Some(line) = head.filter(|h| loaded_prefix_of(h).is_some()) {
            format!("{line}\n{PRUNED_TEXT}")
        } else if let Some(meta) = subagent_meta(output) {
            format!("{PRUNED_TEXT}\n{meta}")
        } else if failed || head.is_some_and(|h| h.starts_with(SOURCE_FAILED_PREFIX)) {
            let head = js::head(head.unwrap_or_default(), PRUNED_ERROR_HEAD_CHARS);
            if head.is_empty() {
                PRUNED_ERROR_TEXT.into()
            } else {
                format!("{head}\n{PRUNED_ERROR_TEXT}")
            }
        } else if result.tool_name.starts_with("mcp__") && !result.tool_call_id.is_empty() {
            pruned_evidence(&result.tool_call_id)
        } else {
            PRUNED_TEXT.into()
        };
        Some(if failed {
            ToolOutput::error(value)
        } else {
            ToolOutput::text(value)
        })
    });
    (out, pruned)
}

/// Skills whose body was loaded with load_skill (its calls, and an earlier compaction's list).
fn loaded_skills(messages: &[Message]) -> Vec<String> {
    let mut names = IndexSet::new();
    for m in messages {
        if is_compact_marker(m) {
            names.extend(compact_carry(m).skills);
        }
        let loads = calls(m).filter(|c| c.tool_name == "load_skill");
        names.extend(loads.filter_map(|c| c.input["name"].as_str().map(str::to_owned)));
    }
    names.into_iter().collect()
}

/// Scales the measured context by how much the history shrank (system and tools are unchanged).
fn scaled(before: f64, from: &[Message], to: &[Message]) -> f64 {
    (before - tokens_of(from) as f64).max(0.0) + tokens_of(to) as f64
}

/// Files attached with `@` outside the last `keep` turns lose their content, when that saves at least
/// `min_tokens`. Returns how many.
pub fn prune_attachments(messages: &[Message], min_tokens: u64, keep: usize) -> (Vec<Message>, usize) {
    let mut out = messages.to_vec();
    let (pruned, saved) = clear_attachments(&mut out, old_messages(messages, keep));
    if pruned == 0 || saved < min_tokens {
        (messages.to_vec(), 0)
    } else {
        (out, pruned)
    }
}

/// Before a request: clears old attachments once they add up. The messages, how many, and the new context
/// size.
pub fn prune_attachments_for_request(
    history: &[Message],
    context_tokens: Option<f64>,
) -> Option<(Vec<Message>, usize, Option<f64>)> {
    let (messages, pruned) = prune_attachments(history, ATTACHMENT_PRUNE_TOKENS, KEEP_TURNS);
    let after = context_tokens.map(|before| scaled(before, history, &messages));
    (pruned > 0).then_some((messages, pruned, after))
}

/// Emergency step for the turns compaction keeps: when they alone exceed their share of the window, every
/// large tool result there keeps its start and its end plus a note. A result the model read back with
/// read_result is not cut again, so compaction cannot loop on "cut → read_result → cut".
pub fn shrink_recent_results(messages: &[Message], max_chars: usize) -> (Vec<Message>, usize) {
    let mut out = messages.to_vec();
    let shrunk = edit_results(&mut out, |result| {
        let output = result.output.as_ref();
        let text = match output {
            _ if result.tool_name == "read_result" => return None,
            Some(ToolOutput::Text { value }) => value.clone(),
            Some(ToolOutput::Json {
                value: Value::String(value),
            }) => value.clone(),
            Some(ToolOutput::Json { value }) => js::stringify(value),
            _ => return None,
        };
        let head = head_of(output);
        let total = js::len(&text);
        let marked = |h: &str| h.starts_with(SHRUNK_PREFIX) || loaded_prefix_of(h).is_some();
        if total <= max_chars
            || is_pruned(head)
            || head.is_some_and(marked)
            || subagent_meta(output).is_some()
        {
            return None;
        }
        let id = Some(result.tool_call_id.as_str())
            .filter(|id| !id.is_empty() && result.tool_name.starts_with("mcp__"));
        // A table's totals or a report's conclusion are often at the end: a quarter of what is kept.
        let tail = max_chars / 4;
        let (start, end) = (js::head(&text, max_chars - tail), js::tail(&text, tail));
        let note = shrunk_note(id, js::len(start), js::len(end), total);
        Some(ToolOutput::text(format!("{note}\n{start}{SHRUNK_GAP}{end}")))
    });
    (out, shrunk)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CompactOptions<'a> {
    /// Tokens of the last request (provider usage), or none to estimate.
    pub context_tokens: Option<f64>,
    /// None → no automatic threshold (manual only) and no tail cap.
    pub limits: Option<ContextLimits>,
    /// Manual /compact: summarize even below the threshold.
    pub manual: bool,
    /// Summarize when the pruned history is still at least this big, in place of the automatic threshold
    /// (idle compaction: 200k on a 1M window is far below it).
    pub summarize_above: Option<f64>,
    pub instructions: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Compacted {
    pub messages: Vec<Message>,
    pub before: f64,
    pub after: f64,
    pub pruned: usize,
    pub summary: Option<String>,
    /// Why summarizing failed (pruning, if any, still applied).
    pub error: Option<String>,
}

/// `summarize`: condenses the head (everything but the kept turns); it costs one request.
pub async fn compact_history<F: Future<Output = Result<String, String>>>(
    history: &[Message],
    options: CompactOptions<'_>,
    summarize: impl FnOnce(Vec<Message>, Option<String>) -> F,
) -> Compacted {
    let before = options
        .context_tokens
        .unwrap_or_else(|| tokens_of(history) as f64);
    let (messages, tools) = prune_tool_results(history, KEEP_TURNS);
    let (messages, files) = prune_attachments(&messages, 0, KEEP_TURNS);
    let pruned = tools + files;
    let after = scaled(before, history, &messages);
    let base = Compacted {
        messages,
        before,
        after,
        pruned,
        summary: None,
        error: None,
    };
    let above = options.summarize_above.or(options.limits.map(|l| l.threshold));
    if !options.manual && above.is_some_and(|above| after < above) {
        return base;
    }
    let turns = split_turns(&base.messages);
    let room = options
        .limits
        .map_or(f64::INFINITY, |l| l.window * TAIL_MAX_SHARE);
    let last = |keep: usize| turns[turns.len().saturating_sub(keep)..].concat();
    let keep = if tokens_of(&last(KEEP_TURNS)) as f64 > room {
        1
    } else {
        KEEP_TURNS
    };
    let mut tail = last(keep);
    let mut shrunk = 0;
    // Even one kept turn is too large: cut its large results, keeping a way back.
    if tokens_of(&tail) as f64 > room {
        (tail, shrunk) = shrink_recent_results(&tail, TAIL_RESULT_MAX_CHARS);
    }
    let head = turns[..turns.len().saturating_sub(keep)].concat();
    if turns.len() <= keep {
        // Too short to summarize: worth saying only when the user asked, unless cutting results helped.
        if shrunk == 0 {
            let error =
                (options.manual && !turns.is_empty()).then(|| "Hội thoại còn quá ngắn để tóm tắt.".into());
            return Compacted { error, ..base };
        }
        let after = scaled(before, history, &tail);
        return Compacted {
            messages: tail,
            after,
            pruned: pruned + shrunk,
            ..base
        };
    }
    let summary = match summarize(head.clone(), options.instructions.map(str::to_owned)).await {
        Ok(text) if text.trim().is_empty() => Err("Model trả về bản tóm tắt rỗng.".to_owned()),
        result => result.map(|text| text.trim().to_owned()),
    };
    let summary = match summary {
        Ok(summary) => summary,
        Err(error) => {
            return Compacted {
                error: Some(error),
                ..base
            };
        }
    };
    let mut messages = compact_pair(
        &summary,
        &loaded_tools(history),
        &loaded_skills(&head),
        &current_todos(history),
    )
    .to_vec();
    messages.extend(tail);
    // A kept "unchanged, see above" file stub may point into the summarized head.
    let messages = without_orphan_stubs(messages);
    let after = scaled(before, history, &messages);
    Compacted {
        messages,
        before,
        after,
        pruned: pruned + shrunk,
        summary: Some(summary),
        error: None,
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AutoCompact {
    pub context_tokens: f64,
    pub limits: Option<ContextLimits>,
    /// Context size right after the last compaction, when that stayed above the threshold.
    pub floor: Option<f64>,
    pub failures: u32,
    pub disabled: bool,
}

/// Whether the next turn should compact first.
pub fn should_auto_compact(state: &AutoCompact) -> bool {
    let Some(limits) = state
        .limits
        .filter(|_| !state.disabled && state.failures < MAX_AUTO_FAILURES)
    else {
        return false;
    };
    if state.context_tokens < limits.threshold {
        return false;
    }
    // Compacted already but still large: wait for real growth, or each turn would pay again — but no further
    // than half the room left under (window − reserve): with a threshold near the window, 10% of a 1M window
    // would lie past the window itself.
    state.floor.is_none_or(|floor| {
        let room = ((limits.window - limits.reserve - floor) / 2.0).max(0.0);
        state.context_tokens >= floor + (limits.window * RECOMPACT_GROWTH_SHARE).min(room)
    })
}

/// Idle compaction: a long conversation left alone is summarized before the next message, so that message
/// does not resend all of it. Provider caches last minutes, hence 15.
pub const IDLE_COMPACT_MINUTES: f64 = 15.0;
pub const IDLE_COMPACT_MIN_TOKENS: f64 = 200_000.0;
/// What the /config row cycles through (0 = off).
pub const IDLE_COMPACT_CHOICES: [f64; 4] = [15.0, 30.0, 54.0, 0.0];

/// Minutes to wait (0 = off) and the smallest conversation worth it, from config.json.
pub fn idle_compact_settings(config: &ot_base::config::Config) -> (f64, f64) {
    let minutes = config
        .number("idleCompact.minutes")
        .filter(|m| *m >= 0.0)
        .map(|m| (m + 0.5).floor());
    let off = config.str("autoCompact") == Some("off");
    let tokens = config.number("idleCompact.minTokens").filter(|t| *t > 0.0);
    (
        if off {
            0.0
        } else {
            minutes.unwrap_or(IDLE_COMPACT_MINUTES)
        },
        tokens.unwrap_or(IDLE_COMPACT_MIN_TOKENS),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    fn messages(v: &Value) -> Vec<Message> {
        serde_json::from_value(v.clone()).unwrap()
    }

    fn limits(v: &Value) -> Option<ContextLimits> {
        let n = |key: &str| v[key].as_f64().unwrap_or(0.0);
        let limits = || ContextLimits {
            window: n("window"),
            reserve: n("reserve"),
            threshold: n("threshold"),
            capped: v["capped"] == true,
        };
        v.is_object().then(limits)
    }

    #[test]
    fn as_before() {
        let module = "core/compact";
        let num = |a: &[Value], i: usize| a.get(i).and_then(Value::as_u64).map(|n| n as usize);
        check_plain(module, "clampPercent", |a| clamp_percent(a[0].as_f64()).into());
        check_plain(module, "contextLimits", |a| {
            let limit = a.first().and_then(|l| serde_json::from_value(l.clone()).ok());
            let opts = a.get(1).cloned().unwrap_or_default();
            context_limits(limit, opts["cap"].as_f64(), opts["percent"].as_f64()).map_or(Value::Null, |l| {
                json!({ "window": l.window, "reserve": l.reserve, "threshold": l.threshold, "capped": l.capped })
            })
        });
        check_plain(module, "compactPrompt", |a| {
            compact_prompt(
                a.first().and_then(Value::as_str),
                a.get(1) == Some(&json!("lean")),
            )
            .into()
        });
        check_plain(module, "formatCompactSummary", |a| {
            format_compact_summary(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "splitTurns", |a| json!(split_turns(&messages(&a[0]))));
        check_plain(module, "prunedEvidence", |a| {
            pruned_evidence(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "shrunkNote", |a| {
            shrunk_note(
                a[0].as_str(),
                num(a, 1).unwrap(),
                num(a, 2).unwrap(),
                num(a, 3).unwrap(),
            )
            .into()
        });
        check_plain(module, "pruneToolResults", |a| {
            let (messages, pruned) = prune_tool_results(&messages(&a[0]), num(a, 1).unwrap_or(KEEP_TURNS));
            json!({ "messages": messages, "pruned": pruned })
        });
        check_plain(module, "pruneAttachments", |a| {
            let min = num(a, 1).map_or(ATTACHMENT_PRUNE_TOKENS, |n| n as u64);
            let (messages, pruned) =
                prune_attachments(&messages(&a[0]), min, num(a, 2).unwrap_or(KEEP_TURNS));
            json!({ "messages": messages, "pruned": pruned })
        });
        check_plain(module, "shrinkRecentResults", |a| {
            let (messages, shrunk) =
                shrink_recent_results(&messages(&a[0]), num(a, 1).unwrap_or(TAIL_RESULT_MAX_CHARS));
            json!({ "messages": messages, "shrunk": shrunk })
        });
        check_plain(module, "shouldAutoCompact", |a| {
            should_auto_compact(&AutoCompact {
                context_tokens: a[0]["contextTokens"].as_f64().unwrap(),
                limits: limits(&a[0]["limits"]),
                floor: a[0]["floor"].as_f64(),
                failures: a[0]["failures"].as_u64().unwrap() as u32,
                disabled: a[0]["disabled"] == true,
            })
            .into()
        });
    }

    fn conversation(turns: usize, result: usize) -> Vec<Message> {
        let turn = |i: usize| {
            vec![
                Message::user(format!("câu {i}")),
                serde_json::from_value(json!({"role":"assistant","content":[
                    {"type":"tool-call","toolCallId":format!("c{i}"),"toolName":"mcp__ot__quote","input":{"n":i}}]})).unwrap(),
                serde_json::from_value(json!({"role":"tool","content":[{"type":"tool-result","toolCallId":format!("c{i}"),
                    "toolName":"mcp__ot__quote","output":{"type":"text","value":"x".repeat(result)}}]})).unwrap(),
                Message::assistant(format!("trả lời {i}")),
            ]
        };
        (1..=turns).flat_map(turn).collect()
    }

    fn window(window: f64, threshold: f64) -> Option<ContextLimits> {
        Some(ContextLimits {
            window,
            reserve: 0.0,
            threshold,
            capped: false,
        })
    }

    #[tokio::test]
    async fn prunes_first_and_summarizes_only_when_needed() {
        let history = conversation(5, 4000);
        let never = |_, _| async { panic!("no request is needed") };
        let options = CompactOptions {
            limits: window(100_000.0, 4_000.0),
            ..CompactOptions::default()
        };
        let pruned = compact_history(&history, options, never).await;
        assert_eq!((pruned.pruned, pruned.summary.is_none()), (3, true));
        assert!(pruned.after < pruned.before);

        let options = CompactOptions {
            manual: true,
            instructions: Some("ngắn"),
            ..options
        };
        let ask = |head: Vec<Message>, extra: Option<String>| async move {
            assert_eq!((split_turns(&head).len(), extra.as_deref()), (3, Some("ngắn")));
            Ok(" tóm tắt ".into())
        };
        let done = compact_history(&history, options, ask).await;
        assert!(is_compact_marker(&done.messages[0]));
        assert_eq!(done.messages[1], Message::assistant("tóm tắt"));
        assert_eq!(done.messages[2..], history[12..]);
        assert_eq!(compact_carry(&done.messages[0]).tools, ["mcp__ot__quote"]);
    }

    #[tokio::test]
    async fn a_failed_or_empty_summary_keeps_the_pruned_history() {
        let history = conversation(4, 4000);
        let options = CompactOptions {
            manual: true,
            ..CompactOptions::default()
        };
        let failed = compact_history(&history, options, |_, _| async { Err("hỏng".into()) }).await;
        assert_eq!(
            (failed.error.as_deref(), failed.messages.len()),
            (Some("hỏng"), history.len())
        );
        let empty = compact_history(&history, options, |_, _| async { Ok("  ".into()) }).await;
        assert_eq!(empty.error.as_deref(), Some("Model trả về bản tóm tắt rỗng."));
        let short = compact_history(&conversation(1, 10), options, |_, _| async { Ok("x".into()) }).await;
        assert_eq!(short.error.as_deref(), Some("Hội thoại còn quá ngắn để tóm tắt."));
    }

    #[tokio::test]
    async fn one_turn_larger_than_its_share_is_cut_at_both_ends() {
        let history = conversation(1, 40_000);
        let options = CompactOptions {
            limits: window(20_000.0, 5_000.0),
            ..CompactOptions::default()
        };
        let cut = compact_history(&history, options, |_, _| async { panic!() }).await;
        assert_eq!((cut.pruned, cut.error), (1, None));
        assert!(cut.after < 5_000.0);
    }
}
