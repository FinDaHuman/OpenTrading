//! One connection to one server: JSON-RPC over whichever transport reaches it.

use crate::errors::Error;
use crate::http::{Http, Legacy};
use crate::oauth::SignIn;
use crate::stdio::Program;
use crate::tape::Tape;
use async_trait::async_trait;
use reqwest::header::HeaderMap;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};
use url::Url;

const VERSION: &str = "2025-11-25";
const VERSIONS: [&str; 5] = [VERSION, "2025-06-18", "2025-03-26", "2024-11-05", "2024-10-07"];

/// What a server says on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The connection is dead. The last event.
    Closed,
    ToolsChanged,
    PromptsChanged,
}

/// Where a server is and how to reach it.
#[derive(Clone)]
pub enum Address {
    Program {
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
        cwd: Option<PathBuf>,
    },
    Http {
        url: Url,
        headers: HeaderMap,
        sign_in: Option<Arc<SignIn>>,
    },
    /// HTTP+SSE, from before Streamable HTTP.
    Legacy {
        url: Url,
        headers: HeaderMap,
        sign_in: Option<Arc<SignIn>>,
    },
}

/// Carries messages to the server. What comes back goes through [`Link::deliver`].
#[async_trait]
pub trait Transport: Send + Sync {
    /// Returns once the message was taken. For a request over HTTP that is when its reply was read.
    async fn send(&self, message: &Value, link: &Arc<Link>) -> Result<(), Error>;

    /// The handshake is over, with this protocol version.
    fn ready(&self, _version: &str, _link: &Arc<Link>) {}

    async fn close(&self) {}
}

struct Waiting {
    answer: oneshot::Sender<Result<Value, Error>>,
    /// The server reported progress: the time limit starts over.
    progress: Arc<Notify>,
}

/// The side of a connection that receives.
pub struct Link {
    waiting: Mutex<HashMap<u64, Waiting>>,
    events: mpsc::UnboundedSender<Event>,
    /// What we send besides requests: answers to the server's own, cancellations.
    outbox: mpsc::UnboundedSender<Value>,
    pub closed: CancellationToken,
}

/// The number of a request; some servers send it back as text.
fn number(id: &Value) -> Option<u64> {
    id.as_u64().or_else(|| id.as_str()?.parse().ok())
}

impl Link {
    fn waiting(&self) -> MutexGuard<'_, HashMap<u64, Waiting>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_waiting(&self, id: Option<u64>) -> bool {
        id.is_some_and(|id| self.waiting().contains_key(&id))
    }

    pub fn deliver(&self, message: Value) {
        if let Value::Array(batch) = message {
            return batch.into_iter().for_each(|m| self.deliver(m));
        }
        let id = message.get("id").filter(|id| !id.is_null());
        match (message["method"].as_str(), id) {
            (None, Some(id)) => {
                let Some(waiting) = number(id).and_then(|id| self.waiting().remove(&id)) else {
                    return;
                };
                let error = message.get("error").filter(|e| !e.is_null()).map(|e| Error::Rpc {
                    code: e["code"].as_i64().unwrap_or(0),
                    message: e["message"].as_str().unwrap_or("unknown error").to_owned(),
                });
                let _ = waiting
                    .answer
                    .send(error.map_or_else(|| Ok(message["result"].clone()), Err));
            }
            (Some(method), Some(id)) => {
                let reply = if method == "ping" {
                    json!({ "jsonrpc": "2.0", "id": id, "result": {} })
                } else {
                    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Method not found" } })
                };
                let _ = self.outbox.send(reply);
            }
            (Some("notifications/progress"), None) => {
                let token = number(&message["params"]["progressToken"]);
                if let Some(waiting) = token.and_then(|t| self.waiting().get(&t).map(|w| w.progress.clone()))
                {
                    waiting.notify_one();
                }
            }
            (Some("notifications/tools/list_changed"), None) => {
                let _ = self.events.send(Event::ToolsChanged);
            }
            (Some("notifications/prompts/list_changed"), None) => {
                let _ = self.events.send(Event::PromptsChanged);
            }
            _ => {}
        }
    }

    /// The connection is dead: everyone waiting hears it.
    pub fn lose(&self, why: &str) {
        if self.closed.is_cancelled() {
            return;
        }
        self.closed.cancel();
        for (_, waiting) in self.waiting().drain() {
            let _ = waiting.answer.send(Err(Error::lost(why)));
        }
        let _ = self.events.send(Event::Closed);
    }
}

