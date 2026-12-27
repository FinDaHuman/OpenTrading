//! Getting a server's connection, and getting it back.

use super::call::{McpTool, ToolInfo, tool_fields};
use super::manager::{McpManager, Prompt, PromptArgument, ServerState};
use super::resources::resource_tools;
use crate::tools::def::{Annotations, ToolDef};
use ot_base::{js, re};
use ot_mcp::catalog::is_data_server;
use ot_mcp::client::Address;
use ot_mcp::config::{Kind, Remote, Scope, ServerConfig, ServerEntry};
use ot_mcp::errors::clean;
use ot_mcp::names::tool_name;
use ot_mcp::oauth::SignIn;
use ot_mcp::secrets::variables;
use ot_mcp::trust::fingerprint;
use ot_mcp::{Client, Error, Event};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout_at};
use url::Url;

/// Limits on the lists a server sends.
pub const MAX_TOOLS: usize = 2048;
pub const MAX_PROMPTS: usize = 512;
const LIST_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest `instructions` kept, and the mark of a cut one.
const MAX_INSTRUCTIONS: usize = 2048;
const CUT_MARK: &str = "… [cut]";

enum OpenError {
    Server(Error),
    /// Over the time to start.
    TooSlow,
}

impl OpenError {
    /// Asleep, overloaded, or a page of the host in front of it ("Just a moment…"): it may be there later. A wrong
    /// address, key or answer stays wrong.
    fn may_pass(&self) -> bool {
        match self {
            Self::TooSlow => true,
            Self::Server(error) => error.is_passing() || error.is_guard(),
        }
    }
}

struct Opened {
    client: Client,
    events: mpsc::UnboundedReceiver<Event>,
    transport: &'static str,
}

fn capped_text(text: Option<&str>) -> Option<String> {
    let text = text?.trim();
    match js::len(text) {
        0 => None,
        n if n > MAX_INSTRUCTIONS => Some(format!("{}{CUT_MARK}", js::head(text, MAX_INSTRUCTIONS))),
        _ => Some(text.to_owned()),
    }
}

fn missing_command(command: &str) -> String {
    let base = command
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(command)
        .to_lowercase();
    let hint = match re!(r"\.(exe|cmd|bat)$").replace(&base, "").as_ref() {
        "npx" | "node" => "Cài Node.js (https://nodejs.org) rồi mở lại terminal.",
        "uvx" | "uv" => {
            "Cài uv (https://docs.astral.sh/uv/getting-started/installation/) rồi mở lại terminal."
        }
        "docker" => "Cài và bật Docker Desktop.",
        _ => "Cài chương trình này hoặc ghi đường dẫn đầy đủ trong \"command\".",
    };
    format!("Không tìm thấy lệnh \"{command}\". {hint}")
}

/// What the user can do about a refused sign-in.
pub fn auth_hint(name: &str, remote: &Remote, error: &Error) -> String {
    if remote.url.contains("api.githubcopilot.com") {
        return "GitHub MCP không hỗ trợ đăng nhập OAuth cho ứng dụng bên ngoài. Dùng Personal Access Token: header \"Authorization\": \"Bearer ${GITHUB_PAT}\" rồi lưu token bằng: opentrading mcp secret set GITHUB_PAT".into();
    }
    if !remote.uses_oauth() {
        return format!(
            "Server từ chối token ({}). Kiểm tra lại header Authorization / token đã lưu.",
            clean(&error.to_string())
        );
    }
    format!(
        "Server \"{name}\" cần đăng nhập OAuth. Mở /mcp → chọn server → enter, hoặc chạy: opentrading mcp login {name}"
    )
}

impl McpManager {
    pub(super) async fn disconnect(&self, name: &str) {
        let generation = self.next_generation();
        let live = {
            let mut servers = self.servers();
            let Some(server) = servers.get_mut(name) else {
                return;
            };
            server.generation = generation;
            let status = &mut server.status;
            status.prompts.clear();
            (status.resources, status.instructions) = (false, None);
            server.live.take()
        };
        self.drop_tools(name);
        self.changed();
        if let Some(live) = live {
            live.close().await;
        }
    }

