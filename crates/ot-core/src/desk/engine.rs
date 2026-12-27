//! Runs playbooks: each call becomes a subagent that only reads, its answer goes into the journal, and one view
//! per run is what UIs show.

use super::journal::{Entry, Journal, call_hash};
use super::sanitize::clean_label;
use super::settings::Settings;
use super::{AgentStatus, Cut, DeskAgent, DeskError, Estimate, Phase, Playbook, RunStatus, RunView, Size};
use crate::chat::Override;
use crate::subagents::manager::random_id;
use crate::subagents::{
    AgentResult, AgentSource, Failure, Handle, Limiter, Manager, SessionRef, Slot, StartSpec, Status,
};
use crate::tools::def::Caller;
use futures::future::join_all;
use indexmap::IndexMap;
use ot_base::config::Config;
use ot_base::js;
use ot_base::paths::Home;
use ot_llm::effort::Effort;
use ot_llm::retry::FailureKind;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

/// The type of an agent when a call names none: a read-only lookup.
const DEFAULT_KIND: &str = "tra-cuu";
const MAX_LOGS: usize = 200;

/// What starts the agents.
pub trait Starter: Send + Sync {
    fn start(&self, spec: StartSpec) -> Result<Handle, String>;
}

impl Starter for Arc<Manager> {
    fn start(&self, spec: StartSpec) -> Result<Handle, String> {
        Manager::start(self, spec)
    }
}

#[derive(Clone)]
pub enum Change {
    View(RunView),
    /// Once per run, when it ends: the one notice the main agent gets.
    Finished(RunView),
    /// The journal could not be written; the run goes on.
    Disk(String),
}

type Listener = Arc<dyn Fn(&Change) + Send + Sync>;
/// Why an answer cannot be used.
pub type Accept = Box<dyn Fn(&Value) -> Option<String> + Send + Sync>;

/// One agent of a playbook. The prompt, type, schema, effort, model and steps are what a resumed run knows it by.
#[derive(Default)]
pub struct Call {
    pub prompt: String,
    pub label: String,
    /// None: the run's current phase.
    pub phase: Option<&'static str>,
    pub kind: Option<&'static str>,
    /// It returns this object instead of text.
    pub schema: Option<Value>,
    pub effort: Option<Effort>,
    pub max_steps: Option<u32>,
    /// Checks the answer before it counts and before the journal keeps it.
    pub accept: Option<Accept>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Start {
    pub size: Option<Size>,
    /// Chosen for this run; none follows `desk.effort`.
    pub effort: Option<Effort>,
}

struct Run {
    view: Mutex<RunView>,
    settings: Settings,
    effort_chosen: bool,
    limiter: Limiter,
    /// Rate-limit failures: the first slows the run down and is tried again, the next cuts it.
    rate_limited: Mutex<u32>,
    cancel: CancellationToken,
    journal: Option<Journal>,
    cache: HashMap<String, Entry>,
    occurrences: Mutex<HashMap<String, u32>>,
    phase: Mutex<String>,
    paused: watch::Sender<bool>,
    /// By the start of a prompt: opens once the first agent with it has an answer.
    stagger: Mutex<HashMap<String, watch::Sender<bool>>>,
    /// The turn that launched it: its choices hold for every agent, also those started after it ended.
    caller: Arc<Caller>,
}

pub struct Engine {
    starter: Box<dyn Starter>,
    agents: AgentSource,
    playbooks: Vec<Arc<dyn Playbook>>,
    home: Home,
    runs: Mutex<IndexMap<String, Arc<Run>>>,
    session: Mutex<Option<SessionRef>>,
    listeners: Mutex<Vec<Listener>>,
}

pub struct Started {
    pub id: String,
    pub done: oneshot::Receiver<RunView>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn phase_of<'a>(view: &'a mut RunView, title: &str) -> &'a mut Phase {
    let at = view
        .phases
        .iter()
        .position(|p| p.title == title)
        .unwrap_or_else(|| {
            view.phases.push(Phase {
                title: title.to_owned(),
                ..Phase::default()
            });
            view.phases.len() - 1
        });
    &mut view.phases[at]
}

