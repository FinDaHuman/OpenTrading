//! What a running OpenTrading holds: the shared parts of every turn, the tools, the skills.

use crate::agent::{Harness, Turn};
use crate::ask::{AskBroker, AskQuestion};
use crate::bundle::Bundle;
use crate::desk::approval::Approvals;
use crate::desk::tool::{Deps, desk_run};
use crate::desk::{Engine, playbooks};
use crate::folder_trust::{FolderTrust, project_extras};
use crate::fs::history::{FileHistory, prune};
use crate::fs::scratch::Scratchpad;
use crate::fs::state::FileState;
use crate::fs::workspace::Workspace;
use crate::mcp::{McpManager, Timing};
use crate::memory::MemoryProvider;
use crate::memory::notebook::Notebook;
use crate::memory::settings::notebook_on;
use crate::memory::stored::StoredMemory;
use crate::permission::PermissionGate;
use crate::permission::auto::AutoReviewer;
use crate::permission::mode::Mode;
use crate::prompt::assemble::Prompts;
use crate::prompt::clock::Calendar;
use crate::skills::loader::{Problem, load_skills, roots};
use crate::skills::schema::Skill;
use crate::subagents::tools::{message_tools, spawn_subagent};
use crate::subagents::types::load_agents;
use crate::subagents::{AgentSource, Manager, SessionRef, Setup};
use crate::tools::ToolRegistry;
use crate::tools::builtin::{
    SkillSource, ask_user, current_time, load_skill, read_result, todo_write, tool_search,
};
use crate::tools::chart::chart_render;
use crate::tools::doctor::doctor_local;
use crate::tools::fs::{WriteDeps, edit_file, glob_files, grep_files, read_file, write_file};
use crate::tools::results::ExportDir;
use crate::tools::run::Gate;
use crate::tools::sessions::session_tools;
use crate::tools::shell::shell;
use crate::tools::watchlist::watchlist_local;
use crate::tools::web::{Web, web_fetch, web_search};
use ot_base::config::Config;
use ot_base::paths::Home;
use ot_llm::catalog::CatalogStore;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

/// How a session is started.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// The session's temp folder: the TUI turns it on.
    pub scratch: bool,
    /// `--sandbox`; also config `shell.sandbox`. Read once: a command can never turn it off.
    pub sandbox: bool,
    /// Failures in a row before an MCP server is left alone; unset, the usual number.
    pub breaker_threshold: Option<u32>,
}

pub struct Runtime {
    pub harness: Arc<Harness>,
    pub registry: Arc<ToolRegistry>,
    pub questions: Arc<AskBroker>,
    pub permissions: Arc<PermissionGate>,
    pub workspace: Arc<Workspace>,
    /// Files read this session: the edit tools require a read first.
    pub files: Arc<FileState>,
    /// Copies taken before a file was changed, for /undo.
    pub history: Arc<FileHistory>,
    pub web: Arc<Web>,
    pub mcp: Arc<McpManager>,
    /// The notebook, when the user chose it.
    memory: Mutex<Option<Arc<Notebook>>>,
    /// The constraints and the check of saved memory blocks, whatever memory is chosen.
    stored: Arc<StoredMemory>,
    /// The shell runs in the sandbox.
    pub sandbox: bool,
    pub trust: FolderTrust,
    pub cwd: PathBuf,
    pub subagents: Arc<Manager>,
    pub desk: Arc<Engine>,
    /// The card before an ultradesk run.
    pub desk_approvals: Arc<Approvals>,
    skills: SkillSource,
    agents: AgentSource,
    bundle: Bundle,
}

/// Where data results are also written as files a script can read. A configured folder must be in the workspace
/// and is always used. Without one, the session's temp folder is used only in ▸▸▸: elsewhere a script that
/// opens a file always asks the user, while a typed arithmetic command runs unasked, so pointing the model at
/// the files would turn every sum over a series into a prompt.
fn export_dir(
    wanted: Option<&str>,
    workspace: &Arc<Workspace>,
    permissions: &Arc<PermissionGate>,
) -> Option<ExportDir> {
    let wanted = wanted
        .map(|dir| workspace.resolve(dir))
        .filter(|dir| workspace.contains(dir))
        .map(PathBuf::from);
    if wanted.is_some() {
        return Some(Arc::new(move || wanted.clone()));
    }
    let scratch = workspace.scratch.clone()?;
    let permissions = permissions.clone();
    Some(Arc::new(move || {
        Some(
            scratch
                .dir()
                .filter(|_| permissions.mode() == Mode::Bypass)?
                .join("ket-qua"),
        )
    }))
}