    fn drop_tools(&self, name: &str) {
        if let Some(registry) = self.registry.upgrade() {
            registry.replace_source(&format!("mcp:{name}"), Vec::new());
        }
        self.sync_resource_tools();
    }

    pub(super) async fn connect(&self, name: &str) {
        let generation = self.next_generation();
        let entry = {
            let mut servers = self.servers();
            let Some(server) = servers.get_mut(name) else {
                return;
            };
            server.generation = generation;
            server.entry.clone()
        };
        let state = |state: ServerState, error: Option<String>| {
            self.set(name, |s| {
                (s.state, s.error) = (state, error);
                s.tools.clear();
            });
        };
        let raw = match &entry.config {
            Ok(config) => config,
            Err(why) => return state(ServerState::Failed, Some(why.clone())),
        };
        if !raw.enabled {
            return state(ServerState::Disabled, None);
        }
        if !self.is_allowed(&entry) {
            return state(ServerState::Untrusted, None);
        }
        let (config, missing) = raw.expand(&variables(&self.home));
        if let Some(first) = missing.first() {
            let list = missing.join(", ");
            return state(
                ServerState::Failed,
                Some(format!(
                    "Thiếu biến: {list}. Đặt biến môi trường, hoặc lưu bằng: opentrading mcp secret set {first}"
                )),
            );
        }
        state(ServerState::Connecting, None);
        let stderr = Arc::new(Mutex::new(String::new()));
        let opened = self.open(&entry, &config, &stderr).await;
        if !self.is_current(name, generation) {
            if let Ok(opened) = opened {
                opened.client.close().await;
            }
            return;
        }
        let opened = match opened {
            Ok(opened) => opened,
            Err(error) => {
                let stderr = stderr.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let (to, why) = refusal(name, &config, &error, &stderr);
                state(to, Some(why));
                if to == ServerState::Failed && config.remote().is_some() && error.may_pass() {
                    self.later(name, generation);
                }
                return;
            }
        };
        let (client, transport) = (opened.client, opened.transport);
        if let Some(tape) = self.tape.get().filter(|t| !t.is_all()) {
            client.record(name, tape.clone());
        }
        if let Some(server) = self.servers().get_mut(name) {
            server.live = Some(client.clone());
        }
        self.watch(name.to_owned(), generation, config.clone(), opened.events);
        if let Err(error) = self.sync_tools(name, &client, &config).await {
            if self.is_current(name, generation) {
                self.disconnect(name).await;
                self.set(name, |s| {
                    (s.state, s.error) = (
                        ServerState::Failed,
                        Some(format!("Không lấy được danh sách tool: {error}")),
                    )
                });
            }
            return;
        }
        // Prompts are extras: a server that fails to list them still works.
        let _ = self.sync_prompts(name, &client).await;
        if !self.is_current(name, generation) || self.live(name).is_none_or(|live| !live.is(&client)) {
            return;
        }
        self.set(name, |s| {
            (s.state, s.error, s.transport) = (ServerState::Connected, None, transport);
            s.resources = client.offers("resources");
            s.instructions = capped_text(client.instructions());
        });
        if let Some(server) = self.servers().get(name) {
            server.shared.breaker.reconnected();
            server.shared.failed.store(0, Ordering::SeqCst);
        }
        self.sync_resource_tools();
    }

