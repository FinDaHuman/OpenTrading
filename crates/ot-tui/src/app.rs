//! What the app knows, and how news from the agent reaches it. One thread owns all of it: work elsewhere
//! sends a function to run on it.

use crate::attention::{Attention, Busy, Kind};
use crate::cache;
use crate::chat::steps::Live;
use crate::chat::{Chat, Item, Look, Show, Thinking, Waiting};
use crate::commands::{self, Command};
use crate::dialogs::{Ask, Pane, approval, choice, desk_ask, question};
use crate::input::{Drag, Wheel};
use crate::notify::{Level, Notice, Notifier};
use crate::prompt::Prompt;
use crate::prompt::history::History;
use crate::session::Sessions;
use crate::turn::{Outgoing, Stream, Work};
use crate::ui::clock;
use crate::ui::text::{one_line, truncate};
use crate::view::Areas;
use indexmap::IndexMap;
use ot_base::build;
use ot_base::config::Config;
use ot_base::store::Object;
use ot_core::ask::AskRequest;
use ot_core::compact::{ContextLimits, context_limits};
use ot_core::desk::settings::Settings;
use ot_core::desk::{RunView, engine};
use ot_core::folder_trust::{ProjectExtras, project_extras};
use ot_core::fs::index::{IndexedPath, index_files, match_paths};
use ot_core::fs::scratch::SizeWarning;
use ot_core::mcp::{ServerState, Status};
use ot_core::model_prefs::ModelPrefs;
use ot_core::permission::ApprovalRequest;
use ot_core::permission::mode::Mode;
use ot_core::prompt::clock::ClockSnapshot;
use ot_core::runtime::Runtime;
use ot_core::session::Session;
use ot_core::skills::loader::Problem;
use ot_core::subagents::result::{short_time, short_tokens};
use ot_core::subagents::{self, Change, View};
use ot_core::tools::todos::{Todo, current_todos};
use ot_core::update::{self, Channel, Install};
use ot_llm::catalog::Catalog;
use ot_llm::{Message, Target};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub type Act = Box<dyn FnOnce(&mut App) + Send>;

/// Reaches the app from anywhere.
#[derive(Clone)]
pub struct Ui(pub mpsc::UnboundedSender<Act>);

impl Ui {
    pub fn tell(&self, act: impl FnOnce(&mut App) + Send + 'static) {
        let _ = self.0.send(Box::new(act));
    }

    /// None once the app is gone.
    pub async fn ask<T: Send + 'static>(
        &self,
        act: impl FnOnce(&mut App) -> T + Send + 'static,
    ) -> Option<T> {
        let (send, receive) = oneshot::channel();
        self.tell(move |app| {
            let _ = send.send(act(app));
        });
        receive.await.ok()
    }
}

/// What the provider counted of the conversation.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// None: not known yet.
    pub tokens: Option<f64>,
    pub estimated: bool,
    /// The size a compaction could not get below: the next waits until it grows past that.
    pub floor: Option<f64>,
    pub failures: u32,
    pub last: Option<cache::Request>,
    pub turn: Option<cache::Turn>,
}

/// The workspace's paths for the `@` list.
#[derive(Default)]
pub struct Files {
    pub paths: Arc<Vec<IndexedPath>>,
    at: i64,
    loading: bool,
    /// The last word nothing matched: not looked up again on every key.
    missed: String,
}

pub struct App {
    pub rt: Arc<Runtime>,
    pub ui: Ui,
    pub config: Config,
    pub catalog: Arc<Catalog>,
    pub connected: Vec<String>,
    pub prefs: ModelPrefs,
    pub provider: Option<String>,
    pub model: Option<String>,

    pub session: Arc<Session>,
    pub sessions: Sessions,
    pub history: Vec<Message>,
    pub clock: Option<ClockSnapshot>,
    pub context: Context,
    /// Skills switched on for the session.
    pub sticky: Vec<String>,
    pub problems: Vec<Problem>,
    /// Constraints in the store, which hold also while the notebook is off.
    pub constraints_off: Option<usize>,
    /// What the folder brings and was not loaded.
    pub left_out: Option<ProjectExtras>,

    pub chat: Chat,
    pub prompt: Prompt,
    pub files: Files,
    pub commands: Vec<Command>,
    pub notes: Notifier,
    pub attention: Attention,
    /// Bytes for the terminal itself: a copy, a notification.
    pub raw: Vec<u8>,

