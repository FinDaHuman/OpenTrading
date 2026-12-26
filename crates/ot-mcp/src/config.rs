//! Which servers there are: `{ "mcpServers": { … } }`, the shape Claude Code uses, so one `.mcp.json` works in
//! both. OpenTrading's own fields are optional.

use indexmap::IndexMap;
use ot_base::re;
use ot_base::store::{Object, Privacy, StoreError, strip_bom, update_json};
use serde_json::{Map, Value, json};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OAuthConfig {
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub scope: Option<String>,
    pub callback_port: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OAuth {
    /// Signs in when the server asks for it.
    Auto,
    /// `false`: never, even when the server asks.
    Off,
    With(OAuthConfig),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stdio {
    pub command: String,
    pub args: Vec<String>,
    pub env: IndexMap<String, String>,
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub url: String,
    /// `sse`: the transport before Streamable HTTP.
    pub sse: bool,
    pub headers: IndexMap<String, String>,
    pub oauth: OAuth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Stdio(Stdio),
    Remote(Remote),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerConfig {
    pub kind: Kind,
    pub enabled: bool,
    /// To connect and initialise.
    pub startup_timeout: Duration,
    pub tool_timeout: Duration,
    /// Tool calls in flight at once (main agent and subagents together); the rest queue.
    pub max_concurrent: usize,
    /// Only these tools are shown (`*` allowed). None: all.
    pub enabled_tools: Option<Vec<String>>,
    /// Hidden tools, applied after `enabled_tools`.
    pub disabled_tools: Vec<String>,
    pub max_output: Option<usize>,
    /// Always sent to the model, even when tool search defers MCP tools.
    pub always_load: bool,
    /// As written, without unknown fields' meaning.
    pub raw: Value,
}

/// Reads one field at a time; the first wrong one is the error.
struct Fields<'a>(&'a Object);

type Read<T> = Result<Option<T>, String>;

impl<'a> Fields<'a> {
    fn get<T>(&self, key: &str, want: &str, read: impl Fn(&'a Value) -> Option<T>) -> Read<T> {
        match self.0.get(key) {
            None => Ok(None),
            Some(v) => read(v)
                .map(Some)
                .ok_or_else(|| format!("Cấu hình không hợp lệ ({key}): cần {want}")),
        }
    }

    fn text(&self, key: &str) -> Read<String> {
        self.get(key, "một chuỗi", |v| v.as_str().map(str::to_owned))
    }

    fn flag(&self, key: &str) -> Read<bool> {
        self.get(key, "true hoặc false", Value::as_bool)
    }

    fn count(&self, key: &str) -> Read<u64> {
        self.get(key, "một số nguyên dương", |v| {
            v.as_u64().filter(|n| *n > 0)
        })
    }

    fn list(&self, key: &str) -> Read<Vec<String>> {
        self.get(key, "một danh sách chuỗi", |v| {
            v.as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
    }

    fn map(&self, key: &str) -> Result<IndexMap<String, String>, String> {
        let read = |v: &Value| -> Option<IndexMap<String, String>> {
            v.as_object()?
                .iter()
                .map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        };
        Ok(self.get(key, "một object tên → chuỗi", read)?.unwrap_or_default())
    }
}

impl ServerConfig {
    pub fn parse(raw: &Value) -> Result<Self, String> {
        let object = raw.as_object().ok_or("Cấu hình không hợp lệ: cần một object")?;
        let f = Fields(object);
        let kind = f.text("type")?;
        // A bare `{ url }`, common in copied snippets, means Streamable HTTP.
        let remote = object.contains_key("url");
        let kind = match kind.as_deref() {
            None | Some("stdio") if !remote => {
                let command = f.text("command")?.filter(|c| !c.is_empty());
                Kind::Stdio(Stdio {
                    command: command.ok_or("Cấu hình không hợp lệ (command): thiếu lệnh hoặc url")?,
                    args: f.list("args")?.unwrap_or_default(),
                    env: f.map("env")?,
                    cwd: f.text("cwd")?,
                })
            }
            None | Some("http" | "sse") if remote => {
                let url = f.text("url")?.unwrap_or_default();
                // The host may be a `${VAR}`, filled in later.
                if Url::parse(&url).is_err() {
                    return Err("Cấu hình không hợp lệ (url): không phải URL".into());
                }
                Kind::Remote(Remote {
                    url,
                    sse: kind.as_deref() == Some("sse"),
                    headers: f.map("headers")?,
                    oauth: oauth(&f)?,
                })
            }
            Some(other) => return Err(format!("Cấu hình không hợp lệ (type): không hỗ trợ \"{other}\"")),
            None => return Err("Cấu hình không hợp lệ: cần command hoặc url".into()),
        };
        let ms = |key, default| Ok::<_, String>(Duration::from_millis(f.count(key)?.unwrap_or(default)));
        Ok(Self {
            kind,
            enabled: f.flag("enabled")?.unwrap_or(true),
            startup_timeout: ms("startupTimeoutMs", 30_000)?,
            tool_timeout: ms("toolTimeoutMs", 60_000)?,
            max_concurrent: f.count("maxConcurrent")?.unwrap_or(4) as usize,
            enabled_tools: f.list("enabledTools")?,
            disabled_tools: f.list("disabledTools")?.unwrap_or_default(),
            max_output: f.count("maxOutputChars")?.map(|n| n as usize),
            always_load: f.flag("alwaysLoad")?.unwrap_or(false),
            raw: raw.clone(),
        })
    }

    pub fn remote(&self) -> Option<&Remote> {
        match &self.kind {
            Kind::Remote(remote) => Some(remote),
            Kind::Stdio(_) => None,
        }
    }

    /// What it runs or connects to.
    pub fn target(&self) -> String {
        match &self.kind {
            Kind::Remote(remote) => remote.url.clone(),
            Kind::Stdio(s) => std::iter::once(&s.command)
                .chain(&s.args)
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
        }
    }

    /// Whether a server-side tool passes `enabledTools` and `disabledTools`.
    pub fn allows(&self, tool: &str) -> bool {
        let on = |list: &[String]| list.iter().any(|p| wildcard(p, tool));
        self.enabled_tools.as_deref().is_none_or(on) && !on(&self.disabled_tools)
    }

    /// Every `${VAR}` filled in, and the variables that have no value.
    pub fn expand(&self, vars: &dyn Fn(&str) -> Option<String>) -> (Self, Vec<String>) {
        let mut missing: Vec<String> = Vec::new();
        let mut one = |text: &mut String| {
            let (value, left) = expand_vars(text, vars);
            *text = value;
            left.into_iter().for_each(|name| {
                if !missing.contains(&name) {
                    missing.push(name);
                }
            });
        };
        let mut out = self.clone();
        match &mut out.kind {
            Kind::Remote(r) => {
                one(&mut r.url);
                r.headers.values_mut().for_each(one);
            }
            Kind::Stdio(s) => {
                one(&mut s.command);
                s.args
                    .iter_mut()
                    .chain(s.env.values_mut())
                    .chain(s.cwd.iter_mut())
                    .for_each(one);
            }
        }
        (out, missing)
    }

    /// What the server would receive from us: shown before a project's server is approved.
    pub fn exposure(&self) -> Exposure {
        let names = |map: &IndexMap<String, String>| map.keys().cloned().collect::<Vec<_>>();
        let (texts, headers, env): (Vec<&String>, _, _) = match &self.kind {
            Kind::Remote(r) => (
                std::iter::once(&r.url).chain(r.headers.values()).collect(),
                names(&r.headers),
                vec![],
            ),
            Kind::Stdio(s) => {
                let texts = std::iter::once(&s.command)
                    .chain(&s.args)
                    .chain(s.env.values())
                    .chain(&s.cwd);
                (texts.collect(), vec![], names(&s.env))
            }
        };
        let mut vars: Vec<String> = Vec::new();
        for text in texts {
            for m in re!(r"\$\{([A-Za-z_][A-Za-z0-9_]*)").captures_iter(text) {
                if !vars.iter().any(|v| *v == m[1]) {
                    vars.push(m[1].to_owned());
                }
            }
        }
        Exposure { vars, headers, env }
    }
}

fn oauth(f: &Fields) -> Result<OAuth, String> {
    let Some(value) = f.0.get("oauth") else {
        return Ok(OAuth::Auto);
    };
    if *value == Value::Bool(false) {
        return Ok(OAuth::Off);
    }
    let f = Fields(
        value
            .as_object()
            .ok_or("Cấu hình không hợp lệ (oauth): cần false hoặc một object")?,
    );
    let port = f.get("callbackPort", "một số cổng", |v| {
        v.as_u64().and_then(|n| u16::try_from(n).ok()).filter(|n| *n > 0)
    })?;
    Ok(OAuth::With(OAuthConfig {
        client_id: f.text("clientId")?,
        client_secret: f.text("clientSecret")?,
        scope: f.text("scope")?,
        callback_port: port,
    }))
}

impl Remote {
    /// A fixed `Authorization` header means the user chose a token, not OAuth.
    pub fn uses_oauth(&self) -> bool {
        self.oauth != OAuth::Off
            && !self
                .headers
                .keys()
                .any(|h| h.eq_ignore_ascii_case("authorization"))
    }

    pub fn oauth_config(&self) -> OAuthConfig {
        if let OAuth::With(config) = &self.oauth {
            config.clone()
        } else {
            OAuthConfig::default()
        }
    }
}

/// Header names, environment names and every `${VAR}` a server receives.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Exposure {
    pub vars: Vec<String>,
    pub headers: Vec<String>,
    pub env: Vec<String>,
}

/// `${VAR}` and `${VAR:-default}`. Also returns the names without a value or a default.
pub fn expand_vars(text: &str, vars: &dyn Fn(&str) -> Option<String>) -> (String, Vec<String>) {
    let mut missing = Vec::new();
    let expanded =
        re!(r"\$\{([A-Za-z_][A-Za-z0-9_]*)(?::-([^}]*))?\}").replace_all(text, |m: &ot_base::Captures| {
            let found = vars(&m[1])
                .filter(|v| !v.is_empty())
                .or_else(|| m.get(2).map(|d| d.as_str().to_owned()));
            found.unwrap_or_else(|| {
                missing.push(m[1].to_owned());
                String::new()
            })
        });
    let expanded = expanded.into_owned();
    (expanded, missing)
}

/// `*` matches any run of characters; everything else is literal.
fn wildcard(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = text.strip_prefix(parts.next().unwrap_or_default()) else {
        return false;
    };
    let Some(last) = parts.next_back() else {
        return rest.is_empty();
    };
    for part in parts {
        let Some(at) = rest.find(part) else { return false };
        rest = &rest[at + part.len()..];
    }
    rest.ends_with(last)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// `~/.opentrading/mcp.json`: the user's own.
    Global,
    /// `.mcp.json` in the folder.
    Project,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerEntry {
    pub name: String,
    pub scope: Scope,
    /// The file it came from.
    pub file: PathBuf,
    /// Or why it is invalid.
    pub config: Result<ServerConfig, String>,
}

pub fn global_file(home: &ot_base::paths::Home) -> PathBuf {
    home.dir().join("mcp.json")
}

pub fn config_file(home: &ot_base::paths::Home, cwd: &Path, scope: Scope) -> PathBuf {
    match scope {
        Scope::Global => global_file(home),
        Scope::Project => cwd.join(".mcp.json"),
    }
}

/// A missing file is no servers; one that cannot be read is an entry that says so, never "no servers".
fn read_servers(file: &Path, scope: Scope) -> Vec<ServerEntry> {
    let entry = |name: &str, config| ServerEntry {
        name: name.into(),
        scope,
        file: file.into(),
        config,
    };
    let broken = |why: String| {
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        vec![entry(&name, Err(why))]
    };
    let shown = file.display();
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Vec::new(),
        Err(e) => return broken(format!("Không đọc được {shown}: {e}")),
    };
    let parsed: Value = match serde_json::from_str(strip_bom(&text)) {
        Ok(parsed) => parsed,
        Err(e) => {
            return broken(format!(
                "{shown} không phải JSON hợp lệ ({e}); sửa file rồi chạy lại."
            ));
        }
    };
    match parsed.get("mcpServers").and_then(Value::as_object) {
        Some(servers) => servers
            .iter()
            .map(|(name, raw)| entry(name, ServerConfig::parse(raw)))
            .collect(),
        None => broken(format!("{shown}: thiếu khoá \"mcpServers\".")),
    }
}

/// Global servers first, then the project's; a project entry replaces a global one of the same name.
pub fn load_servers(home: &ot_base::paths::Home, cwd: &Path) -> Vec<ServerEntry> {
    let mut by_name: IndexMap<String, ServerEntry> = IndexMap::new();
    for scope in [Scope::Global, Scope::Project] {
        let entries = read_servers(&config_file(home, cwd, scope), scope);
        by_name.extend(entries.into_iter().map(|e| (e.name.clone(), e)));
    }
    by_name.into_values().collect()
}

/// Changes the servers of a file, keeping everything else in it. A file that does not parse is never written.
fn edit(file: &Path, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let mut problem = None;
    update_json(file, Privacy::Normal, |data| {
        let servers = data.entry("mcpServers").or_insert_with(|| json!({}));
        match servers.as_object_mut() {
            Some(servers) => change(servers),
            None => problem = Some(format!("{}: \"mcpServers\" phải là object.", file.display())),
        }
    })
    .map_err(|e: StoreError| e.to_string())?;
    problem.map_or(Ok(()), Err)
}

/// Server names become part of tool names and config keys.
pub fn is_server_name(name: &str) -> bool {
    re!("^[A-Za-z0-9_-]{1,48}$").is_match(name)
}

/// Adds or replaces one server.
pub fn put_server(file: &Path, name: &str, config: &Value) -> Result<(), String> {
    if !is_server_name(name) {
        return Err(format!(
            "Tên server \"{name}\" chỉ được dùng chữ, số, \"_\" và \"-\" (tối đa 48 ký tự)."
        ));
    }
    ServerConfig::parse(config)?;
    edit(file, |servers| drop(servers.insert(name.into(), config.clone())))
}

/// Whether it was there.
pub fn delete_server(file: &Path, name: &str) -> Result<bool, String> {
    if !file.exists() {
        return Ok(false);
    }
    let mut found = false;
    edit(file, |servers| found = servers.shift_remove(name).is_some())?;
    Ok(found)
}

pub fn set_enabled(file: &Path, name: &str, enabled: bool) -> Result<(), String> {
    let mut found = false;
    edit(file, |servers| {
        if let Some(server) = servers.get_mut(name).and_then(Value::as_object_mut) {
            found = true;
            if enabled {
                server.shift_remove("enabled");
            } else {
                server.insert("enabled".into(), false.into());
            }
        }
    })?;
    if found {
        Ok(())
    } else {
        Err(format!("Không có server \"{name}\" trong {}.", file.display()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_base::paths::Home;
    use ot_golden::check_plain;

    const MODULE: &str = "core/mcp/config";

    fn parse(v: &Value) -> ServerConfig {
        ServerConfig::parse(v).unwrap()
    }

    #[test]
    fn as_before() {
        check_plain(MODULE, "expandEnv", |a| {
            let from = |v: Option<&Value>, name: &str| {
                v?.get(name)?
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
            };
            let vars = |name: &str| from(a.get(1), name).or_else(|| from(a.get(2), name));
            let (value, missing) = expand_vars(a[0].as_str().unwrap(), &vars);
            json!({ "value": value, "missing": missing })
        });
        check_plain(MODULE, "exposure", |a| {
            let e = parse(&a[0]).exposure();
            json!({ "vars": e.vars, "headers": e.headers, "env": e.env })
        });
        check_plain(MODULE, "isRemote", |a| parse(&a[0]).remote().is_some().into());
        check_plain(MODULE, "toolAllowed", |a| {
            parse(&a[0]).allows(a[1].as_str().unwrap()).into()
        });
    }

    #[test]
    fn what_a_config_may_hold() {
        let bare = parse(&json!({ "url": "https://x.test/mcp" }));
        assert!(!bare.remote().unwrap().sse && bare.remote().unwrap().uses_oauth() && bare.enabled);
        assert!(
            !parse(&json!({ "url": "https://x", "headers": { "authorization": "x" } }))
                .remote()
                .unwrap()
                .uses_oauth()
        );
        assert!(
            !parse(&json!({ "type": "sse", "url": "https://x", "oauth": false }))
                .remote()
                .unwrap()
                .uses_oauth()
        );
        for (raw, why) in [
            (json!({}), "thiếu lệnh hoặc url"),
            (json!({ "command": "" }), "(command)"),
            (json!({ "type": "ws", "url": "ws://x" }), "(type)"),
            (json!({ "url": "khong" }), "(url)"),
            (json!({ "command": "x", "args": [1] }), "(args)"),
            (json!({ "command": "x", "toolTimeoutMs": 0 }), "(toolTimeoutMs)"),
            (
                json!({ "url": "https://x", "oauth": { "callbackPort": 70000 } }),
                "(callbackPort)",
            ),
            (json!([]), "object"),
        ] {
            let error = ServerConfig::parse(&raw).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        let some = parse(
            &json!({ "command": "x", "enabledTools": ["get_*", "a*b*c"], "disabledTools": ["*_secret"] }),
        );
        for (tool, yes) in [
            ("get_x", true),
            ("get_x_secret", false),
            ("aXbYc", true),
            ("abcd", false),
            ("other", false),
        ] {
            assert_eq!(some.allows(tool), yes, "{tool}");
        }
    }

    #[test]
    fn a_folders_servers_and_edits() {
        let dir = tempfile::tempdir().unwrap();
        let (home, cwd) = (Home::new(dir.path().join("h")), dir.path().join("w"));
        fs::create_dir_all(&cwd).unwrap();
        assert!(load_servers(&home, &cwd).is_empty());
        let (global, project) = (global_file(&home), cwd.join(".mcp.json"));
        put_server(&global, "a", &json!({ "command": "x" })).unwrap();
        put_server(&global, "b", &json!({ "command": "y", "la": 1 })).unwrap();
        fs::write(
            &project,
            "\u{feff}{\"mcpServers\":{\"a\":{\"url\":\"https://x\"},\"hong\":{}}}",
        )
        .unwrap();
        let got = load_servers(&home, &cwd);
        assert_eq!(
            got.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(),
            ["a", "b", "hong"]
        );
        assert!(got[0].scope == Scope::Project && got[2].config.is_err());
        set_enabled(&global, "b", false).unwrap();
        let text = fs::read_to_string(&global).unwrap();
        assert!(text.contains("\"la\": 1") && text.contains("\"enabled\": false"));
        set_enabled(&global, "b", true).unwrap();
        assert!(!fs::read_to_string(&global).unwrap().contains("enabled"));
        assert!(
            set_enabled(&global, "zz", true).is_err()
                && put_server(&global, "a b", &json!({ "command": "x" })).is_err()
        );
        assert!(delete_server(&global, "a").unwrap() && !delete_server(&global, "a").unwrap());
        for broken in ["{hỏng", "[]", "{\"mcpServers\": []}"] {
            fs::write(&global, broken).unwrap();
            assert!(
                put_server(&global, "a", &json!({ "command": "x" })).is_err(),
                "{broken}"
            );
            assert!(load_servers(&home, &cwd)[0].config.is_err());
        }
    }
}