/// Forgets a request however its wait ends; the server hears that nobody waits for the answer any more.
struct Asked<'a> {
    link: &'a Link,
    id: u64,
    method: &'a str,
}

impl Drop for Asked<'_> {
    fn drop(&mut self) {
        let open = self.link.waiting().remove(&self.id).is_some();
        if open && self.method != "initialize" {
            let params = json!({ "requestId": self.id, "reason": "cancelled" });
            let _ = self
                .link
                .outbox
                .send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": params }));
        }
    }
}

struct Inner {
    link: Arc<Link>,
    transport: Arc<dyn Transport>,
    next: AtomicU64,
    capabilities: Value,
    instructions: Option<String>,
    server_info: Value,
    _stop: DropGuard,
    /// Recorded answers, and this server's name in them.
    tape: OnceLock<(String, Arc<dyn Tape>)>,
}

#[derive(Clone)]
pub struct Client(Arc<Inner>);

impl Client {
    /// Connects and shakes hands. Dropping the future gives up cleanly. `stderr` collects what a program
    /// complains about.
    pub async fn connect(
        address: &Address,
        events: mpsc::UnboundedSender<Event>,
        stderr: &Arc<Mutex<String>>,
    ) -> Result<Self, Error> {
        let (outbox, inbox) = mpsc::unbounded_channel();
        let link = Arc::new(Link {
            waiting: Mutex::default(),
            events,
            outbox,
            closed: CancellationToken::new(),
        });
        // Whatever ends this connection, its tasks and its program stop.
        let stop = link.closed.clone().drop_guard();
        let transport: Arc<dyn Transport> = match address {
            Address::Program {
                command,
                args,
                env,
                cwd,
            } => Arc::new(Program::start(command, args, env, cwd.as_deref(), &link, stderr)?),
            Address::Http {
                url,
                headers,
                sign_in,
            } => Arc::new(Http::new(url, headers, sign_in.clone())?),
            Address::Legacy {
                url,
                headers,
                sign_in,
            } => Arc::new(Legacy::open(url, headers, sign_in.clone(), &link).await?),
        };
        Self::handshake(transport, link, inbox, stop, None).await
    }

    /// A server that is only its recorded answers.
    pub async fn recorded(
        server: &str,
        tape: Arc<dyn Tape>,
        events: mpsc::UnboundedSender<Event>,
    ) -> Result<Self, Error> {
        struct Nobody;
        #[async_trait]
        impl Transport for Nobody {
            async fn send(&self, _: &Value, _: &Arc<Link>) -> Result<(), Error> {
                Ok(())
            }
        }
        Self::start(Arc::new(Nobody), events, Some((server.to_owned(), tape))).await
    }

    /// Keeps the answers from here on, and asks the server only for new ones.
    pub fn record(&self, server: &str, tape: Arc<dyn Tape>) {
        let mut hello = json!({ "protocolVersion": VERSION, "capabilities": self.0.capabilities, "serverInfo": self.0.server_info });
        if let Some(text) = &self.0.instructions {
            hello["instructions"] = text.as_str().into();
        }
        tape.heard(server, "initialize", &Value::Null, &hello);
        let _ = self.0.tape.set((server.to_owned(), tape));
    }

    /// Over a transport of the caller's own.
    pub async fn over(
        transport: Arc<dyn Transport>,
        events: mpsc::UnboundedSender<Event>,
    ) -> Result<Self, Error> {
        Self::start(transport, events, None).await
    }

    async fn start(
        transport: Arc<dyn Transport>,
        events: mpsc::UnboundedSender<Event>,
        tape: Option<(String, Arc<dyn Tape>)>,
    ) -> Result<Self, Error> {
        let (outbox, inbox) = mpsc::unbounded_channel();
        let link = Arc::new(Link {
            waiting: Mutex::default(),
            events,
            outbox,
            closed: CancellationToken::new(),
        });
        let stop = link.closed.clone().drop_guard();
        Self::handshake(transport, link, inbox, stop, tape).await
    }