impl Runtime {
    /// Loads nothing of the folder's own until [`Runtime::reload`].
    pub fn open(home: Home, cwd: PathBuf, options: Options) -> Result<Self, String> {
        let bundle = Bundle::open(&home).map_err(|e| format!("Không mở được dữ liệu kèm theo: {e}"))?;
        let harness = Arc::new(Harness {
            catalog: CatalogStore::new(&home),
            prompts: Prompts::shipped(bundle.prompts()),
            calendar: Calendar::load(&bundle.calendar())?,
            retry_scale: None,
            home: home.clone(),
        });
        let config = Config::load(&home);
        let dirs = config.get("workspace.dirs").and_then(Value::as_array);
        let dirs: Vec<String> = dirs
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let scratch = options.scratch.then(|| Arc::new(Scratchpad::new(&cwd)));
        if let Some(pad) = &scratch {
            pad.enable(config.flag("scratchpad.enabled") != Some(false));
        }
        let workspace = Arc::new(Workspace::new(&home, &cwd, &dirs, scratch));
        let sandbox = options.sandbox || config.flag("shell.sandbox") == Some(true);

        let mut registry = ToolRegistry::default();
        registry.workspace = Some(workspace.clone());
        let registry = Arc::new(registry);
        let mut timing = Timing::default();
        timing.breaker_threshold = options.breaker_threshold.unwrap_or(timing.breaker_threshold);
        let mcp = McpManager::new(&home, cwd.clone(), &registry, timing);

        let weak = Arc::downgrade(&mcp);
        let servers = Arc::new(move || weak.upgrade().map(|m| m.connected()).unwrap_or_default());
        let auto = Arc::new(AutoReviewer::new(harness.clone(), workspace.clone(), servers));
        let permissions = Arc::new(PermissionGate::new(home.clone(), Some(auto.clone())));
        let questions = Arc::new(AskBroker::default());
        questions.on_answered(move |questions, answers| {
            let line = |q: &AskQuestion| {
                let answer = answers.get(&q.question).map_or("(skipped)", String::as_str);
                format!("{} → {answer}", q.question)
            };
            auto.log()
                .answer(&questions.iter().map(line).collect::<Vec<_>>().join("\n"));
        });

        registry.set_gate(permissions.clone());
        let wanted = config.str("results.exportDir").filter(|d| !d.is_empty());
        registry
            .results
            .export_to(export_dir(wanted, &workspace, &permissions));

        let files = Arc::new(FileState::default());
        let copies = home.dir().join("file-history");
        let history = Arc::new(FileHistory::new(&copies));
        let output = home.dir().join("tool-output");
        std::thread::spawn(move || {
            prune(&copies, 30);
            // Saved shell output can hold whatever an approved command printed: kept a week.
            prune(&output, 7);
        });

        let skills = SkillSource::default();
        let web = Web::new(harness.clone());
        let weak = || Arc::downgrade(&registry);
        let (status, busy) = (Arc::downgrade(&mcp), Arc::downgrade(&mcp));
        let stored = Arc::new(StoredMemory::new(&home));
        let write = WriteDeps {
            workspace: workspace.clone(),
            state: files.clone(),
            history: history.clone(),
        };
        let [session_list, session_get] = session_tools(&home, Some(stored.clone()));
        for def in [
            current_time(None),
            read_result(registry.results.clone()),
            ask_user(questions.clone()),
            todo_write(),
            read_file(workspace.clone(), files.clone()),
            glob_files(workspace.clone()),
            grep_files(workspace.clone()),
            write_file(write.clone()),
            edit_file(write),
            shell(workspace.clone(), sandbox),
            load_skill(skills.clone(), weak()),
            chart_render(registry.results.clone()),
            session_list,
            session_get,
            watchlist_local(&home),
            web_fetch(web.clone()),
            web_search(web.clone()),
            doctor_local(
                harness.clone(),
                weak(),
                skills.clone(),
                Arc::new(move || status.upgrade().map(|m| m.summary()).unwrap_or_default()),
            ),
            tool_search(
                weak(),
                Arc::new(move || busy.upgrade().map(|m| m.connecting()).unwrap_or_default()),
                skills.clone(),
            ),
        ] {
            registry.register(def);
        }
        let agents = AgentSource::default();
        let servers = Arc::downgrade(&mcp);
        let subagents = Manager::new(Setup {
            harness: harness.clone(),
            registry: Arc::downgrade(&registry),
            skills: skills.clone(),
            agents: agents.clone(),
            instructions: Arc::new(move || servers.upgrade().map(|m| m.instructions()).unwrap_or_default()),
            constraints: Some(stored.clone()),
        });
        registry.register(spawn_subagent(subagents.clone()));
        message_tools(subagents.clone())
            .into_iter()
            .for_each(|def| registry.register(def));
        let desk = Engine::new(subagents.clone(), agents.clone(), playbooks(), home.clone());
        let desk_approvals = Arc::new(Approvals::default());
        let gate = permissions.clone();
        registry.register(desk_run(Deps {
            engine: desk.clone(),
            approvals: desk_approvals.clone(),
            home: home.clone(),
            catalog: harness.catalog.clone(),
            mode: Arc::new(move || gate.mode()),
        }));
        let runtime = Self {
            subagents,
            desk,
            desk_approvals,
            agents,
            memory: Mutex::default(),
            stored,
            trust: FolderTrust::new(&home),
            harness,
            registry,
            questions,
            permissions,
            workspace,
            files,
            history,
            web,
            mcp,
            sandbox,
            cwd,
            skills,
            bundle,
        };
        runtime.set_memory(notebook_on(&config));
        Ok(runtime)
    }