    pub mcp: Vec<Status>,
    /// Data sources the user was told are away.
    away: std::collections::HashSet<String>,
    pub agents: IndexMap<String, View>,
    pub runs: IndexMap<String, RunView>,
    pub approvals: Vec<ApprovalRequest>,
    pub question: Option<AskRequest>,
    /// Cards that take the keys from everything else, the most urgent first.
    pub asks: BTreeMap<Ask, Box<dyn Pane>>,
    pub pane: Option<Box<dyn Pane>>,

    /// What runs now: an answer or a compaction.
    pub work: Option<Work>,
    pub cancel: CancellationToken,
    pub stream: Stream,
    /// Another conversation began: whatever still runs for the old one says nothing here.
    pub epoch: u64,
    pub queue: Vec<Outgoing>,
    /// The one of them that is in the input box, to be changed.
    pub amended: Option<usize>,
    /// Background results the model has not had yet.
    pub results: Vec<String>,
    /// After a failed turn they wait until the user writes: a quota error must not loop.
    pub results_wait: bool,
    pub live_todos: Option<Vec<Todo>>,
    pub desk_on: bool,
    pub idle_since: i64,
    pub idle_spent: bool,
    pub scratch: Arc<std::sync::Mutex<SizeWarning>>,

    /// Ctrl+O.
    pub expand: bool,
    /// The agent whose row has the keys.
    pub panel: Option<usize>,
    pub stop_armed: Option<(String, i64)>,
    pub exit_armed: Option<(&'static str, i64)>,
    pub esc_armed: i64,
    pub leaving: bool,
    /// When the last two letters were typed, wherever they went.
    pub typed: (i64, i64),
    /// Something was typed or pasted since the last enter: every further letter belongs to it.
    pub typing: bool,
    /// The last key was pressed on purpose for a card: an arrow, or one letter by itself.
    pub alone: bool,
    pub home: crate::home::Home,
    /// Seconds the lines beside the conversation have moved, and when that was counted.
    pub drifted: (f64, i64),
    /// Cells free at each side of the conversation.
    pub margin: usize,
    /// When the first question left the start screen.
    pub parted: Option<i64>,
    pub time: fn() -> i64,

    pub areas: Areas,
    pub drag: Option<Drag>,
    pub wheel: Wheel,
    /// Ctrl+G: the draft goes to the user's editor before the next frame.
    pub editing: bool,
}

/// How long a finished agent stays on the panel.
pub const LINGER: i64 = 5000;
/// How long the lines of the start screen take to make room for the conversation.
pub const PARTS: i64 = 900;
/// Without a key for this long the lines stand still.
const RESTS: i64 = 10 * 60_000;
/// Two presses this close mean it.
pub const DOUBLE: i64 = 800;

impl App {
    pub fn new(rt: Arc<Runtime>, ui: Ui) -> Self {
        let home = rt.harness.home.clone();
        let config = Config::load(&home);
        let session = Arc::new(Session::create(&home));
        let playbooks = rt.desk.playbooks().iter().map(|p| Command {
            name: p.meta().name.into(),
            args: "<yêu cầu>".into(),
            needs_args: true,
            about: format!(
                "Ultradesk: {}",
                p.meta().description.lines().next().unwrap_or_default()
            ),
            aliases: &[],
        });
        let commands = commands::with_playbooks(commands::commands(), playbooks.collect());
        let env = crate::ui::term::env;
        let mut chat = Chat::default();
        chat.links.on = crate::ui::links::supported(env);
        let now = clock::now();
        Self {
            prefs: ModelPrefs::load(&home),
            provider: config.provider().map(str::to_owned),
            model: config.model().map(str::to_owned),
            desk_on: Settings::of(&config).always_on,
            prompt: Prompt::new(History::open(home.dir().join("prompt-history.jsonl"))),
            sessions: Sessions::new(session.clone()),
            session,
            config,
            commands,
            chat,
            ui,
            catalog: Arc::default(),
            connected: Vec::new(),
            history: Vec::new(),
            clock: None,
            context: Context::default(),
            sticky: Vec::new(),
            problems: Vec::new(),
            left_out: None,
            constraints_off: None,
            files: Files::default(),
            notes: Notifier::default(),
            // Not `env`: which terminal draws the console is not known, and elsewhere the ring is a notification.
            attention: Attention::new(|name| std::env::var(name).ok()),
            raw: Vec::new(),
            mcp: Vec::new(),
            away: Default::default(),
            agents: IndexMap::new(),
            runs: IndexMap::new(),
            approvals: Vec::new(),
            question: None,
            asks: BTreeMap::new(),
            pane: None,
            work: None,
            cancel: CancellationToken::new(),
            stream: Stream::default(),
            epoch: 0,
            queue: Vec::new(),
            amended: None,
            results: Vec::new(),
            results_wait: false,
            live_todos: None,
            idle_since: now,
            idle_spent: false,
            scratch: Arc::default(),
            expand: false,
            panel: None,
            stop_armed: None,
            exit_armed: None,
            esc_armed: 0,
            leaving: false,
            typed: (0, 0),
            typing: false,
            alone: false,
            home: Default::default(),
            drifted: (0.0, now),
            parted: None,
            margin: 0,
            time: clock::now,
            areas: Areas::default(),
            drag: None,
            wheel: Wheel::default(),
            editing: false,
            rt,
        }
    }

