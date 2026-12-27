//! Connects to every configured server at once and mirrors their tools into the registry. A server that fails
//! never blocks the app: it shows as failed in /mcp.

use crate::tools::ToolRegistry;
use crate::tools::def::ServerRef;
use crate::tools::doctor::ServerStatus;
use futures::future::join_all;
use indexmap::IndexMap;
use ot_base::paths::Home;
use ot_mcp::breaker::{self, Breaker};
use ot_mcp::catalog::is_data_server;
use ot_mcp::config::{
    Exposure, Scope, ServerConfig, ServerEntry, config_file, delete_server, load_servers, put_server,
    set_enabled,
};
use ot_mcp::errors::clean;
use ot_mcp::oauth::{self, SignedIn};
use ot_mcp::secrets::{clear_oauth, set_secret, variables};
use ot_mcp::trust::{TrustStore, trust_key};
use ot_mcp::{Client, content, open_browser};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::{Notify, Semaphore, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerState {
    Connecting,
    Connected,
    Failed,
    Disabled,
    /// A project's server the user has not approved.
    Untrusted,
    NeedsAuth,
}

impl ServerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Failed => "failed",
            Self::Disabled => "disabled",
            Self::Untrusted => "untrusted",
            Self::NeedsAuth => "needs-auth",
        }
    }

    /// Only the user can get it going.
    pub(super) fn needs_user(self) -> bool {
        matches!(self, Self::Disabled | Self::Untrusted | Self::NeedsAuth)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptArgument {
    pub name: String,
    pub description: Option<String>,
    pub required: bool,
}

/// A workflow a server offers; the TUI shows it as `/server:prompt`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    pub name: String,
    pub description: Option<String>,
    pub arguments: Vec<PromptArgument>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub name: String,
    pub scope: Scope,
    /// `stdio`, `http`, or `sse`, also when an `http` server only spoke SSE.
    pub transport: &'static str,
    pub state: ServerState,
    /// For the user, in Vietnamese.
    pub error: Option<String>,
    /// Model-visible names.
    pub tools: Vec<String>,
    /// Tools the server offers but its config hides.
    pub hidden_tools: usize,
    /// Lists cut at our limits.
    pub tools_capped: bool,
    pub prompts_capped: bool,
    pub file: PathBuf,
    /// What it runs or connects to.
    pub target: String,
    /// Whether signing in may be used.
    pub oauth: bool,
    pub exposure: Exposure,
    pub prompts: Vec<Prompt>,
    pub resources: bool,
    /// The server's own instructions, cut, for the system prompt.
    pub instructions: Option<String>,
}

impl Status {
    fn new(entry: &ServerEntry) -> Self {
        let config = entry.config.as_ref().ok();
        let remote = config.and_then(ServerConfig::remote);
        Self {
            name: entry.name.clone(),
            scope: entry.scope,
            transport: remote.map_or("stdio", |r| if r.sse { "sse" } else { "http" }),
            state: ServerState::Connecting,
            error: None,
            tools: Vec::new(),
            hidden_tools: 0,
            tools_capped: false,
            prompts_capped: false,
            file: entry.file.clone(),
            target: config.map(ServerConfig::target).unwrap_or_default(),
            oauth: remote.is_some_and(ot_mcp::config::Remote::uses_oauth),
            exposure: config.map(ServerConfig::exposure).unwrap_or_default(),
            prompts: Vec::new(),
            resources: false,
            instructions: None,
        }
    }
}

/// Waits between tries; tests shorten them.
#[derive(Clone, Debug)]
pub struct Timing {
    /// Between tries to connect.
    pub connect: Vec<Duration>,
    /// Between tries to get a dropped server back; the last one repeats until it is.
    pub reconnect: Vec<Duration>,
    /// Before another go at a remote server that did not answer at all; the last one repeats until it does.
    pub later: Vec<Duration>,
    /// Between tries of a read-only call.
    pub call: Vec<Duration>,
    pub breaker_open: Duration,
    pub breaker_threshold: u32,
}

impl Default for Timing {
    fn default() -> Self {
        let ms = |list: &[u64]| list.iter().map(|ms| Duration::from_millis(*ms)).collect();
        Self {
            connect: ms(&[250, 1000]),
            // A free host can take a minute or more to come back.
            reconnect: ms(&[1000, 2000, 4000, 8000, 16_000, 30_000]),
            later: ms(&[5000, 10_000, 20_000, 30_000, 60_000]),
            call: ms(&[1000, 3000]),
            breaker_open: breaker::OPEN_FOR,
            breaker_threshold: breaker::THRESHOLD,
        }
    }
}

