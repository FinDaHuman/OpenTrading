//! The loop of a turn: ask the model, run the tools it calls, feed the results back, repeat until it stops
//! calling tools; then judge whether what it wrote is an answer.

use super::budget::Budget;
use super::event::{Done, Emit, Event, Outcome};
use super::offer;
use super::prepare::{Prepared, Turn, TurnError, cap, prepare};
use super::shape::{
    continue_answer, cut_messages, drop_final_text, dropped_requests, step_nudge, strip_echo_messages,
    user_message, visible_user_text, with_nudge,
};
use super::step::{self, Failure, Step, StepRequest, stall_window};
use crate::compact::{KEEP_TURNS, prune_attachments, prune_tool_results, tokens_of};
use crate::memory::binding::{Bound, bind_turn, check_fits};
use crate::memory::cards::{accept_card, strip_card_messages};
use crate::memory::redaction::redact_history;
use crate::messages::{calls, close_dangling_calls, output_text, results};
use crate::notices::typed_text;
use crate::prompt::assemble::{LOCAL_SOURCE, Role};
use crate::prompt::budget::Tier;
use crate::tools::errors::clean_tool_errors;
use crate::tools::loaded::loaded_tools;
use crate::tools::loop_guard::LoopGuard;
use crate::tools::registry::{Defer, MAX_TOOLS_PER_REQUEST};
use crate::tools::shell::is_math_here;
use crate::tools::todos::{retire_left_todos, retired_note};
use crate::turn::failures::{failure_nudge, failure_streak_final, gaps_answer, turn_failures};
use crate::turn::operands::{operand_note, python_computation, untraced_operands};
use crate::turn::shape::answer_after_tools;
use crate::turn::stop_gate::{
    GAPS_RESCUE_START, LastStep, MAX_RECOVERIES, RecoveryKind, Verdict, answered_and_closed_todos,
    figure_sources, is_empty_answer, is_unfetched, judge_stop, no_data_from, ran_data_tool,
    unfetched_figures, ungrounded_in_turn,
};
use indexmap::IndexSet;
use ot_base::config::Config;
use ot_base::js;
use ot_llm::message::{Message, Role as Speaker};
use ot_llm::retry::{self, RetryNotice};
use ot_llm::{ToolChoice, Usage};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SUMMARY_PROMPT: &str = "The tool-call budget for this question is used up. Call no more tools. Write the answer from the data you have, saying which parts are missing.";
/// The result of a call cut by a dropped connection: the model may call it again.
/// How the notice about tools that wait to be loaded begins; a UI may leave it out.
pub const DEFERRED: &str = "Đang hoãn";
const STREAM_CUT: &str = "Tool interrupted: the connection to the model dropped before its result came back. Call it again if you still need it.";
const TURN_CUT: &str = "Tool interrupted because the turn was stopped midway.";
/// Times a turn goes on after the stream broke midway; a provider that keeps dropping fails it.
const STREAM_RESUMES: u32 = 2;

/// A command whose numbers should come from what was read.
fn is_arithmetic(command: &str) -> bool {
    is_math_here(command) || python_computation(command)
}

/// What the user is told when the stop gate sends the model back.
fn rescue_notice(kind: RecoveryKind) -> &'static str {
    match kind {
        RecoveryKind::Malformed => "Model gọi tool sai định dạng nên lượt dừng khi chưa trả lời.",
        RecoveryKind::TextCall => "Model viết lời gọi tool thành chữ nên tool chưa chạy.",
        RecoveryKind::Length => "Câu trả lời bị cắt vì chạm giới hạn độ dài output.",
        RecoveryKind::Empty | RecoveryKind::Blocked => "Model dừng khi chưa viết câu trả lời.",
        RecoveryKind::Promise => "Model nói sẽ lấy thêm dữ liệu nhưng dừng mà chưa làm.",
        RecoveryKind::Fragment => {
            "Câu trả lời bị cụt đầu (model viết tiếp câu cũ thay vì trả lời tin nhắn mới)."
        }
        RecoveryKind::Unfetched => {
            "Câu trả lời trên ghi số liệu kèm nguồn nhưng chưa gọi tool nào: đừng dùng các số đó."
        }
        RecoveryKind::Draft => "Model viết bản nháp (dàn ý, việc sẽ làm) thay vì câu trả lời.",
        RecoveryKind::QuestionEcho => "Model chỉ lặp lại câu hỏi thay vì trả lời.",
        RecoveryKind::NudgeEcho => "Model chép lại lời nhắc của harness thay vì trả lời.",
    }
}