impl Run {
    fn view(&self) -> MutexGuard<'_, RunView> {
        lock(&self.view)
    }

    fn cut(&self) -> Option<Cut> {
        self.view().cut
    }

    /// Fails once the run is cut.
    fn check_cut(&self) -> Result<(), DeskError> {
        self.cut().map_or(Ok(()), |cut| Err(DeskError::Cut(cut)))
    }

    async fn slot(&self) -> Result<Slot, DeskError> {
        let slot = self.limiter.queue();
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => Err(DeskError::Cut(self.cut().unwrap_or(Cut::Stop))),
            slot = slot => slot.map_err(|_| DeskError::Cut(Cut::Stop)),
        }
    }

    async fn unpaused(&self) {
        let _ = self.paused.subscribe().wait_for(|paused| !paused).await;
    }

    /// A pause that came while an agent waited holds it too. The slot goes back meanwhile, so a stop never waits
    /// on it.
    async fn hold(&self, mut slot: Slot) -> Result<Slot, DeskError> {
        while *self.paused.borrow() && self.cut().is_none() {
            drop(slot);
            self.unpaused().await;
            self.check_cut()?;
            slot = self.slot().await?;
        }
        self.check_cut()?;
        Ok(slot)
    }
}

impl Engine {
    pub fn new(
        starter: impl Starter + 'static,
        agents: AgentSource,
        playbooks: Vec<Arc<dyn Playbook>>,
        home: Home,
    ) -> Arc<Self> {
        Arc::new(Self {
            starter: Box::new(starter),
            agents,
            playbooks,
            home,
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
        self.tell(&Change::View(view));
    }

    fn on_disk(&self, result: std::io::Result<()>) {
        if let Err(e) = result {
            self.tell(&Change::Disk(e.to_string()));
        }
    }

    pub fn attach_session(&self, session: Option<SessionRef>) {
        *lock(&self.session) = session;
    }

    pub fn playbooks(&self) -> &[Arc<dyn Playbook>] {
        &self.playbooks
    }

    pub fn list(&self) -> Vec<RunView> {
        lock(&self.runs).values().map(|r| r.view().clone()).collect()
    }

    pub fn get(&self, id: &str) -> Option<RunView> {
        self.run(id).map(|r| r.view().clone())
    }

    fn run(&self, id: &str) -> Option<Arc<Run>> {
        lock(&self.runs).get(id).cloned()
    }

    fn playbook(&self, name: &str) -> Result<Arc<dyn Playbook>, String> {
        self.playbooks
            .iter()
            .find(|p| p.meta().name == name)
            .cloned()
            .ok_or_else(|| {
                let known: Vec<&str> = self.playbooks.iter().map(|p| p.meta().name).collect();
                format!("No playbook \"{name}\". Available: {}.", known.join(", "))
            })
    }

    fn settings(&self) -> Settings {
        Settings::of(&Config::load(&self.home))
    }

    fn parse(playbook: &dyn Playbook, args: &Value) -> Result<Value, String> {
        playbook
            .parse(args)
            .map_err(|e| format!("Invalid arguments for playbook {}: {e}", playbook.meta().name))
    }

    pub fn estimate(&self, name: &str, args: &Value, size: Size) -> Result<Estimate, String> {
        let playbook = self.playbook(name)?;
        Ok(playbook.estimate(&Self::parse(&*playbook, args)?, size))
    }

    /// Starts a run in the background. Bad arguments fail here.
    pub fn start(
        self: &Arc<Self>,
        name: &str,
        args: &Value,
        start: Start,
        caller: Arc<Caller>,
    ) -> Result<Started, String> {
        let playbook = self.playbook(name)?;
        let args = Self::parse(&*playbook, args)?;
        Ok(self.launch(
            random_id("dk"),
            playbook,
            args,
            start,
            HashMap::new(),
            None,
            caller,
        ))
    }

    /// Runs a stopped or cut run again: answered agents come back from its journal. It takes the choices of the
    /// turn that resumes it, none when the user does so from /desk.
    pub fn resume(self: &Arc<Self>, id: &str, caller: Arc<Caller>) -> Result<Started, String> {
        if self.run(id).is_some_and(|r| r.view().status.is_live()) {
            return Err(format!("Run {id} vẫn đang chạy."));
        }
        let session = lock(&self.session)
            .clone()
            .ok_or("Chưa có phiên nào để tìm run.")?;
        let journal = Journal::new(&session.dir, id);
        let known = journal
            .read_meta()
            .ok_or_else(|| format!("Không tìm thấy run {id} trong phiên này."))?;
        let playbook = self.playbook(&known.playbook)?;
        let args = Self::parse(&*playbook, &known.args)?;
        let created = known
            .created_at
            .parse::<jiff::Timestamp>()
            .ok()
            .map(jiff::Timestamp::as_millisecond);
        let version = playbook.meta().version;
        let start = Start {
            size: Some(known.size),
            effort: known.effort,
        };
        let started = self.launch(
            id.to_owned(),
            playbook,
            args,
            start,
            journal.load(),
            created,
            caller,
        );
        if let Some(run) = self.run(id).filter(|_| known.version != version) {
            self.log(
                &run,
                &format!(
                    "Playbook đã đổi phiên bản ({} → {version}): mọi agent chạy lại.",
                    known.version
                ),
            );
        }
        Ok(started)
    }

    pub fn stop(&self, id: &str) -> bool {
        let Some(run) = self.run(id).filter(|r| r.view().status.is_live()) else {
            return false;
        };
        self.cut(&run, Cut::Stop);
        run.cancel.cancel();
        run.paused.send_replace(false);
        true
    }

    /// /clear, /new, exit.
    pub fn stop_all(&self) -> usize {
        let ids: Vec<String> = lock(&self.runs).keys().cloned().collect();
        ids.iter().filter(|id| self.stop(id)).count()
    }

    pub fn pause(&self, id: &str, on: bool) -> bool {
        let (from, to) = if on {
            (RunStatus::Running, RunStatus::Paused)
        } else {
            (RunStatus::Paused, RunStatus::Running)
        };
        let Some(run) = self.run(id).filter(|r| r.view().status == from) else {
            return false;
        };
        run.view().status = to;
        run.paused.send_replace(on);
        self.changed(&run);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn launch(
        self: &Arc<Self>,
        id: String,
        playbook: Arc<dyn Playbook>,
        args: Value,
        start: Start,
        cache: HashMap<String, Entry>,
        created: Option<i64>,
        caller: Arc<Caller>,
    ) -> Started {
        let mut settings = self.settings();
        let meta = playbook.meta();
        let size = start.size.unwrap_or(settings.size);
        settings.effort = start.effort.or(settings.effort);
        let session = lock(&self.session).clone();
        let view = RunView {
            id: id.clone(),
            playbook: meta.name.into(),
            version: meta.version.into(),
            args: args.clone(),
            size,
            effort: settings.effort,
            phases: meta
                .phases
                .iter()
                .map(|title| Phase {
                    title: (*title).to_owned(),
                    ..Phase::default()
                })
                .collect(),
            created_at: created.unwrap_or_else(|| jiff::Timestamp::now().as_millisecond()),
            session: session.as_ref().map(|s| s.id.clone()),
            ..RunView::default()
        };
        let run = Arc::new(Run {
            view: Mutex::new(view),
            effort_chosen: start.effort.is_some(),
            limiter: Limiter::new(settings.max_concurrent),
            settings,
            rate_limited: Mutex::new(0),
            cancel: CancellationToken::new(),
            journal: session.map(|s| Journal::new(&s.dir, &id)),
            cache,
            occurrences: Mutex::default(),
            phase: Mutex::new(meta.phases.first().map_or("Chạy", |p| p).to_owned()),
            paused: watch::Sender::new(false),
            stagger: Mutex::default(),
            caller,
        });
        lock(&self.runs).insert(id.clone(), run.clone());
        self.write_meta(&run);
        self.changed(&run);
        let (tell, done) = oneshot::channel();
        let engine = self.clone();
        tokio::spawn(async move {
            let desk = Desk {
                engine: engine.clone(),
                run: run.clone(),
                playbook: playbook.clone(),
                args,
                size,
                prefix: String::new(),
            };
            let result = playbook.run(desk).await;
            let view = {
                let mut view = run.view();
                let early = if view.cut == Some(Cut::Stop) {
                    RunStatus::Stopped
                } else {
                    RunStatus::Partial
                };
                view.status = match (&result, view.cut) {
                    (_, Some(_)) | (Err(DeskError::Cut(_)), None) => early,
                    (Ok(_), None) => RunStatus::Done,
                    (Err(error), None) => {
                        view.error = Some(error.to_string());
                        RunStatus::Failed
                    }
                };
                view.result = result.ok();
                view.ended_at = Some(jiff::Timestamp::now().as_millisecond());
                view.clone()
            };
            engine.write_meta(&run);
            engine.tell(&Change::View(view.clone()));
            engine.tell(&Change::Finished(view.clone()));
            let _ = tell.send(view);
        });
        Started { id, done }
    }

    fn write_meta(&self, run: &Run) {
        if let Some(journal) = &run.journal {
            let view = run.view().clone();
            self.on_disk(journal.write_meta(&view, run.effort_chosen));
        }
    }

    fn cut(&self, run: &Run, cut: Cut) {
        {
            let mut view = run.view();
            if view.cut.is_some() {
                return;
            }
            view.cut = Some(cut);
        }
        self.log(run, cut.text());
    }

    fn log(&self, run: &Run, message: &str) {
        {
            let mut view = run.view();
            view.logs.push(clean_label(message, 200));
            let extra = view.logs.len().saturating_sub(MAX_LOGS);
            view.logs.drain(..extra);
        }
        self.changed(run);
    }

    /// Checks the caps and counts one agent start in one go: siblings that waited together must not all pass.
    fn claim(&self, run: &Run) -> Result<(), DeskError> {
        self.check_caps(run)?;
        run.view().counters.agents += 1;
        Ok(())
    }

    fn check_caps(&self, run: &Run) -> Result<(), DeskError> {
        let counters = run.view().counters;
        if counters.agents >= run.settings.max_agents {
            self.cut(run, Cut::Agents);
        } else if run
            .settings
            .max_requests
            .is_some_and(|max| counters.requests >= max)
        {
            self.cut(run, Cut::Requests);
        }
        run.check_cut()
    }

    /// Whether to try again: only after the first rate-limit failure, which slows the run to one agent at a time.
    fn rate_limited(&self, run: &Run, result: &AgentResult) -> bool {
        if result.failure != Some(Failure::Model(FailureKind::RateLimit)) || run.cut().is_some() {
            return false;
        }
        let first = {
            let mut seen = lock(&run.rate_limited);
            *seen += 1;
            *seen == 1
        };
        if first {
            run.limiter.set_max(1);
        } else {
            self.cut(run, Cut::Rate);
        }
        first
    }
}

/// What a playbook's code may use.
#[derive(Clone)]
pub struct Desk {
    engine: Arc<Engine>,
    run: Arc<Run>,
    playbook: Arc<dyn Playbook>,
    pub args: Value,
    pub size: Size,
    /// `kiem-chung › ` inside another playbook.
    prefix: String,
}

impl Desk {
    /// Starts one agent and waits for its answer: its object with a schema, else its text.
    pub async fn agent(&self, call: Call) -> Result<Value, DeskError> {
        let (engine, run) = (&self.engine, &self.run);
        run.check_cut()?;
        let meta = self.playbook.meta();
        let kind = call.kind.unwrap_or(DEFAULT_KIND);
        if !meta.agent_types.contains(&kind) {
            return Err(DeskError::Failed(format!(
                "Playbook {} does not declare the agent type \"{kind}\".",
                meta.name
            )));
        }
        // The key holds what the playbook asked for, not the settings: a user who changes desk.model after the
        // quota ran out still gets the answered agents back.
        let mut identity = json!({ "type": kind });
        if let Some(schema) = &call.schema {
            identity["schema"] = schema.clone();
        }
        if let Some(effort) = call.effort {
            identity["effort"] = effort.as_str().into();
        }
        let prefix = js::stringify(&identity);
        if let Some(steps) = call.max_steps {
            identity["maxSteps"] = steps.into();
        }
        let hash = call_hash(meta.version, &call.prompt, &identity);
        let key = {
            let mut seen = lock(&run.occurrences);
            let n = seen.entry(hash.clone()).or_default();
            *n += 1;
            format!("{hash}#{}", *n - 1)
        };
        let phase = call
            .phase
            .map_or_else(|| lock(&run.phase).clone(), |p| format!("{}{p}", self.prefix));
        let label = clean_label(&call.label, 60);
        let at = {
            let mut view = run.view();
            view.agents.push(DeskAgent {
                label: label.clone(),
                phase: phase.clone(),
                kind: kind.into(),
                ..DeskAgent::default()
            });
            phase_of(&mut view, &phase).total += 1;
            view.agents.len() - 1
        };
        let refused = |value: &Value| call.accept.as_ref().and_then(|accept| accept(value));
        // An answer the playbook no longer accepts runs again.
        if let Some(cached) = run.cache.get(&key).filter(|c| refused(&c.value).is_none()) {
            {
                let mut view = run.view();
                let agent = &mut view.agents[at];
                (agent.status, agent.agent_id, agent.data_gaps) = (
                    AgentStatus::Cached,
                    cached.agent_id.clone(),
                    cached.data_gaps.clone(),
                );
                view.counters.cached += 1;
                phase_of(&mut view, &phase).done += 1;
            }
            engine.changed(run);
            return Ok(cached.value.clone());
        }
        engine.changed(run);
        let answer = self.answer(&call, kind, at, &prefix, &label).await;
        let answer = answer.and_then(|value| match refused(&value) {
            Some(why) => Err(DeskError::Agent(format!("Unusable result: {why}"))),
            None => Ok(value),
        });
        {
            let mut view = run.view();
            let cut = view.cut;
            match &answer {
                Ok(_) => {
                    view.agents[at].status = AgentStatus::Done;
                    phase_of(&mut view, &phase).done += 1;
                }
                Err(DeskError::Cut(_)) => view.agents[at].status = AgentStatus::Skipped,
                Err(_) if cut.is_some() && view.agents[at].status == AgentStatus::Queued => {
                    view.agents[at].status = AgentStatus::Skipped
                }
                Err(error) => {
                    view.agents[at].status = AgentStatus::Failed;
                    view.agents[at].error = Some(error.to_string());
                    phase_of(&mut view, &phase).failed += 1;
                }
            }
        }
        if let (Ok(value), Some(journal)) = (&answer, &run.journal) {
            let agent = run.view().agents[at].clone();
            let entry = Entry {
                key,
                label,
                phase,
                value: value.clone(),
                requests: agent.requests,
                tokens: agent.tokens,
                agent_id: agent.agent_id,
                data_gaps: agent.data_gaps,
            };
            engine.on_disk(journal.append(&entry));
        }
        engine.changed(run);
        match answer {
            Err(_) if run.cut().is_some() => Err(DeskError::Cut(run.cut().unwrap_or(Cut::Stop))),
            answer => answer,
        }
    }

    /// The first with a prompt's start leads (its gate comes back); the others wait for its answer, so that their
    /// requests read its cache.
    async fn staggered(&self, prefix: &str) -> Option<watch::Sender<bool>> {
        let stagger = self.run.settings.stagger;
        if stagger.is_zero() {
            return None;
        }
        let mut gate = {
            let mut gates = lock(&self.run.stagger);
            match gates.get(prefix) {
                Some(gate) => gate.subscribe(),
                None => {
                    let gate = watch::Sender::new(false);
                    gates.insert(prefix.to_owned(), gate.clone());
                    return Some(gate);
                }
            }
        };
        let _ = tokio::time::timeout(stagger, gate.wait_for(|open| *open)).await;
        None
    }

    async fn answer(
        &self,
        call: &Call,
        kind: &str,
        at: usize,
        prefix: &str,
        label: &str,
    ) -> Result<Value, DeskError> {
        let (engine, run) = (&self.engine, &self.run);
        run.unpaused().await;
        let slot = run.slot().await?;
        let slot = run.hold(slot).await?;
        // Spares a capped agent the wait below; `claim` decides.
        engine.check_caps(run)?;
        let leads = self.staggered(prefix).await;
        let open = |gate: &Option<watch::Sender<bool>>| _ = gate.as_ref().map(|g| g.send_replace(true));
        let agent = engine
            .agents
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|a| a.name == kind)
            .cloned();
        let ready = async {
            let slot = run.hold(slot).await?;
            let agent = agent.ok_or_else(|| DeskError::Agent(format!("No agent type \"{kind}\".")))?;
            engine.claim(run)?;
            Ok((slot, agent))
        };
        // A first agent that never started must not keep its siblings waiting.
        let (_slot, agent) = ready.await.inspect_err(|_| open(&leads))?;
        let spec = StartSpec {
            kind: kind.to_owned(),
            agent: Some(Arc::new(agent)),
            description: label.to_owned(),
            prompt: call.prompt.clone(),
            cancel: Some(run.cancel.clone()),
            schema: call.schema.clone(),
            desk_run: Some(run.view().id.clone()),
            // Desk agents only read: a playbook can never widen what the user allowed.
            read_only: true,
            max_steps: call.max_steps,
            effort: call.effort.or(run.settings.effort),
            model: run.settings.model.clone().unwrap_or_else(Override::default),
            caller: run.caller.clone(),
            ..StartSpec::default()
        };
        run.view().agents[at].status = AgentStatus::Running;
        let mut result = self.start(spec.clone(), at, leads).await?;
        // A limit per minute that outlasted the request's own retries: one agent at a time from here, and this
        // one once more. A second one, the retry's included, stops the run.
        if engine.rate_limited(run, &result) {
            engine.log(
                run,
                "Bị giới hạn tốc độ (429): chạy từng agent một và thử lại agent này.",
            );
            engine.claim(run)?;
            result = self.start(spec, at, None).await?;
            engine.rate_limited(run, &result);
        }
        if result.status == Status::Completed {
            run.view().agents[at].data_gaps = result.data_gaps;
            return Ok(if call.schema.is_some() {
                result.data.unwrap_or_default()
            } else {
                result.text.into()
            });
        }
        if result.failure == Some(Failure::Model(FailureKind::DailyQuota)) {
            engine.cut(run, Cut::Quota);
        }
        if result.status == Status::Stopped {
            run.check_cut()?;
        }
        let fallback = if result.status == Status::Stopped {
            "The agent was stopped."
        } else {
            "The agent failed."
        };
        Err(DeskError::Agent(result.error.unwrap_or_else(|| fallback.into())))
    }

    async fn start(
        &self,
        spec: StartSpec,
        at: usize,
        leads: Option<watch::Sender<bool>>,
    ) -> Result<AgentResult, DeskError> {
        let (engine, run) = (&self.engine, &self.run);
        let handle = engine.starter.start(spec);
        let handle = handle.map_err(|e| {
            _ = leads.as_ref().map(|g| g.send_replace(true));
            DeskError::Agent(e)
        })?;
        run.view().agents[at].agent_id = Some(handle.id);
        engine.changed(run);
        let mut answered = handle.answered;
        let open = async {
            let _ = answered.wait_for(|a| *a).await;
            _ = leads.as_ref().map(|g| g.send_replace(true));
        };
        let (result, ()) = tokio::join!(handle.done, open);
        let result = result.unwrap_or_else(|_| AgentResult {
            status: Status::Failed,
            error: Some("The agent crashed.".into()),
            ..AgentResult::default()
        });
        let mut view = run.view();
        let agent = &mut view.agents[at];
        agent.requests += result.requests;
        agent.tokens.input += result.tokens.input;
        agent.tokens.output += result.tokens.output;
        view.counters.requests += result.requests;
        view.counters.tokens.input += result.tokens.input;
        view.counters.tokens.output += result.tokens.output;
        Ok(result)
    }

    /// The text of an agent's report.
    pub async fn text(&self, call: Call) -> Result<String, DeskError> {
        Ok(self.agent(call).await?.as_str().unwrap_or_default().to_owned())
    }

    /// All at once; waits for all. One that fails gives none.
    pub async fn all<T>(
        &self,
        work: impl IntoIterator<Item = impl Future<Output = Result<T, DeskError>>>,
    ) -> Vec<Option<T>> {
        let done = join_all(work).await.into_iter();
        done.map(|result| match result {
            Ok(value) => Some(value),
            Err(error) => {
                // Agents say so in their own row.
                if let DeskError::Failed(why) = error {
                    self.log(&format!("Lỗi trong code playbook: {why}"));
                }
                None
            }
        })
        .collect()
    }

    pub fn phase(&self, title: &str) {
        let title = format!("{}{title}", self.prefix);
        phase_of(&mut self.run.view(), &title);
        *lock(&self.run.phase) = title;
        self.engine.changed(&self.run);
    }

    pub fn log(&self, message: &str) {
        self.engine.log(&self.run, message);
    }

    /// Whether the run is winding down: long loops should end early.
    pub fn stopping(&self) -> bool {
        self.run.cut().is_some()
    }

    /// Runs another playbook inside this run, with its caps and journal. One level only.
    pub async fn playbook(&self, name: &str, args: &Value, size: Size) -> Result<String, DeskError> {
        if !self.prefix.is_empty() {
            return Err(DeskError::Failed("Playbooks nest only one level deep.".into()));
        }
        let playbook = self.engine.playbook(name).map_err(DeskError::Failed)?;
        let args = Engine::parse(&*playbook, args).map_err(DeskError::Failed)?;
        let outer = lock(&self.run.phase).clone();
        let inner = Self {
            playbook: playbook.clone(),
            args,
            size,
            prefix: format!("{name} › "),
            ..self.clone()
        };
        let result = playbook.run(inner).await;
        *lock(&self.run.phase) = outer;
        result
    }
}
