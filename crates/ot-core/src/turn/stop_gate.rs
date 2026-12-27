//! When a turn may end. Every harness ends a turn when the model calls no tool; what differs is the gate at
//! that point. This one is code only — no model call judges the answer — and spends a request only on a
//! final step that is already broken, never on a valid answer.

use super::figures::{Numbers, answer_figures, source_numbers, traces_to, ungrounded_figures};
use super::markup::{is_call_tag, strip_markup};
use crate::ablation::Ablations;
use crate::messages::{output_json, parts, results};
use crate::tools::todos::{
    LEGACY_TODO_PREFIX, TODO_PREFIX, TODO_WRITE, VI_TODO_PREFIX, has_open_todos, todos_of,
};
use indexmap::IndexSet;
use ot_base::{js, look, re};
use ot_llm::message::{Message, Part, Role};
use serde::Deserialize;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Recovery requests a turn may spend at most: the gate never loops.
pub const MAX_RECOVERIES: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RecoveryKind {
    Malformed,
    TextCall,
    Length,
    Empty,
    Promise,
    Fragment,
    Unfetched,
    Draft,
    QuestionEcho,
    NudgeEcho,
    /// Stopped by the provider's filters: only ever given up on.
    Blocked,
}

impl RecoveryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::TextCall => "text-call",
            Self::Length => "length",
            Self::Empty => "empty",
            Self::Promise => "promise",
            Self::Fragment => "fragment",
            Self::Unfetched => "unfetched",
            Self::Draft => "draft",
            Self::QuestionEcho => "question-echo",
            Self::NudgeEcho => "nudge-echo",
            Self::Blocked => "blocked",
        }
    }
}

/// What the last request's final step produced.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LastStep {
    /// Text of that step only (an earlier step's preamble is not an answer).
    pub text: String,
    /// What the user typed this turn, to spot an answer that only repeats it.
    pub user_text: String,
    pub tool_names: Vec<String>,
    /// The unified finish reason (stop, length, content-filter…).
    pub finish: Option<String>,
    /// The provider's own (Gemini: MALFORMED_FUNCTION_CALL, SAFETY…).
    pub raw_finish: Option<String>,
    /// The step came right after tool results.
    pub after_tools: bool,
    /// A tool already ran in this turn (a fragment is only judged on a turn without any).
    pub tools_in_turn: bool,
    /// A tool other than todo_write ran in this turn: there is data to answer from.
    pub data_in_turn: bool,
    /// Data tools whose data the turn lacks.
    pub gaps: Vec<String>,
    /// Whether any tool other than the harness's own returned something.
    pub usable_data: Option<bool>,
    /// A data tool returned data in this turn.
    pub fetched_data: Option<bool>,
    /// Data tools that returned an error of their own this turn.
    pub errored: Vec<String>,
    /// Figures presented as fetched data with nothing behind them (see [`unfetched_figures`]).
    pub unfetched: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Accept,
    /// Send the model back with `nudge`; `tools`: whether it may call any.
    Continue {
        kind: RecoveryKind,
        nudge: String,
        tools: bool,
    },
    /// Broken and no recovery left (or none would help): end the turn and say so.
    GiveUp(RecoveryKind),
}

const RESCUE_MALFORMED: &str = "<nhac_nho>\nThe last tool call was malformed, so it did not run. Call the tool again with valid arguments, or answer the user if you have enough data.\n</nhac_nho>";
/// The step was only a tool call written as text. Tools stay on: the empty-answer rescue would turn them off
/// right after tool results, and the model then does in its head the arithmetic it meant to run.
const RESCUE_TEXT_CALL: &str = "<nhac_nho>\nThe last tool call was written out as text in the answer, so it did not run. Make that call as a real tool call in this step, or answer the user if you have enough data. Never write tool-call tags as text.\n</nhac_nho>";
const RESCUE_LENGTH: &str = "<nhac_nho>\nThe answer was cut off at the output length limit. Continue right where it stopped: no apology, no recap of what was written.\n</nhac_nho>";
/// The answer, or a tool when data is missing.
const RESCUE_EMPTY: &str = "<nhac_nho>\nYou have not written any answer for the user. Answer now from the data you have, or call a tool if data is missing. Do not write a task-status line.\n</nhac_nho>";
const RESCUE_PROMISE: &str = "<nhac_nho>\nThe last step ended without any tool call. If data is missing, call a tool in this step; if you have enough, answer the user.\n</nhac_nho>";
const RESCUE_FRAGMENT: &str =
    "<nhac_nho>\nAnswer the user's latest message above directly; call tools if you need data.\n</nhac_nho>";