    pub fn now(&self) -> i64 {
        (self.time)()
    }

    // ---- saying things

    pub fn push(&mut self, item: Item) {
        self.chat.push(item);
    }

    pub fn info(&mut self, text: impl Into<String>) {
        self.push(Item::Info(text.into()));
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.push(Item::Error(text.into()));
    }

    pub fn notify(&mut self, notice: Notice) {
        let now = self.now();
        self.notes.show(notice, now);
    }

    /// The answer to what the user just did, where they are looking.
    pub fn say(&mut self, level: Level, text: impl Into<String>) {
        let millis = if matches!(level, Level::Error | Level::Warning) {
            8000
        } else {
            4000
        };
        self.say_for(level, text, millis);
    }

    pub fn say_for(&mut self, level: Level, text: impl Into<String>, millis: i64) {
        self.notify(Notice {
            key: "say".into(),
            text: text.into(),
            level,
            now: true,
            millis,
            ..Notice::default()
        });
    }

    pub fn done(&mut self, text: impl Into<String>) {
        self.say(Level::Success, text);
    }

    pub fn fail(&mut self, text: impl Into<String>) {
        self.say(Level::Error, text);
    }

    pub fn warn(&mut self, text: impl Into<String>) {
        self.say(Level::Warning, text);
    }

    pub fn call_user(&mut self, kind: Kind, text: &str) {
        let on = self.config.flag("ui.terminalNotify") != Some(false);
        self.attention.call(kind, &truncate(&one_line(text), 120), on);
    }

    pub fn copy(&mut self, text: String) {
        self.raw
            .extend(crate::clipboard::osc52(&text).unwrap_or_default());
        tokio::spawn(crate::clipboard::copy(text));
    }

    // ---- settings

    pub fn update(&mut self, change: impl FnOnce(&mut Object)) -> bool {
        match Config::update(&self.rt.harness.home, change) {
            Ok(config) => {
                self.config = config;
                true
            }
            Err(error) => {
                self.fail(format!("Không lưu được: {error}"));
                false
            }
        }
    }

    /// One setting by its path ("ui.tips"); None takes it out.
    pub fn save(&mut self, path: &str, value: Option<Value>) -> bool {
        self.update(|config| set_path(config, path, value))
    }

    pub fn target_of(&self, provider: &str, model: &str) -> Option<Target> {
        Some(Target {
            provider: self.catalog.get(provider)?.clone(),
            model: model.to_owned(),
        })
    }

    pub fn target(&self) -> Option<Target> {
        self.target_of(self.provider.as_deref()?, self.model.as_deref()?)
    }

    pub fn provider_name(&self, id: &str) -> String {
        self.catalog
            .get(id)
            .map_or_else(|| id.to_owned(), |p| p.name.clone())
    }

    pub fn limits(&self) -> Option<ContextLimits> {
        let limit = self.target().and_then(|t| t.info().and_then(|m| m.limit));
        context_limits(
            limit,
            self.config.number("compactWindow"),
            self.config.number("autoCompactPercent"),
        )
    }

    pub fn compacts_itself(&self) -> bool {
        self.config.str("autoCompact") != Some("off")
    }

    pub fn thinking(&self) -> Thinking {
        Thinking::parse(self.config.str("ui.thinking"))
    }

    // ---- what is on screen

    pub fn is_busy(&self) -> bool {
        self.work.is_some()
    }

    /// A card has the keys.
    pub fn is_asked(&self) -> bool {
        !self.asks.is_empty()
    }

    pub fn todos(&self) -> Vec<Todo> {
        self.live_todos
            .clone()
            .unwrap_or_else(|| current_todos(&self.history))
    }