/// Runs one user turn. Problems before the first request (no model, a turn held by its binding) are the
/// error; everything after that is told as events, and the [`Done`] always holds a history that is safe to
/// send back next turn.
pub async fn run(mut turn: Turn, emit: Emit) -> Result<Done, TurnError> {
    // A subagent spends its parent's budget, less the reserve kept for the parent's answer.
    let own = if turn.role == Role::Main {
        turn.budget()
    } else {
        None
    };
    let budget = match &own {
        Some(own) => Some(own.view()),
        None if turn.role == Role::Subagent => Budget::of_child(turn.conversation.as_deref()),
        None => None,
    };
    if turn.max_requests == Some(0) {
        return Err(TurnError::Setup(
            "maxRequests phải là số nguyên từ 1 trở lên (nhận 0).".into(),
        ));
    }
    // The profile and the constraints first: a source that failed to read holds the turn before the model is
    // resolved. Read once per turn: the stop gate's reruns reuse this turn's system part.
    let harness = turn.harness.clone();
    let bound = bind_turn(&harness.home, turn.role, turn.constraints.as_deref(), turn.waive)
        .await
        .map_err(|hold| TurnError::held(hold, turn.role))?;
    let resolved = turn.resolve().await?;
    let identity = harness
        .prompts
        .identity(turn.role, None)
        .map_err(TurnError::Setup)?;
    // Never cut the constraints to fit: a model too small for them whole gets no request.
    check_fits(&bound, identity.as_deref().unwrap_or_default(), &resolved.target)
        .map_err(|hold| TurnError::held(hold, turn.role))?;
    // After the binding, so a held turn masks and says nothing. Every request of this turn uses this one view.
    if let Some(check) = turn.redaction.clone() {
        let masked = redact_history(&turn.history, &*check).await;
        if !masked.record.is_empty() || masked.held.is_some() {
            emit(Event::MemoryRedaction {
                kept: masked.kept,
                record: masked.record,
                held: masked.held,
            });
        }
        turn.history = masked.sent;
    }
    if let Some(gate) = turn.registry.gate() {
        gate.turn(&turn.input, turn.registry.origin.as_ref());
    }
    let context = resolved.target.info().and_then(|m| m.limit?.context);
    let recalled = turn.recall(Tier::of(context)).await;
    let recalled = (!recalled.is_empty()).then(|| {
        // Never invisible: say what was used.
        let names = recalled
            .iter()
            .map(|m| m.title.as_deref().unwrap_or(js::head(&m.text, 40)));
        let names = names.collect::<Vec<_>>().join(", ");
        emit(Event::Notice(format!("Dùng {} memory: {names}", recalled.len())));
        cap(recalled
            .iter()
            .map(|m| format!("- {}", m.text))
            .collect::<Vec<_>>()
            .join("\n"))
    });
    let config = Config::load(&harness.home);
    let effort = turn.effort_for(&config, &resolved.target);
    let prepared = prepare(&turn, &resolved, effort, &bound, recalled.as_deref()).await?;
    tell_about_tools(&turn, &prepared, &emit);
    let configured = config
        .number("maxSteps")
        .filter(|n| *n >= 2.0 && n.fract() == 0.0)
        .map(|n| n as u32);
    let user = user_message(
        &turn.input,
        &prepared.assembled.reminders,
        &turn.images,
        &turn.attachments,
    );
    // Past turns are sent with answers after their tool results.
    let mut request = answer_after_tools(&turn.history);
    request.push(user.clone());
    let request = prepared.conversation(request);
    let work = Loop {
        nudge: offer::nudge_after_tools(&resolved.target),
        max_steps: turn.max_steps.or(configured).unwrap_or(u32::MAX),
        stall: turn.stall.unwrap_or_else(stall_window),
        markup: (!turn.off.has("strip-markup")).then(IndexSet::new),
        turn: &turn,
        prepared: &prepared,
        bound: &bound,
        budget,
        emit: &emit,
        user,
        request,
        kept: Vec::new(),
        run_start: 0,
        run_steps: 0,
        steps: 0,
        started: 0,
        rescue: None,
        usage: Usage::default(),
        billed: None,
        repeats: Arc::default(),
        pruned: None,
        saved: 0,
        summarized: false,
        budget_closed: false,
        reasoned: false,
    };
    Ok(work.run().await)
}