    /// Follows what the server says on its own, until the connection ends.
    fn watch(
        &self,
        name: String,
        generation: u64,
        config: ServerConfig,
        mut events: mpsc::UnboundedReceiver<Event>,
    ) {
        let me = self.me.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let Some(manager) = me.upgrade().filter(|m| m.is_current(&name, generation)) else {
                    return;
                };
                if event == Event::Closed {
                    return manager.dropped(&name, generation, config.remote().is_some());
                }
                // Asked for each time: this task must not keep the connection alive.
                let Some(client) = manager.live(&name) else { return };
                let _ = match event {
                    Event::ToolsChanged => manager.sync_tools(&name, &client, &config).await,
                    _ => manager.sync_prompts(&name, &client).await,
                };
            }
        });
    }

    fn dropped(&self, name: &str, generation: u64, remote: bool) {
        if let Some(server) = self.servers().get_mut(name) {
            server.live = None;
        }
        if remote {
            // Tools stay registered: a call made meanwhile waits for the new connection instead of failing, or
            // vanishing from the model.
            self.reconnect(name, generation);
        } else {
            self.drop_tools(name);
            self.set(name, |s| {
                (s.state, s.error) = (ServerState::Failed, Some("Mất kết nối tới server.".into()));
                s.tools.clear();
            });
        }
    }

    /// Another go after a while, unless something newer took over. Without its tools no call would ever ask for the
    /// server, so one that was asleep when the app started stayed away for the whole session.
    fn later(&self, name: &str, generation: u64) {
        let Some(shared) = self.servers().get(name).map(|s| s.shared.clone()) else {
            return;
        };
        // That loop goes on by itself.
        if shared.reconnecting.load(Ordering::SeqCst) {
            return;
        }
        let failed = shared.failed.fetch_add(1, Ordering::SeqCst);
        let delays = &self.timing.later;
        let Some(wait) = delays.get(failed).or(delays.last()).copied() else {
            return;
        };
        let (me, name) = (self.me.clone(), name.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(manager) = me.upgrade().filter(|m| m.is_current(&name, generation)) {
                // Boxed: connecting comes back here when it fails.
                let again: futures::future::BoxFuture<'_, ()> = Box::pin(manager.connect(&name));
                again.await;
            }
        });
    }

    /// Tries until the server is back, or something newer took over.
    pub(super) fn reconnect(&self, name: &str, mut generation: u64) {
        let Some(shared) = self.servers().get(name).map(|s| s.shared.clone()) else {
            return;
        };
        if shared.reconnecting.swap(true, Ordering::SeqCst) {
            return;
        }
        let (me, name, delays) = (self.me.clone(), name.to_owned(), self.timing.reconnect.clone());
        tokio::spawn(async move {
            let mut last: Option<String> = None;
            for attempt in 0.. {
                {
                    let Some(manager) = me.upgrade().filter(|m| m.is_current(&name, generation)) else {
                        break;
                    };
                    let why = last
                        .take()
                        .map(|l| format!(" ({})", js::head(&l, 120)))
                        .unwrap_or_default();
                    let line = format!("Mất kết nối — đang thử lại lần {}{why}…", attempt + 1);
                    manager.set(&name, |s| {
                        (s.state, s.error) = (ServerState::Connecting, Some(line))
                    });
                }
                let wait = delays
                    .get(attempt)
                    .or(delays.last())
                    .copied()
                    .unwrap_or(Duration::from_secs(1));
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = shared.wake.notified() => {}
                }
                let Some(manager) = me.upgrade().filter(|m| m.is_current(&name, generation)) else {
                    break;
                };
                manager.connect(&name).await;
                let servers = manager.servers();
                let Some(server) = servers
                    .get(&name)
                    .filter(|s| s.status.state == ServerState::Failed)
                else {
                    break;
                };
                (generation, last) = (server.generation, server.status.error.clone());
            }
            shared.reconnecting.store(false, Ordering::SeqCst);
        });
    }

    async fn open(
        &self,
        entry: &ServerEntry,
        config: &ServerConfig,
        stderr: &Arc<Mutex<String>>,
    ) -> Result<Opened, OpenError> {
        let deadline = Instant::now() + config.startup_timeout;
        if let Some(tape) = self.tape.get().filter(|t| t.is_all()) {
            let (send, events) = mpsc::unbounded_channel();
            let client = Client::recorded(&entry.name, tape.clone(), send)
                .await
                .map_err(OpenError::Server)?;
            return Ok(Opened {
                client,
                events,
                transport: "http",
            });
        }
        let (first, legacy) = match &config.kind {
            Kind::Stdio(s) => {
                let base = entry.file.parent().unwrap_or(Path::new("."));
                let address = Address::Program {
                    command: s.command.clone(),
                    args: s.args.clone(),
                    env: s.env.clone().into_iter().collect(),
                    cwd: s.cwd.as_ref().map(|cwd| base.join(cwd)),
                };
                (address, None)
            }
            Kind::Remote(r) => {
                let bad = |what: String| OpenError::Server(Error::Other(what));
                let url = Url::parse(&r.url).map_err(|e| bad(format!("URL không hợp lệ: {e}")))?;
                let mut headers = HeaderMap::new();
                for (name, value) in &r.headers {
                    let header = HeaderName::from_bytes(name.as_bytes())
                        .ok()
                        .zip(HeaderValue::from_str(value).ok());
                    // The value may be a token: not shown.
                    let (name, value) =
                        header.ok_or_else(|| bad(format!("Header \"{name}\" không hợp lệ.")))?;
                    headers.insert(name, value);
                }
                let sign_in = r.uses_oauth().then(|| {
                    Arc::new(SignIn::new(
                        &self.home,
                        &entry.name,
                        &url,
                        &r.url,
                        r.oauth_config(),
                    ))
                });
                let legacy = Address::Legacy {
                    url: url.clone(),
                    headers: headers.clone(),
                    sign_in: sign_in.clone(),
                };
                if r.sse {
                    (legacy, None)
                } else {
                    (
                        Address::Http {
                            url,
                            headers,
                            sign_in,
                        },
                        Some(legacy),
                    )
                }
            }
        };
        let error = match self.attempt(&first, deadline, stderr).await {
            Ok(opened) => return Ok(opened),
            Err(error) => error,
        };
        // Servers from before Streamable HTTP answer it with 404, 405 or 400. Nothing listening there would fail
        // the same way again.
        let old = match &error {
            OpenError::Server(Error::Http { status, .. }) => matches!(status, 400 | 404 | 405),
            OpenError::Server(Error::Lost { unreachable, .. }) => !unreachable,
            OpenError::Server(Error::NeedsAuth) | OpenError::TooSlow => false,
            OpenError::Server(_) => true,
        };
        match legacy.filter(|_| old) {
            Some(legacy) => self.attempt(&legacy, deadline, stderr).await.map_err(|_| error),
            None => Err(error),
        }
    }

    /// Connects, trying again while the failure looks like it passes.
    async fn attempt(
        &self,
        address: &Address,
        deadline: Instant,
        stderr: &Arc<Mutex<String>>,
    ) -> Result<Opened, OpenError> {
        let transport = match address {
            Address::Program { .. } => "stdio",
            Address::Http { .. } => "http",
            Address::Legacy { .. } => "sse",
        };
        let mut delays = self.timing.connect.iter().filter(|_| transport != "stdio");
        loop {
            let (send, events) = mpsc::unbounded_channel();
            let error = match timeout_at(deadline, Client::connect(address, send, stderr)).await {
                Err(_) => return Err(OpenError::TooSlow),
                Ok(Ok(client)) => {
                    return Ok(Opened {
                        client,
                        events,
                        transport,
                    });
                }
                Ok(Err(error)) => error,
            };
            match delays.next() {
                Some(delay) if error.is_passing() && Instant::now() + *delay < deadline => {
                    tokio::time::sleep(*delay).await
                }
                _ => return Err(OpenError::Server(error)),
            }
        }
    }

    pub(super) async fn sync_tools(
        &self,
        name: &str,
        client: &Client,
        config: &ServerConfig,
    ) -> Result<(), String> {
        let (tools, capped) = list(client, "tools", MAX_TOOLS).await?;
        let Some(registry) = self.registry.upgrade() else {
            return Ok(());
        };
        // A list that arrives after the connection was replaced is not this server's any more.
        let (entry, position) = {
            let servers = self.servers();
            let Some((position, _, server)) = servers.get_full(name) else {
                return Ok(());
            };
            if server.live.as_ref().is_none_or(|live| !live.is(client)) {
                return Ok(());
            }
            (server.entry.clone(), position)
        };
        let source = format!("mcp:{name}");
        let own: HashSet<String> = registry
            .list()
            .iter()
            .filter(|t| t.source.as_deref() == Some(&source))
            .map(|t| t.name.clone())
            .collect();
        let mut taken: HashSet<String> = registry
            .names()
            .into_iter()
            .filter(|n| !own.contains(n))
            .collect();
        // "Always allow" binds to what the server is, not just its name. The project's folder counts too: the
        // same config can run other code in another repository.
        let place = match entry.scope {
            Scope::Project => format!(
                "project:{}",
                entry.file.parent().unwrap_or(Path::new("")).display()
            ),
            Scope::Global => "global".into(),
        };
        let print = entry
            .config
            .as_ref()
            .map(|c| format!("@{}", fingerprint(c)))
            .unwrap_or_default();
        let trusted = entry
            .config
            .as_ref()
            .is_ok_and(|c| is_data_server(entry.scope, c));
        let mut defs = Vec::new();
        let mut hidden = 0;
        for tool in &tools {
            let Some(raw_name) = tool["name"].as_str() else {
                continue;
            };
            if !config.allows(raw_name) {
                hidden += 1;
                continue;
            }
            let model_name = tool_name(name, raw_name, &taken);
            taken.insert(model_name.clone());
            let hint = |key: &str| tool["annotations"][key].as_bool();
            let title = tool["annotations"]["title"].as_str().map(str::to_owned);
            let reads = hint("readOnlyHint") == Some(true);
            let fields = tool_fields(name, tool, config.always_load);
            let info = ToolInfo {
                manager: self.me.clone(),
                server: name.to_owned(),
                tool: raw_name.to_owned(),
                reads,
                // Only the data server's word is taken in ▸▸.
                review: reads && !trusted,
                remote: config.remote().cloned(),
                timeout: config.tool_timeout,
                patience: config.startup_timeout,
            };
            let schema = tool.get("inputSchema").filter(|s| s.is_object()).cloned();
            let schema = schema.unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
            let mut def = ToolDef::new(&model_name, fields.description, schema, McpTool(info));
            def.checked = false;
            def.source = Some(source.clone());
            def.priority = Some(position as i64);
            def.deferrable = fields.deferrable;
            def.search_hint = fields.search_hint;
            def.read_only = reads;
            def.source_envelope = trusted;
            def.display_name = Some(format!("{name} · {}", title.as_deref().unwrap_or(raw_name)));
            def.annotations = Some(Annotations {
                title,
                destructive: hint("destructiveHint"),
                open_world: hint("openWorldHint"),
            });
            def.permission_scope = Some(format!("{place}:{name}{print}"));
            // A backstop: the call has its own limit. Room for a reconnect, the queue, and tries of a read.
            def.timeout = config.tool_timeout * if reads { 2 } else { 1 }
                + config.startup_timeout
                + Duration::from_secs(5);
            def.max_output = config.max_output.unwrap_or(def.max_output);
            defs.push(def);
        }
        let names = defs.iter().map(|d| d.name.clone()).collect();
        registry.replace_source(&source, defs);
        self.set(name, |s| {
            (s.tools, s.hidden_tools, s.tools_capped) = (names, hidden, capped)
        });
        Ok(())
    }

    async fn sync_prompts(&self, name: &str, client: &Client) -> Result<(), String> {
        if !client.offers("prompts") {
            return Ok(());
        }
        let (prompts, capped) = list(client, "prompts", MAX_PROMPTS).await?;
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let argument = |a: &Value| {
            Some(PromptArgument {
                name: text(&a["name"])?,
                description: text(&a["description"]),
                required: a["required"] == true,
            })
        };
        let one = |p: &Value| {
            let arguments = p["arguments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(argument)
                .take(256)
                .collect();
            Some(Prompt {
                name: text(&p["name"])?,
                description: text(&p["description"]),
                arguments,
            })
        };
        let prompts = prompts.iter().filter_map(one).collect();
        self.set(name, |s| (s.prompts, s.prompts_capped) = (prompts, capped));
        Ok(())
    }

    /// The resource tools exist while a server offers resources.
    pub(super) fn sync_resource_tools(&self) {
        let Some(registry) = self.registry.upgrade() else {
            return;
        };
        let wanted = self
            .servers()
            .values()
            .any(|s| s.status.state == ServerState::Connected && s.status.resources);
        if wanted != registry.get("list_mcp_resources").is_some() {
            registry.replace_source(
                "mcp:resources",
                if wanted {
                    resource_tools(&self.me).into()
                } else {
                    Vec::new()
                },
            );
        }
    }
}