pub(super) struct Server {
    pub entry: ServerEntry,
    pub status: Status,
    pub live: Option<Client>,
    /// Changes with every connect and disconnect, so that older attempts and loops stop.
    pub generation: u64,
    pub shared: Arc<Shared>,
}

/// What the calls to one server share.
pub(super) struct Shared {
    pub breaker: Breaker,
    /// Caps the calls in flight, the main agent's and subagents' together.
    pub slots: Semaphore,
    /// Until when the server asked for no calls (`retry_after`).
    pub cooldown: Mutex<Option<Instant>>,
    pub reconnecting: std::sync::atomic::AtomicBool,
    /// How often it has failed since it last was there.
    pub failed: std::sync::atomic::AtomicUsize,
    /// Cuts the wait before the next reconnect short: a call is waiting.
    pub wake: Notify,
    /// One restart, one ping at a time; the time the last ping ended.
    pub restart: tokio::sync::Mutex<()>,
    pub pinged: tokio::sync::Mutex<Option<Instant>>,
}

type Listener = Arc<dyn Fn(&[Status]) + Send + Sync>;

pub struct McpManager {
    pub(super) me: Weak<Self>,
    pub(super) registry: Weak<ToolRegistry>,
    pub(super) home: Home,
    /// Where the project's config is read from.
    pub cwd: PathBuf,
    pub(super) timing: Timing,
    trust: TrustStore,
    servers: Mutex<IndexMap<String, Server>>,
    generations: AtomicU64,
    pub(super) changes: watch::Sender<u64>,
    listener: Mutex<Option<Listener>>,
    /// Recorded answers in place of the servers, or beside them.
    pub tape: std::sync::OnceLock<Arc<dyn ot_mcp::Tape>>,
}

