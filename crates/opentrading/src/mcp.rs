//! `opentrading mcp …`: MCP servers without opening the TUI, like `claude mcp`. Config goes to
//! `~/.opentrading/mcp.json` (`--scope user`, the default) or `./.mcp.json` (`--scope project`), secrets to
//! `~/.opentrading/mcp-auth.json`.

use ot_base::auth::mask_key;
use ot_base::paths::Home;
use ot_base::store::read_json;
use ot_base::{js, re};
use ot_core::mcp::{McpManager, ServerState, Status, Timing};
use ot_core::tools::ToolRegistry;
use ot_mcp::config::{
    Scope, ServerConfig, ServerEntry, config_file, delete_server, is_server_name, load_servers, put_server,
    set_enabled,
};
use ot_mcp::oauth;
use ot_mcp::secrets::{clear_oauth, secret_vars, secrets_file, set_secret, variables};
use ot_mcp::trust::{TrustStore, trust_key};
use serde_json::{Map, Value, json};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use url::Url;

const HELP: &str = r#"Quản lý MCP server

  opentrading mcp list                         kết nối thử mọi server, in trạng thái
  opentrading mcp get <tên>                    cấu hình + trạng thái một server
  opentrading mcp add <tên> <url>              server remote (Streamable HTTP; tự thử SSE nếu cần)
  opentrading mcp add <tên> -- <lệnh> [args…]  server chạy bằng lệnh (stdio)
      -s, --scope user|project   user = ~/.opentrading/mcp.json (mặc định), project = ./.mcp.json
      -t, --transport http|sse|stdio
      -H, --header "Tên: giá trị"  (dùng ${BIẾN} cho token, rồi: mcp secret set BIẾN)
      -e, --env TÊN=giá_trị        biến môi trường cho server stdio
      --client-id <id>  --oauth-scope "<scopes>"  --callback-port <port>  --no-oauth
      --force                      ghi đè server cùng tên
      --no-connect                 chỉ ghi cấu hình, không kết nối thử
  Server thêm bằng add/import luôn ở trạng thái bật; tắt bằng: opentrading mcp disable <tên>
  opentrading mcp add-json <tên> '<json>' [-s scope]
  opentrading mcp import claude [--all | <tên>…]  nhập server từ Claude Code / Claude Desktop
  opentrading mcp remove <tên> [-s scope]
  opentrading mcp enable|disable <tên>
  opentrading mcp login <tên>                  đăng nhập OAuth (mở trình duyệt)
  opentrading mcp logout <tên>
  opentrading mcp secret set <TÊN> [giá_trị]  lưu giá trị cho ${TÊN} (bỏ trống → nhập từ bàn phím)
  opentrading mcp secret unset <TÊN> | list
  opentrading mcp debug <tên>                  chẩn đoán kết nối / OAuth
"#;

/// Wrong arguments exit with 2, anything else that fails with 1.
enum Failure {
    Usage(String),
    Other(String),
}

impl From<String> for Failure {
    fn from(text: String) -> Self {
        Self::Other(text)
    }
}

fn usage<T>(text: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Usage(text.into()))
}

#[derive(Debug, Default)]
struct Parsed {
    positional: Vec<String>,
    /// Everything after `--`.
    rest: Vec<String>,
    flags: Vec<(String, String)>,
}

