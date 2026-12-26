//! Starts, follows, continues and stops the subagents of one session. A foreground run ends with its parent's
//! turn; a background one goes on, and its result reaches the main agent as a notice.

use super::limiter::{Limiter, Slot};
use super::pick::{effort_of, target_for};
use super::result::{AgentResult, Failure, last_text};
use super::sidechain::{self, Sidechain};
use super::types::{AgentSource, AgentType};
use super::{Status, ToolView, View};
use crate::agent::{
    self, Budget, ErrorKind, Event, FinalTool, Harness, Outcome, SUBAGENT_MIN_REQUESTS, Turn,
};
use crate::chat::{Override, Resolved};
use crate::memory::binding::ConstraintReader;
use crate::messages::close_dangling_calls;
use crate::prompt::assemble::Role;
use crate::tools::ToolRegistry;
use crate::tools::builtin::{SkillSource, load_skill, tool_search};
use crate::tools::def::{AgentOrigin, Caller, Reply, Tool, ToolContext, ToolDef};
use crate::turn::failures::gaps_note;
use async_trait::async_trait;
use indexmap::IndexMap;
use ot_base::config::Config;
use ot_llm::Message;
use ot_llm::effort::{Effort, effective_effort};
use ot_llm::retry::{FailureKind, retry_text};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::{OwnedMutexGuard, oneshot, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const MAX_CONCURRENT: usize = 10;
const DEFAULT_STEPS: u32 = 8;
/// Reporting nothing for this long, not queued and not waiting on the user, stops a run.
const IDLE: Duration = Duration::from_secs(300);
/// Finished runs kept in memory; their files keep the rest.
const MAX_FINISHED: usize = 20;
const MAX_TOOL_VIEWS: usize = 50;

/// Structured output: a tool the agent must call once with the result as its input. Tool input is checked on
/// every provider, so this needs nobody's JSON mode.
const RESULT_TOOL: &str = "tra_ket_qua";
/// Turns a run may take to give a valid result.
const RESULT_ATTEMPTS: u32 = 5;
const RESULT_REMINDER: &str = "You have not called tra_ket_qua with a valid result. Call tra_ket_qua now, matching the schema, with what you have; mark missing figures as missing, never invent them.";
const RESULT_LAST_STEP: &str =
    "This is the last step. Call tra_ket_qua now with the result you have; mark anything missing as missing.";

/// Tools a subagent never gets: no nesting, nothing that talks to the user or the pinned panel. tool_search and
/// load_skill are made again for its own registry.
const EXCLUDED: [&str; 8] = [
    "spawn_subagent",
    "send_message",
    "stop_agent",
    "ask_user",
    "todo_write",
    "tool_search",
    "load_skill",
    "desk_run",
];

/// The tools an agent gets: those a subagent may have and its type keeps, else that tool's read-only version
/// when the type keeps that. `read_only`: whatever the type says.
pub fn child_tools(
    tools: Vec<Arc<ToolDef>>,
    agent: Option<&AgentType>,
    read_only: bool,
) -> Vec<Arc<ToolDef>> {
    let may = |t: &ToolDef| {
        !EXCLUDED.contains(&t.name.as_str())
            && !t.main_agent_only
            && !t.source.as_deref().is_some_and(|s| s.starts_with("memory:"))
    };
    let keeps = |t: &ToolDef| (!read_only || t.read_only) && agent.is_none_or(|a| a.allows(t));
    let pick = |t: Arc<ToolDef>| {
        if keeps(&t) {
            Some(t)
        } else {
            t.read_only_variant.clone().filter(|v| keeps(v))
        }
    };
    tools.into_iter().filter(|t| may(t)).filter_map(pick).collect()
}

#[derive(Clone, Default)]
pub struct StartSpec {
    /// The type's name; `agent` holds its definition when there is one.
    pub kind: String,
    pub agent: Option<Arc<AgentType>>,
    pub description: String,
    pub prompt: String,
    /// The spawn_subagent call in the parent's transcript.
    pub parent_call: Option<String>,
    /// Stops with this (the parent's turn); a background run has none.
    pub cancel: Option<CancellationToken>,
    pub background: bool,
    /// The agent must return an object matching this JSON schema.
    pub schema: Option<Value>,
    pub desk_run: Option<String>,
    /// Never a tool that changes anything.
    pub read_only: bool,
    pub max_steps: Option<u32>,
    pub effort: Option<Effort>,
    pub model: Override,
    /// The turn that started it: its waived sources, its profile, its conversation.
    pub caller: Arc<Caller>,
}

/// A started run.
pub struct Handle {
    pub id: String,
    pub done: oneshot::Receiver<AgentResult>,
    /// Turns true once the run has an answer of any kind: a request done, a tool called, or its end.
    pub answered: watch::Receiver<bool>,
}

/// What listeners are told.
#[derive(Clone)]
pub enum Change {
    View(View),
    /// A background run ended: its result is ready for the main agent.
    Finished(View),
    /// A subagent's tool drew a chart: it has no transcript of its own to show it in.
    Chart {
        agent: View,
        call_id: String,
        chart: Value,
    },
    /// A transcript could not be written.
    Disk(String),
}

type Listener = Arc<dyn Fn(&Change) + Send + Sync>;

pub struct Setup {
    pub harness: Arc<Harness>,
    pub registry: Weak<ToolRegistry>,
    pub skills: SkillSource,
    pub agents: AgentSource,
    pub instructions: Arc<dyn Fn() -> Vec<(String, String)> + Send + Sync>,
    pub constraints: Option<Arc<dyn ConstraintReader>>,
}

struct Followup {
    text: String,
    caller: Arc<Caller>,
}

/// What a run holds between its turns.
#[derive(Default)]
struct Inner {
    messages: Vec<Message>,
    /// Messages for the next turn; taken while `open`.
    inbox: Vec<Followup>,
    open: bool,
    data: Option<Value>,
    cancel: CancellationToken,
}

struct Run {
    spec: StartSpec,
    child: Arc<ToolRegistry>,
    view: Mutex<View>,
    inner: Arc<Mutex<Inner>>,
    answered: watch::Sender<bool>,
    /// Held while it works: a continuation waits for the end of the last one.
    busy: Arc<tokio::sync::Mutex<()>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Run {
    fn view(&self) -> MutexGuard<'_, View> {
        lock(&self.view)
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        lock(&self.inner)
    }

    fn origin(&self) -> AgentOrigin {
        let view = self.view();
        AgentOrigin {
            id: view.id.clone(),
            kind: view.kind.clone(),
            description: view.description.clone(),
        }
    }

    fn status(&self) -> Status {
        self.view().status
    }
}

/// Where transcripts go. None (headless runs): nowhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRef {
    pub id: String,
    pub dir: PathBuf,
}

