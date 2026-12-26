//! A turn's request: the model, its tools and the system prompt.

use super::budget::RequestBudget;
use super::offer::{self, ToolPlan};
use super::shape::{last_reminder, mark_cache, system_message, with_context};
use crate::ablation::Ablations;
use crate::chat::{self, Override, describe_error, resolve_target};
use crate::compact::tokens_of;
use crate::desk::keyword::OptIn;
use crate::memory::binding::{Bound, ConstraintReader, Hold, Sources, bind_lenient};
use crate::memory::redaction::{RedactionCheck, labels_only};
use crate::memory::{CardOutcome, MAX_CHARS, MAX_RECALLED, MemoryContext, MemoryItem, MemoryProvider};
use crate::prompt::assemble::{Assembled, Channel, Input, LayerReport, Prompts, Role, assemble};
use crate::prompt::budget::Tier;
use crate::prompt::clock::{Calendar, ClockSnapshot};
use crate::reminder::REMINDER_CAP_MARK;
use crate::skills::schema::Skill;
use crate::tools::ToolRegistry;
use crate::tools::def::{Caller, Image};
use crate::tools::loaded::loaded_tools;
use crate::tools::native_deferral::{carry_reasoning_signatures, native_tool_results};
use crate::tools::registry::{BuiltToolSet, Defer, ToolSetOptions, strip_images};
use crate::tools::todos::current_todos;
use crate::turn::failures::{FAILURE_STREAK_NUDGE, FAILURE_STREAK_STOP};
use crate::turn::shape::answer_after_tools;
use jiff::Timestamp;
use ot_base::config::Config;
use ot_base::js;
use ot_base::paths::Home;
use ot_llm::catalog::CatalogStore;
use ot_llm::effort::{Effort, effort_options, merge_options, saved_effort};
use ot_llm::providers::ANTHROPIC;
use ot_llm::retry::RetryOptions;
use ot_llm::tokens::{estimate, is_context_overflow};
use ot_llm::{FinishReason, Message, Model, ModelError, Options, Request, Target, ToolChoice};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// What every turn of this process shares.
pub struct Harness {
    pub home: Home,
    pub catalog: CatalogStore,
    pub prompts: Prompts,
    pub calendar: Calendar,
    /// Multiplies every retry's wait; tests set 0.
    pub retry_scale: Option<f64>,
}

impl Harness {
    pub(super) fn retry(&self) -> RetryOptions {
        RetryOptions {
            scale: self.retry_scale,
            ..RetryOptions::default()
        }
    }
}

/// A turn that ends when its tool is called: the last allowed step must call it instead of answering in
/// prose.
#[derive(Clone, Debug)]
pub struct FinalTool {
    pub name: String,
    pub prompt: Option<String>,
}

#[derive(Clone)]
pub struct Turn {
    pub harness: Arc<Harness>,
    pub registry: Arc<ToolRegistry>,
    pub history: Vec<Message>,
    pub input: String,
    /// Images pasted into the prompt, sent after the text.
    pub images: Vec<Image>,
    /// Files the user @-mentioned, read for the model.
    pub attachments: Vec<String>,
    /// Every loaded skill.
    pub skills: Arc<Vec<Skill>>,
    /// Skills the user switched on with /skill <name>.
    pub sticky: Vec<String>,
    /// Market-clock snapshot last sent in this conversation.
    pub prev_clock: Option<ClockSnapshot>,
    pub now: Option<Timestamp>,
    /// Historical data runs omit the live market-session reminder.
    pub live_clock: bool,
    /// The caller is a program that sets its own output format.
    pub machine: bool,
    pub cancel: CancellationToken,
    /// How long a request may stream nothing before it is cut.
    pub stall: Option<Duration>,
    pub max_steps: Option<u32>,
    /// The caller's cap on model requests for this turn.
    pub max_requests: Option<u32>,
    /// Between tool steps, a request that would reach this size goes out with old tool results pruned; the
    /// next turn compacts for real.
    pub compact_at: Option<u64>,
    pub session_id: String,
    /// The conversation a gateway routes and caches by; a subagent's is `<parent>/<agent id>`.
    pub conversation: Option<String>,
    pub memory: Option<Arc<dyn MemoryProvider>>,
    /// Suggestion cards are on. Blocks are taken out of the answer either way.
    pub cards: bool,
    pub card_outcomes: Vec<CardOutcome>,
    /// `instructions` of connected MCP servers: name and text.
    pub server_instructions: Vec<(String, String)>,
    /// The model to use instead of the configured one.
    pub target: Option<chat::Resolved>,
    pub role: Role,
    /// A subagent type's own instructions.
    pub agent_prompt: Option<String>,
    /// None: what is saved for the model. A subagent's is resolved by its manager.
    pub effort: Option<Effort>,
    /// Someone reads the reasoning: ask Claude for its summary.
    pub show_thoughts: bool,
    pub final_tool: Option<FinalTool>,
    /// Deferred tools callable this turn without tool_search.
    pub preload: Vec<String>,
    /// The ultradesk reminder.
    pub desk: Option<String>,
    /// Why this request may run playbooks.
    pub desk_opt_in: Option<OptIn>,
    pub constraints: Option<Arc<dyn ConstraintReader>>,
    /// The user's choice for this turn: run without the sources that failed to read.
    pub waive: Sources,
    /// Checks the history's memory blocks against memory.db: blocks of deleted items are masked, blocks it
    /// cannot vouch for are held in what is sent.
    pub redaction: Option<Arc<dyn RedactionCheck>>,
    /// What an eval switched off.
    pub off: Ablations,
    /// Failed steps in a row before the model is told, and before its tools are taken away.
    pub failure_streak: (u32, u32),
}