    pub fn look(&self, width: usize) -> LookParts {
        let mut waiting = HashMap::new();
        if let Some(request) = self.approvals.first() {
            waiting.insert(request.call_id.clone(), "Đang chờ bạn xác nhận…");
        }
        if let Some(question) = &self.question {
            waiting.insert(question.call_id.clone(), "Đang chờ bạn trả lời…");
        }
        LookParts {
            now: self.now(),
            width,
            margin: self.margin,
            expand: self.expand,
            thinking: self.thinking(),
            steps: Show::parse(self.config.str("ui.toolCalls")),
            live: self.live(),
            waiting,
            asking: self
                .approvals
                .iter()
                .filter_map(|a| a.agent.as_ref())
                .map(|a| a.id.clone())
                .collect(),
            slots: self.slots(),
            docked: self.is_docked(),
            queue: self
                .queue
                .iter()
                .enumerate()
                .map(|(i, m)| Waiting {
                    text: m.display.clone(),
                    edited: self.amended == Some(i),
                })
                .collect(),
        }
    }

    /// What the head of the running turn's steps says.
    pub fn live(&self) -> Option<Live> {
        let tips = self.config.flag("ui.tips") != Some(false);
        let work = self.work.as_ref().filter(|w| !w.compacting)?;
        Some(work.live(self.todos(), tips, self.now()))
    }

    /// Subagents running, and how many may.
    pub fn slots(&self) -> (usize, usize) {
        let running = self
            .agents
            .values()
            .filter(|a| a.status == subagents::Status::Running)
            .count();
        (running, self.max_agents())
    }

    pub fn max_agents(&self) -> usize {
        self.config
            .number("subagents.maxConcurrent")
            .map_or(10, |n| n as usize)
    }

    /// Everything after a slash: ours, the playbooks, and the prompts of connected servers.
    pub fn all_commands(&self) -> Vec<Command> {
        let mut out = self.commands.clone();
        for server in self.mcp.iter().filter(|s| s.state == ServerState::Connected) {
            out.extend(server.prompts.iter().map(|p| {
                Command {
                    name: format!("{}:{}", server.name, p.name),
                    args: commands::usage(&p.arguments),
                    needs_args: p.arguments.iter().any(|a| a.required),
                    about: p
                        .description
                        .as_ref()
                        .and_then(|d| d.lines().next())
                        .map_or_else(|| format!("Prompt của MCP server {}", server.name), str::to_owned),
                    aliases: &[],
                }
            }));
        }
        out
    }

    /// Paths for the word after `@`; looks at the folder again when that is old or finds nothing.
    pub fn matching_files(&mut self) -> Vec<IndexedPath> {
        let Some((_, query)) = self.prompt.mention() else {
            return Vec::new();
        };
        let query = query.to_owned();
        let found: Vec<IndexedPath> = match_paths(&self.files.paths, &query, 50)
            .into_iter()
            .cloned()
            .collect();
        let age = self.now() - self.files.at;
        let missed = found.is_empty() && self.files.missed != query && age > 1000;
        if !self.files.loading && (missed || age > 30_000) {
            self.files.loading = true;
            if found.is_empty() {
                self.files.missed = query;
            }
            let (ui, workspace) = (self.ui.clone(), self.rt.workspace.clone());
            tokio::task::spawn_blocking(move || {
                let paths = Arc::new(index_files(&workspace.roots(), &workspace.places));
                ui.tell(move |app| {
                    app.files.at = app.now();
                    (app.files.paths, app.files.loading) = (paths, false);
                });
            });
        }
        found
    }

    // ---- news