pub struct Manager {
    setup: Setup,
    limiter: Limiter,
    runs: Mutex<IndexMap<String, Arc<Run>>>,
    session: Mutex<Option<SessionRef>>,
    listeners: Mutex<Vec<Listener>>,
}

struct ResultTool(Arc<Mutex<Inner>>);

#[async_trait]
impl Tool for ResultTool {
    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        lock(&self.0).data = Some(input);
        Ok("Result received. Stop here.".into())
    }

    fn summarize(&self, _: &Value) -> Option<String> {
        Some(format!("{RESULT_TOOL}(…)"))
    }
}

fn result_tool(schema: &Value, inner: Arc<Mutex<Inner>>) -> ToolDef {
    let about = "Returns the task's final result to whoever assigned it, matching the schema. Call exactly once when done; after the call, stop and write nothing more.";
    // Before every other tool, so a provider's limit on tools can never drop it.
    ToolDef {
        priority: Some(-1000),
        ..ToolDef::new(RESULT_TOOL, about, schema.clone(), ResultTool(inner))
    }
}

/// What one turn's events leave behind.
struct Live {
    streamed: String,
    /// Where the request still writing began: a dropped connection takes its text back.
    step_start: usize,
    /// The model ignored the forced result call.
    missed_tool: bool,
    failure: Option<Failure>,
    notes: Vec<Value>,
    last: Instant,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

/// A prefix and six characters.
pub(crate) fn random_id(prefix: &str) -> String {
    format!("{prefix}-{}", &ot_base::unique_id()[..6])
}

impl Manager {
    pub fn new(setup: Setup) -> Arc<Self> {
        Arc::new(Self {
            setup,
            limiter: Limiter::new(MAX_CONCURRENT),
            runs: Mutex::default(),
            session: Mutex::default(),
            listeners: Mutex::default(),
        })
    }

    pub fn on_change(&self, listener: impl Fn(&Change) + Send + Sync + 'static) {
        lock(&self.listeners).push(Arc::new(listener));
    }

    fn tell(&self, change: &Change) {
        let listeners = lock(&self.listeners).clone();
        listeners.iter().for_each(|listener| listener(change));
    }