impl Parsed {
    fn new(args: &[String]) -> Result<Self, Failure> {
        let mut out = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            if arg == "--" {
                out.rest = args.cloned().collect();
                break;
            }
            let Some(m) = re!("(?s)^(?:--([a-z-]+)|-([a-zA-Z]))(?:=(.*))?$").captures(arg) else {
                out.positional.push(arg.clone());
                continue;
            };
            let name = match m.get(1).or(m.get(2)).map_or("", |n| n.as_str()) {
                "s" => "scope",
                "t" => "transport",
                "H" => "header",
                "e" => "env",
                name => name,
            };
            let alone = matches!(name, "force" | "all" | "no-oauth" | "no-connect" | "help");
            let value = match m.get(3) {
                Some(value) => value.as_str().to_owned(),
                None if alone => "true".into(),
                None => match args.next() {
                    Some(value) => value.clone(),
                    None => return usage(format!("Thiếu giá trị cho --{name}.")),
                },
            };
            out.flags.push((name.into(), value));
        }
        Ok(out)
    }

    fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.flags
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    fn flag(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .rfind(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    fn has(&self, name: &str) -> bool {
        self.flag(name).is_some()
    }

    fn scope(&self) -> Result<Option<Scope>, Failure> {
        match self.flag("scope") {
            None => Ok(None),
            Some("user" | "global") => Ok(Some(Scope::Global)),
            Some("project") => Ok(Some(Scope::Project)),
            Some(other) => usage(format!("--scope phải là user hoặc project (nhận: {other}).")),
        }
    }

    /// The server `mcp add` describes.
    fn config(&self) -> Result<Value, Failure> {
        let transport = self.flag("transport");
        let mut headers = Map::new();
        for header in self.all("header") {
            let Some((name, value)) = header.split_once(':').filter(|(n, _)| !n.is_empty()) else {
                return usage(format!("Header phải có dạng \"Tên: giá trị\" (nhận: {header})."));
            };
            // In double quotes the shell already replaced ${TOKEN}, usually with nothing.
            let value = value.trim();
            if value.is_empty() || re!("(?i)^(bearer|token|basic)$").is_match(value) {
                return usage(format!(
                    "Header \"{header}\" không có giá trị — có thể shell đã thay ${{BIẾN}} bằng chuỗi rỗng. Dùng nháy đơn: -H 'Authorization: Bearer ${{TÊN_BIẾN}}'"
                ));
            }
            headers.insert(name.trim().into(), value.into());
        }
        let mut env = Map::new();
        for pair in self.all("env") {
            let Some((name, value)) = pair.split_once('=').filter(|(n, _)| !n.is_empty()) else {
                return usage(format!("--env phải có dạng TÊN=giá_trị (nhận: {pair})."));
            };
            env.insert(name.into(), value.into());
        }
        if !self.rest.is_empty() || transport == Some("stdio") {
            let words = if self.rest.is_empty() {
                self.positional.get(2..).unwrap_or_default()
            } else {
                &self.rest
            };
            let Some((command, args)) = words.split_first() else {
                return usage(
                    "Thiếu lệnh. Ví dụ: opentrading mcp add fs -- npx -y @modelcontextprotocol/server-filesystem D:/data",
                );
            };
            if !headers.is_empty() {
                return usage("--header chỉ dùng cho server remote.");
            }
            let mut out = json!({ "command": command, "args": args });
            if !env.is_empty() {
                out["env"] = env.into();
            }
            return Ok(out);
        }
        let Some(url) = self.positional.get(2) else {
            return usage("Thiếu URL hoặc lệnh (sau --).");
        };
        if !re!("(?i)^https?://").is_match(url) {
            return usage(format!(
                "\"{url}\" không phải URL. Server chạy bằng lệnh thì đặt sau dấu --, ví dụ: opentrading mcp add tên -- {url}"
            ));
        }
        if !matches!(transport, None | Some("http" | "sse")) {
            return usage("--transport phải là http, sse hoặc stdio.");
        }
        if !env.is_empty() {
            return usage("--env chỉ dùng cho server stdio; server remote dùng --header.");
        }
        let mut out = json!({ "type": transport.unwrap_or("http"), "url": url });
        if !headers.is_empty() {
            out["headers"] = headers.into();
        }
        let mut oauth = Map::new();
        oauth.extend(self.flag("client-id").map(|v| ("clientId".to_owned(), v.into())));
        oauth.extend(self.flag("oauth-scope").map(|v| ("scope".to_owned(), v.into())));
        if let Some(port) = self.flag("callback-port") {
            let Ok(port) = port.parse::<u16>() else {
                return usage("--callback-port phải là một số cổng.");
            };
            oauth.insert("callbackPort".into(), port.into());
        }
        if self.has("no-oauth") {
            out["oauth"] = false.into();
        } else if !oauth.is_empty() {
            out["oauth"] = oauth.into();
        }
        Ok(out)
    }
}

fn mark(state: ServerState) -> &'static str {
    match state {
        ServerState::Connected => "●",
        ServerState::Connecting => "…",
        ServerState::Failed => "✕",
        ServerState::Disabled => "○",
        ServerState::Untrusted => "?",
        ServerState::NeedsAuth => "!",
    }
}