    /// Hears everything the runtime has to say.
    pub fn listen(&mut self) {
        let rt = self.rt.clone();
        let ui = self.ui.clone();
        rt.permissions.attach({
            let ui = ui.clone();
            move |pending| ui.tell(move |app| app.on_approvals(pending))
        });
        rt.questions.attach({
            let ui = ui.clone();
            move |head| ui.tell(move |app| app.on_question(head))
        });
        rt.permissions.on_mode_change({
            let ui = ui.clone();
            // Only so that the screen is drawn again.
            move |_| ui.tell(|_| {})
        });
        rt.mcp.on_change({
            let ui = ui.clone();
            move |servers| {
                let servers = servers.to_vec();
                ui.tell(move |app| app.on_servers(servers));
            }
        });
        rt.subagents.on_change({
            let ui = ui.clone();
            move |change| {
                let change = change.clone();
                ui.tell(move |app| app.on_agent(change));
            }
        });
        rt.desk.on_change({
            let ui = ui.clone();
            move |change| {
                let change = change.clone();
                ui.tell(move |app| app.on_desk(change));
            }
        });
        let (approvals, head) = (rt.desk_approvals.clone(), ui.clone());
        rt.desk_approvals.on_change(move || {
            let request = approvals.head();
            head.tell(move |app| app.on_desk_ask(request));
        });
        rt.harness.catalog.on_change({
            let ui = ui.clone();
            move |catalog, _| {
                let catalog = catalog.clone();
                ui.tell(move |app| {
                    app.catalog = catalog;
                    app.count_providers();
                });
            }
        });
        if let Some(auto) = &rt.permissions.auto {
            let (reviewer, blocked) = (auto.clone(), std::sync::Mutex::new(0u32));
            auto.on_change(move || {
                let status = reviewer.status();
                let mut seen = blocked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let new = status.total > *seen;
                *seen = status.total;
                if let Some(latest) = status.recent.first().filter(|_| new) {
                    let text = format!("{} bị auto mode chặn · /permissions", latest.tool);
                    ui.tell(move |app| {
                        app.notify(Notice {
                            key: "auto-block".into(),
                            text,
                            level: Level::Warning,
                            toast: true,
                            ..Notice::default()
                        });
                    });
                }
            });
        }
    }

    /// Counts the providers with a key again: a new catalog may name one whose variable is set.
    pub fn count_providers(&self) {
        let (ui, rt) = (self.ui.clone(), self.rt.clone());
        tokio::spawn(async move {
            let connected = ot_core::chat::connected_providers(&rt.harness.home, &rt.harness.catalog).await;
            ui.tell(move |app| app.connected = connected);
        });
    }

    pub fn count_constraints(&self) {
        let (ui, home) = (self.ui.clone(), self.rt.harness.home.clone());
        tokio::spawn(async move {
            let count = ot_core::memory::stored::constraint_count(&home).await;
            ui.tell(move |app| app.constraints_off = count);
        });
    }

    fn on_approvals(&mut self, pending: Vec<ApprovalRequest>) {
        let head = pending.first().map(|r| r.id);
        let before = self.approvals.first().map(|r| r.id);
        self.approvals = pending;
        if head == before {
            return;
        }
        match self.approvals.first().cloned() {
            Some(request) => {
                self.call_user(
                    Kind::Approval,
                    &format!("Cần bạn duyệt: {}", truncate(&request.label, 80)),
                );
                let now = self.now();
                self.asks
                    .insert(Ask::Approval, Box::new(approval::Approval::new(request, now)));
            }
            None => {
                self.asks.remove(&Ask::Approval);
                self.deliver_results();
            }
        }
    }

    fn on_question(&mut self, head: Option<AskRequest>) {
        let same = self.question.as_ref().map(|q| q.id) == head.as_ref().map(|q| q.id);
        self.question = head;
        if same {
            return;
        }
        match self.question.clone() {
            Some(request) => {
                self.call_user(Kind::Question, "Model đang hỏi bạn một câu");
                self.asks
                    .insert(Ask::Question, Box::new(question::Question::new(request)));
            }
            None => {
                self.asks.remove(&Ask::Question);
                self.deliver_results();
            }
        }
    }

    fn on_desk_ask(&mut self, request: Option<ot_core::desk::approval::DeskRequest>) {
        match request {
            Some(request) => {
                self.call_user(
                    Kind::Question,
                    &format!("Ultradesk cần bạn duyệt: {}", request.playbook),
                );
                let now = self.now();
                self.asks
                    .insert(Ask::Desk, Box::new(desk_ask::DeskAsk::new(request, now)));
            }
            None => {
                self.asks.remove(&Ask::Desk);
                self.deliver_results();
            }
        }
    }