const RESCUE_UNFETCHED: &str = "<nhac_nho>\nNo tool has run in this turn. Call a tool for the data in this step before writing any figures; if it cannot be fetched, say the data is missing and write no numbers.\n</nhac_nho>";
const RESCUE_DRAFT: &str = "<nhac_nho>\nYou have not written the answer for the user. Write the complete answer now from the tool results above, following the loaded skill's structure; mark any section without data as missing. Do not write an outline, a plan or tool names.\n</nhac_nho>";
/// A draft written before any data came: fetch first, or answer.
const RESCUE_DRAFT_FETCH: &str = "<nhac_nho>\nYou have not written the answer for the user and no data was fetched this turn. Call tools for the data in this step, then answer; do not write an outline, a plan or tool names.\n</nhac_nho>";
/// The answer only restated a harness instruction, in a turn with something to answer from.
const RESCUE_NUDGE_ECHO: &str = "<nhac_nho>\nYour last reply repeated an instruction instead of answering. Write the answer for the user now, in the user's language, from the tool results above; say which parts are missing and write no figures for them. Do not write instructions.\n</nhac_nho>";
/// Where tools are off there is no `shell`, so a figure still missing is worked out in the answer itself,
/// every input written out and the result marked as the model's own estimate.
macro_rules! estimate_rule {
    () => {
        r#"If a figure still has to be computed, work it out from exactly the numbers the tools returned: write the formula with every input number, and mark the result "tự tính, ước tính"."#
    };
}
/// Tools off.
const RESCUE_EMPTY_FINAL: &str = concat!(
    "Answer the user's question from the tool results above. Call no more tools. ",
    estimate_rule!()
);
/// Last empty-answer rescue: data is in the turn, write the final answer now.
const RESCUE_ANSWER_NOW: &str = concat!(
    "Write the final answer for the user NOW, in the requested format, using only the numbers the tools returned above. ",
    estimate_rule!(),
    " No long reasoning, no tool calls, no empty answer."
);
/// How the gap rescue starts: the loop leaves out the failure reminder beside it (same gaps).
pub const GAPS_RESCUE_START: &str = "<nhac_nho>\nThese sources returned no data this turn:";

/// What a turn that fetched no data is missing: failed sources, and data tools that returned errors.
#[derive(Clone, Debug, PartialEq)]
pub struct NoData {
    pub gaps: Vec<String>,
    pub errored: Vec<String>,
}

/// The data tools a turn called with nothing to show for it; none when some data came back. Tools that
/// returned errors of their own count only when nothing else gave anything to answer from.
pub fn no_data_from(last: &LastStep) -> Option<NoData> {
    if last.fetched_data != Some(false) {
        return None;
    }
    let gaps = last.gaps.clone();
    let errored: Vec<String> = if last.usable_data == Some(true) {
        Vec::new()
    } else {
        last.errored
            .iter()
            .filter(|name| !gaps.contains(name))
            .cloned()
            .collect()
    };
    (!gaps.is_empty() || !errored.is_empty()).then_some(NoData { gaps, errored })
}

/// An empty answer when every data source of the turn failed: answer about what is missing. Tools that
/// returned errors of their own are not called an outage: the error may come from the call's arguments, so
/// the answer quotes what the tool said, and with tools on (`retry`) a corrected call is allowed.
pub fn rescue_gaps(gaps: &[String], errored: &[String], retry: bool) -> String {
    let names: IndexSet<&str> = gaps.iter().chain(errored).map(String::as_str).collect();
    let names = names.into_iter().collect::<Vec<_>>().join(", ");
    if errored.is_empty() {
        return format!(
            "{GAPS_RESCUE_START} {names}. Write the answer for the user now: say which parts could not be fetched and why (source error, timeout), use the other data you have, never fill in numbers for the missing parts, suggest trying again later. Do not say you are fixing or reconnecting the source. Do not write reminder lines or system tags.\n</nhac_nho>"
        );
    }
    let fix = if retry {
        " If an error came from your call's arguments, call the tool again with corrected arguments instead."
    } else {
        ""
    };
    format!(
        "{GAPS_RESCUE_START} {names}.{fix} Write the answer for the user now, in the user's language: say which parts could not be fetched and what the tool's error said, use the other data you have, never fill in numbers for the missing parts. Do not call a source down unless its error says so. Do not say you are fixing or reconnecting the source. Do not write reminder lines or system tags.\n</nhac_nho>"
    )
}

fn nfc(text: &str) -> String {
    text.nfc().collect()
}

/// Lower-case words: runs of letters and digits.
fn words(text: &str) -> Vec<String> {
    re!(r"[\p{L}\p{N}]+")
        .find_iter(&text.to_lowercase())
        .map(|m| m.as_str().to_owned())
        .collect()
}