/// Tells the user once whenever deferral or the hidden tools change. Keyed on every deferrable tool, not on
/// those still unloaded: loading tools must not repeat the notice. Deferring only the default local tools is
/// the normal state and stays silent.
fn tell_about_tools(turn: &Turn, prepared: &Prepared, emit: &Emit) {
    let registry = &turn.registry;
    let Some(built) = &prepared.built else {
        let takes = prepared
            .model
            .target
            .info()
            .is_none_or(|m| m.tool_call != Some(false));
        if !takes && !registry.list().is_empty() {
            emit(Event::Notice(
                "Model này không hỗ trợ tool; trả lời không dùng tool.".into(),
            ));
        }
        return;
    };
    let mut deferrable: Vec<String> = Vec::new();
    if built.deferring == Defer::All {
        deferrable.extend(
            registry
                .list()
                .iter()
                .filter(|d| d.deferrable)
                .map(|d| d.name.clone()),
        );
    }
    let key = format!("{:?} {}", built.hidden, deferrable.len());
    let quiet = built.hidden.is_empty() && deferrable.is_empty();
    let mut last = registry
        .last_hidden_notice
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let before = std::mem::replace(&mut *last, key.clone());
    drop(last);
    if key == before || quiet {
        return;
    }
    if !deferrable.is_empty() {
        // Built-in tools are deferrable too, but they are not MCP.
        let (local, servers): (Vec<_>, Vec<_>) = offer::deferred_by_server(registry, &deferrable)
            .into_iter()
            .partition(|g| g.server == LOCAL_SOURCE);
        let servers = servers
            .iter()
            .map(|g| format!("{} MCP của {}", g.tools.len(), g.server));
        let parts: Vec<String> = servers
            .chain(local.iter().map(|g| format!("{} tool có sẵn", g.tools.len())))
            .collect();
        emit(Event::Notice(format!(
            "{DEFERRED} {} tool ({}); model tự nạp bằng tool_search khi cần. Đổi trong /config.",
            deferrable.len(),
            parts.join(", ")
        )));
    }
    if !built.hidden.is_empty() {
        let name = |source: &str| source.strip_prefix("mcp:").unwrap_or(source).to_owned();
        let parts: Vec<String> = built
            .hidden
            .iter()
            .map(|(s, n)| format!("{n} tool của {}", name(s)))
            .collect();
        emit(Event::Notice(format!(
            "Model chỉ nhận tối đa {} tool mỗi lần; đang ẩn {}. Lọc bằng \"enabledTools\"/\"disabledTools\" trong cấu hình MCP hoặc tắt bớt server (/mcp).",
            built.names.len().min(MAX_TOOLS_PER_REQUEST),
            parts.join(", ")
        )));
    }
}

/// A recovery's nudge, never stored, and whether its first step may call tools.
struct Rescue {
    nudge: String,
    tools: bool,
}

/// What a step sends beyond the conversation.
struct Plan {
    messages: Vec<Message>,
    active: Vec<String>,
    choice: Option<ToolChoice>,
}

struct Loop<'a> {
    turn: &'a Turn,
    prepared: &'a Prepared,
    bound: &'a Bound,
    budget: Option<Budget>,
    emit: &'a Emit,
    nudge: bool,
    max_steps: u32,
    stall: Duration,
    /// The turn's user message, as stored.
    user: Message,
    /// The conversation up to this turn's user message, as sent.
    request: Vec<Message>,
    /// What this turn added so far (a recovered run's broken final step is dropped).
    kept: Vec<Message>,
    /// Where the run now going starts in `kept`: a recovery judges only its own run.
    run_start: usize,
    run_steps: u32,
    /// Steps of the whole turn: the cap and its forced summary count them all.
    steps: u32,
    /// Requests a provider accepted, for the step number of tool events.
    started: u32,
    rescue: Option<Rescue>,
    /// Of the last finished request.
    usage: Usage,
    billed: Option<(u64, u64)>,
    repeats: Arc<Mutex<LoopGuard>>,
    /// Tool results pruned mid-turn (none: not near the threshold).
    pruned: Option<usize>,
    /// Tokens that prune keeps out of the last request; the history still holds them.
    saved: u64,
    summarized: bool,
    /// The summary was forced by the request budget, not the step cap.
    budget_closed: bool,
    reasoned: bool,
    /// Markup taken out this turn, streamed or stored; none: left as written.
    markup: Option<IndexSet<String>>,
}

/// How the loop ended.
enum End {
    /// The answer stands.
    Answer,
    /// The stop gate gave up, or the harness wrote the answer.
    Unanswered {
        fallback: bool,
    },
    Aborted,
    Failed(Failure),
}