    /// Where subagents and desk runs keep their transcripts: a new or resumed session.
    pub fn attach_session(&self, session: Option<SessionRef>) {
        self.subagents.attach_session(session.clone());
        self.desk.attach_session(session);
    }

    pub fn memory(&self) -> Option<Arc<Notebook>> {
        self.memory.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Opens the notebook, again if it was on, or closes it: its tool goes with it and Windows no longer keeps
    /// the file locked. Nothing else restarts.
    pub fn set_memory(&self, on: bool) {
        let mut memory = self.memory.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = memory.take() {
            old.close();
        }
        let file = self.harness.home.dir().join("memory.db");
        *memory = on.then(|| {
            Notebook::open(
                &file,
                self.harness.prompts.file("memory"),
                ot_memory::Options::default(),
            )
        });
        let tools = memory.iter().map(Notebook::tool).collect();
        self.registry.replace_source("memory:notebook", tools);
    }

    /// Whether the folder's own skills and agents may load: it has none, or the user trusted it.
    pub fn folder_trusted(&self) -> bool {
        project_extras(&self.harness.home, &self.cwd).is_none() || self.trust.is_trusted(&self.cwd)
    }

    /// Skills and agent types; spawn_subagent's description lists the types.
    pub fn reload(&self) -> Vec<Problem> {
        let project = self.folder_trusted().then_some(self.cwd.as_path());
        let (agents, problems) = load_agents(&roots("agents", &self.harness.home, &self.bundle, project));
        *self.agents.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(agents);
        self.registry.register(spawn_subagent(self.subagents.clone()));
        let mut loaded = load_skills(&roots("skills", &self.harness.home, &self.bundle, project));
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(loaded.skills);
        loaded.problems.extend(problems);
        loaded.problems
    }

    /// The constraints and the check of saved memory blocks, whether or not the notebook is on.
    pub fn stored(&self) -> Arc<StoredMemory> {
        self.stored.clone()
    }

    /// None from here on, for subagents too.
    pub fn drop_skills(&self) {
        *self.skills.write().unwrap_or_else(PoisonError::into_inner) = Arc::default();
        self.registry.forget("load_skill");
    }

    pub fn skills(&self) -> Arc<Vec<Skill>> {
        self.skills.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn turn(&self, input: impl Into<String>) -> Turn {
        let mut turn = Turn::new(self.harness.clone(), self.registry.clone(), input);
        turn.skills = self.skills();
        turn.server_instructions = self.mcp.instructions();
        turn.memory = self.memory().map(|m| m as Arc<dyn MemoryProvider>);
        turn.constraints = Some(self.stored.clone());
        turn.redaction = Some(self.stored.clone());
        turn
    }
}