    pub fn on_servers(&mut self, servers: Vec<Status>) {
        // Switched off, removed or waiting for the user: what comes next is news again.
        let tried = |s: &Status| {
            use ServerState::{Connected, Connecting, Failed};
            matches!(s.state, Connected | Connecting | Failed)
        };
        self.away
            .retain(|name| servers.iter().any(|s| s.name == *name && tried(s)));
        for server in &servers {
            let was = self.mcp.iter().find(|s| s.name == server.name).map(|s| s.state);
            if was == Some(server.state) {
                continue;
            }
            let key = format!("mcp:{}", server.name);
            // Said once: it is tried again and again by itself.
            if server.state == ServerState::Failed && self.away.insert(server.name.clone()) {
                let why = server
                    .error
                    .as_ref()
                    .and_then(|e| e.lines().next())
                    .map(|e| format!("{} · ", truncate(e, 120)))
                    .unwrap_or_default();
                self.notify(Notice {
                    key,
                    title: Some(format!("MCP {} không kết nối được", server.name)),
                    text: format!("{why}/mcp để xem"),
                    level: Level::Error,
                    toast: true,
                    ..Notice::default()
                });
            } else if server.state == ServerState::Connected && self.away.remove(&server.name) {
                self.notify(Notice {
                    key: format!("mcp-ok:{}", server.name),
                    text: format!("MCP {} đã kết nối lại", server.name),
                    level: Level::Success,
                    retires: vec![key],
                    millis: 5000,
                    ..Notice::default()
                });
            }
        }
        self.mcp = servers;
    }

    fn is_here(&self, session: Option<&str>) -> bool {
        session == Some(self.session.id.as_str())
    }

    fn on_agent(&mut self, change: Change) {
        match change {
            Change::View(view) if self.is_here(view.session.as_deref()) => {
                self.agents.insert(view.id.clone(), view);
            }
            Change::Finished(view) if self.is_here(view.session.as_deref()) => {
                let took = view.ended_at.unwrap_or(self.now()) - view.started_at.unwrap_or(view.created_at);
                let (word, good) = match view.status {
                    subagents::Status::Failed => ("lỗi", Some(false)),
                    subagents::Status::Stopped => ("đã dừng", None),
                    _ => ("xong", Some(true)),
                };
                let why = view.error.as_ref().map(|e| format!(" · {e}")).unwrap_or_default();
                let text = format!(
                    "Subagent nền {} ({}) · {word} · {} tool · {} token · {}{why}",
                    view.kind,
                    view.description,
                    view.tool_count,
                    short_tokens(view.tokens.total()),
                    short_time(took)
                );
                self.push(Item::Notice { text, good });
                self.results.push(ot_core::notices::agent_notice(&view));
                self.agents.insert(view.id.clone(), view);
                self.deliver_results();
            }
            Change::Chart {
                agent,
                call_id,
                chart,
            } if self.is_here(agent.session.as_deref()) => {
                self.note_chart(&call_id, &chart);
                self.push_chart(&chart);
            }
            Change::Disk(error) => self.error(format!("Không lưu được transcript của subagent: {error}")),
            _ => {}
        }
    }

    pub fn push_chart(&mut self, data: &Value) {
        if let Ok(data) = serde_json::from_value(data.clone()) {
            self.push(Item::Chart(Box::new(data)));
        }
    }

    fn on_desk(&mut self, change: engine::Change) {
        match change {
            engine::Change::View(run) if self.is_here(run.session.as_deref()) => {
                self.runs.insert(run.id.clone(), run);
            }
            engine::Change::Finished(run) if self.is_here(run.session.as_deref()) => {
                let why = run.error.as_ref().map(|e| format!(" · {e}")).unwrap_or_default();
                let text = format!("{} ({}){why}", crate::chat::run_summary(&run, self.now()), run.id);
                let good = match run.status {
                    ot_core::desk::RunStatus::Done => Some(true),
                    ot_core::desk::RunStatus::Failed => Some(false),
                    _ => None,
                };
                self.push(Item::Notice {
                    text: capitalized(&text),
                    good,
                });
                self.results.push(format!(
                    "{}\n{}",
                    ot_core::desk::notice::desk_notice(&run),
                    ot_core::notices::DESK_NOTE
                ));
                self.runs.insert(run.id.clone(), run);
                self.deliver_results();
            }
            engine::Change::Disk(error) => {
                self.error(format!("Không lưu được journal của ultradesk: {error}"))
            }
            _ => {}
        }
    }

    // ---- starting