fn describe(s: &Status) -> String {
    let error = s.error.clone().unwrap_or_default();
    match s.state {
        ServerState::Connected => {
            let hidden = if s.hidden_tools > 0 {
                format!(" (ẩn {})", s.hidden_tools)
            } else {
                String::new()
            };
            format!("{} · {} tool{hidden}", s.transport, s.tools.len())
        }
        ServerState::Disabled => "đã tắt".into(),
        ServerState::Untrusted => "chưa được cho phép (mở TUI → /mcp để cho phép server của project)".into(),
        ServerState::NeedsAuth => format!("cần đăng nhập — {error}"),
        state => format!(
            "{} [{}]",
            if error.is_empty() {
                state.as_str().to_owned()
            } else {
                error
            },
            scope_name(s.scope)
        ),
    }
}

fn scope_name(scope: Scope) -> &'static str {
    if scope == Scope::Global { "user" } else { "project" }
}

/// Servers of Claude Code (the user's and this folder's) and of Claude Desktop: name, place, config.
fn claude_servers(cwd: &std::path::Path) -> Vec<(String, &'static str, Value)> {
    let user = std::env::home_dir().unwrap_or_default();
    let mut found = Vec::new();
    let mut add = |servers: &Value, place: &'static str| {
        found.extend(
            servers
                .as_object()
                .into_iter()
                .flatten()
                .map(|(name, config)| (name.clone(), place, config.clone())),
        );
    };
    let code = read_json(&user.join(".claude.json")).unwrap_or_default();
    add(&code["mcpServers"], "Claude Code (user)");
    let plain = |path: &str| {
        path.trim_end_matches(['/', '\\'])
            .replace('\\', "/")
            .to_lowercase()
    };
    let here = plain(&cwd.to_string_lossy());
    let project = code["projects"]
        .as_object()
        .into_iter()
        .flatten()
        .find(|(path, _)| plain(path) == here);
    if let Some((_, project)) = project {
        add(&project["mcpServers"], "Claude Code (local)");
    }
    let desktop = if cfg!(windows) {
        std::env::var_os("APPDATA").map_or_else(|| user.join("AppData").join("Roaming"), PathBuf::from)
    } else if cfg!(target_os = "macos") {
        user.join("Library").join("Application Support")
    } else {
        user.join(".config")
    };
    let desktop = read_json(&desktop.join("Claude").join("claude_desktop_config.json")).unwrap_or_default();
    add(&desktop["mcpServers"], "Claude Desktop");
    found
}

struct Cli {
    home: Home,
    cwd: PathBuf,
    /// The manager counts tools in it.
    registry: Arc<ToolRegistry>,
    parsed: Parsed,
}

pub async fn run(args: &[String]) -> ExitCode {
    let result = async {
        let cli = Cli {
            home: Home::from_env(),
            cwd: std::env::current_dir().unwrap_or_default(),
            registry: Arc::default(),
            parsed: Parsed::new(args)?,
        };
        cli.run().await
    };
    match result.await {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure::Usage(text)) => {
            eprintln!("{text}");
            ExitCode::from(2)
        }
        Err(Failure::Other(text)) => {
            eprintln!("Lỗi: {text}");
            ExitCode::FAILURE
        }
    }
}

impl Cli {
    fn name(&self) -> Result<&str, Failure> {
        match self.parsed.positional.get(1) {
            Some(name) => Ok(name),
            None => usage("Thiếu tên server. Xem: opentrading mcp help"),
        }
    }

    fn entry(&self) -> Result<ServerEntry, Failure> {
        let name = self.name()?;
        let found = load_servers(&self.home, &self.cwd)
            .into_iter()
            .find(|e| e.name == name);
        found.ok_or_else(|| Failure::Usage(format!("Không có server \"{name}\".")))
    }

    fn manager(&self) -> Arc<McpManager> {
        McpManager::new(&self.home, self.cwd.clone(), &self.registry, Timing::default())
    }

