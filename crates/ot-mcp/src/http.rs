//! Servers across the network: Streamable HTTP, and the HTTP+SSE transport before it.

use crate::client::{Link, Transport};
use crate::errors::Error;
use crate::oauth::SignIn;
use crate::sse::{SseEvent, SseReader};
use async_trait::async_trait;
use futures::StreamExt;
use ot_base::js;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, WWW_AUTHENTICATE};
use reqwest::redirect::Policy;
use reqwest::{Client, IntoUrl, RequestBuilder, Response};
use serde_json::Value;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::oneshot;
use url::Url;

const SESSION: &str = "mcp-session-id";
const PROTOCOL: &str = "mcp-protocol-version";
/// Waits before listening again after the server's own stream broke.
const LISTEN_AGAIN: [Duration; 2] = [Duration::from_millis(1000), Duration::from_millis(1500)];
/// Longest error page kept.
const MAX_ERROR_BODY: usize = 64 * 1024;
/// How often a reply cut short is asked for again.
const RESUMES: usize = 2;
const MAX_RETRY_WAIT: Duration = Duration::from_secs(30);

/// Clients that follow a redirect only on the same server (or from http to https there): headers with keys and
/// tokens go with it. A request with a body also needs 307 or 308, the ones that send it again as it is.
#[derive(Clone)]
pub(crate) struct Web {
    get: Client,
    post: Client,
}

fn stays(from: &Url, to: &Url) -> bool {
    let upgrade =
        from.scheme() == "http" && to.scheme() == "https" && from.port().is_none() && to.port().is_none();
    from.host() == to.host() && (upgrade || from.origin() == to.origin())
}

impl Web {
    pub fn new() -> Result<Self, Error> {
        let client = |body: bool| {
            let follow = Policy::custom(move |attempt| {
                let same = attempt
                    .previous()
                    .last()
                    .is_some_and(|from| stays(from, attempt.url()));
                if attempt.previous().len() > 5 {
                    attempt.error("too many redirects")
                } else if same && (!body || matches!(attempt.status().as_u16(), 307 | 308)) {
                    attempt.follow()
                } else {
                    let to = attempt.url().origin().ascii_serialization() + attempt.url().path();
                    attempt.error(format!("redirect to {to} was not followed"))
                }
            });
            Client::builder()
                .user_agent(concat!("opentrading/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(20))
                .redirect(follow)
                .build()
                .map_err(Error::network)
        };
        Ok(Self {
            get: client(false)?,
            post: client(true)?,
        })
    }

    pub fn get(&self, url: impl IntoUrl) -> RequestBuilder {
        self.get.get(url)
    }

    pub fn post(&self, url: impl IntoUrl) -> RequestBuilder {
        self.post.post(url)
    }
}

/// What each request carries.
struct Dial {
    client: Web,
    headers: HeaderMap,
    sign_in: Option<Arc<SignIn>>,
}

impl Dial {
    /// Sends, signing in again once when the server refuses the token.
    async fn send(&self, request: impl Fn(&Web) -> RequestBuilder) -> Result<Response, Error> {
        let mut token = match &self.sign_in {
            Some(sign_in) => sign_in.token(),
            None => None,
        };
        for again in [false, true] {
            let mut headers = self.headers.clone();
            if let Some(token) = &token {
                let value =
                    HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| Error::NeedsAuth)?;
                headers.insert(AUTHORIZATION, value);
            }
            let response = request(&self.client)
                .headers(headers)
                .send()
                .await
                .map_err(Error::network)?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            if status == 401
                && let Some(sign_in) = &self.sign_in
            {
                if again {
                    return Err(Error::NeedsAuth);
                }
                let asks = response
                    .headers()
                    .get(WWW_AUTHENTICATE)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                token = Some(sign_in.refresh(token.as_deref(), asks.as_deref()).await?);
                continue;
            }
            return Err(Error::Http {
                status: status.as_u16(),
                body: error_body(response).await,
            });
        }
        Err(Error::NeedsAuth)
    }
}

/// What a server says to a first request, for `mcp debug`.
#[derive(Clone, Debug, Default)]
pub struct Probe {
    pub status: String,
    pub content_type: Option<String>,
    pub session: bool,
    /// Its `WWW-Authenticate` header.
    pub asks: Option<String>,
}

pub async fn probe(
    url: &str,
    headers: impl IntoIterator<Item = (String, String)>,
    limit: Duration,
) -> Result<Probe, Error> {
    let about = serde_json::json!({ "name": "opentrading-debug", "version": env!("CARGO_PKG_VERSION") });
    let hello = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": about } });
    let mut request = Web::new()?
        .post(url)
        .header(ACCEPT, "application/json, text/event-stream");
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let response = request
        .json(&hello)
        .timeout(limit)
        .send()
        .await
        .map_err(Error::network)?;
    let of = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    Ok(Probe {
        status: response.status().to_string(),
        content_type: of("content-type"),
        session: of(SESSION).is_some(),
        asks: of("www-authenticate"),
    })
}

async fn error_body(response: Response) -> String {
    let mut body = Vec::new();
    let mut chunks = response.bytes_stream();
    while let Some(Ok(chunk)) = chunks.next().await {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_ERROR_BODY {
            break;
        }
    }
    String::from_utf8_lossy(&body).into_owned()
}

fn content_type(response: &Response) -> String {
    let kind = response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok());
    kind.unwrap_or_default().to_ascii_lowercase()
}