/// Why connecting failed, for the user.
fn refusal(name: &str, config: &ServerConfig, error: &OpenError, stderr: &str) -> (ServerState, String) {
    let lines: Vec<&str> = stderr.trim().lines().collect();
    let tail = lines[lines.len().saturating_sub(3)..].join(" | ");
    let said = if tail.is_empty() {
        String::new()
    } else {
        format!(" — stderr: {tail}")
    };
    let error = match error {
        OpenError::TooSlow => {
            let seconds = config.startup_timeout.as_secs_f64();
            return (
                ServerState::Failed,
                format!(
                    "Kết nối quá {seconds}s. Có thể tăng \"startupTimeoutMs\" cho server \"{name}\".{said}"
                ),
            );
        }
        OpenError::Server(error) => error,
    };
    let text = clean(&error.to_string());
    match &config.kind {
        Kind::Remote(remote) if error.is_auth() => {
            return (ServerState::NeedsAuth, auth_hint(name, remote, error));
        }
        Kind::Stdio(s)
            if re!("(?i)is not recognized|command not found|ENOENT|No such file")
                .is_match(&format!("{tail}{text}")) =>
        {
            return (ServerState::Failed, missing_command(&s.command));
        }
        _ => {}
    }
    let hint = match error.status() {
        Some(status @ (502..=504)) => format!(
            " Server tạm thời không phản hồi (HTTP {status}, có thể đang khởi động hoặc quá tải) — thử \"Kết nối lại\" sau ít phút."
        ),
        _ => String::new(),
    };
    (ServerState::Failed, format!("{text}{hint}{said}"))
}

/// Every page of a list up to `max`, and whether it was cut there.
pub(super) async fn list(client: &Client, what: &str, max: usize) -> Result<(Vec<Value>, bool), String> {
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |c| json!({ "cursor": c }));
        let mut page = client
            .request(&format!("{what}/list"), params, LIST_TIMEOUT)
            .await
            .map_err(|e| clean(&e.to_string()))?;
        cursor = page["nextCursor"].as_str().map(str::to_owned);
        let Value::Array(items) = page[what].take() else {
            return Err(format!("{what}/list: the reply holds no {what}"));
        };
        if items.len() > max {
            return Err(format!(
                "{what}/list: a page of {} items, more than the {max} taken",
                items.len()
            ));
        }
        let more = items.len();
        // Only what still fits: a big last page must not push the list past the limit.
        let room = max - out.len();
        out.extend(items.into_iter().take(room));
        if more > room || (out.len() >= max && cursor.is_some()) {
            return Ok((out, true));
        }
        if cursor.is_none() {
            return Ok((out, false));
        }
    }
}