    fn changed(&self, run: &Run) {
        let view = run.view().clone();
        if view.requests > 0 || view.tokens.input > 0 || view.tool_count > 0 || !view.status.is_active() {
            run.answered
                .send_if_modified(|seen| !std::mem::replace(seen, true));
        }
        self.tell(&Change::View(view));
    }

    /// Only runs of the attached session notify: after /clear or a resume, the others belong to nobody shown.
    pub fn attach_session(&self, session: Option<SessionRef>) {
        *lock(&self.session) = session;
    }

    fn session(&self) -> Option<SessionRef> {
        lock(&self.session).clone()
    }

    pub fn set_max(&self, max: usize) {
        self.limiter.set_max(max);
    }

    fn run(&self, id: &str) -> Option<Arc<Run>> {
        lock(&self.runs).get(id).cloned()
    }

    pub fn get(&self, id: &str) -> Option<View> {
        self.run(id).map(|run| run.view().clone())
    }

    pub fn list(&self) -> Vec<View> {
        lock(&self.runs).values().map(|run| run.view().clone()).collect()
    }

    pub fn agent_type(&self, name: &str) -> Option<Arc<AgentType>> {
        self.agents()
            .iter()
            .find(|a| a.name == name)
            .cloned()
            .map(Arc::new)
    }