impl Turn {
    pub fn new(harness: Arc<Harness>, registry: Arc<ToolRegistry>, input: impl Into<String>) -> Self {
        Self {
            harness,
            registry,
            history: Vec::new(),
            input: input.into(),
            images: Vec::new(),
            attachments: Vec::new(),
            skills: Arc::default(),
            sticky: Vec::new(),
            prev_clock: None,
            now: None,
            live_clock: true,
            machine: false,
            cancel: CancellationToken::new(),
            stall: None,
            max_steps: None,
            max_requests: None,
            compact_at: None,
            session_id: String::new(),
            conversation: None,
            memory: None,
            cards: false,
            card_outcomes: Vec::new(),
            server_instructions: Vec::new(),
            target: None,
            role: Role::Main,
            agent_prompt: None,
            effort: None,
            show_thoughts: false,
            final_tool: None,
            preload: Vec::new(),
            desk: None,
            desk_opt_in: None,
            constraints: None,
            waive: Sources::default(),
            redaction: None,
            off: Ablations::default(),
            failure_streak: (FAILURE_STREAK_NUDGE, FAILURE_STREAK_STOP),
        }
    }

    /// What a call of this turn hands to the work it starts.
    pub(super) fn caller(&self) -> Arc<Caller> {
        Arc::new(Caller {
            waive: self.waive,
            machine: self.machine,
            conversation: self.conversation.clone(),
            now: self.now,
            off: self.off.clone(),
            desk: self.desk_opt_in,
        })
    }

    pub(super) async fn resolve(&self) -> Result<chat::Resolved, TurnError> {
        match &self.target {
            Some(target) => Ok(target.clone()),
            None => {
                let harness = &self.harness;
                Ok(resolve_target(&harness.home, &harness.catalog, &Override::default()).await?)
            }
        }
    }

    /// The main agent's effort is the level saved for its model.
    pub(super) fn effort_for(&self, config: &Config, target: &Target) -> Option<Effort> {
        let saved = || saved_effort(config.raw(), target).filter(|_| self.role == Role::Main);
        self.effort.or_else(saved)
    }

    /// Cards this turn: switched on, the main agent, the notebook present, a model above tier C.
    pub(super) fn cards_on(&self, tier: Tier) -> bool {
        self.cards && self.role == Role::Main && self.memory.is_some() && tier != Tier::C
    }

    pub(super) fn budget(&self) -> Option<RequestBudget> {
        self.max_requests
            .map(|max| RequestBudget::new(max, self.conversation.clone()))
    }

    /// Memory relevant to this message.
    pub(super) async fn recall(&self, tier: Tier) -> Vec<MemoryItem> {
        let Some(memory) = &self.memory else {
            return Vec::new();
        };
        let mut items = memory.recall(&self.input, &self.memory_context(tier)).await;
        items.truncate(MAX_RECALLED);
        items
    }