    /// `resume`: a session's id, or "latest" for the newest one of this folder.
    pub fn start(&mut self, resume: Option<String>, yolo: bool) {
        self.listen();
        let gate = self.rt.permissions.clone();
        gate.set_mode(Mode::at_start(&self.config));
        if yolo {
            gate.allow_bypass();
            self.asks.insert(Ask::Yolo, Box::new(choice::yolo()));
        }
        for problem in gate.rule_problems() {
            self.push(Item::Warning(problem));
        }
        let extras =
            project_extras(&self.rt.harness.home, &self.rt.cwd).filter(|_| !self.rt.folder_trusted());
        if let Some(extras) = extras {
            self.asks.insert(Ask::Trust, Box::new(choice::trust(&extras)));
            self.left_out = Some(extras);
        }
        // Set to open in ▸▸ without ever having said yes to it.
        if self.config.str("permissions.defaultMode") == Some("auto") && !self.knows_auto() {
            self.asks.insert(
                Ask::Auto,
                Box::new(choice::auto(ot_core::tools::run::Gate::mode(gate.as_ref()))),
            );
        }
        self.reload();
        if let Some(moved) = ot_core::memory::settings::migrate_legacy(&self.rt.harness.home) {
            self.config = Config::load(&self.rt.harness.home);
            self.rt
                .set_memory(ot_core::memory::settings::notebook_on(&self.config));
            self.info(moved);
        }
        if self.rt.sandbox {
            let (ready, text) = ot_core::tools::shell::sandbox::Sandbox::here().notice();
            self.push(if ready {
                Item::Info(text)
            } else {
                Item::Warning(text)
            });
        } else if let Some(line) = ot_core::tools::shell::sandbox::recommendation().filter(|_| yolo) {
            self.push(Item::Warning(line.into()));
        }
        if let Some(problem) = self.rt.memory().and_then(|m| m.problem()) {
            self.error(problem);
        }
        if let Some(max) = self.config.number("subagents.maxConcurrent") {
            self.rt.subagents.set_max(max as usize);
        }
        self.attach_session("");
        self.load_home();
        crate::ui::clock::set_motion(self.config.flag("ui.motion") != Some(false));
        self.chat.links.set_roots(self.rt.workspace.roots());
        let (rt, ui) = (self.rt.clone(), self.ui.clone());
        tokio::spawn(async move { rt.mcp.start(None).await });
        let rt = self.rt.clone();
        tokio::spawn(async move {
            let catalog = rt.harness.catalog.load().await;
            let connected = ot_core::chat::connected_providers(&rt.harness.home, &rt.harness.catalog).await;
            ui.tell(move |app| {
                app.catalog = catalog;
                if app.provider.is_none() {
                    // A key in a variable counts even before /connect was used.
                    app.provider = connected.first().cloned();
                }
                app.connected = connected;
                match resume {
                    Some(target) => app.resume(target),
                    None => app.prune_scratch(),
                }
            });
        });
    }

    pub fn knows_auto(&self) -> bool {
        self.config.flag("permissions.autoAcknowledged") == Some(true)
    }

    /// Skills and agent types again.
    pub fn reload(&mut self) {
        self.problems = self.rt.reload();
        if !self.problems.is_empty() {
            self.error(format!(
                "{} file skill/subagent bị lỗi và không được nạp. Xem /skills, /agents.",
                self.problems.len()
            ));
        }
    }

    /// Says once a day at most that there is a newer version, and clears what a Windows update left behind.
    pub fn look_for_update(&self, channel: Channel, install: Install) {
        if install == Install::Source {
            return;
        }
        let (ui, home, wanted) = (
            self.ui.clone(),
            self.rt.harness.home.clone(),
            update::wants_checks(&self.config),
        );
        let now = self.now();
        tokio::spawn(async move {
            if let Install::Binary { dir, .. } = &install {
                update::remove_leftovers(dir);
            }
            if !wanted {
                return;
            }
            let Some(latest) = channel.check(&home, build::VERSION, &install, now).await else {
                return;
            };
            let how = if install == Install::Npm {
                format!("npm i -g {}@latest", build::NPM_PACKAGE)
            } else {
                "ot update".into()
            };
            ui.tell(move |app| {
                app.notify(Notice {
                    key: "update".into(),
                    title: Some(format!("Có OpenTrading {latest}")),
                    text: format!(
                        "Đang dùng {}. Cập nhật: {how} (tắt thông báo trong /config)",
                        build::VERSION
                    ),
                    toast: true,
                    millis: 15_000,
                    ..Notice::default()
                });
            });
        });
    }

    /// Old temp folders go, never this session's.
    pub fn prune_scratch(&self) {
        let Some(pad) = self.rt.workspace.scratch.clone().filter(|p| p.usable()) else {
            return;
        };
        let days = self
            .config
            .number("scratchpad.keepDays")
            .map_or(ot_core::fs::scratch::KEEP_DAYS, |d| d as u64);
        if days > 0 {
            tokio::task::spawn_blocking(move || {
                let own = pad.dir();
                ot_core::fs::scratch::prune(&pad.base, days, own.as_deref().and_then(Path::parent));
            });
        }
    }