/// The whole answer is the user's question again. Only bare questions count: one that adds a figure the
/// question lacks, offers a choice or speaks to the user is a clarification, and the user must see it.
fn echoes_question(answer: &str, question: &str) -> bool {
    const OVERLAP: f64 = 0.7;
    let asks_user = look!(
        r"(?i)(?<![\p{L}\p{N}])((bạn|anh|chị|quý khách)\s+(\p{L}+\s+)?(muốn|cần|định|đang|hỏi|nói|ý|quan tâm)|hay(?!\p{L})|hoặc|(do|did|would|should)\s+(you|i))(?![\p{L}\p{N}])"
    );
    let trimmed = answer.trim();
    // The markers of a numbered list of questions are no words of it. Options to choose from have lines that
    // ask nothing and keep theirs, and so does a longer number: "2025. " is content.
    let questions = trimmed
        .split('\n')
        .all(|l| l.trim().is_empty() || l.trim_end().ends_with('?'));
    let text = if questions {
        re!(r"(?m)^[\t ]*[0-9]{1,2}[.)][\t ]+")
            .replace_all(trimmed, "")
            .into_owned()
    } else {
        trimmed.to_owned()
    };
    if !text.ends_with('?') || text.contains(['.', '!', '。', '！', '？']) || asks_user.is_match(&nfc(&text))
    {
        return false;
    }
    let original: IndexSet<String> = words(&nfc(&re!(r"https?://\S+").replace_all(question, "")))
        .into_iter()
        .collect();
    let parts: Vec<Vec<String>> = text
        .split('?')
        .map(|p| words(&nfc(p)))
        .filter(|p| !p.is_empty())
        .collect();
    original.len() >= 4
        && !parts.is_empty()
        && parts.iter().all(|part| {
            let distinct: IndexSet<&String> = part.iter().collect();
            let number = |w: &str| w.chars().any(char::is_numeric);
            if distinct.iter().any(|w| number(w) && !original.contains(*w)) {
                return false;
            }
            let overlap = distinct.iter().filter(|w| original.contains(**w)).count();
            overlap >= 4 && overlap as f64 / distinct.len() as f64 >= OVERLAP
        })
}

/// Above this, the text is an answer of its own.
const INSTRUCTION_MAX_CHARS: usize = 400;