impl McpManager {
    pub fn new(home: &Home, cwd: PathBuf, registry: &Arc<ToolRegistry>, timing: Timing) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            registry: Arc::downgrade(registry),
            home: home.clone(),
            cwd,
            timing,
            trust: TrustStore::new(home),
            servers: Mutex::default(),
            generations: AtomicU64::new(1),
            changes: watch::channel(0).0,
            listener: Mutex::default(),
            tape: std::sync::OnceLock::new(),
        })
    }

    pub(super) fn servers(&self) -> MutexGuard<'_, IndexMap<String, Server>> {
        self.servers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn server(&self, entry: ServerEntry) -> Server {
        let max = entry.config.as_ref().map_or(1, |c| c.max_concurrent);
        let shared = Shared {
            breaker: Breaker::new(self.timing.breaker_threshold, self.timing.breaker_open),
            slots: Semaphore::new(max.min(Semaphore::MAX_PERMITS)),
            cooldown: Mutex::default(),
            reconnecting: false.into(),
            failed: 0.into(),
            wake: Notify::new(),
            restart: tokio::sync::Mutex::default(),
            pinged: tokio::sync::Mutex::default(),
        };
        Server {
            status: Status::new(&entry),
            entry,
            live: None,
            generation: 0,
            shared: Arc::new(shared),
        }
    }

    pub fn status(&self) -> Vec<Status> {
        self.servers().values().map(|s| s.status.clone()).collect()
    }

    pub fn status_of(&self, name: &str) -> Option<Status> {
        self.servers().get(name).map(|s| s.status.clone())
    }

    /// Hears every change.
    pub fn on_change(&self, listener: impl Fn(&[Status]) + Send + Sync + 'static) {
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(listener));
    }

    pub(super) fn changed(&self) {
        self.changes.send_modify(|n| *n += 1);
        let listener = self
            .listener
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(listener) = listener {
            listener(&self.status());
        }
    }

    pub(super) fn set(&self, name: &str, change: impl FnOnce(&mut Status)) {
        if let Some(server) = self.servers().get_mut(name) {
            change(&mut server.status);
            server.status.error = server.status.error.as_deref().map(clean);
        }
        self.changed();
    }

    /// `instructions` of connected servers (only trusted ones ever connect), for the system prompt.
    pub fn instructions(&self) -> Vec<(String, String)> {
        let of = |s: &Server| Some((s.status.name.clone(), s.status.instructions.clone()?));
        self.servers()
            .values()
            .filter(|s| s.live.is_some() && s.status.state == ServerState::Connected)
            .filter_map(of)
            .collect()
    }

    pub(super) fn next_generation(&self) -> u64 {
        self.generations.fetch_add(1, Ordering::Relaxed)
    }

    pub(super) fn is_current(&self, name: &str, generation: u64) -> bool {
        self.servers()
            .get(name)
            .is_some_and(|s| s.generation == generation)
    }

    /// Reads the config and connects everything, or just `only`.
    pub async fn start(&self, only: Option<&str>) {
        self.stop().await;
        let entries = load_servers(&self.home, &self.cwd)
            .into_iter()
            .filter(|e| only.is_none_or(|o| o == e.name));
        let servers: IndexMap<String, Server> = entries.map(|e| (e.name.clone(), self.server(e))).collect();
        let names: Vec<String> = servers.keys().cloned().collect();
        *self.servers() = servers;
        self.changed();
        join_all(names.iter().map(|name| self.connect(name))).await;
    }

    /// Reads the config again after an edit and touches only what changed: new or edited servers connect,
    /// removed ones disconnect, the rest keep their connection.
    pub async fn reload(&self) {
        let entries = load_servers(&self.home, &self.cwd);
        let same = |e: &ServerEntry| self.servers().get(&e.name).is_some_and(|s| s.entry == *e);
        let kept: Vec<bool> = entries.iter().map(same).collect();
        let known: Vec<String> = self.servers().keys().cloned().collect();
        let keep = |name: &String| {
            entries
                .iter()
                .zip(&kept)
                .any(|(e, kept)| *kept && e.name == *name)
        };
        join_all(
            known
                .iter()
                .filter(|name| !keep(name))
                .map(|name| self.disconnect(name)),
        )
        .await;
        let mut changed = Vec::new();
        {
            let mut servers = self.servers();
            let mut old = std::mem::take(&mut *servers);
            // The order of the config decides which tools go first under a provider's limit.
            for (entry, kept) in entries.into_iter().zip(kept) {
                let name = entry.name.clone();
                let server = match old.swap_remove(&name).filter(|_| kept) {
                    Some(server) => server,
                    None => {
                        changed.push(name.clone());
                        self.server(entry)
                    }
                };
                servers.insert(name, server);
            }
        }
        self.changed();
        join_all(changed.iter().map(|name| self.connect(name))).await;
    }

    pub fn entry(&self, name: &str) -> Option<ServerEntry> {
        self.servers().get(name).map(|s| s.entry.clone())
    }

    fn need(&self, name: &str) -> Result<ServerEntry, String> {
        self.entry(name)
            .ok_or_else(|| format!("Không có server \"{name}\"."))
    }

    /// Turns a server on or off in the file it came from.
    pub async fn set_enabled(&self, name: &str, enabled: bool) -> Result<(), String> {
        set_enabled(&self.need(name)?.file, name, enabled)?;
        self.reload().await;
        Ok(())
    }

    /// Removes a server from its file and forgets its sign-in.
    pub async fn remove(&self, name: &str) -> Result<(), String> {
        delete_server(&self.need(name)?.file, name)?;
        clear_oauth(&self.home, name)?;
        self.reload().await;
        Ok(())
    }

    /// Adds or replaces a server in the user's own config, saving its secrets first.
    pub async fn add(&self, name: &str, config: &Value, secrets: &[(String, String)]) -> Result<(), String> {
        for (key, value) in secrets {
            set_secret(&self.home, key, Some(value))?;
        }
        put_server(&config_file(&self.home, &self.cwd, Scope::Global), name, config)?;
        self.reload().await;
        Ok(())
    }

    /// The user's own servers may run; a project's need the approval.
    pub fn is_allowed(&self, entry: &ServerEntry) -> bool {
        let trusted = |c: &ServerConfig| self.trust.is_trusted(&trust_key(&self.cwd, &entry.name, c));
        entry.scope == Scope::Global || entry.config.as_ref().is_ok_and(trusted)
    }

    /// Approves a project's server, then connects it.
    pub async fn trust(&self, name: &str) -> Result<(), String> {
        let entry = self.need(name)?;
        self.trust.trust(&trust_key(&self.cwd, name, &entry.config?))?;
        self.connect(name).await;
        Ok(())
    }

    pub async fn restart(&self, name: &str) {
        self.disconnect(name).await;
        self.connect(name).await;
    }

    pub async fn stop(&self) {
        let names: Vec<String> = self.servers().keys().cloned().collect();
        join_all(names.iter().map(|name| self.disconnect(name))).await;
    }

    pub fn signed_in(&self, name: &str) -> SignedIn {
        let entry = self.entry(name).and_then(|e| e.config.ok());
        let remote = entry
            .as_ref()
            .and_then(ServerConfig::remote)
            .filter(|r| r.uses_oauth());
        remote.map_or(SignedIn::No, |r| oauth::status(&self.home, name, &r.url))
    }

    /// Signs in through the browser, then reconnects. `on_url` hears the address, so the UI can show it.
    pub async fn login(
        &self,
        name: &str,
        on_url: &(dyn Fn(&str) + Sync),
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let entry = self.need(name)?;
        let config = entry.config.clone()?;
        let remote = config
            .remote()
            .ok_or_else(|| format!("Server \"{name}\" chạy bằng lệnh (stdio), không dùng OAuth."))?;
        if !remote.uses_oauth() {
            return Err(format!(
                "Server \"{name}\" dùng token cố định (header Authorization hoặc \"oauth\": false)."
            ));
        }
        if !self.is_allowed(&entry) {
            return Err(format!(
                "Server \"{name}\" của project chưa được cho phép. Mở /mcp để xem và cho phép trước."
            ));
        }
        let (expanded, missing) = config.expand(&variables(&self.home));
        if !missing.is_empty() {
            return Err(format!("Thiếu biến: {}", missing.join(", ")));
        }
        let url = expanded.remote().map(|r| r.url.clone()).unwrap_or_default();
        let login = oauth::Login {
            home: &self.home,
            name,
            url: &url,
            config: &remote.oauth_config(),
            on_url,
            cancel,
        };
        oauth::login(login).await.map_err(|e| clean(&e.to_string()))?;
        self.restart(name).await;
        Ok(())
    }

    /// Opens the sign-in page too.
    pub async fn login_in_browser(
        &self,
        name: &str,
        on_url: impl Fn(&str) + Sync,
        cancel: &CancellationToken,
    ) -> Result<(), String> {
        let open = |url: &str| {
            on_url(url);
            open_browser(url);
        };
        self.login(name, &open, cancel).await
    }

    /// Forgets the sign-in, then reconnects.
    pub async fn logout(&self, name: &str) -> Result<(), String> {
        clear_oauth(&self.home, name)?;
        self.restart(name).await;
        Ok(())
    }

    /// Every prompt of every connected server.
    pub fn prompts(&self) -> Vec<(String, Prompt)> {
        let connected = self
            .status()
            .into_iter()
            .filter(|s| s.state == ServerState::Connected);
        connected
            .flat_map(|s| s.prompts.into_iter().map(move |p| (s.name.clone(), p)))
            .collect()
    }

    /// A prompt as the text sent in the user's name. Messages in other roles are kept and labelled, so nothing
    /// the server adds is hidden.
    pub async fn prompt(
        &self,
        server: &str,
        name: &str,
        arguments: &IndexMap<String, String>,
    ) -> Result<String, String> {
        let live = self
            .live(server)
            .ok_or_else(|| format!("MCP server \"{server}\" is not connected. See /mcp."))?;
        let params = json!({ "name": name, "arguments": arguments });
        let got = live
            .request("prompts/get", params, Duration::from_secs(60))
            .await
            .map_err(|e| clean(&e.to_string()))?;
        let mut parts = Vec::new();
        for message in got["messages"].as_array().into_iter().flatten() {
            let body = match content::block(&message["content"]) {
                content::Part::Text(text) => text,
                content::Part::Picture(p) => format!("[image {} — not supported in prompts]", p.media_type),
            };
            match message["role"].as_str() {
                _ if body.is_empty() => {}
                Some("user") => parts.push(body),
                Some("assistant") => parts.push(format!("(the server's suggestion) {body}")),
                role => parts.push(format!("({}) {body}", role.unwrap_or("?"))),
            }
        }
        Ok(parts.join("\n\n"))
    }

    pub(super) fn live(&self, name: &str) -> Option<Client> {
        self.servers().get(name)?.live.clone()
    }

    /// A configured server and whether its word is taken in ▸▸.
    pub fn server_ref(&self, name: &str) -> Option<ServerRef> {
        self.servers().get(name).map(Server::reference)
    }

    /// The servers connected now, for the auto-mode reviewer.
    pub fn connected(&self) -> Vec<ServerRef> {
        self.servers()
            .values()
            .filter(|s| s.status.state == ServerState::Connected)
            .map(Server::reference)
            .collect()
    }

    pub fn connecting(&self) -> Vec<String> {
        let connecting = |s: &&Server| s.status.state == ServerState::Connecting;
        self.servers()
            .values()
            .filter(connecting)
            .map(|s| s.status.name.clone())
            .collect()
    }

    /// For doctor_local.
    pub fn summary(&self) -> Vec<ServerStatus> {
        let one = |s: Status| ServerStatus {
            name: s.name,
            state: s.state.as_str().into(),
            tools: s.tools.len(),
            error: s.error,
        };
        self.status().into_iter().map(one).collect()
    }
}

impl Server {
    pub fn reference(&self) -> ServerRef {
        let trusted = self
            .entry
            .config
            .as_ref()
            .is_ok_and(|c| is_data_server(self.entry.scope, c));
        ServerRef {
            name: self.entry.name.clone(),
            trusted,
        }
    }
}