    // ---- time

    /// What the terminal's tab shows.
    pub fn tick(&mut self) {
        let now = self.now();
        self.notes.tick(now);
        self.drift(now);
        self.flow_text();
        if self.exit_armed.is_some_and(|(_, at)| now - at > DOUBLE) {
            self.exit_armed = None;
        }
        let waits = self.is_asked();
        if let Some(work) = &mut self.work {
            work.pause(waits, now);
        }
        let busy = match (&self.work, waits) {
            (_, true) => Busy::Waiting,
            (Some(_), _) => Busy::Working,
            _ => Busy::Idle,
        };
        let on = self.config.flag("ui.terminalNotify") != Some(false);
        self.attention.busy(busy, on);
        self.raw.extend(self.attention.take());
        let rows = self.panel_rows().len();
        if let Some(at) = self.panel {
            self.panel =
                (rows > 0 && !waits && self.pane.is_none()).then_some(at.min(rows.saturating_sub(1)));
        }
        self.compact_when_idle();
    }

    /// The lines beside the conversation move: not where nobody looks, nor in a window left open for long.
    pub fn is_moving(&self) -> bool {
        self.config.flag("ui.motion") != Some(false)
            && self.attention.is_seen()
            && (self.is_busy() || self.now() - self.idle_since < RESTS)
    }

    /// Slowly while nothing works.
    fn drift(&mut self, now: i64) {
        let speed = if self.is_busy() && !self.is_asked() {
            1.0
        } else {
            0.45
        };
        if self.is_moving() {
            self.drifted.0 += (now - self.drifted.1).clamp(0, 200) as f64 / 1000.0 * speed;
        }
        self.drifted.1 = now;
        if self.chat.is_empty() {
            self.parted = None;
        } else {
            self.parted.get_or_insert(now);
        }
    }

    /// When the screen changes by itself next, in ms from now.
    pub fn next_change(&self) -> i64 {
        let now = self.now();
        let live = |id: &View| id.status.is_active();
        if self.stream.has_text() || self.parted.is_some_and(|at| now - at < PARTS) {
            return 30;
        }
        if self.is_busy() || self.runs.values().any(|r| r.status.is_live()) {
            return 60;
        }
        if self.agents.values().any(live) {
            return 90;
        }
        if self.is_moving() {
            return 100;
        }
        let leaves = |v: &View| v.ended_at.map(|end| end + LINGER - now).filter(|ms| *ms > 0);
        let notes = self.notes.wake().map(|at| (at - now).max(10));
        let armed = self.exit_armed.map(|(_, at)| (at + DOUBLE - now).max(10));
        // The market's clock and the notes about idle time change by the minute.
        self.agents
            .values()
            .filter_map(leaves)
            .chain(notes)
            .chain(armed)
            .chain([15_000])
            .min()
            .unwrap_or(15_000)
    }
}

/// [`Look`] without what it borrows.
pub struct LookParts {
    pub now: i64,
    pub width: usize,
    pub margin: usize,
    pub expand: bool,
    pub thinking: Thinking,
    pub steps: Show,
    pub live: Option<Live>,
    pub waiting: HashMap<String, &'static str>,
    pub asking: HashSet<String>,
    pub slots: (usize, usize),
    pub docked: bool,
    pub queue: Vec<Waiting>,
}

impl LookParts {
    pub fn with(self, app: &App) -> Look<'_> {
        Look {
            now: self.now,
            width: self.width,
            margin: self.margin,
            expand: self.expand,
            thinking: self.thinking,
            steps: self.steps,
            live: self.live,
            waiting: self.waiting,
            asking: self.asking,
            slots: self.slots,
            agents: &app.agents,
            runs: &app.runs,
            playbooks: app.rt.desk.playbooks(),
            docked: self.docked,
            queue: self.queue,
        }
    }
}

pub fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(letters).collect())
}

pub fn set_path(object: &mut Object, path: &str, value: Option<Value>) {
    let Some((head, rest)) = path.split_once('.') else {
        match value {
            Some(value) => object.insert(path.to_owned(), value),
            None => object.shift_remove(path),
        };
        return;
    };
    let inner = object.entry(head).or_insert_with(|| Value::Object(Object::new()));
    if !inner.is_object() {
        *inner = Value::Object(Object::new());
    }
    if let Value::Object(inner) = inner {
        set_path(inner, rest, value);
    }
}