    fn memory_context(&self, tier: Tier) -> MemoryContext<'_> {
        MemoryContext {
            session_id: &self.session_id,
            history: &self.history,
            tier,
            cards: &self.card_outcomes,
        }
    }
}

/// A turn that was not sent.
#[derive(Clone, Debug, thiserror::Error)]
pub enum TurnError {
    /// A source the turn is bound by failed to read, or does not fit the model.
    #[error("{message}")]
    Held { hold: Box<Hold>, message: String },
    /// No provider, model or key.
    #[error("{0}")]
    Setup(String),
}

impl TurnError {
    pub(super) fn held(hold: Hold, role: Role) -> Self {
        Self::Held {
            message: hold.message(role),
            hold: Box::new(hold),
        }
    }
}

impl From<ModelError> for TurnError {
    fn from(error: ModelError) -> Self {
        Self::Setup(describe_error(&error))
    }
}

pub(super) fn cap(text: String) -> String {
    if js::len(&text) > MAX_CHARS {
        format!("{}\n{REMINDER_CAP_MARK}", js::head(&text, MAX_CHARS))
    } else {
        text
    }
}

pub(super) struct Prepared {
    pub model: Model,
    pub tier: Tier,
    /// None: the model takes no tools.
    pub built: Option<BuiltToolSet>,
    pub plan: ToolPlan,
    /// Images in tool results reach the model.
    pub images: bool,
    pub assembled: Assembled,
    pub options: Options,
    /// The system prompt is marked for Anthropic's cache, and so is the end of each step's prompt.
    marks_cache: bool,
    max_output: Option<u64>,
}

/// The prompt and tools of a turn, without the model to send them to (/context works before one is
/// configured, assuming tier B).
pub(super) struct Layout {
    pub tier: Tier,
    pub built: Option<BuiltToolSet>,
    pub plan: ToolPlan,
    pub assembled: Assembled,
}

pub(super) async fn lay_out(
    turn: &Turn,
    target: Option<&Target>,
    bound: &Bound,
    recalled: Option<&str>,
) -> Result<Layout, TurnError> {
    let registry = &turn.registry;
    let info = target.and_then(Target::info);
    let context = info.and_then(|m| m.limit?.context).filter(|c| *c > 0.0);
    let tier = Tier::of(context);
    let flavor = offer::flavor(target);
    let config = Config::load(&turn.harness.home);
    // ‖ read-only sends the local write tools by name only; ▸ declares them in full.
    let mode = registry.mode();
    let mode_tools: Vec<String> = if mode == Default::default() {
        Vec::new()
    } else {
        registry
            .list()
            .iter()
            .filter(|d| d.effect.is_some())
            .map(|d| d.name.clone())
            .collect()
    };
    let built = info.is_none_or(|m| m.tool_call != Some(false)).then(|| {
        let defer = offer::defer(&config, registry, context, flavor);
        // Native deferral: a load is a tool_reference, not a change of the list. Only what must be declared
        // in full counts as loaded there.
        let native = defer != Defer::Off && target.is_some_and(offer::native_deferral);
        let history = &turn.history;
        let loaded = if native {
            offer::carried_tools(history)
        } else {
            loaded_tools(history)
        };
        let loaded = loaded
            .into_iter()
            .chain(mode_tools.iter().cloned())
            .chain(turn.preload.iter().cloned());
        registry.tool_set(&ToolSetOptions {
            flavor,
            defer,
            loaded: loaded.collect(),
            native,
        })
    });
    let empty = BuiltToolSet::default();
    let set = built.as_ref().unwrap_or(&empty);
    let memory = turn.memory.as_deref();
    let index = match memory {
        Some(memory) => memory.index(&turn.memory_context(tier)).await.map(cap),
        None => None,
    };
    let instructions = memory.and_then(MemoryProvider::instructions);
    let deferred = offer::deferred_by_server(registry, &set.deferrable);
    let declared: Vec<String> = set.tools.keys().cloned().collect();
    let todos = current_todos(&turn.history);
    let files = registry.file_access_note(&set.names, turn.machine);
    let input = Input {
        tier,
        tools: &set.names,
        skills: &turn.skills,
        sticky: &turn.sticky,
        investor_profile: bound.profile.as_deref(),
        constraints: bound.constraints.as_deref(),
        unread: bound.unread.as_deref(),
        memory_instructions: instructions.as_deref(),
        memory_cards: turn.cards_on(tier),
        memory_index: index.as_deref(),
        recalled,
        hook_context: &[],
        desk: turn.desk.as_deref(),
        off: &turn.off,
        input: &turn.input,
        now: turn.now.unwrap_or_else(Timestamp::now),
        live_clock: turn.live_clock,
        prev_clock: turn.prev_clock.as_ref(),
        calendar: &turn.harness.calendar,
        // Every tool the policy defers, loaded or not: loading one must not change the system prompt.
        deferred_tools: &deferred,
        native_deferral: set.native,
        declared_tools: &declared,
        mcp_instructions: &turn.server_instructions,
        todos: &todos,
        file_access: files.as_deref(),
        prev_file_access: last_reminder(&turn.history, "quyen_tep"),
        role: turn.role,
        agent_prompt: turn.agent_prompt.as_deref(),
        machine: turn.machine,
    };
    let mut assembled = assemble(&input, &turn.harness.prompts).map_err(TurnError::Setup)?;
    if !set.names.is_empty() {
        assembled.report.push(tools_report(set, context));
    }
    let plan = ToolPlan::new(set, registry, &mode_tools, &turn.preload);
    Ok(Layout {
        tier,
        built,
        plan,
        assembled,
    })
}

