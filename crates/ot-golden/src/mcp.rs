//! An MCP server on this machine for tests: Streamable HTTP, optionally behind a made-up OAuth server, or the
//! old HTTP+SSE transport. It can break the ways real hosts do.

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, oneshot};

const PAGE: &str = "<!DOCTYPE html><html><head><title>502 Bad Gateway</title></head><body>xxxx</body></html>";
/// What a host's guard shows before it lets anyone in.
const GUARD: &str =
    "<!DOCTYPE html><html><head><title>Just a moment...</title></head><body>xxxx</body></html>";
/// A 1×1 PNG.
const PIXEL: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub oauth: bool,
    /// Requires this bearer token, without OAuth.
    pub token: Option<String>,
    /// The first initialize gets this instead.
    pub fail_first: Option<(u16, String)>,
    /// A restarted server comes back at the same address.
    pub port: u16,
    /// HTTP+SSE at `/sse`.
    pub legacy: bool,
    /// So many more tools.
    pub flood: usize,
}

/// What the next calls get instead of an answer.
#[derive(Clone, Debug, Default)]
pub struct Failing {
    pub count: usize,
    pub status: u16,
    /// None: a proxy's HTML page.
    pub body: Option<Value>,
}

#[derive(Default)]
struct State {
    options: Options,
    sessions: HashSet<String>,
    tokens: HashSet<String>,
    clients: Vec<Value>,
    codes: HashMap<String, String>,
    issued: usize,
    failing: Failing,
    /// Every request gets this status.
    down: Option<u16>,
    streams: HashMap<String, mpsc::UnboundedSender<Value>>,
    methods: Vec<String>,
}

#[derive(Default)]
pub struct Counts {
    pub calls: AtomicUsize,
    running: AtomicUsize,
    pub most: AtomicUsize,
    pub notes: AtomicUsize,
}