    pub fn agents(&self) -> Arc<Vec<AgentType>> {
        self.setup
            .agents
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Stops one that is queued or running.
    pub fn stop(&self, id: &str) -> bool {
        let Some(run) = self.run(id).filter(|r| r.status().is_active()) else {
            return false;
        };
        run.inner().cancel.cancel();
        true
    }

    /// Exit, /clear. How many were stopped.
    pub fn stop_all(&self) -> usize {
        let ids: Vec<String> = lock(&self.runs).keys().cloned().collect();
        ids.iter().filter(|id| self.stop(id)).count()
    }

    /// The user's answer to a subagent's approval prompt, shown under that call.
    pub fn record_decision(&self, id: &str, call_id: &str, text: &str) {
        let Some(run) = self.run(id) else { return };
        if let Some(call) = run.view().tools.iter_mut().find(|t| t.call_id == call_id) {
            call.decision = Some(text.to_owned());
        }
        self.changed(&run);
    }

    /// The registry of one agent. It shares the parent's lock, so writes exclude each other across agents, and
    /// its gate, so approvals reach the user.
    fn child(&self, spec: &StartSpec, id: &str) -> Result<Arc<ToolRegistry>, String> {
        let parent = self.setup.registry.upgrade().ok_or("The session is closing.")?;
        let tools = child_tools(parent.list(), spec.agent.as_deref(), spec.read_only);
        if tools.is_empty() {
            return Err(
                "The subagent has no tools to use (the tool list is empty or matches nothing).".into(),
            );
        }
        let origin = AgentOrigin {
            id: id.into(),
            kind: spec.kind.clone(),
            description: spec.description.clone(),
        };
        let child = Arc::new(parent.child(origin));
        let skills = &self.setup.skills;
        if tools.iter().any(|t| t.deferrable) {
            child.register(tool_search(
                Arc::downgrade(&child),
                Arc::new(Vec::new),
                skills.clone(),
            ));
        }
        child.register(load_skill(skills.clone(), Arc::downgrade(&child)));
        tools.into_iter().for_each(|t| child.register_shared(t));
        Ok(child)
    }

    fn new_run(&self, spec: StartSpec, view: View, messages: Vec<Message>) -> Result<Arc<Run>, String> {
        let child = self.child(&spec, &view.id)?;
        let inner = Arc::new(Mutex::new(Inner {
            messages,
            ..Inner::default()
        }));
        if let Some(schema) = &spec.schema {
            child.register(result_tool(schema, inner.clone()));
        }
        let run = Arc::new(Run {
            spec,
            child,
            view: Mutex::new(view),
            inner,
            answered: watch::Sender::new(false),
            busy: Arc::default(),
        });
        let mut runs = lock(&self.runs);
        runs.insert(run.view().id.clone(), run.clone());
        let finished: Vec<String> = runs
            .iter()
            .filter(|(_, r)| !r.status().is_active())
            .map(|(id, _)| id.clone())
            .collect();
        for id in &finished[..finished.len().saturating_sub(MAX_FINISHED)] {
            runs.shift_remove(id);
        }
        Ok(run)
    }

    /// Starts one. Fails at once when it would have no tools, or too few requests are left in the turn's
    /// budget; anything later is in the result.
    pub fn start(self: &Arc<Self>, spec: StartSpec) -> Result<Handle, String> {
        // Children still running share the room: each keeps its minimum, so a batch cannot all pass and then
        // starve each other.
        if let Some(budget) = Budget::of_child(spec.caller.conversation.as_deref()) {
            let others = lock(&self.runs)
                .values()
                .filter(|r| r.status().is_active())
                .count() as i64;
            let left = budget.remaining() - others * SUBAGENT_MIN_REQUESTS;
            if left < SUBAGENT_MIN_REQUESTS {
                return Err(format!(
                    "Not started: {} model requests are left for another subagent in this turn's budget (at least {SUBAGENT_MIN_REQUESTS} needed). Do the step yourself, or answer with the data you already have.",
                    left.max(0)
                ));
            }
        }
        let view = View {
            id: random_id("ag"),
            kind: spec.kind.clone(),
            description: spec.description.clone(),
            prompt: spec.prompt.clone(),
            parent_call: spec.parent_call.clone(),
            background: spec.background,
            created_at: now(),
            session: self.session().map(|s| s.id),
            desk_run: spec.desk_run.clone(),
            ..View::default()
        };
        let (prompt, caller, cancel) = (spec.prompt.clone(), spec.caller.clone(), spec.cancel.clone());
        let run = self.new_run(spec, view, Vec::new())?;
        let busy = run.busy.clone().try_lock_owned().map_err(|e| e.to_string())?;
        Ok(self.launch(run, Followup { text: prompt, caller }, cancel, busy, true))
    }

    fn launch(
        self: &Arc<Self>,
        run: Arc<Run>,
        input: Followup,
        cancel: Option<CancellationToken>,
        busy: OwnedMutexGuard<()>,
        first: bool,
    ) -> Handle {
        let config = Config::load(&self.setup.harness.home);
        if let Some(max) = config.number("subagents.maxConcurrent") {
            self.limiter.set_max(max.max(1.0) as usize);
        }
        // In line now, so slots are taken in the order they were asked for.
        let slot = self.limiter.queue();
        {
            let mut inner = run.inner();
            (inner.open, inner.cancel) = (
                true,
                cancel.map_or_else(CancellationToken::new, |c| c.child_token()),
            );
            // A continuation gives its own structured result, never the last one again.
            inner.data = None;
        }
        self.changed(&run);
        let (tell, done) = oneshot::channel();
        let handle = Handle {
            id: run.view().id.clone(),
            done,
            answered: run.answered.subscribe(),
        };
        let manager = self.clone();
        tokio::spawn(async move {
            let result = manager.work(&run, input, slot, config, first).await;
            drop(busy);
            let _ = tell.send(result);
        });
        handle
    }

    /// send_message: a running agent gets it after its current turn (true); a finished one goes on in the
    /// background with its conversation, from memory or from its transcript.
    pub async fn resume(
        self: &Arc<Self>,
        id: &str,
        message: &str,
        caller: Arc<Caller>,
    ) -> Result<bool, String> {
        // Another session's agent is not this conversation's to continue.
        let session = self.session();
        let ours = |r: &Arc<Run>| r.view().session == session.as_ref().map(|s| s.id.clone());
        let run = match self.run(id).filter(ours) {
            Some(run) => run,
            None => self.restore(id, session.as_ref())?,
        };
        let input = Followup {
            text: message.to_owned(),
            caller,
        };
        {
            let mut inner = run.inner();
            if inner.open {
                inner.inbox.push(input);
                return Ok(true);
            }
        }
        let busy = run.busy.clone().lock_owned().await;
        {
            let mut view = run.view();
            (view.status, view.background) = (Status::Queued, true);
            (view.text, view.error, view.ended_at) = (String::new(), None, None);
        }
        let _ = self.launch(run, input, None, busy, false);
        Ok(false)
    }

    /// An agent of a resumed session, or one dropped from memory, from its transcript.
    fn restore(&self, id: &str, session: Option<&SessionRef>) -> Result<Arc<Run>, String> {
        let missing = || {
            let known: Vec<String> = self
                .list()
                .into_iter()
                .filter(|v| v.session.as_ref() == session.map(|s| &s.id))
                .map(|v| v.id)
                .collect();
            let known = if known.is_empty() {
                String::new()
            } else {
                format!(" Existing subagents: {}.", known.join(", "))
            };
            format!("No subagent \"{id}\".{known}")
        };
        let session = session
            .filter(|_| ot_base::re!("^ag-[a-z0-9]+$").is_match(id))
            .ok_or_else(missing)?;
        let saved = Sidechain::new(&session.dir, id).read().ok_or_else(missing)?;
        let text = |key: &str| {
            saved
                .meta
                .get(key)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let kind = text("agentType").unwrap_or_default();
        let agent = self.agent_type(&kind);
        let own_model = agent.as_ref().is_some_and(|a| a.model.is_some());
        let spec = StartSpec {
            description: text("description").unwrap_or_default(),
            prompt: text("prompt").unwrap_or_default(),
            // The model it ran on, unless its type names one.
            model: if own_model {
                Override::default()
            } else {
                Override {
                    provider: text("provider"),
                    model: text("model"),
                }
            },
            background: true,
            read_only: text("deskRunId").is_some(),
            kind,
            agent,
            ..StartSpec::default()
        };
        let messages = close_dangling_calls(
            saved.messages,
            "Tool interrupted because the previous session ended midway.",
        )
        .0;
        let view = View {
            id: id.to_owned(),
            kind: spec.kind.clone(),
            description: spec.description.clone(),
            prompt: spec.prompt.clone(),
            parent_call: text("parentCallId"),
            background: true,
            status: Status::Completed,
            created_at: text("createdAt")
                .and_then(|t| t.parse::<jiff::Timestamp>().ok())
                .map_or_else(now, jiff::Timestamp::as_millisecond),
            tool_count: saved.tool_count,
            text: last_text(&messages),
            session: Some(session.id.clone()),
            desk_run: text("deskRunId"),
            ..View::default()
        };
        self.new_run(spec, view, messages)
    }

    /// One run: a slot, then turns until nothing is left to say to it.
    async fn work(
        self: &Arc<Self>,
        run: &Arc<Run>,
        input: Followup,
        slot: oneshot::Receiver<Slot>,
        config: Config,
        first: bool,
    ) -> AgentResult {
        let began = now();
        let (tools_before, tokens_before, requests_before) = {
            let view = run.view();
            (view.tool_count, view.tokens, view.requests)
        };
        let cancel = run.inner().cancel.clone();
        let session = self.session();
        let mut live = Live {
            streamed: String::new(),
            step_start: 0,
            missed_tool: false,
            failure: None,
            notes: Vec::new(),
            last: Instant::now(),
        };
        let mut entries: Vec<Value> = Vec::new();
        let mut gaps: Vec<String> = Vec::new();
        let ready = self
            .prepare(
                run,
                &config,
                &cancel,
                session.as_ref().filter(|_| first),
                &mut entries,
            )
            .await;
        let ready = match ready {
            Ok((target, effort)) => tokio::select! {
                biased;
                () = cancel.cancelled() => Err(None),
                slot = slot => slot.map(|slot| (target, effort, slot)).map_err(|_| None),
            },
            Err(error) => Err(Some(error)),
        };
        match ready {
            Err(error) => {
                let mut view = run.view();
                view.status = if error.is_none() {
                    Status::Stopped
                } else {
                    Status::Failed
                };
                view.error = error;
                live.failure = Some(Failure::Model(FailureKind::Fatal));
            }
            Ok((target, effort, _slot)) => {
                run.view().started_at.get_or_insert_with(now);
                self.turns(
                    run,
                    input,
                    &target,
                    effort,
                    &config,
                    &cancel,
                    &mut live,
                    &mut entries,
                    &mut gaps,
                )
                .await;
            }
        }
        let lost: Vec<String> = {
            let mut inner = run.inner();
            inner.open = false;
            std::mem::take(&mut inner.inbox)
                .into_iter()
                .map(|m| m.text)
                .collect()
        };
        {
            let mut view = run.view();
            // Messages for a turn that never came: said, not dropped.
            if !lost.is_empty() {
                let before = view.error.take().map(|e| format!("{e}. ")).unwrap_or_default();
                let text = lost.join(" / ");
                view.error = Some(format!(
                    "{before}{} follow-up messages were not handled: {}",
                    lost.len(),
                    ot_base::js::head(&text, 300)
                ));
            }
            view.ended_at = Some(now());
            view.retry = None;
            view.tools
                .iter_mut()
                .filter(|t| t.ok.is_none())
                .for_each(|t| t.ok = Some(false));
        }
        self.changed(run);
        // ▸▸: a look back over what it did, before its result reaches the main agent.
        if let Some(gate) = run.child.gate() {
            let completed = run.status() == Status::Completed;
            if let Some(warning) = gate.agent_done(&run.origin(), completed, &cancel).await {
                let mut view = run.view();
                view.text = format!("{warning}\n\n{}", view.text);
            }
        }
        let view = run.view().clone();
        let result = AgentResult {
            status: view.status,
            text: view.text.clone(),
            error: view.error.clone(),
            failure: (view.status == Status::Failed)
                .then(|| live.failure.unwrap_or(Failure::Model(FailureKind::Fatal))),
            data: run.inner().data.clone(),
            data_gaps: gaps,
            tool_count: view.tool_count - tools_before,
            tokens: super::Tokens {
                input: view.tokens.input - tokens_before.input,
                output: view.tokens.output - tokens_before.output,
            },
            requests: view.requests - requests_before,
            millis: view.ended_at.unwrap_or_default()
                - if first {
                    view.started_at.unwrap_or(view.created_at)
                } else {
                    began
                },
        };
        if let Some(session) = &session {
            entries.push(sidechain::end(&result));
            if let Err(e) = Sidechain::new(&session.dir, &view.id).write(&entries, &view) {
                self.tell(&Change::Disk(e.to_string()));
            }
        }
        if view.background && view.session == self.session().map(|s| s.id) {
            self.tell(&Change::Finished(view));
        }
        result
    }

    /// The model and the effort; the error is one readable line.
    async fn prepare(
        &self,
        run: &Run,
        config: &Config,
        cancel: &CancellationToken,
        session: Option<&SessionRef>,
        entries: &mut Vec<Value>,
    ) -> Result<(Resolved, Option<Effort>), String> {
        let spec = &run.spec;
        let agent = spec.agent.as_deref();
        let (resolved, fell) = target_for(&self.setup.harness, &spec.model, agent)
            .await
            .map_err(|e| crate::chat::describe_error(&e))?;
        let target = &resolved.target;
        let effort = effort_of(spec.effort.or(agent.and_then(|a| a.effort)), config, target);
        // A level this model lacks steps down, said on the run's row.
        let stepped = effort
            .zip(effective_effort(target, effort))
            .filter(|(asked, sent)| asked != sent);
        let stepped = stepped.map(|(asked, sent)| {
            format!(
                "effort {} chạy như {}: {} không có {}",
                asked.as_str(),
                sent.as_str(),
                target.model,
                asked.as_str()
            )
        });
        let notes: Vec<String> = fell.iter().cloned().chain(stepped).collect();
        {
            let mut view = run.view();
            view.model = format!("{} · {}", target.provider.name, target.model);
            view.notice = (!notes.is_empty()).then(|| notes.join(" · "));
            if let Some(session) = session {
                entries.push(sidechain::head(
                    &view,
                    &session.id,
                    &target.provider.id,
                    &target.model,
                ));
            }
        }
        entries.extend(fell.map(|text| sidechain::notice(&text)));
        if target.info().is_some_and(|m| m.tool_call == Some(false)) {
            return Err(format!(
                "Model {} does not support tool calls, so the subagent cannot run. Change \"Model cho subagent\" in /config.",
                target.model
            ));
        }
        if !cancel.is_cancelled() {
            self.changed(run);
        }
        Ok((resolved, effort))
    }

    /// A turn per message: the task, then what send_message queued meanwhile. With a schema, a turn that ended
    /// without a valid result is followed by a reminder with a single step, the forced one: the findings are
    /// there, only the call is missing. So such a run makes at most its steps + RESULT_ATTEMPTS - 1 requests.
    #[allow(clippy::too_many_arguments)]
    async fn turns(
        self: &Arc<Self>,
        run: &Arc<Run>,
        input: Followup,
        target: &Resolved,
        effort: Option<Effort>,
        config: &Config,
        cancel: &CancellationToken,
        live: &mut Live,
        entries: &mut Vec<Value>,
        gaps: &mut Vec<String>,
    ) {
        let spec = &run.spec;
        let first = input.caller.clone();
        let idle = config
            .number("subagents.idleMs")
            .filter(|ms| *ms >= 1000.0)
            .map(|ms| Duration::from_millis(ms as u64));
        let limit = idle.unwrap_or(IDLE);
        let tick = limit.min(Duration::from_secs(10));
        let mut next = Some((input, false));
        let mut attempts = 0;
        while let Some((input, reminding)) = next.take() {
            attempts += 1;
            run.view().status = Status::Running;
            self.changed(run);
            (live.streamed, live.step_start, live.missed_tool) = (String::new(), 0, false);
            let history = run.inner().messages.clone();
            let conversation = first.conversation.clone().or_else(|| run.view().session.clone());
            let agent = spec.agent.as_deref();
            let mut turn = Turn::new(self.setup.harness.clone(), run.child.clone(), input.text);
            turn.history = history.clone();
            turn.skills = self
                .setup
                .skills
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            turn.role = Role::Subagent;
            turn.cancel = cancel.clone();
            turn.max_steps = Some(if reminding {
                1
            } else {
                spec.max_steps
                    .or(agent.and_then(|a| a.max_steps))
                    .unwrap_or(DEFAULT_STEPS)
            });
            // Past the watchdog's next look, so the watchdog, not the stall, stops a silent run.
            turn.stall = idle.map(|idle| idle + 2 * tick);
            turn.target = Some(target.clone());
            // Its own conversation for gateways that cache by it, the same over its continuations.
            turn.conversation = Some(format!(
                "{}/{}",
                conversation.as_deref().unwrap_or("ot"),
                run.view().id
            ));
            (turn.now, turn.off) = (first.now, first.off.clone());
            turn.agent_prompt = agent.map(|a| a.body.clone()).filter(|b| !b.is_empty());
            turn.server_instructions = (self.setup.instructions)();
            turn.constraints = self.setup.constraints.clone();
            turn.waive = input.caller.waive;
            turn.machine = input.caller.machine;
            turn.effort = effort;
            turn.final_tool = spec.schema.as_ref().map(|_| FinalTool {
                name: RESULT_TOOL.into(),
                prompt: Some(RESULT_LAST_STEP.into()),
            });

            let shared = Arc::new(Mutex::new(std::mem::replace(
                live,
                Live {
                    streamed: String::new(),
                    step_start: 0,
                    missed_tool: false,
                    failure: None,
                    notes: Vec::new(),
                    last: Instant::now(),
                },
            )));
            lock(&shared).last = Instant::now();
            let (manager, on, events) = (self.clone(), run.clone(), shared.clone());
            let work = agent::run(turn, Arc::new(move |event| manager.event(&on, &events, event)));
            let mut work = std::pin::pin!(work);
            let mut looks = tokio::time::interval(tick);
            let mut stalled = false;
            let done = loop {
                tokio::select! {
                    done = &mut work => break done,
                    _ = looks.tick() => {
                        // Waiting on the user, or on a tool still running, is not being idle.
                        let waiting = run.view().tools.iter().any(|t| t.ok.is_none())
                            || run.child.gate().is_some_and(|g| g.is_asking(&run.view().id));
                        let mut live = lock(&shared);
                        if waiting {
                            live.last = Instant::now();
                        } else if live.last.elapsed() > limit && !stalled {
                            stalled = true;
                            cancel.cancel();
                        }
                    }
                }
            };
            {
                let empty = Live {
                    streamed: String::new(),
                    step_start: 0,
                    missed_tool: false,
                    failure: None,
                    notes: Vec::new(),
                    last: Instant::now(),
                };
                *live = std::mem::replace(&mut *lock(&shared), empty);
            }
            entries.append(&mut live.notes);
            let mut view = run.view();
            match done {
                Err(error) => {
                    view.status = if cancel.is_cancelled() {
                        Status::Stopped
                    } else {
                        Status::Failed
                    };
                    view.error = Some(error.to_string());
                    live.failure = Some(Failure::Model(FailureKind::Fatal));
                }
                Ok(done) => {
                    gaps.extend(
                        done.data_gaps
                            .iter()
                            .filter(|g| !gaps.contains(g))
                            .cloned()
                            .collect::<Vec<_>>(),
                    );
                    entries.extend(sidechain::messages(&done.messages));
                    let text = last_text(&done.messages);
                    run.inner().messages = [history, done.messages].concat();
                    let missed = live.missed_tool && done.outcome == Outcome::Failed;
                    view.status = match done.outcome {
                        _ if missed => Status::Completed,
                        Outcome::Completed => Status::Completed,
                        Outcome::Failed => Status::Failed,
                        Outcome::Aborted => Status::Stopped,
                    };
                    view.text = if done.outcome != Outcome::Completed {
                        live.streamed.trim().to_owned()
                    } else {
                        // The parent only reads the report: what the child did not get must be in it.
                        let text = if text.starts_with("(không có câu trả lời") {
                            String::new()
                        } else {
                            text
                        };
                        let note = (!done.data_gaps.is_empty() && spec.schema.is_none())
                            .then(|| gaps_note(&done.data_gaps));
                        [text]
                            .into_iter()
                            .chain(note)
                            .collect::<Vec<_>>()
                            .join("\n\n")
                            .trim()
                            .to_owned()
                    };
                }
            }
            if stalled {
                let long = if limit >= Duration::from_secs(60) {
                    format!("{} min", (limit.as_secs_f64() / 60.0).round())
                } else {
                    format!("{} s", limit.as_secs_f64())
                };
                view.error = Some(format!(
                    "The subagent made no progress for {long}, so it was stopped."
                ));
                (view.status, live.failure) = (Status::Stopped, Some(Failure::Stall));
            }
            if view.status != Status::Completed {
                return;
            }
            let mut inner = run.inner();
            let waiting = std::mem::take(&mut inner.inbox);
            if let Some(last) = waiting.last() {
                let caller = last.caller.clone();
                let text = waiting
                    .iter()
                    .map(|m| m.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                next = Some((Followup { text, caller }, false));
            } else if spec.schema.is_some() && inner.data.is_none() {
                if attempts < RESULT_ATTEMPTS {
                    next = Some((
                        Followup {
                            text: RESULT_REMINDER.into(),
                            caller: first.clone(),
                        },
                        true,
                    ));
                } else {
                    view.status = Status::Failed;
                    view.error = Some(format!(
                        "The subagent did not return a schema-valid result through {RESULT_TOOL} after {attempts} turns."
                    ));
                    live.failure = Some(Failure::InvalidOutput);
                }
            }
            // Closed under the lock that sees the inbox empty: no message can slip in between.
            inner.open = next.is_some();
        }
    }

    fn event(&self, run: &Run, live: &Mutex<Live>, event: Event) {
        let mut live = lock(live);
        live.last = Instant::now();
        let mut view = run.view();
        // Anything after a retry notice means the wait is over.
        let mut changed = !matches!(event, Event::Retry(_)) && view.retry.take().is_some();
        let mut drawn = None;
        match event {
            Event::Text(text) => live.streamed.push_str(&text),
            Event::ToolStart {
                call_id, name, label, ..
            } => {
                view.tool_count += 1;
                view.tools.push(ToolView {
                    call_id,
                    name,
                    label,
                    ok: None,
                    millis: None,
                    decision: None,
                });
                let extra = view.tools.len().saturating_sub(MAX_TOOL_VIEWS);
                view.tools.drain(..extra);
                changed = true;
            }
            Event::ToolEnd {
                call_id,
                ok,
                chart,
                millis,
                ..
            } => {
                if let Some(call) = view.tools.iter_mut().find(|t| t.call_id == call_id) {
                    (call.ok, call.millis) = (Some(ok), Some(millis));
                }
                drawn = chart.filter(|_| ok).map(|chart| (call_id, chart));
                changed = true;
            }
            // A request cut by a dropped connection is sent again: its half answer is not the report.
            Event::Retract(0) => {
                let at = live.step_start;
                live.streamed.truncate(at);
            }
            Event::Step { served_by, usage, .. } => {
                live.step_start = live.streamed.len();
                view.requests += 1;
                view.tokens.input += usage.input.unwrap_or(0);
                view.tokens.output += usage.output.unwrap_or(0);
                if let Some(provider) = served_by {
                    *view.served_by.entry(provider).or_default() += 1;
                }
                changed = true;
            }
            Event::Notice(text) => live.notes.push(sidechain::notice(&text)),
            Event::Retry(notice) => {
                live.notes.push(sidechain::notice(&retry_text(&notice)));
                view.retry = Some(notice);
                changed = true;
            }
            // Prose where the result call was required is a missing result, not a failure: asked again.
            Event::Error {
                kind: ErrorKind::ToolChoice,
                ..
            } if run.spec.schema.is_some() => live.missed_tool = true,
            Event::Error { message, kind } => {
                view.error = Some(message);
                live.failure = Some(match kind {
                    ErrorKind::Model(kind) => Failure::Model(kind),
                    ErrorKind::Stall => Failure::Stall,
                    ErrorKind::ToolChoice => Failure::Model(FailureKind::Fatal),
                });
            }
            _ => {}
        }
        let agent = drawn.is_some().then(|| view.clone());
        drop((view, live));
        if changed {
            self.changed(run);
        }
        if let (Some((call_id, chart)), Some(agent)) = (drawn, agent) {
            self.tell(&Change::Chart {
                agent,
                call_id,
                chart,
            });
        }
    }
}