fn tools_report(set: &BuiltToolSet, context: Option<f64>) -> LayerReport {
    let count = set.names.len();
    let mut note = format!("{count} tool");
    if !set.deferred.is_empty() {
        let how = if set.native {
            " (native, defer_loading)"
        } else {
            ""
        };
        note += &format!(" · hoãn {}{how}", set.deferred.len());
    }
    if !set.hidden.is_empty() {
        let hidden: usize = set.hidden.iter().map(|h| h.1).sum();
        note += &format!(" · ẩn {hidden} do giới hạn {count}");
    }
    let share = context.map_or(0.0, |c| set.tokens as f64 / c);
    if share > 0.25 {
        note += &format!(" · chiếm {}% context, nên lọc bớt tool", (share * 100.0).round());
    }
    LayerReport {
        id: "tool_schemas".into(),
        layer: 7,
        channel: Channel::System,
        tokens: set.tokens,
        truncated: !set.hidden.is_empty(),
        dropped: false,
        note: Some(note),
    }
}

pub(super) async fn prepare(
    turn: &Turn,
    resolved: &chat::Resolved,
    effort: Option<Effort>,
    bound: &Bound,
    recalled: Option<&str>,
) -> Result<Prepared, TurnError> {
    let target = &resolved.target;
    let Layout {
        tier,
        built,
        plan,
        assembled,
    } = lay_out(turn, Some(target), bound, recalled).await?;
    let options = merge_options([
        offer::thought_options(target),
        turn.show_thoughts
            .then(|| offer::claude_summary_options(target, effort))
            .flatten(),
        effort_options(target, effort),
    ]);
    // OpenRouter's Messages API wants a limit, and its Claude ids are not Anthropic's.
    let limit = target.info().and_then(|m| m.limit?.output);
    let messages_api = ot_llm::providers::sdk_of(&target.provider, &target.model).is_openrouter_messages();
    Ok(Prepared {
        model: resolved.model(turn.conversation.clone())?,
        tier,
        built: built.filter(|b| !b.names.is_empty()),
        plan,
        images: offer::images_in_results(target),
        assembled,
        options: options.unwrap_or_default(),
        marks_cache: offer::marks_cache(target),
        max_output: messages_api.then(|| limit.map_or(32_000, |n| n as u64)),
    })
}

impl Prepared {
    /// The conversation as sent: placeholders for images the model cannot see, the context on the first user
    /// message, tool_reference blocks. Turns and the compaction summary share it, so both send the same
    /// prefix.
    pub fn conversation(&self, messages: Vec<Message>) -> Vec<Message> {
        let user_images = offer::accepts_images(&self.model.target);
        let mut messages = if self.images && user_images {
            messages
        } else {
            strip_images(&messages, !self.images, !user_images)
        };
        let target = &self.model.target;
        if ot_llm::providers::sdk_of(&target.provider, &target.model).is(ANTHROPIC) {
            carry_reasoning_signatures(&mut messages);
        }
        self.as_references(&mut messages);
        with_context(messages, self.assembled.context.as_deref())
    }