    async fn run(&self) -> Result<(), Failure> {
        let p = &self.parsed;
        let command = p.positional.first().map(String::as_str);
        if p.has("help") {
            print!("{HELP}");
            return Ok(());
        }
        match command {
            None | Some("help") => print!("{HELP}"),
            Some("list") => self.list().await,
            Some("get") => {
                let entry = self.entry()?;
                println!(
                    "{}  [{}] {}",
                    entry.name,
                    scope_name(entry.scope),
                    entry.file.display()
                );
                match &entry.config {
                    Ok(config) => println!("{}", js::stringify_pretty(&config.raw)),
                    Err(why) => println!("{}", js::stringify_pretty(&json!({ "error": why }))),
                }
                if let Some(remote) = entry.config.as_ref().ok().and_then(ServerConfig::remote) {
                    println!(
                        "OAuth: {}",
                        oauth::status(&self.home, &entry.name, &remote.url).as_str()
                    );
                }
            }
            Some(kind @ ("add" | "add-json")) => self.add(kind).await?,
            Some("import") => self.import()?,
            Some("remove") => {
                let name = self.name()?;
                let scopes = p
                    .scope()?
                    .map_or(vec![Scope::Global, Scope::Project], |s| vec![s]);
                let mut removed = false;
                for file in scopes.into_iter().map(|s| config_file(&self.home, &self.cwd, s)) {
                    if delete_server(&file, name)? {
                        println!("Đã xoá \"{name}\" khỏi {}.", file.display());
                        removed = true;
                    }
                }
                if !removed {
                    return usage(format!("Không có server \"{name}\"."));
                }
                clear_oauth(&self.home, name)?;
            }
            Some(word @ ("enable" | "disable")) => {
                let entry = self.entry()?;
                let on = word == "enable";
                set_enabled(&entry.file, &entry.name, on)?;
                println!("Đã {} \"{}\".", if on { "bật" } else { "tắt" }, entry.name);
            }
            Some("login") => self.login().await?,
            Some("logout") => {
                let name = self.name()?;
                clear_oauth(&self.home, name)?;
                println!("Đã xoá thông tin đăng nhập OAuth của \"{name}\".");
            }
            Some("secret") => self.secret()?,
            Some("debug") => self.debug().await?,
            Some(other) => return usage(format!("Lệnh không rõ: {other}. Xem: opentrading mcp help")),
        }
        Ok(())
    }

    async fn list(&self) {
        let entries = load_servers(&self.home, &self.cwd);
        if entries.is_empty() {
            return println!(
                "Chưa có MCP server nào. Thêm: opentrading mcp add <tên> <url>  (xem: opentrading mcp help)"
            );
        }
        println!("Đang kết nối {} server…", entries.len());
        let manager = self.manager();
        manager.start(None).await;
        for s in manager.status() {
            println!("{} {}  {}\n    {}", mark(s.state), s.name, s.target, describe(&s));
        }
        manager.stop().await;
    }

    async fn add(&self, kind: &str) -> Result<(), Failure> {
        let (p, name) = (&self.parsed, self.name()?);
        if !is_server_name(name) {
            return usage("Tên server chỉ được dùng chữ, số, \"_\" và \"-\".");
        }
        let raw = if kind == "add" {
            p.config()?
        } else {
            let Some(text) = p.positional.get(2) else {
                return usage(
                    "Thiếu JSON. Ví dụ: opentrading mcp add-json ctx7 '{\"type\":\"http\",\"url\":\"https://mcp.context7.com/mcp\"}'",
                );
            };
            serde_json::from_str(text).map_err(|e| Failure::Usage(format!("JSON lỗi: {e}")))?
        };
        let config = ServerConfig::parse(&raw).map_err(Failure::Usage)?;
        let scope = p.scope()?.unwrap_or(Scope::Global);
        let file = config_file(&self.home, &self.cwd, scope);
        let known = load_servers(&self.home, &self.cwd)
            .iter()
            .any(|e| e.name == name && e.scope == scope);
        if known && !p.has("force") {
            return usage(format!(
                "Đã có server \"{name}\" trong {}. Thêm --force để ghi đè.",
                file.display()
            ));
        }
        put_server(&file, name, &raw)?;
        // The user added it themselves, so it is approved, even in a project's file.
        if scope == Scope::Project {
            TrustStore::new(&self.home).trust(&trust_key(&self.cwd, name, &config))?;
        }
        println!("Đã thêm \"{name}\" vào {} (đang bật).", file.display());
        let (_, missing) = config.expand(&variables(&self.home));
        for var in &missing {
            println!("  Cần giá trị cho ${{{var}}}: opentrading mcp secret set {var}");
        }
        if !missing.is_empty() || p.has("no-connect") {
            return Ok(());
        }
        println!("Đang kết nối thử…");
        self.show(name).await;
        Ok(())
    }