#[derive(Clone)]
pub struct Server {
    pub port: u16,
    pub url: String,
    pub counts: Arc<Counts>,
    state: Arc<Mutex<State>>,
    stop: broadcast::Sender<()>,
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn decode(text: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        match b {
            b'+' => out.push(b' '),
            b'%' => {
                let hex: String = bytes.by_ref().take(2).map(char::from).collect();
                out.push(u8::from_str_radix(&hex, 16).unwrap_or(b'?'));
            }
            b => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn form(text: &str) -> HashMap<String, String> {
    text.split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

async fn read(socket: &mut TcpStream) -> Option<Request> {
    let mut raw = Vec::new();
    let end = loop {
        socket.read_buf(&mut raw).await.ok().filter(|n| *n > 0)?;
        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
    };
    let head = String::from_utf8_lossy(&raw[..end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_owned(), first.next()?);
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.to_lowercase(), v.trim().to_owned()))
        .collect();
    let length = headers
        .get("content-length")
        .and_then(|l| l.parse().ok())
        .unwrap_or(0);
    let mut body = raw.split_off(end + 4);
    while body.len() < length {
        socket.read_buf(&mut body).await.ok().filter(|n| *n > 0)?;
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Some(Request {
        method,
        path: path.to_owned(),
        query: form(query),
        headers,
        body,
    })
}

async fn reply(socket: &mut TcpStream, status: u16, headers: &[(&str, &str)], body: &str) {
    let extra: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    let head = format!(
        "HTTP/1.1 {status} X\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(head.as_bytes()).await;
    let _ = socket.shutdown().await;
}

async fn reply_json(socket: &mut TcpStream, status: u16, body: &Value) {
    reply(
        socket,
        status,
        &[("content-type", "application/json")],
        &body.to_string(),
    )
    .await;
}

async fn open_stream(socket: &mut TcpStream) {
    let _ = socket
        .write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n")
        .await;
}

impl Server {
    pub async fn start(options: Options) -> Self {
        let mut listener = TcpListener::bind(("127.0.0.1", options.port)).await;
        // The port of a server just stopped may take a moment.
        for _ in 0..50 {
            if listener.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            listener = TcpListener::bind(("127.0.0.1", options.port)).await;
        }
        let listener = listener.expect("a free port");
        let port = listener.local_addr().expect("a bound port").port();
        let url = format!(
            "http://127.0.0.1:{port}/{}",
            if options.legacy { "sse" } else { "mcp" }
        );
        let (stop, mut stopped) = broadcast::channel(1);
        let state = Arc::new(Mutex::new(State {
            options,
            ..State::default()
        }));
        let server = Self {
            port,
            url,
            counts: Arc::default(),
            state,
            stop,
        };
        let serving = server.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stopped.recv() => return,
                    accepted = listener.accept() => {
                        let Ok((mut socket, _)) = accepted else { return };
                        let server = serving.clone();
                        let mut stopped = server.stop.subscribe();
                        tokio::spawn(async move {
                            tokio::select! {
                                _ = stopped.recv() => {}
                                _ = server.serve(&mut socket) => {}
                            }
                        });
                    }
                }
            }
        });
        server
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().expect("not poisoned")
    }

    /// Cuts every connection.
    pub fn stop(&self) {
        let _ = self.stop.send(());
    }

    pub fn fail_calls(&self, count: usize, status: u16, body: Option<Value>) {
        self.state().failing = Failing { count, status, body };
    }

    /// How many of [`Server::fail_calls`] are left.
    pub fn failures_left(&self) -> usize {
        self.state().failing.count
    }

    pub fn down(&self, status: Option<u16>) {
        self.state().down = status;
    }

    pub fn forget_sessions(&self) {
        self.state().sessions.clear();
    }

    pub fn forget_tokens(&self) {
        self.state().tokens.clear();
    }

    /// As a server that cleans up its registrations. New ones get other names.
    pub fn forget_clients(&self) {
        for client in &mut self.state().clients {
            client["client_id"] = Value::Null;
        }
    }

    /// What each registered client sent.
    pub fn clients(&self) -> Vec<Value> {
        self.state().clients.clone()
    }

    /// The JSON-RPC methods received.
    pub fn methods(&self) -> Vec<String> {
        self.state().methods.clone()
    }

    fn issue(&self) -> Value {
        let mut state = self.state();
        state.issued += 1;
        let token = format!("tok{}", state.issued);
        state.tokens.insert(token.clone());
        json!({ "access_token": token, "token_type": "Bearer", "expires_in": 3600, "refresh_token": format!("refresh-{token}") })
    }

    async fn sign_in(&self, socket: &mut TcpStream, request: &Request) -> bool {
        let base = format!("http://127.0.0.1:{}", self.port);
        let path = request.path.as_str();
        if path.starts_with("/.well-known/oauth-protected-resource") {
            reply_json(
                socket,
                200,
                &json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base] }),
            )
            .await;
        } else if path.starts_with("/.well-known/") {
            let at = |p: &str| format!("{base}{p}");
            let about = json!({
                "issuer": base, "authorization_endpoint": at("/authorize"), "token_endpoint": at("/token"),
                "registration_endpoint": at("/register"), "response_types_supported": ["code"],
                "code_challenge_methods_supported": ["S256"], "token_endpoint_auth_methods_supported": ["none"],
            });
            reply_json(socket, 200, &about).await;
        } else if path == "/register" {
            let mut client: Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let id = self.state().clients.len() + 1;
            client["client_id"] = format!("client-{id}").into();
            self.state().clients.push(client.clone());
            reply_json(socket, 201, &client).await;
        } else if path == "/authorize" {
            // Agrees at once: the browser goes straight back with a code.
            let of = |key: &str| request.query.get(key).cloned().unwrap_or_default();
            let known = self.clients().iter().any(|c| {
                c["client_id"] == of("client_id").as_str()
                    && c["redirect_uris"][0] == of("redirect_uri").as_str()
            });
            if !known {
                reply(socket, 400, &[], "bad redirect_uri").await;
                return true;
            }
            let code = format!("code-{}", self.state().codes.len() + 1);
            self.state().codes.insert(code.clone(), of("code_challenge"));
            let back = format!("{}?code={code}&state={}", of("redirect_uri"), of("state"));
            reply(socket, 302, &[("location", &back)], "").await;
        } else if path == "/token" {
            let form = form(&String::from_utf8_lossy(&request.body));
            let of = |key: &str| form.get(key).map(String::as_str).unwrap_or_default();
            if !self.clients().iter().any(|c| c["client_id"] == of("client_id")) {
                reply_json(socket, 401, &json!({ "error": "invalid_client" })).await;
                return true;
            }
            let good = match of("grant_type") {
                "authorization_code" => {
                    self.state().codes.remove(of("code")).is_some() && of("code_verifier").len() >= 43
                }
                _ => of("refresh_token").starts_with("refresh-"),
            };
            if good {
                reply_json(socket, 200, &self.issue()).await
            } else {
                reply_json(socket, 400, &json!({ "error": "invalid_grant" })).await
            }
        } else {
            return false;
        }
        true
    }

    async fn serve(&self, socket: &mut TcpStream) -> Option<()> {
        let request = read(socket).await?;
        let options = self.state().options.clone();
        if options.oauth && self.sign_in(socket, &request).await {
            return Some(());
        }
        if options.legacy {
            return self.serve_legacy(socket, request).await;
        }
        if request.path != "/mcp" {
            reply(socket, 404, &[], "not found").await;
            return None;
        }
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let method = body["method"].as_str().unwrap_or_default().to_owned();
        self.state().methods.push(method.clone());
        let bearer = request
            .headers
            .get("authorization")
            .and_then(|a| a.strip_prefix("Bearer "))
            .unwrap_or_default()
            .to_owned();
        if options.oauth && !self.state().tokens.contains(&bearer) {
            let asks = format!(
                "Bearer resource_metadata=\"http://127.0.0.1:{}/.well-known/oauth-protected-resource/mcp\"",
                self.port
            );
            reply(socket, 401, &[("www-authenticate", &asks)], "unauthorized").await;
            return None;
        }
        if options.token.is_some_and(|t| t != bearer) {
            reply(socket, 401, &[], "unauthorized").await;
            return None;
        }
        let failure = {
            let mut state = self.state();
            if let Some(status) = state.down {
                Some((status, None))
            } else if method == "tools/call" && state.failing.count > 0 {
                state.failing.count -= 1;
                Some((state.failing.status, state.failing.body.clone()))
            } else {
                None
            }
        };
        match failure {
            Some((status, Some(body))) => {
                reply_json(socket, status, &body).await;
                return None;
            }
            Some((status, None)) => {
                let page = if status == 403 { GUARD } else { PAGE };
                reply(socket, status, &[("content-type", "text/html")], page).await;
                return None;
            }
            None => {}
        }
        if method == "initialize" {
            let first = self.state().options.fail_first.take();
            if let Some((status, body)) = first {
                reply(socket, status, &[], &body).await;
                return None;
            }
        }
        let session = request.headers.get("mcp-session-id").cloned();
        let session = match session {
            Some(session) if !self.state().sessions.contains(&session) => {
                reply_json(
                    socket,
                    404,
                    &json!({ "error": { "code": -32001, "message": "Session not found" } }),
                )
                .await;
                return None;
            }
            Some(session) => session,
            None => {
                let mut state = self.state();
                let session = format!("s{}-{}", self.port, state.sessions.len() + state.methods.len());
                state.sessions.insert(session.clone());
                session
            }
        };
        if request.method == "GET" {
            open_stream(socket).await;
            return std::future::pending().await;
        }
        match self.answer(&body).await {
            None => reply(socket, 202, &[], "").await,
            // Both ways a server may answer.
            Some(answer) if method == "tools/call" => {
                let text = format!("event: message\ndata: {answer}\n\n");
                reply(
                    socket,
                    200,
                    &[
                        ("content-type", "text/event-stream"),
                        ("mcp-session-id", &session),
                    ],
                    &text,
                )
                .await;
            }
            Some(answer) => {
                let headers = [
                    ("content-type", "application/json"),
                    ("mcp-session-id", session.as_str()),
                ];
                reply(socket, 200, &headers, &answer.to_string()).await;
            }
        }
        Some(())
    }

    async fn serve_legacy(&self, socket: &mut TcpStream, request: Request) -> Option<()> {
        if request.method == "GET" && request.path == "/sse" {
            let (send, mut messages) = mpsc::unbounded_channel::<Value>();
            let id = format!("l{}", self.state().streams.len());
            self.state().streams.insert(id.clone(), send);
            open_stream(socket).await;
            socket
                .write_all(format!("event: endpoint\ndata: /messages?sessionId={id}\n\n").as_bytes())
                .await
                .ok()?;
            while let Some(message) = messages.recv().await {
                socket
                    .write_all(format!("event: message\ndata: {message}\n\n").as_bytes())
                    .await
                    .ok()?;
            }
            return None;
        }
        let stream = request
            .query
            .get("sessionId")
            .and_then(|id| self.state().streams.get(id).cloned());
        let Some(stream) = stream.filter(|_| request.path == "/messages") else {
            // What an old server says to a Streamable HTTP request.
            reply(socket, 405, &[], "method not allowed").await;
            return None;
        };
        reply(socket, 202, &[], "Accepted").await;
        let body: Value = serde_json::from_slice(&request.body).ok()?;
        stream.send(self.answer(&body).await?).ok()
    }

    async fn answer(&self, request: &Value) -> Option<Value> {
        let id = request.get("id")?;
        let params = &request["params"];
        let text = |t: String| json!({ "content": [{ "type": "text", "text": t }] });
        let args = &params["arguments"];
        let of = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
        let result = match request["method"].as_str()? {
            "initialize" => json!({
                "protocolVersion": "2025-06-18", "serverInfo": { "name": "test", "version": "1" },
                "capabilities": { "tools": {}, "prompts": {}, "resources": {} }, "instructions": "  Dùng echo.  ",
            }),
            "ping" => json!({}),
            "tools/list" => json!({ "tools": self.tools() }),
            "prompts/list" => {
                json!({ "prompts": [{ "name": "ticker_analysis", "description": "Phân tích một mã",
                "arguments": [{ "name": "ticker", "required": true }, { "name": "focus" }] }] })
            }
            "prompts/get" => json!({ "messages": [
                { "role": "user", "content": { "type": "text", "text": format!("Phân tích {}", of("ticker")) } },
                { "role": "assistant", "content": { "type": "text", "text": "Tôi sẽ dùng dữ liệu giá." } },
            ] }),
            "resources/list" => {
                json!({ "resources": [{ "uri": "ot://calendar", "name": "calendar", "mimeType": "text/plain" }] })
            }
            "resources/read" => {
                json!({ "contents": [{ "uri": "ot://calendar", "text": "02/09: nghỉ Quốc khánh" }] })
            }
            "tools/call" => match params["name"].as_str()? {
                "echo" => text(of("text")),
                "screenshot" => {
                    json!({ "content": [{ "type": "text", "text": "đã chụp" }, { "type": "image", "data": PIXEL, "mimeType": "image/png" }] })
                }
                // Breaks its own output schema, as real servers do.
                "price" => {
                    json!({ "content": [{ "type": "text", "text": "giá 25.000" }], "structuredContent": { "price": "25.000" } })
                }
                "upstream_down" => {
                    self.counts.calls.fetch_add(1, Ordering::SeqCst);
                    json!({ "isError": true, "content": [{ "type": "text", "text": "upstream fetch failed: ECONNRESET" }] })
                }
                name => {
                    let wait = Duration::from_millis(args["ms"].as_u64().unwrap_or(0));
                    let running = self.counts.running.fetch_add(1, Ordering::SeqCst) + 1;
                    self.counts.most.fetch_max(running, Ordering::SeqCst);
                    tokio::time::sleep(wait).await;
                    self.counts.running.fetch_sub(1, Ordering::SeqCst);
                    if name == "note" {
                        self.counts.notes.fetch_add(1, Ordering::SeqCst);
                        text(format!("saved {}", of("text")))
                    } else {
                        self.counts.calls.fetch_add(1, Ordering::SeqCst);
                        text(format!("waited {}", wait.as_millis()))
                    }
                }
            },
            _ => {
                return Some(
                    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } }),
                );
            }
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }

    fn tools(&self) -> Vec<Value> {
        let tool = |name: &str, about: &str, reads: bool| json!({ "name": name, "description": about, "inputSchema": { "type": "object", "properties": {} }, "annotations": { "readOnlyHint": reads } });
        let mut tools = vec![
            tool("echo", "Echo back the text.", true),
            tool("screenshot", "Return a tiny PNG.", true),
            tool("slow", "Wait, then answer.", true),
            tool("upstream_down", "Report an upstream failure.", true),
            tool("note", "Write a note.", false),
            tool("price", "A price.", true),
        ];
        tools.extend((0..self.state().options.flood).map(|i| tool(&format!("t{i}"), "", true)));
        tools
    }
}