    /// Under native deferral, results that load tools as tool_reference blocks.
    pub fn as_references(&self, messages: &mut [Message]) {
        if let Some(built) = self.built.as_ref().filter(|b| b.native) {
            let deferred: HashSet<String> = built.deferred.iter().cloned().collect();
            native_tool_results(messages, &deferred);
        }
    }

    pub fn request(&self, messages: &[Message], tools: &[String], choice: Option<ToolChoice>) -> Request {
        let mut sent = vec![system_message(&self.assembled.system, self.marks_cache)];
        sent.extend_from_slice(messages);
        if self.marks_cache {
            mark_cache(&mut sent);
        }
        let declared = |name: &String| Some(self.built.as_ref()?.tools.get(name)?.1.clone());
        Request {
            messages: sent,
            tools: tools.iter().filter_map(declared).collect(),
            tool_choice: choice.filter(|_| self.built.is_some()),
            max_output_tokens: self.max_output,
            options: self.options.clone(),
            ..Request::default()
        }
    }

    /// The next request's size when the provider reported no usage.
    pub fn estimate(&self, messages: &[Message]) -> u64 {
        let system = estimate(&self.assembled.system);
        system + tokens_of(messages) + self.built.as_ref().map_or(0, |b| b.tokens)
    }
}

/// The summary plus its `<analysis>` scratchpad; never above what the model can write.
const COMPACT_MAX_OUTPUT_TOKENS: u64 = 12_000;

/// Compaction step 2: the model condenses `head` (older turns) into a structured summary. Same system prompt
/// and tool set as a turn, tools off; the instruction comes last. A prompt-too-long error drops the oldest
/// turn and tries again, at most twice.
///
/// Memory never reaches the summary: a summary is plain text, so a delete could not mask what it copied, and
/// the index and constraints are sent again with every request anyway. The memory blocks in `head` are cut
/// down to their labels.
pub async fn summarize(turn: &Turn, head: &[Message], prompt: &str) -> Result<String, String> {
    let text = |e: TurnError| e.to_string();
    let resolved = turn.resolve().await.map_err(text)?;
    let effort = turn.effort_for(&Config::load(&turn.harness.home), &resolved.target);
    let mut turn = Turn {
        memory: None,
        constraints: None,
        input: String::new(),
        history: labels_only(head),
        ..turn.clone()
    };
    // Not an answer turn, and idle compaction runs while the user is away: a failed source is left out.
    let (bound, _) = bind_lenient(&turn.harness.home, turn.role, None).await;
    let limit = resolved
        .target
        .info()
        .and_then(|m| m.limit?.output)
        .filter(|n| *n > 0.0);
    let limit = limit.map_or(COMPACT_MAX_OUTPUT_TOKENS, |n| {
        COMPACT_MAX_OUTPUT_TOKENS.min(n as u64)
    });
    for attempt in 0.. {
        let prepared = prepare(&turn, &resolved, effort, &bound, None)
            .await
            .map_err(text)?;
        let mut messages = answer_after_tools(&turn.history);
        messages.push(Message::user(prompt));
        let messages = prepared.conversation(messages);
        let tools = prepared
            .built
            .as_ref()
            .map(|b| prepared.plan.send_order(b, &messages, None));
        let mut request = prepared.request(&messages, &tools.unwrap_or_default(), Some(ToolChoice::None));
        request.max_output_tokens = Some(limit);
        let error = match prepared
            .model
            .generate(&request, &turn.cancel, &turn.harness.retry(), None)
            .await
        {
            // A cut-off summary loses its last section (what to do next): never use it.
            Ok(reply)
                if reply
                    .finish
                    .as_ref()
                    .is_some_and(|f| f.reason == FinishReason::Length) =>
            {
                return Err(format!(
                    "Bản tóm tắt dài quá {COMPACT_MAX_OUTPUT_TOKENS} token và bị cắt; đã giữ nguyên hội thoại."
                ));
            }
            Ok(reply) => return Ok(reply.text),
            Err(error) => describe_error(&error),
        };
        let mut turns = turn
            .history
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, m)| m.role == ot_llm::Role::User);
        let Some((second, _)) = turns
            .next()
            .filter(|_| attempt < 2 && is_context_overflow(&error))
        else {
            return Err(error);
        };
        turn.history.drain(..second);
    }
    unreachable!("the loop returns")
}