/// Sentences without list markers; a marker left alone by the split is no sentence.
fn sentences_of(text: &str) -> Vec<String> {
    // The break after ".", "!" or "?" eats the space: mark it, then split.
    let broken = re!(r"([.!?])\s+").replace_all(text, "$1\n");
    broken
        .split('\n')
        .map(|s| {
            re!(r"^[\s>*_•-]+|^[0-9]+[.)]\s*")
                .replace(s, "")
                .trim()
                .to_owned()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// The whole answer reads as an instruction to the model about a missing answer, not as an answer: every
/// sentence is an English order to report. Quoted text is left out (an instruction may quote the sentence
/// to write). Any other sentence, a figure or a first person makes it an answer.
pub fn echoes_instruction(text: &str) -> bool {
    // Verbs of reporting an instruction starts with; most are nouns too ("Report date…"), hence the word an
    // order goes on with. Verbs that also start advice to the user ("use", "call", "keep") are left out.
    let imperative = look!(concat!(
        r"(?i)^((if|when|where|for)\s[^.;:!?]{1,160}?,\s*(then\s+)?)?((do not|don['’]t|never)\s+",
        r"(write|fill|invent|guess|estimate|make up|fabricate|repeat|include|mention|state|report|claim|call|use)",
        r"|(clearly\s+)?(state|say|report|write|answer|mention|reply|respond|explain|indicate|tell|inform)\s+",
        r"(clearly|plainly|explicitly|briefly|which|what|that|whether|the|an?|this|no|now|only|any|all|each|it|in|from|with)",
        r")(?![\p{L}\p{N}])"
    ));
    let topic = look!(
        r"(?i)(?<![\p{L}\p{N}])(no data|missing|unavailable|not available|tools?|the user|the answer)(?![\p{L}\p{N}])"
    );
    let first_person = look!(r"(?<![\p{L}\p{N}])(I|me|my|we|our)(?![\p{L}\p{N}])");
    let body = nfc(&strip_echoes(&visible(text), true));
    let body = re!("^[\"“]([^\"“”]*)[\"”]$").replace(body.trim(), "$1");
    if body.is_empty() || js::len(&body) > INSTRUCTION_MAX_CHARS {
        return false;
    }
    let unquoted = re!("\"[^\"\n]*\"|“[^”\n]*”").replace_all(&body, "");
    if !topic.is_match(&unquoted) || first_person.is_match(&unquoted) || !answer_figures(&unquoted).is_empty()
    {
        return false;
    }
    let sentences = sentences_of(&unquoted);
    !sentences.is_empty() && sentences.iter().all(|s| imperative.is_match(s))
}

/// Every sentence the rescues are made of, as words.
static RESCUE_SENTENCES: LazyLock<Vec<String>> = LazyLock::new(|| {
    let fixed = [
        RESCUE_EMPTY,
        RESCUE_PROMISE,
        RESCUE_FRAGMENT,
        RESCUE_UNFETCHED,
        RESCUE_DRAFT,
        RESCUE_DRAFT_FETCH,
        RESCUE_EMPTY_FINAL,
        RESCUE_NUDGE_ECHO,
        RESCUE_ANSWER_NOW,
        RESCUE_MALFORMED,
        RESCUE_TEXT_CALL,
    ];
    let gaps = [
        rescue_gaps(&[], &[], false),
        rescue_gaps(&[], &["x".into()], true),
    ];
    fixed
        .into_iter()
        .chain(gaps.iter().map(String::as_str))
        .flat_map(|nudge| sentences_of(&re!("</?nhac_nho>").replace_all(nudge, "")))
        .map(|s| words(&s).join(" "))
        .collect()
});

/// The whole answer is sentences of the harness's own rescues, word for word, maybe cut short.
pub fn copies_rescue(text: &str) -> bool {
    let body = nfc(&strip_echoes(&visible(text), true));
    let body = re!(r"^\s*These sources returned no data this turn:[^.\n]*\.").replace(&body, "");
    let sentences: Vec<Vec<String>> = sentences_of(&body)
        .iter()
        .map(|s| words(s))
        .filter(|w| !w.is_empty())
        .collect();
    !sentences.is_empty()
        && sentences.iter().all(|sentence| {
            let start = format!("{} ", sentence.join(" "));
            sentence.len() >= 4
                && RESCUE_SENTENCES
                    .iter()
                    .any(|rescue| format!("{rescue} ").starts_with(&start))
        })
}

pub fn judge_stop(last: &LastStep, done: &[RecoveryKind], off: &Ablations) -> Verdict {
    use RecoveryKind::{
        Blocked, Draft, Empty, Fragment, Length, Malformed, NudgeEcho, Promise, QuestionEcho, TextCall,
        Unfetched,
    };
    // Still calling tools: the step cap ended the run, and its summary step has its own rules.
    if last.tool_names.iter().any(|name| name != TODO_WRITE) {
        return Verdict::Accept;
    }
    let raw = last.raw_finish.as_deref().unwrap_or_default();
    let finish = last.finish.as_deref();
    let empty = is_empty_answer(&last.text);
    let left = MAX_RECOVERIES.saturating_sub(done.len());
    let used = |kind: RecoveryKind| done.iter().filter(|k| **k == kind).count();
    let on = |kind: RecoveryKind| !off.has(&format!("gate-{}", kind.as_str()));
    let once = |kind: RecoveryKind| left > 0 && used(kind) == 0 && on(kind);
    let go = |kind, nudge: &str, tools| Verdict::Continue {
        kind,
        nudge: nudge.into(),
        tools,
    };

    // Asking again gets the same answer.
    let blocked = re!("(?i)^(SAFETY|RECITATION|BLOCKLIST|PROHIBITED_CONTENT|SPII|IMAGE_SAFETY|LANGUAGE)$");
    if empty && (blocked.is_match(raw) || finish == Some("content-filter")) {
        return Verdict::GiveUp(Blocked);
    }
    // A call the model meant but sent malformed, or a call where none was allowed.
    if empty && re!("(?i)^(MALFORMED_FUNCTION_CALL|UNEXPECTED_TOOL_CALL)$").is_match(raw) {
        return if once(Malformed) {
            go(Malformed, RESCUE_MALFORMED, true)
        } else {
            Verdict::GiveUp(Malformed)
        };
    }
    // Nothing but a call written as text: ask for the real call once. A second one is an empty answer.
    if empty && is_text_call(&last.text) && once(TextCall) {
        return go(TextCall, RESCUE_TEXT_CALL, true);
    }
    if !empty && finish == Some("length") {
        // A cut answer is still an answer: out of budget, keep it as it is.
        return if left > 0 && on(Length) {
            go(Length, RESCUE_LENGTH, true)
        } else {
            Verdict::Accept
        };
    }
    if empty {
        // Every source failed: "answer from the tool results" left the model nothing to write. Ask for the
        // answer about what is missing instead, tools off first (the calls were already retried), then on.
        let failed = no_data_from(last);
        if let Some(NoData { gaps, errored }) = failed.as_ref().filter(|_| left > 0 && on(Empty)) {
            let retry = used(Empty) > 0;
            return go(Empty, &rescue_gaps(gaps, errored, retry), retry);
        }
        // Fetched data and no answer after both rescues: one last, answer-only rescue with tools off.
        let has_data = failed.is_none() && last.usable_data.unwrap_or(last.data_in_turn);
        if left == 0 && has_data && used(Empty) < MAX_RECOVERIES + 1 && on(Empty) {
            return go(Empty, RESCUE_ANSWER_NOW, false);
        }
        if left == 0 || !on(Empty) {
            return Verdict::GiveUp(Empty);
        }
        // Right after tool results the data is there: tools off first. Otherwise the model may still lack
        // data, so it may call a tool first. The second try is the other one.
        return if last.after_tools != (used(Empty) > 0) {
            go(Empty, RESCUE_EMPTY_FINAL, false)
        } else {
            go(Empty, RESCUE_EMPTY, true)
        };
    }
    // After a cut answer the step holds only the rest of it, so the checks below cannot judge it.
    let continuing = done.contains(&Length);
    // The step ended on its own: no tool, or only a todo_write beside the answer (which finishes as
    // "tool-calls").
    let finished = matches!(finish, None | Some("stop" | "tool-calls"));
    let whole = finished && !continuing;
    if whole
        && last.fetched_data == Some(true)
        && !last.user_text.is_empty()
        && on(QuestionEcho)
        && echoes_question(&last.text, &last.user_text)
    {
        return if left > 0 && used(QuestionEcho) == 0 {
            go(QuestionEcho, RESCUE_EMPTY_FINAL, false)
        } else {
            Verdict::GiveUp(QuestionEcho)
        };
    }
    // Restated a harness instruction instead of answering: once, tools off. Judged only after a rescue. A
    // copy of a rescue is never an answer; a paraphrase counts only when every data call of the turn failed.
    let unserved = last.fetched_data == Some(false) && !(last.gaps.is_empty() && last.errored.is_empty());
    if whole
        && !done.is_empty()
        && on(NudgeEcho)
        && (copies_rescue(&last.text) || (unserved && echoes_instruction(&last.text)))
    {
        if left == 0 || used(NudgeEcho) > 0 {
            return Verdict::GiveUp(NudgeEcho);
        }
        // No tool ran: the answer may need one.
        if !last.tools_in_turn {
            return go(NudgeEcho, RESCUE_EMPTY, true);
        }
        // The nudge is not stored, so with nothing fetched it names what failed again.
        return match no_data_from(last) {
            Some(NoData { gaps, errored }) => go(NudgeEcho, &rescue_gaps(&gaps, &errored, false), false),
            None => go(NudgeEcho, RESCUE_NUDGE_ECHO, false),
        };
    }
    // Wrote its own working notes as the answer, once. With data fetched, tools off: write the answer from
    // it. Without, it may fetch first.
    if whole && is_draft(&last.text) && once(Draft) {
        return if last.data_in_turn {
            go(Draft, RESCUE_DRAFT, false)
        } else {
            go(Draft, RESCUE_DRAFT_FETCH, true)
        };
    }
    let plain_stop = last.tool_names.is_empty() && matches!(finish, None | Some("stop"));
    // Said it would fetch something and stopped without calling a tool.
    if plain_stop && is_promise(&last.text) && once(Promise) {
        return go(Promise, RESCUE_PROMISE, true);
    }
    // Presented figures as fetched data with no tool behind them.
    if whole && is_unfetched(last.unfetched) && once(Unfetched) {
        return go(Unfetched, RESCUE_UNFETCHED, true);
    }
    // Continued an earlier sentence instead of answering the new message.
    if plain_stop && !last.tools_in_turn && !continuing && is_fragment(&last.text) && once(Fragment) {
        return go(Fragment, RESCUE_FRAGMENT, true);
    }
    Verdict::Accept
}

/// Zero-width characters and HTML comments carry no answer.
fn visible(text: &str) -> String {
    let text = re!("[\u{200b}-\u{200f}\u{feff}]").replace_all(text, "");
    re!("(?s)<!--.*?-->").replace_all(&text, "").into_owned()
}

/// A line stripped of markdown emphasis and wrapping parentheses.
fn bare(line: &str) -> String {
    nfc(line)
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || "*_()".contains(c))
        .to_owned()
}

/// Lines a model writes when it echoes the todo tool instead of answering.
fn is_echo_line(bare: &str) -> bool {
    static ECHO: LazyLock<ot_base::Regex> = LazyLock::new(|| {
        let prefixes = [TODO_PREFIX, VI_TODO_PREFIX, LEGACY_TODO_PREFIX]
            .map(|p| p.replace('[', r"\[").replace(']', r"\]"));
        let pattern = format!(
            "(?i)^({}|Cập nhật việc cần làm|Đã hoàn thành (hết |tất cả |toàn bộ )?(các )?việc cần làm|Đã đóng (danh sách )?việc cần làm)",
            prefixes.join("|")
        );
        ot_base::Regex::new(&pattern).expect("a valid pattern")
    });
    ECHO.is_match(bare)
}

/// The text without echoed todo status lines (and the item list printed under one), and without harness
/// markup when `markup` is set.
pub fn strip_echoes(text: &str, markup: bool) -> String {
    let text = if markup {
        strip_markup(text).0
    } else {
        text.to_owned()
    };
    if !text.split('\n').any(|line| is_echo_line(&bare(line))) {
        return text;
    }
    let item = re!(r"^\[[x> -]\] ");
    let kept: Vec<&str> = text
        .split('\n')
        .filter(|line| !is_echo_line(&bare(line)) && !item.is_match(line.trim()))
        .collect();
    re!(r"\n{3,}")
        .replace_all(&kept.join("\n"), "\n\n")
        .trim()
        .to_owned()
}

/// Above this, the text is an answer that happens to end on a plan, not a bare promise.
const PROMISE_MAX_CHARS: usize = 400;

/// Verbs of fetching or working that a promise names.
const ACTS: &str = "lấy|tải|nạp|kiểm tra|tra cứu|tra|xem|tìm|gọi|phân tích|tổng hợp|truy vấn|so sánh|vẽ|đọc|thu thập|cập nhật|tính|rà soát|đối chiếu|chạy|thử|sử dụng|dùng|gửi|bổ sung|nghiên cứu";
/// What a fetch is about: a promise names data or tools, advice to the user does not.
const OBJECTS: &str = "dữ liệu|số liệu|thông tin|tool|công cụ|skill|chúng|nguồn|báo cáo|BCTC|giá|kết quả";
/// Word edges: `\b` only knows ASCII letters in JavaScript, where these patterns come from.
const B: &str = r"(?<![\p{L}\p{N}_])";
const E: &str = r"(?![\p{L}\p{N}_])";

/// A promise to act: "mình sẽ lấy…", "để mình kiểm tra", "vui lòng chờ", "let me…".
static INTENT: LazyLock<ot_base::look::Look> = LazyLock::new(|| {
    let patterns = [
        format!(r"{B}(mình|tôi|em)\s+(sẽ|đang|xin phép|cần|tiến hành)\s+(đi\s+)?({ACTS}){E}"),
        // Subject-less, at the start of the sentence or clause, about data or tools: advice to the user
        // ("Tiếp tục nghiên cứu ngành…") names no data or tool.
        format!(
            r"(^|[,;]\s*)(đang|bây giờ|giờ|tiếp theo|trước tiên|bắt đầu)\s+(cần\s+)?({ACTS}){E}.{{0,30}}{B}({OBJECTS}){E}"
        ),
        format!(r"(^|[,;]\s*)thử\s+(lại|các nguồn|nguồn|tool|công cụ|cách khác|dữ liệu|{B}[A-Z]{{3,}}{E})"),
        format!(r"(^|[,;]\s*)(gọi thêm|gọi song song|gọi cùng lúc){E}"),
        format!(r"{B}(để|chờ|đợi)\s+(mình|tôi|em){E}"),
        format!(r"{B}vui lòng (chờ|đợi){E}"),
        format!(r"{B}tiếp theo,?\s+(mình|tôi|em){E}"),
        format!(r"{B}let me{E}"),
        format!(r"{B}I('ll| will| am going to){E}"),
        format!(r"{B}next,? I{E}"),
    ];
    ot_base::look::Look::new(&format!("(?i){}", patterns.join("|")))
});

/// The sentence waits on someone other than the model: the user gives something, or a source comes back.
/// "bạn" counts only where a clause starts: "thông tin bạn cung cấp, mình sẽ phân tích" is about what the
/// user already gave, a real promise.
static WAITS: LazyLock<ot_base::look::Look> = LazyLock::new(|| {
    ot_base::look::Look::new(&format!(
        r"(?i)(^|[,;:]\s*|{B}(khi|nếu|sau khi|một khi|ngay khi|hoặc)\s+)bạn\s+((vui lòng|có thể|hãy|cứ|chỉ cần|thử)\s+)*(thử lại|cung cấp|gửi|nhập|chọn|chia sẻ|xác nhận|cho (mình|tôi|em) biết){E}|{B}(khi|nếu|sau khi|một khi|ngay khi)\s+(nguồn|hệ thống|kết nối|dữ liệu|máy chủ){E}[^,.;!?]{{0,40}}{B}(hoạt động|trở lại|ổn định|khôi phục|phục hồi|có lại){E}"
    ))
});

/// The step only promised to act and stopped: short, no table, no figure, and its last sentence says the
/// model is about to do something (or it ends on ":"), without offering it to the user.
pub fn is_promise(text: &str) -> bool {
    let body = strip_echoes(&visible(text), true);
    let body = body.trim();
    if body.is_empty()
        || js::len(body) > PROMISE_MAX_CHARS
        || re!(r"(?m)^\s*\|.*\|\s*$").is_match(body)
        || !answer_figures(body).is_empty()
    {
        return false;
    }
    // The model offers or asks: the user speaks next.
    let offer = re!(r"(?i)\?\s*$|^(nếu bạn|nếu cần|bạn có muốn|bạn muốn|if you|would you|do you want)");
    let last_line = bare(
        body.split('\n')
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or_default(),
    );
    if offer.is_match(&last_line) {
        return false;
    }
    if last_line.trim_end().ends_with(':') {
        return true;
    }
    let broken = re!(r"([.!…])\s+").replace_all(&last_line, "$1\n");
    let last = broken
        .split('\n')
        .rfind(|s| !s.trim().is_empty())
        .unwrap_or(&last_line);
    // An offer within the sentence (the check above only sees the start of the line).
    INTENT.is_match(last) && !WAITS.is_match(last) && !offer.is_match(last)
}

/// Signals a step must show at least this many kinds of before it counts as a draft.
const DRAFT_MIN_SIGNALS: usize = 2;

/// The step is the model's working notes, not an answer. Each signal alone also turns up in real answers,
/// so two kinds are needed.
pub fn is_draft(text: &str) -> bool {
    let body = nfc(&strip_echoes(&visible(text), true));
    // A harness tool named in prose: an answer for the user has no use for these names.
    let tool = look!(r"(?<![0-9A-Za-z_])(todo_write|load_skill|tool_search|spawn_subagent)(?![0-9A-Za-z_])");
    // A line the model writes to itself.
    let note = re!(
        r"(?i)^(cấu trúc (câu )?trả lời|cần phân tích (tiếp|thêm)|đã đủ dữ liệu để|kết quả đã lấy\s*:|todo close)"
    );
    // A section it means to fill later: "Kỹ thuật (chưa lấy - sẽ dựa trên…)".
    let planned = look!(
        r"(?i)(?<![\p{L}\p{N}_])chưa (lấy|có dữ liệu)(?![\p{L}\p{N}_])[^\n]{0,40}(?<![\p{L}\p{N}_])sẽ(?![\p{L}\p{N}_])"
    );
    let signals = [
        tool.is_match(&body),
        body.split('\n').any(|l| note.is_match(&bare(l))),
        planned.is_match(&body),
    ];
    signals.into_iter().filter(|s| *s).count() >= DRAFT_MIN_SIGNALS
}

/// Above this, the text is an answer of its own, not a stray continuation.
const FRAGMENT_MAX_CHARS: usize = 300;

/// The whole answer is the tail of a sentence: a space then a lowercase word, or a comma, semicolon, colon,
/// closing bracket or ellipsis first. A real answer starts a sentence, a ticker, a number or markdown.
pub fn is_fragment(text: &str) -> bool {
    let raw = nfc(&visible(text));
    let body = strip_echoes(&raw, true);
    let body = body.trim();
    !body.is_empty()
        && js::len(body) <= FRAGMENT_MAX_CHARS
        && (re!(r"^[ \t]+\p{Ll}").is_match(&raw) || body.starts_with([',', ';', ':', ')', '…']))
}

/// The answer carries figures no tool, user or earlier turn gave: at least two, before a request is spent.
pub fn is_unfetched(figures: usize) -> bool {
    figures >= 2
}

/// The answer claims its data was fetched: it names a tool, says so, or cites a data source.
pub fn claims_fetch(text: &str) -> bool {
    let body = nfc(text);
    // "Chưa lấy dữ liệu" and offers do not match.
    let claim = look!(
        r"(?i)(?<![\p{L}\p{N}_])(đã|vừa)\s+(lấy|tra cứu|truy xuất|tải)\s+(được\s+)?(dữ liệu|số liệu)(?![\p{L}\p{N}_])"
    );
    if re!("mcp__[0-9A-Za-z_]+|default_api:").is_match(&body) || claim.is_match(&body) {
        return true;
    }
    // A `Nguồn:` line, unless the source is the user, the model's own arithmetic or an example.
    let own = look!(
        r"(?i)(?<![\p{L}\p{N}_])(bạn|người dùng|tự tính|tính từ|ví dụ|giả định|minh họa|minh hoạ)(?![\p{L}\p{N}_])"
    );
    look!(r"(?i)(?<![\p{L}\p{N}_])nguồn\s*[:：]([^\n]*)")
        .captures_iter(&body)
        .any(|m| !own.is_match(m.get(1).map_or("", |m| m.as_str())))
}

/// Figures of an answer that claims fetched data but that `known` does not hold, at any common scale and
/// rounded as the answer writes them. An answer that claims nothing is never judged: it may be a worked
/// example or the user's own numbers. An answer whose figures are mostly known is a follow-up on fetched
/// data: empty result.
pub fn unfetched_figures(text: &str, known: &str) -> Vec<String> {
    if !claims_fetch(text) {
        return Vec::new();
    }
    let mut seen = IndexSet::new();
    let mut figures = answer_figures(text);
    figures.retain(|f| !f.derived && seen.insert(f.text.clone()));
    if figures.is_empty() {
        return Vec::new();
    }
    let numbers = source_numbers(known);
    let missing: Vec<String> = figures
        .iter()
        .filter(|f| !traces_to(f, &numbers))
        .map(|f| f.text.clone())
        .collect();
    if missing.len() * 2 >= figures.len() {
        missing
    } else {
        Vec::new()
    }
}

/// Figures of a turn's answer that nothing it read holds, in a turn where tools ran. Only measured. None
/// when it cannot judge: no tool ran, or an image or file is in the turn.
pub fn ungrounded_in_turn(earlier: &[Message], turn: &[Message], context: &str) -> Option<Vec<String>> {
    let asked = figure_sources(earlier)?;
    let mut read = turn.iter().filter(|m| m.role == Role::Tool).peekable();
    read.peek()?;
    let answer = turn.iter().rfind(|m| m.role == Role::Assistant)?;
    let mut numbers: Numbers = source_numbers(&format!("{context}\n{asked}"));
    // Each result on its own: a JSON result reads as JSON.
    for result in read.flat_map(results) {
        numbers.extend(source_numbers(&output_json(result.output.as_ref())).iter());
    }
    Some(ungrounded_figures(&answer.text(), &numbers))
}

/// Everything a turn may take figures from, as text; none when it has an image or a file (figures read
/// from one cannot be checked here).
pub fn figure_sources(messages: &[Message]) -> Option<String> {
    let opaque = messages
        .iter()
        .flat_map(parts)
        .any(|p| matches!(p, Part::Image(_) | Part::File(_)));
    (!opaque).then(|| js::stringify(&serde_json::to_value(messages).unwrap_or_default()))
}

/// A tool other than the todo list ran: a todo_write fetches nothing.
pub fn ran_data_tool(messages: &[Message]) -> bool {
    messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .flat_map(results)
        .any(|r| r.tool_name != TODO_WRITE)
}

/// The text holds a tool call written as markup (it never ran). A fake todo_write is not counted: like a
/// real one, it is no reason to hand the tools back.
pub fn is_text_call(text: &str) -> bool {
    strip_markup(text)
        .1
        .iter()
        .any(|tag| tag != TODO_WRITE && is_call_tag(tag))
}

/// Nothing visible once echoed todo lines and markup are gone.
pub fn is_empty_answer(text: &str) -> bool {
    strip_echoes(&visible(text), true).trim().is_empty()
}

/// Stop condition: the step wrote the answer and closed the todo list in the same step. Without it one more
/// request would come back empty. A step that opens a list goes on. `calls`: each call's tool, input and
/// result text.
pub fn answered_and_closed_todos<'a>(
    text: &str,
    calls: impl IntoIterator<Item = (&'a str, &'a serde_json::Value, &'a str)>,
) -> bool {
    // An echoed status line is no answer: the next step runs as it would anyway.
    if is_empty_answer(text) {
        return false;
    }
    let mut any = false;
    let closed = calls.into_iter().all(|(tool, input, result)| {
        any = true;
        tool == TODO_WRITE
            && result.starts_with(TODO_PREFIX)
            && todos_of(input).is_some_and(|t| !has_open_todos(&t))
    });
    any && closed
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};

    const MODULE: &str = "core/loop/stop-gate";

    fn list(v: Option<&Value>) -> Vec<String> {
        v.map(|v| serde_json::from_value(v.clone()).unwrap_or_default())
            .unwrap_or_default()
    }

    fn last(v: &Value) -> LastStep {
        // Absent members were recorded as undefined, and dropped.
        serde_json::from_value(v.clone()).unwrap()
    }

    fn no_data(n: Option<NoData>) -> Value {
        n.map_or(Value::Null, |n| json!({ "gaps": n.gaps, "errored": n.errored }))
    }

    #[test]
    fn text_checks_as_before() {
        type Check = fn(&str) -> bool;
        let checks: [(&str, Check); 8] = [
            ("claimsFetch", claims_fetch),
            ("copiesRescue", copies_rescue),
            ("echoesInstruction", echoes_instruction),
            ("isDraft", is_draft),
            ("isEmptyAnswer", is_empty_answer),
            ("isFragment", is_fragment),
            ("isPromise", is_promise),
            ("isTextCall", is_text_call),
        ];
        for (name, check) in checks {
            check_plain(MODULE, name, |a| check(a[0].as_str().unwrap()).into());
        }
        check_plain(MODULE, "stripEchoes", |a| {
            let markup = a.get(1).is_none_or(|o| o["markup"] != false);
            strip_echoes(a[0].as_str().unwrap(), markup).into()
        });
        check_plain(MODULE, "unfetchedFigures", |a| {
            json!(unfetched_figures(a[0].as_str().unwrap(), a[1].as_str().unwrap()))
        });
    }

    #[test]
    fn turns_as_before() {
        let messages = |v: &Value| serde_json::from_value::<Vec<Message>>(v.clone()).unwrap();
        check_plain(MODULE, "figureSources", |a| {
            // The text's key order is free: only the numbers in it are read.
            json!(
                figure_sources(&messages(&a[0]))
                    .map(|s| serde_json::from_str::<Value>(&s).unwrap().to_string())
            )
        });
        check_plain(MODULE, "ranDataTool", |a| ran_data_tool(&messages(&a[0])).into());
        check_plain(MODULE, "ungroundedInTurn", |a| {
            let context = a.get(2).and_then(Value::as_str).unwrap_or_default();
            json!(ungrounded_in_turn(&messages(&a[0]), &messages(&a[1]), context))
        });
    }

    #[test]
    fn verdicts_as_before() {
        check_plain(MODULE, "isUnfetched", |a| {
            is_unfetched(a[0]["unfetched"].as_u64().unwrap_or(0) as usize).into()
        });
        check_plain(MODULE, "noDataFrom", |a| no_data(no_data_from(&last(&a[0]))));
        check_plain(MODULE, "rescueGaps", |a| {
            let retry = a.get(2).is_some_and(|o| o["retry"] == true);
            rescue_gaps(&list(a.first()), &list(a.get(1)), retry).into()
        });
        check_plain(MODULE, "judgeStop", |a| {
            let done: Vec<RecoveryKind> = serde_json::from_value(a[1].clone()).unwrap();
            let off = list(a.get(2));
            let off = Ablations::parse(off.iter().map(String::as_str)).unwrap();
            match judge_stop(&last(&a[0]), &done, &off) {
                Verdict::Accept => json!({ "action": "accept" }),
                Verdict::GiveUp(kind) => json!({ "action": "give-up", "kind": kind.as_str() }),
                Verdict::Continue { kind, nudge, tools } => {
                    json!({ "action": "continue", "kind": kind.as_str(),
                    "nudge": nudge, "toolChoice": if tools { "auto" } else { "none" } })
                }
            }
        });
    }

    #[test]
    fn closing_the_list_beside_the_answer_ends_the_turn() {
        let done = json!({ "todos": [{ "content": "a", "status": "completed" }] });
        let open = json!({ "todos": [{ "content": "a", "status": "pending" }] });
        let saved = "[todo_write] Saved 1/1";
        assert!(answered_and_closed_todos(
            "FPT tăng.",
            [(TODO_WRITE, &done, saved)]
        ));
        assert!(!answered_and_closed_todos(
            "FPT tăng.",
            [(TODO_WRITE, &open, saved)]
        ));
        assert!(!answered_and_closed_todos("", [(TODO_WRITE, &done, saved)]));
        assert!(!answered_and_closed_todos(
            "FPT tăng.",
            [(TODO_WRITE, &done, saved), ("shell", &done, "")]
        ));
        assert!(!answered_and_closed_todos("FPT tăng.", []));
    }
}