fn is_stream(response: &Response) -> bool {
    content_type(response).starts_with("text/event-stream")
}

/// Reads a stream of events to its end, or until `each` says stop. The reader remembers where it was.
async fn read_events(
    response: Response,
    reader: &mut SseReader,
    mut each: impl FnMut(SseEvent) -> bool,
) -> Result<(), Error> {
    let mut chunks = response.bytes_stream();
    while let Some(chunk) = chunks.next().await {
        for event in reader.push(&chunk.map_err(Error::network)?) {
            if !each(event) {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn message(event: &SseEvent) -> Option<Value> {
    matches!(event.name.as_str(), "" | "message")
        .then(|| js::parse(&event.data).ok())
        .flatten()
}

pub struct Http(Arc<HttpInner>);

struct HttpInner {
    url: Url,
    dial: Dial,
    /// Headers the handshake adds: the session, the protocol version.
    own: Mutex<HeaderMap>,
}

impl HttpInner {
    fn own(&self) -> HeaderMap {
        self.own.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn remember(&self, name: &'static str, value: HeaderValue) {
        self.own
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(name, value);
    }

    /// The stream a server sends its own messages on, when it has one. Its end is how a remote server's death
    /// is noticed between calls.
    async fn listen(&self, link: std::sync::Weak<Link>) {
        let mut broken = 0;
        let mut reader = SseReader::default();
        loop {
            let opened = self.dial.send(|client| {
                let mut get = client
                    .get(self.url.clone())
                    .headers(self.own())
                    .header(ACCEPT, "text/event-stream");
                if let Some(id) = &reader.last_id {
                    get = get.header("last-event-id", id);
                }
                get
            });
            match opened.await {
                Ok(response) => {
                    broken = 0;
                    reader.restart();
                    let read = read_events(response, &mut reader, |event| {
                        let Some(link) = link.upgrade() else { return false };
                        if let Some(message) = message(&event) {
                            link.deliver(message);
                        }
                        true
                    });
                    let _ = read.await;
                }
                // It never had one.
                Err(_) if broken == 0 => return,
                Err(_) => {}
            }
            let Some(wait) = LISTEN_AGAIN.get(broken) else {
                if let Some(link) = link.upgrade() {
                    link.lose("Maximum reconnection attempts exceeded");
                }
                return;
            };
            broken += 1;
            tokio::time::sleep(*wait).await;
        }
    }
}

impl Http {
    pub fn new(url: &Url, headers: &HeaderMap, sign_in: Option<Arc<SignIn>>) -> Result<Self, Error> {
        let dial = Dial {
            client: Web::new()?,
            headers: headers.clone(),
            sign_in,
        };
        Ok(Self(Arc::new(HttpInner {
            url: url.clone(),
            dial,
            own: Mutex::default(),
        })))
    }
}

#[async_trait]
impl Transport for Http {
    async fn send(&self, body: &Value, link: &Arc<Link>) -> Result<(), Error> {
        let id = body["id"].as_u64().filter(|_| body.get("method").is_some());
        let inner = &self.0;
        let post = |client: &Web| {
            let accept = "application/json, text/event-stream";
            client
                .post(inner.url.clone())
                .headers(inner.own())
                .header(ACCEPT, accept)
                .json(body)
        };
        let response = inner.dial.send(post).await?;
        if let Some(session) = response.headers().get(SESSION) {
            inner.remember(SESSION, session.clone());
        }
        if !is_stream(&response) {
            let kind = content_type(&response);
            let bytes = response.bytes().await.map_err(Error::network)?;
            if let Ok(message) = js::parse_bytes(&bytes) {
                link.deliver(message);
            }
            return if link.is_waiting(id) {
                Err(Error::Other(format!(
                    "Unexpected content type: {}",
                    if kind.is_empty() { "none" } else { &kind }
                )))
            } else {
                Ok(())
            };
        }
        let mut reader = SseReader::default();
        let mut response = response;
        for again in 0..=RESUMES {
            let read = read_events(response, &mut reader, |event| {
                if let Some(message) = message(&event) {
                    link.deliver(message);
                }
                id.is_none() || link.is_waiting(id)
            });
            let ended = read.await;
            if !link.is_waiting(id) {
                return Ok(());
            }
            // A server may close the stream of a long call and give the answer to whoever asks for what came after
            // the last event.
            let Some(last) = reader.last_id.clone().filter(|_| again < RESUMES) else {
                ended?;
                break;
            };
            tokio::time::sleep(reader.retry.unwrap_or(Duration::from_secs(1)).min(MAX_RETRY_WAIT)).await;
            let get = |client: &Web| {
                client
                    .get(inner.url.clone())
                    .headers(inner.own())
                    .header(ACCEPT, "text/event-stream")
                    .header("last-event-id", &last)
            };
            response = inner.dial.send(get).await?;
            reader.restart();
        }
        // A reply that ended without the answer never brings it.
        Err(Error::lost("SSE stream disconnected before the answer"))
    }

    fn ready(&self, version: &str, link: &Arc<Link>) {
        if let Ok(version) = HeaderValue::from_str(version) {
            self.0.remember(PROTOCOL, version);
        }
        let (inner, closed, link) = (self.0.clone(), link.closed.clone(), Arc::downgrade(link));
        tokio::spawn(async move {
            tokio::select! {
                () = closed.cancelled() => {}
                () = inner.listen(link) => {}
            }
        });
    }
}

pub struct Legacy {
    dial: Dial,
    /// Where the server said to post.
    endpoint: Url,
}

impl Legacy {
    pub async fn open(
        url: &Url,
        headers: &HeaderMap,
        sign_in: Option<Arc<SignIn>>,
        link: &Arc<Link>,
    ) -> Result<Self, Error> {
        let dial = Dial {
            client: Web::new()?,
            headers: headers.clone(),
            sign_in,
        };
        let response = dial
            .send(|client| client.get(url.clone()).header(ACCEPT, "text/event-stream"))
            .await?;
        if !is_stream(&response) {
            return Err(Error::Other(
                "The server did not answer with an event stream.".into(),
            ));
        }
        let (found, endpoint) = oneshot::channel();
        let (closed, side) = (link.closed.clone(), Arc::downgrade(link));
        tokio::spawn(async move {
            let mut found = Some(found);
            let mut reader = SseReader::default();
            let read = read_events(response, &mut reader, |event| {
                let Some(link) = side.upgrade() else { return false };
                if event.name == "endpoint" {
                    if let Some(found) = found.take() {
                        let _ = found.send(event.data);
                    }
                } else if let Some(message) = message(&event) {
                    link.deliver(message);
                }
                true
            });
            tokio::select! {
                () = closed.cancelled() => {}
                _ = read => {
                    if let Some(link) = side.upgrade() {
                        link.lose("SSE stream disconnected");
                    }
                }
            }
        });
        let endpoint = endpoint
            .await
            .map_err(|_| Error::lost("SSE stream disconnected"))?;
        let endpoint = url
            .join(&endpoint)
            .map_err(|e| Error::Other(format!("Invalid endpoint: {e}")))?;
        // Our headers and token go there.
        if endpoint.origin() != url.origin() {
            return Err(Error::Other(format!(
                "Endpoint origin does not match connection origin: {endpoint}"
            )));
        }
        Ok(Self { dial, endpoint })
    }
}

#[async_trait]
impl Transport for Legacy {
    async fn send(&self, body: &Value, _: &Arc<Link>) -> Result<(), Error> {
        self.dial
            .send(|client| client.post(self.endpoint.clone()).json(body))
            .await
            .map(drop)
    }
}