    async fn handshake(
        transport: Arc<dyn Transport>,
        link: Arc<Link>,
        mut inbox: mpsc::UnboundedReceiver<Value>,
        stop: DropGuard,
        tape: Option<(String, Arc<dyn Tape>)>,
    ) -> Result<Self, Error> {
        let (sender, side) = (transport.clone(), Arc::downgrade(&link));
        let closed = link.closed.clone();
        tokio::spawn(async move {
            while let Some(reply) = tokio::select! { r = inbox.recv() => r, () = closed.cancelled() => None }
            {
                let Some(link) = side.upgrade() else { return };
                let _ = sender.send(&reply, &link).await;
            }
        });
        let mut inner = Inner {
            link,
            transport,
            next: AtomicU64::new(0),
            capabilities: Value::Null,
            instructions: None,
            server_info: Value::Null,
            _stop: stop,
            tape: tape.map(OnceLock::from).unwrap_or_default(),
        };
        let about = json!({ "name": "opentrading", "version": env!("CARGO_PKG_VERSION") });
        let hello = json!({ "protocolVersion": VERSION, "capabilities": {}, "clientInfo": about });
        let mut answer = inner.request("initialize", hello, None).await?;
        let version = answer["protocolVersion"].as_str().unwrap_or_default().to_owned();
        if !VERSIONS.contains(&version.as_str()) {
            return Err(Error::Other(format!(
                "Server's protocol version is not supported: {version}"
            )));
        }
        inner.capabilities = answer["capabilities"].take();
        inner.server_info = answer["serverInfo"].take();
        inner.instructions = answer["instructions"].as_str().map(str::to_owned);
        inner.transport.ready(&version, &inner.link);
        let started = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        inner.transport.send(&started, &inner.link).await?;
        Ok(Self(Arc::new(inner)))
    }

    pub fn instructions(&self) -> Option<&str> {
        self.0.instructions.as_deref()
    }

    /// Whether the server offers `prompts`, `resources`….
    pub fn offers(&self, capability: &str) -> bool {
        self.0.capabilities.get(capability).is_some_and(|c| !c.is_null())
    }

    /// `limit` starts over whenever the server reports progress.
    pub async fn request(&self, method: &str, params: Value, limit: Duration) -> Result<Value, Error> {
        self.0.request(method, params, Some(limit)).await
    }

    pub async fn close(&self) {
        self.0.transport.close().await;
        self.0.link.closed.cancel();
    }

    /// The same connection, not only an equal one.
    pub fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn is_closed(&self) -> bool {
        self.0.link.closed.is_cancelled()
    }

    /// Treats the connection as dead.
    pub fn lose(&self, why: &str) {
        self.0.link.lose(why);
    }
}

impl Inner {
    async fn request(&self, method: &str, params: Value, limit: Option<Duration>) -> Result<Value, Error> {
        let Some((server, tape)) = self.tape.get().filter(|_| method != "ping") else {
            return self.ask(method, params, limit).await;
        };
        if let Some(known) = tape.answer(server, method, &params) {
            return known;
        }
        let result = self.ask(method, params.clone(), limit).await?;
        tape.heard(server, method, &params, &result);
        Ok(result)
    }

    async fn ask(&self, method: &str, mut params: Value, limit: Option<Duration>) -> Result<Value, Error> {
        let link = &self.link;
        if link.closed.is_cancelled() {
            return Err(Error::lost("Connection closed"));
        }
        if method == "ping" && self.tape.get().is_some_and(|t| t.1.is_all()) {
            return Ok(json!({}));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        if method == "tools/call" {
            // Without a token a long-running tool cannot report progress.
            if let Some(params) = params.as_object_mut() {
                let meta = params.entry("_meta").or_insert_with(|| Map::new().into());
                meta["progressToken"] = id.into();
            }
        }
        let (send, mut answer) = oneshot::channel();
        let progress = Arc::new(Notify::new());
        link.waiting().insert(
            id,
            Waiting {
                answer: send,
                progress: progress.clone(),
            },
        );
        let _asked = Asked { link, id, method };
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let sending = self.transport.send(&message, link);
        // Without a limit of its own the caller keeps the time.
        let limit = limit.unwrap_or(Duration::from_secs(86_400));
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(sending, deadline);
        let mut sent = false;
        loop {
            tokio::select! {
                // The answer first: over HTTP it comes while its request is still being read.
                biased;
                answer = &mut answer => return answer.unwrap_or_else(|_| Err(Error::lost("Connection closed"))),
                result = &mut sending, if !sent => {
                    if let Err(error) = result {
                        link.waiting().remove(&id);
                        return Err(error);
                    }
                    sent = true;
                }
                () = progress.notified() => deadline.as_mut().reset(tokio::time::Instant::now() + limit),
                () = &mut deadline => return Err(Error::Timeout),
            }
        }
    }
}