impl Loop<'_> {
    fn say(&self, text: impl Into<String>) {
        (self.emit)(Event::Notice(text.into()));
    }

    fn capped(&self) -> bool {
        self.steps >= self.max_steps || self.budget.as_ref().is_some_and(|b| b.remaining() <= 0)
    }

    async fn run(mut self) -> Done {
        let mut recoveries: Vec<RecoveryKind> = Vec::new();
        let mut resumes = 0;
        let end = loop {
            let plan = self.plan();
            let messages = plan.messages;
            let wanted = match &plan.choice {
                Some(ToolChoice::Tool(name)) => Some(name.clone()),
                _ => None,
            };
            let step = step::run(StepRequest {
                prepared: self.prepared,
                registry: &self.turn.registry,
                loaded: loaded_tools(&messages),
                messages,
                active: plan.active,
                choice: plan.choice,
                number: self.started + 1,
                repeats: self.repeats.clone(),
                cancel: &self.turn.cancel,
                caller: self.turn.caller(),
                stall: self.stall,
                retry: self.turn.harness.retry(),
                clean: self.markup.is_some(),
                emit: self.emit,
            })
            .await;
            self.count(&step);
            if step.aborted || self.turn.cancel.is_cancelled() {
                self.kept.extend(step.messages);
                break End::Aborted;
            }
            if let Some(failure) = step.failure {
                if resumes < STREAM_RESUMES && !self.capped() && failure.is_dropped_connection() {
                    resumes += 1;
                    self.resume(step.messages, &failure, resumes).await;
                    if self.turn.cancel.is_cancelled() {
                        break End::Aborted;
                    }
                    continue;
                }
                self.kept.extend(step.messages);
                break End::Failed(failure);
            }
            if let Some(tool) = wanted.filter(|t| !step.tools.contains(t)) {
                self.kept.extend(step.messages);
                break End::Failed(Failure::ToolChoice(tool));
            }
            if step.refused && step.text.trim().is_empty() {
                self.kept.extend(step.messages);
                break End::Failed(Failure::ToolsOff);
            }
            self.kept.extend(step.messages.iter().cloned());
            if self.goes_on(&step) {
                continue;
            }
            match self.judge(step, &mut recoveries) {
                Some(end) => break end,
                None => {
                    self.run_start = self.kept.len();
                    self.run_steps = 0;
                }
            }
        };
        if self.pruned.is_some_and(|n| n > 0) {
            let pruned = self.pruned.unwrap_or_default();
            self.say(format!("Context gần ngưỡng tự nén giữa lượt: các bước sau gửi kèm {pruned} kết quả tool cũ đã dọn. Lượt sau sẽ nén hội thoại."));
        }
        match end {
            End::Answer => self.answered(recoveries, false, false),
            End::Unanswered { fallback } => self.answered(recoveries, true, fallback),
            End::Aborted => self.cut(Outcome::Aborted),
            End::Failed(failure) => {
                (self.emit)(Event::Error {
                    message: failure.message(),
                    kind: failure.kind(),
                });
                self.cut(Outcome::Failed)
            }
        }
    }

    fn count(&mut self, step: &Step) {
        if step.started {
            self.started += 1;
            self.steps += 1;
            self.run_steps += 1;
        }
        self.reasoned |= step.reasoned;
        if let Some(tags) = &mut self.markup {
            tags.extend(step.tags.iter().cloned());
        }
        if step.usage.input.is_some() || step.usage.output.is_some() {
            let (input, output) = self.billed.unwrap_or_default();
            let add = |n: Option<u64>| n.unwrap_or_default();
            self.billed = Some((input + add(step.usage.input), output + add(step.usage.output)));
        }
        if step.failure.is_none() && !step.aborted {
            self.usage = step.usage.clone();
        }
    }

    /// The messages, tools and choice of the next request. Every step rebuilds its messages from the
    /// conversation, so a nudge stays a one-step addition.
    fn plan(&mut self) -> Plan {
        let messages: Vec<Message> = self.request.iter().chain(&self.kept).cloned().collect();
        let first = self.run_steps == 0;
        let rescue = self.rescue.as_ref().filter(|_| first);
        let Some(built) = &self.prepared.built else {
            let messages = match rescue {
                Some(rescue) => with_nudge(messages, &rescue.nudge),
                None => messages,
            };
            return Plan {
                messages,
                active: Vec::new(),
                choice: None,
            };
        };
        // Cleaned before anything reads them: the model never sees the raw error strings of an old session.
        let mut messages = clean_tool_errors(&messages);
        // Near the threshold: prune old tool results, and keep doing so for the rest of the turn (switching
        // back would grow past it again and break the provider's cache).
        if self.pruned.is_none() && self.turn.compact_at.is_some_and(|at| self.size(&messages) >= at) {
            self.pruned = Some(0);
        }
        if let Some(pruned) = &mut self.pruned {
            let before = tokens_of(&messages);
            let (fewer, tools) = prune_tool_results(&messages, KEEP_TURNS);
            let (fewer, files) = prune_attachments(&fewer, 0, KEEP_TURNS);
            *pruned = (*pruned).max(tools + files);
            self.saved = before.saturating_sub(tokens_of(&fewer));
            messages = fewer;
        }
        self.prepared.as_references(&mut messages);
        let active = self
            .prepared
            .plan
            .send_order(built, &messages, Some(self.request.len() - 1));
        let failures = turn_failures(&messages);
        let stopped = failures.streak >= self.turn.failure_streak.1;
        // With tools off a run that must end in its final tool could not: it ends there now.
        let last_tool = self
            .turn
            .final_tool
            .as_ref()
            .filter(|f| built.tools.contains_key(&f.name));
        let closing = self.budget.as_ref().is_some_and(Budget::closing);
        if self.steps + 1 >= self.max_steps || closing || (stopped && last_tool.is_some()) {
            if let Some(tool) = last_tool {
                let prompt = tool.prompt.as_deref().unwrap_or(SUMMARY_PROMPT);
                return Plan {
                    messages: with_nudge(messages, prompt),
                    active: vec![tool.name.clone()],
                    choice: Some(ToolChoice::Tool(tool.name.clone())),
                };
            }
            // Tools stay declared (some providers reject tool history otherwise) but may not be called, so
            // the turn always ends with an answer.
            self.summarized = true;
            self.budget_closed |= closing;
            return Plan {
                messages: with_nudge(messages, SUMMARY_PROMPT),
                active,
                choice: Some(ToolChoice::None),
            };
        }
        // A route that rejects user words after tool results gets the rescue without its text: tools off
        // still makes the model answer.
        let after_tool = messages.last().is_some_and(|m| m.role == Speaker::Tool);
        let nudged = self.nudge && after_tool;
        let off = &self.turn.off;
        let base = match rescue {
            Some(rescue) => (!after_tool || self.nudge).then(|| rescue.nudge.clone()),
            None => nudged.then(|| step_nudge(&messages, off)).flatten(),
        };
        let mut tail: Vec<String> = base.into_iter().collect();
        if nudged {
            if stopped {
                tail.push(failure_streak_final());
                (self.emit)(Event::FailurePolicy {
                    stopped: true,
                    streak: failures.streak,
                    step: self.steps,
                });
            } else if !off.has("failure-nudge") {
                // The gap rescue already names the failed sources: their reminder would say it twice.
                let told = rescue.is_some_and(|r| r.nudge.starts_with(GAPS_RESCUE_START));
                let gaps = if told { &[][..] } else { &failures.gaps };
                let threshold = self.turn.failure_streak.0;
                let told = failure_nudge(gaps, failures.streak, threshold);
                if told.is_some() && failures.streak == threshold {
                    (self.emit)(Event::FailurePolicy {
                        stopped: false,
                        streak: threshold,
                        step: self.steps,
                    });
                }
                tail.extend(told);
            }
            if !off.has("operand-note") {
                // Numbers typed into an arithmetic command that nothing read holds.
                let sources = [
                    &self.bound.profile,
                    &self.bound.constraints,
                    &self.prepared.assembled.context,
                ];
                let sources: Vec<&str> = sources.into_iter().flatten().map(String::as_str).collect();
                let odd = untraced_operands(&messages, is_arithmetic, &sources.join("\n"));
                tail.extend((!odd.is_empty()).then(|| operand_note(&odd)));
            }
        }
        let silent = stopped || rescue.is_some_and(|r| !r.tools || tail.is_empty());
        let messages = if tail.is_empty() {
            messages
        } else {
            with_nudge(messages, &tail.join("\n"))
        };
        Plan {
            messages,
            active,
            choice: silent.then_some(ToolChoice::None),
        }
    }

    /// What the next request will hold: the last request and its answer as the provider counted them, plus
    /// what came after that answer.
    fn size(&self, messages: &[Message]) -> u64 {
        let Some(input) = self.usage.input.filter(|_| self.steps > 0) else {
            return 0;
        };
        let answered = messages
            .iter()
            .rposition(|m| m.role == Speaker::Assistant)
            .map_or(0, |i| i + 1);
        input + self.usage.output.unwrap_or_default() + tokens_of(&messages[answered..])
    }

    /// Whether the model gets another request right away: it called tools and all of them answered.
    fn goes_on(&self, step: &Step) -> bool {
        if step.tools.is_empty() || self.steps >= self.max_steps || self.budget_closed {
            return false;
        }
        if self
            .turn
            .final_tool
            .as_ref()
            .is_some_and(|f| step.tools.contains(&f.name))
        {
            return false;
        }
        // A step that answers and closes the todo list ends the turn: no request after it.
        let answers = step
            .messages
            .iter()
            .flat_map(results)
            .map(|r| output_text(r.output.as_ref()));
        let made = step.messages.iter().flat_map(calls);
        let made = made
            .zip(answers)
            .map(|(c, text)| (c.tool_name.as_str(), &c.input, text));
        !answered_and_closed_todos(&step.text, made)
    }

    /// The connection dropped mid-stream: what completed stays, so a tool that ran is not run again, and the
    /// turn goes on from there. A step cut while it wrote its answer is dropped, on screen too, and written
    /// again; one that called tools keeps its calls.
    async fn resume(&mut self, cut: Vec<Message>, failure: &Failure, attempt: u32) {
        if cut.iter().any(|m| calls(m).next().is_some()) {
            self.kept.extend(cut);
            self.kept = close_dangling_calls(std::mem::take(&mut self.kept), STREAM_CUT).0;
        } else if !cut.is_empty() {
            (self.emit)(Event::Retract(0));
        }
        let Failure::Model(error) = failure else { return };
        let delay_ms = retry::backoff_ms(attempt, retry::jitter());
        let slept = delay_ms * self.turn.harness.retry_scale.unwrap_or_else(retry::scale);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as f64;
        (self.emit)(Event::Retry(RetryNotice {
            attempt,
            max: STREAM_RESUMES,
            delay_ms,
            until: now + slept,
            label: retry::classify(error).label,
        }));
        tokio::select! {
            () = self.turn.cancel.cancelled() => {}
            () = tokio::time::sleep(Duration::from_secs_f64(slept / 1000.0)) => {}
        }
        (self.run_start, self.run_steps) = (self.kept.len(), 0);
    }

    /// Judges what the run ended on. None: the model goes back to work, with a nudge.
    fn judge(&mut self, step: Step, recoveries: &mut Vec<RecoveryKind>) -> Option<End> {
        let response = self.kept.split_off(self.run_start);
        let prior = std::mem::take(&mut self.kept);
        let final_tool = self.turn.final_tool.is_some();
        let turn: Vec<Message> = prior.iter().chain(&response).cloned().collect();
        let data = ran_data_tool(&turn);
        let failures = turn_failures(&[std::slice::from_ref(&self.user), &turn].concat());
        // Only a turn where no data tool ran is checked: the sources are the conversation itself.
        let check = !data && !self.turn.off.has("gate-unfetched");
        let earlier = || [&self.turn.history[..], std::slice::from_ref(&self.user)].concat();
        let sources = check.then(|| figure_sources(&earlier())).flatten();
        let context = self.prepared.assembled.context.as_deref().unwrap_or_default();
        let unfetched = sources.map_or(0, |s| {
            unfetched_figures(&step.text, &format!("{context}\n{s}")).len()
        });
        let ran = |m: &&Message| m.role == Speaker::Tool;
        let before = self
            .request
            .iter()
            .chain(&turn)
            .rfind(|m| m.role != Speaker::Assistant);
        let used_tools = turn.iter().any(|m| ran(&m));
        let last = LastStep {
            text: step.text.clone(),
            user_text: visible_user_text(&self.user),
            tool_names: step.tools.clone(),
            finish: step.finish.map(|f| f.as_str().to_owned()),
            raw_finish: step.raw_finish.clone(),
            after_tools: before.as_ref().is_some_and(ran),
            tools_in_turn: used_tools,
            data_in_turn: data,
            gaps: failures.gaps,
            usable_data: Some(failures.usable),
            fetched_data: Some(failures.fetched),
            errored: failures.errored,
            unfetched,
        };
        // A run with a final tool is judged by its caller.
        let verdict = if final_tool {
            Verdict::Accept
        } else {
            judge_stop(&last, recoveries, &self.turn.off)
        };
        let capped = self.capped();
        let continuing = recoveries.last() == Some(&RecoveryKind::Length);
        let join = |prior: Vec<Message>, response: &[Message]| {
            if continuing {
                continue_answer(prior, response)
            } else {
                [prior, response.to_vec()].concat()
            }
        };
        let echo = |kind| matches!(kind, RecoveryKind::QuestionEcho | RecoveryKind::NudgeEcho);
        let retract = Event::Retract(dropped_requests(&response, self.run_steps as usize));
        let kind = match verdict {
            // Capped, a step with text is the turn's last word (the summary may well say what is missing). An
            // echo is never the answer, capped or not.
            Verdict::Continue { kind, .. } if capped && !echo(kind) && !is_empty_answer(&step.text) => {
                self.accept(join(prior, &response), final_tool || continuing, unfetched);
                return Some(End::Answer);
            }
            Verdict::Accept => {
                self.accept(join(prior, &response), final_tool || continuing, unfetched);
                return Some(End::Answer);
            }
            Verdict::Continue { kind, nudge, tools } if !capped => {
                recoveries.push(kind);
                // A cut answer stays and the rest is joined onto it; any other broken step is dropped.
                if kind == RecoveryKind::Length {
                    self.kept = join(prior, &response);
                } else {
                    self.kept = [prior, drop_final_text(response)].concat();
                    (self.emit)(retract);
                }
                self.rescue = Some(Rescue { nudge, tools });
                let (n, max) = (recoveries.len(), MAX_RECOVERIES.max(recoveries.len()));
                self.say(format!(
                    "{} Đã nhắc model trả lời tiếp ({n}/{max}).",
                    rescue_notice(kind)
                ));
                return None;
            }
            Verdict::Continue { kind, .. } | Verdict::GiveUp(kind) => kind,
        };
        // Gave up: say why, and keep a placeholder so the session file shows what happened.
        if echo(kind) {
            (self.emit)(retract);
        }
        self.kept = [prior, drop_final_text(response)].concat();
        // Every data call failed and the model wrote nothing, or only an echoed instruction: the harness says
        // what is missing, no figure.
        let failed =
            no_data_from(&last).filter(|_| matches!(kind, RecoveryKind::Empty | RecoveryKind::NudgeEcho));
        if let Some(failed) = failed {
            let text = gaps_answer(&failed.gaps, &failed.errored);
            (self.emit)(Event::Text(text.clone()));
            let what = if kind == RecoveryKind::NudgeEcho {
                "Model chỉ chép lại lời nhắc của harness"
            } else {
                "Model không viết được câu trả lời"
            };
            self.say(format!(
                "{what} khi không lấy được dữ liệu; câu trên do OpenTrading tự ghi phần còn thiếu."
            ));
            self.kept.push(Message::assistant(text));
            return Some(End::Unanswered { fallback: true });
        }
        let why = empty_reason(
            step.raw_finish.as_deref(),
            step.finish_message.as_deref(),
            self.reasoned,
        );
        let reason = why
            .as_ref()
            .map(|why| format!(" Lý do từ provider: {why}."))
            .unwrap_or_default();
        self.say(match (kind, used_tools) {
            (RecoveryKind::QuestionEcho, _) => "Model chỉ lặp lại câu hỏi và chưa trả lời. Kết quả tool ở phía trên; thử hỏi lại hoặc đổi model.".into(),
            (RecoveryKind::NudgeEcho, true) => "Model chỉ chép lại lời nhắc của harness và chưa trả lời. Kết quả tool ở phía trên; thử hỏi lại hoặc đổi model.".into(),
            (RecoveryKind::NudgeEcho, false) => "Model chỉ chép lại lời nhắc của harness và chưa trả lời. Thử hỏi lại hoặc đổi model.".to_owned(),
            (_, true) => format!("Model không trả lời sau khi gọi tool (câu trả lời rỗng).{reason} Kết quả tool ở phía trên; thử hỏi lại hoặc đổi model."),
            (_, false) => format!("Model trả về câu trả lời rỗng.{reason} Thử hỏi lại hoặc đổi model."),
        });
        let why = why.map(|why| format!(" — {why}")).unwrap_or_default();
        self.kept
            .push(Message::assistant(format!("(không có câu trả lời{why})")));
        Some(End::Unanswered { fallback: false })
    }

    /// Out of recoveries, the answer stands: the user still hears that nothing backs its figures.
    fn accept(&mut self, messages: Vec<Message>, unchecked: bool, unfetched: usize) {
        self.kept = messages;
        if !unchecked && is_unfetched(unfetched) {
            self.say("Câu trả lời ghi số liệu kèm nguồn nhưng lượt này không có tool nào chạy: các số đó chưa được kiểm chứng.");
        }
    }

    fn answered(mut self, recoveries: Vec<RecoveryKind>, unanswered: bool, fallback: bool) -> Done {
        let turn = self.turn;
        // Echoed todo lines and harness markup never reach history, so a later turn has nothing to imitate.
        let messages = std::mem::take(&mut self.kept);
        let messages = strip_echo_messages(messages, !turn.off.has("strip-echoes"), self.markup.as_mut());
        // Card blocks never reach history; a valid one at the end of the final answer is a card.
        let (mut messages, card) = strip_card_messages(messages);
        if let Some(card) = card.filter(|_| !unanswered && turn.cards_on(self.prepared.tier))
            && let Some(card) = accept_card(&card, &typed_text(&turn.input))
        {
            (self.emit)(Event::Card(card));
        }
        let earlier = [&turn.history[..], std::slice::from_ref(&self.user)].concat();
        // Answered with items of this turn's list still open: retire the list (never mark them done for the
        // model) and say which ones stay unconfirmed.
        let mut retired_todos = 0;
        if !unanswered {
            let (kept, left) = retire_left_todos(&earlier, messages);
            messages = kept;
            retired_todos = left.len();
            if !left.is_empty() {
                self.say(retired_note(&left));
            }
        }
        if let Some(budget) = self.budget.as_ref().filter(|_| self.budget_closed) {
            self.say(format!(
                "Gần chạm trần {} request của lượt; câu trả lời là bản tổng kết.",
                budget.max()
            ));
        } else if self.summarized {
            self.say(format!(
                "Đã dùng hết {} bước gọi tool; câu trả lời là bản tổng kết.",
                self.max_steps
            ));
        }
        let context = self.prepared.assembled.context.as_deref().unwrap_or_default();
        let ungrounded = ungrounded_in_turn(&earlier, &messages, context).unwrap_or_default();
        // Measured on the pruned request: add back what the history still holds, so the next turn sees the
        // real size and compacts.
        let measured = self
            .usage
            .input
            .map(|n| n + self.usage.output.unwrap_or_default() + self.saved);
        Done {
            recoveries,
            unanswered,
            fallback,
            retired_todos,
            ungrounded,
            markup: self.markup.take().unwrap_or_default().into_iter().collect(),
            ..self.done(messages, measured, Outcome::Completed)
        }
    }

    /// Aborted or failed midway: the steps whose tools already ran stay, every call closed so providers still
    /// accept the history, then the partial text.
    fn cut(mut self, outcome: Outcome) -> Done {
        let (messages, _) = close_dangling_calls(std::mem::take(&mut self.kept), TURN_CUT);
        let mut messages = cut_messages(messages, self.markup.as_mut());
        // No square brackets: the markdown renderer reads "[Đã dừng]" as a link.
        if messages.last().is_none_or(|m| m.role == Speaker::Tool) {
            let marker = if outcome == Outcome::Aborted {
                "(đã dừng)"
            } else {
                "(lỗi)"
            };
            messages.push(Message::assistant(marker));
        }
        self.done(messages, None, outcome)
    }

    fn done(&self, messages: Vec<Message>, measured: Option<u64>, outcome: Outcome) -> Done {
        let sent: Vec<Message> = self.request.iter().chain(&messages).cloned().collect();
        let mut all = vec![self.user.clone()];
        all.extend(messages);
        Done {
            context_tokens: measured.unwrap_or_else(|| self.prepared.estimate(&sent)),
            estimated: measured.is_none(),
            data_gaps: turn_failures(&all).gaps,
            messages: all,
            clock: Some(self.prepared.assembled.clock.clone()),
            billed: self.billed,
            outcome,
            ..Done::default()
        }
    }
}

/// Why a run ended without text, from what the provider reported; none when it just stopped.
fn empty_reason(raw: Option<&str>, message: Option<&str>, reasoned: bool) -> Option<String> {
    let raw = raw.filter(|r| !r.is_empty() && !r.eq_ignore_ascii_case("stop"));
    let thought = (raw.is_none() && reasoned).then_some("chỉ có phần suy luận, không có câu trả lời");
    let parts: Vec<&str> = [raw, message, thought]
        .into_iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" — "))
}

#[cfg(test)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/agent", "emptyReason", |a| {
            super::empty_reason(
                a[0]["rawFinish"].as_str(),
                a[0]["finishMessage"].as_str(),
                a[0]["reasoned"] == true,
            )
            .into()
        });
    }
}