/// What [`scripted`] hears of a request.
#[derive(Clone, Debug)]
pub struct Heard {
    /// `POST /mcp`.
    pub line: String,
    pub headers: HashMap<String, String>,
    pub body: String,
}

/// Status, headers and body.
pub type Scripted = (u16, Vec<(&'static str, String)>, String);

/// A server that answers as the test says, for what no real server should do. Its address and what it heard.
pub async fn scripted(
    answer: impl Fn(&Heard) -> Scripted + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<Heard>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let url = format!("http://{}", listener.local_addr().expect("a bound port"));
    let heard: Arc<Mutex<Vec<Heard>>> = Arc::default();
    let (all, answer) = (heard.clone(), Arc::new(answer));
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let (all, answer) = (all.clone(), answer.clone());
            tokio::spawn(async move {
                let Some(request) = read(&mut socket).await else {
                    return;
                };
                let one = Heard {
                    line: format!("{} {}", request.method, request.path),
                    headers: request.headers,
                    body: String::from_utf8_lossy(&request.body).into_owned(),
                };
                all.lock().expect("not poisoned").push(one.clone());
                let (status, headers, body) = answer(&one);
                let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
                reply(&mut socket, status, &headers, &body).await;
            });
        }
    });
    (url, heard)
}

/// Follows an address the way a browser would.
pub async fn browse(url: &str) {
    let mut url = url.to_owned();
    loop {
        let Some((host, path)) = url.strip_prefix("http://").and_then(|u| u.split_once('/')) else {
            return;
        };
        let Ok(mut socket) = TcpStream::connect(host).await else {
            return;
        };
        let ask = format!("GET /{path} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\n\r\n");
        let _ = socket.write_all(ask.as_bytes()).await;
        let mut answer = String::new();
        let _ = socket.read_to_string(&mut answer).await;
        match answer.lines().find_map(|l| l.strip_prefix("location: ")) {
            Some(next) => url = next.to_owned(),
            None => return,
        }
    }
}

/// A port nothing listens on, held until the sender drops.
pub async fn hold(port: u16) -> oneshot::Sender<()> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await.expect("a free port");
    let (release, held) = oneshot::channel();
    tokio::spawn(async move {
        let _ = held.await;
        drop(listener);
    });
    release
}