    /// Connects to one server and says how it went.
    async fn show(&self, name: &str) {
        let manager = self.manager();
        manager.start(Some(name)).await;
        if let Some(s) = manager.status_of(name) {
            println!("{} {name}: {}", mark(s.state), describe(&s));
        }
        manager.stop().await;
    }

    fn import(&self) -> Result<(), Failure> {
        let p = &self.parsed;
        if p.positional.get(1).map(String::as_str) != Some("claude") {
            return usage("Hiện chỉ hỗ trợ: opentrading mcp import claude");
        }
        let found = claude_servers(&self.cwd);
        if found.is_empty() {
            println!("Không tìm thấy MCP server nào trong Claude Code / Claude Desktop.");
            return Ok(());
        }
        let wanted = &p.positional[2..];
        if wanted.is_empty() && !p.has("all") {
            println!("Tìm thấy:");
            found
                .iter()
                .for_each(|(name, place, _)| println!("  {name}  ({place})"));
            println!(
                "Nhập tất cả: opentrading mcp import claude --all   ·   hoặc chọn: opentrading mcp import claude <tên>…"
            );
            return Ok(());
        }
        let scope = p.scope()?.unwrap_or(Scope::Global);
        let file = config_file(&self.home, &self.cwd, scope);
        let entries = load_servers(&self.home, &self.cwd);
        let mut known: Vec<String> = entries
            .into_iter()
            .filter(|e| e.scope == scope)
            .map(|e| e.name)
            .collect();
        for (name, place, config) in found {
            if !wanted.is_empty() && !wanted.contains(&name) {
                continue;
            }
            if known.contains(&name) && !p.has("force") {
                println!("  bỏ qua {name}: đã có (thêm --force để ghi đè)");
                continue;
            }
            match put_server(&file, &name, &config) {
                Ok(()) => println!("  đã nhập {name} ({place})"),
                Err(why) => println!("  bỏ qua {name}: {why}"),
            }
            known.push(name);
        }
        println!("Lưu ở {}. Kiểm tra: opentrading mcp list", file.display());
        Ok(())
    }

    async fn login(&self) -> Result<(), Failure> {
        let name = self.entry()?.name;
        let manager = self.manager();
        manager.start(Some(&name)).await;
        let show = |url: &str| {
            println!(
                "Mở trình duyệt để đăng nhập. Nếu không tự mở, dán link này vào trình duyệt:\n\n{url}\n\nĐang chờ (tối đa 5 phút)…"
            )
        };
        let cancel = CancellationToken::new();
        let done = tokio::select! {
            done = manager.login_in_browser(&name, show, &cancel) => done,
            _ = tokio::signal::ctrl_c() => Err("Đã huỷ đăng nhập.".into()),
        };
        let status = manager.status_of(&name);
        manager.stop().await;
        done?;
        match status {
            Some(s) if s.state == ServerState::Connected => {
                println!("{} {name}: {}", mark(s.state), describe(&s));
                Ok(())
            }
            s => Err(Failure::Other(s.map(|s| describe(&s)).unwrap_or_default())),
        }
    }

    fn secret(&self) -> Result<(), Failure> {
        let words = &self.parsed.positional;
        let action = words.get(1).map(String::as_str);
        if action == Some("list") {
            let saved = secret_vars(&self.home);
            if saved.is_empty() {
                println!("Chưa lưu secret nào.");
            }
            saved
                .iter()
                .for_each(|(name, value)| println!("  {name} = {}", mask_key(value)));
            return Ok(());
        }
        let Some(name) = words
            .get(2)
            .filter(|n| re!("^[A-Za-z_][A-Za-z0-9_]*$").is_match(n))
        else {
            return usage("Tên biến không hợp lệ. Ví dụ: opentrading mcp secret set GITHUB_PAT");
        };
        match action {
            Some("unset") => {
                set_secret(&self.home, name, None)?;
                println!("Đã xoá {name}.");
            }
            Some("set") => {
                let value = match words.get(3) {
                    Some(value) => value.clone(),
                    None => {
                        print!("Giá trị cho {name}: ");
                        let _ = std::io::stdout().flush();
                        let mut line = String::new();
                        std::io::stdin()
                            .read_line(&mut line)
                            .map_err(|e| Failure::Other(e.to_string()))?;
                        line.trim().to_owned()
                    }
                };
                if value.is_empty() {
                    return usage("Giá trị rỗng.");
                }
                set_secret(&self.home, name, Some(&value))?;
                println!(
                    "Đã lưu {name} ({}) vào {}.",
                    mask_key(&value),
                    secrets_file(&self.home).display()
                );
            }
            _ => return usage("Dùng: opentrading mcp secret set|unset|list"),
        }
        Ok(())
    }

    async fn debug(&self) -> Result<(), Failure> {
        let entry = self.entry()?;
        let name = &entry.name;
        let raw = entry.config.as_ref().map_err(|why| Failure::Usage(why.clone()))?;
        // This sends saved secrets to the address: never for a project's server the user has not approved.
        if entry.scope == Scope::Project
            && !TrustStore::new(&self.home).is_trusted(&trust_key(&self.cwd, name, raw))
        {
            return usage(format!(
                "Server \"{name}\" khai báo trong .mcp.json của project và chưa được cho phép. Mở TUI → /mcp để xem và cho phép trước."
            ));
        }
        let (config, missing) = raw.expand(&variables(&self.home));
        if !missing.is_empty() {
            println!("Thiếu biến: {}", missing.join(", "));
        }
        if let Some(remote) = config.remote() {
            println!(
                "URL: {} ({})",
                remote.url,
                if remote.sse { "sse" } else { "http" }
            );
            remote
                .headers
                .iter()
                .for_each(|(k, v)| println!("  header {k}: {}", mask_key(v)));
            let mut asks = None;
            match ot_mcp::probe(&remote.url, remote.headers.clone(), config.startup_timeout).await {
                Ok(probe) => {
                    println!("POST initialize → HTTP {}", probe.status);
                    println!("  content-type: {}", probe.content_type.as_deref().unwrap_or("-"));
                    if probe.session {
                        println!("  mcp-session-id: có");
                    }
                    probe
                        .asks
                        .iter()
                        .for_each(|asks| println!("  www-authenticate: {asks}"));
                    asks = probe.asks;
                }
                Err(error) => println!("POST initialize lỗi: {error}"),
            }
            let provider = match Url::parse(&remote.url) {
                Ok(url) => oauth::discover(&url, asks.as_deref())
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            match provider {
                Ok(provider) if provider.is_known() => {
                    println!("OAuth: authorization server {}", provider.issuer);
                    println!(
                        "  đăng ký client động (DCR): {}",
                        if provider.registers() { "có" } else { "không" }
                    );
                }
                Ok(_) => println!("OAuth: không tìm thấy metadata"),
                Err(why) => println!("OAuth: không tìm thấy metadata ({why})"),
            }
            println!(
                "Token đã lưu: {}",
                oauth::status(&self.home, name, &remote.url).as_str()
            );
        } else {
            println!("Lệnh: {}", config.target());
        }
        print!("Kết nối qua OpenTrading: ");
        self.show(name).await;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, plain};

    fn parsed(v: &Value) -> Parsed {
        let list = |v: &Value| {
            v.as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let pairs = v["flags"]["v"].as_array().unwrap().iter();
        let flags = pairs.flat_map(|p| {
            list(&p[1])
                .into_iter()
                .map(move |value| (p[0].as_str().unwrap().to_owned(), value))
        });
        Parsed {
            positional: list(&v["positional"]),
            rest: list(&v["rest"]),
            flags: flags.collect(),
        }
    }

    fn said(failure: Failure) -> String {
        match failure {
            Failure::Usage(text) | Failure::Other(text) => text,
        }
    }

    #[test]
    fn as_before() {
        for case in calls("cli/mcp", "parseArgs") {
            let args: Vec<String> = serde_json::from_value(case.args[0].clone()).unwrap();
            let (got, want) = (
                Parsed::new(&args).unwrap_or_else(|_| panic!()),
                parsed(&case.outcome.unwrap()),
            );
            assert_eq!((&got.positional, &got.rest), (&want.positional, &want.rest));
            for (name, _) in &want.flags {
                assert!(got.all(name).eq(want.all(name)), "{args:?}");
            }
        }
        for case in calls("cli/mcp", "configFromArgs") {
            let got = parsed(&case.args[0]).config().map_err(said);
            match case.outcome {
                Ok(want) => assert_eq!(got.unwrap(), plain(&want)),
                Err(why) => assert_eq!(got.unwrap_err(), why),
            }
        }
    }
}
