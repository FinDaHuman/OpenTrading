//! Sends requests to models and streams the replies.

use crate::Target;
use crate::error::{ModelError, TIMEOUT};
use crate::message::Options;
use crate::providers::{self, Responses, Route, Wire};
use crate::request::{Event, Finish, Request};
use crate::requests::{self, ModelRequest};
use crate::retry::{RetryOptions, with_retries};
use crate::routing::Routing;
use crate::sse::Decoder;
use crate::tokens;
use crate::wire::{Endpoint, Parser};
use futures::stream::BoxStream;
use futures::{Stream, StreamExt};
use ot_base::js::Joiner;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// `opentrading/0.8.0 (linux x64)`, named as Node names them.
pub static USER_AGENT: LazyLock<String> = LazyLock::new(|| {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        os => os,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        arch => arch,
    };
    format!("opentrading/{} ({os} {arch})", env!("CARGO_PKG_VERSION"))
});

/// Names are looked up as the system does, IPv4 first. Some networks carry IPv6 through another country, where
/// a gateway then refuses models for the region. IPv6 stays the fallback.
struct Ipv4First;

fn ipv4_first(mut found: Vec<SocketAddr>) -> Vec<SocketAddr> {
    // Stable: the system's order stays within each kind.
    found.sort_by_key(SocketAddr::is_ipv6);
    found
}

impl Resolve for Ipv4First {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            // Port 0: the address's own port is put in later.
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            Ok(Box::new(ipv4_first(found).into_iter()) as Addrs)
        })
    }
}

/// The shared HTTP client: one connection pool for the process.
pub fn http() -> &'static reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT.as_str())
            .connect_timeout(Duration::from_secs(30))
            .dns_resolver(Arc::new(Ipv4First))
            .build()
            .unwrap_or_default()
    });
    &CLIENT
}

/// OpenRouter app attribution (openrouter.ai/docs/app-attribution). Some free models only answer apps it
/// can attribute.
const OPENROUTER_APP: [(&str, &str); 4] = [
    ("http-referer", "https://github.com/FinDaHuman/OpenTrading"),
    ("x-openrouter-title", "OpenTrading"),
    ("x-title", "OpenTrading"),
    ("x-openrouter-categories", "cli-agent"),
];

/// The provider OpenRouter routed the request to.
const SERVED_BY: &str = "x-provider-name";
/// OpenRouter keeps a conversation on the endpoint that cached its prompt, keyed by this header.
const OPENROUTER_SESSION: &str = "x-session-id";
const OPENROUTER_SESSION_MAX: usize = 256;

/// One model with the key and settings to call it.
#[derive(Clone, Debug)]
pub struct Model {
    pub target: Target,
    route: Route,
    key: String,
    pub routing: Option<Routing>,
    /// The conversation a gateway routes and caches by.
    pub conversation: Option<String>,
}

impl Model {
    pub fn new(target: Target, key: impl Into<String>) -> Result<Self, ModelError> {
        let route = providers::route(&target.provider, Some(&target.model)).ok_or_else(|| {
            ModelError::new(format!(
                "Provider {} chưa được hỗ trợ trong bản này.",
                target.provider.name
            ))
        })?;
        Ok(Self {
            target,
            route,
            key: key.into(),
            routing: None,
            conversation: None,
        })
    }

    pub fn endpoint(&self) -> Endpoint<'_> {
        Endpoint {
            wire: self.route.wire,
            provider: &self.target.provider.id,
            model: &self.target.model,
            openrouter: providers::is_openrouter_host(Some(&self.route.base_url)),
            routing: self.routing.as_ref(),
            max_output: self
                .target
                .info()
                .and_then(|m| m.limit?.output)
                .filter(|n| *n > 0.0)
                .map(|n| n as u64),
        }
    }

    pub fn url(&self) -> String {
        format!("{}{}", self.route.base_url, self.endpoint().path())
    }

    pub fn headers(&self, request: &Request) -> Vec<(&'static str, String)> {
        let at = self.endpoint();
        let mut out = vec![("content-type", "application/json".to_owned())];
        match self.route.wire {
            Wire::Anthropic => {
                out.push(("anthropic-version", "2023-06-01".into()));
                if at.openrouter {
                    out.push(("authorization", format!("Bearer {}", self.key)));
                } else {
                    out.push(("x-api-key", self.key.clone()));
                }
                let betas = at.betas(request);
                if !betas.is_empty() {
                    out.push(("anthropic-beta", betas.join(",")));
                }
            }
            Wire::Gemini => out.push(("x-goog-api-key", self.key.clone())),
            _ => out.push(("authorization", format!("Bearer {}", self.key))),
        }
        if self.route.wire == Wire::Responses(Responses::Perplexity) {
            out.push(("x-pplx-integration", "vercel-ai-sdk".into()));
        }
        if at.openrouter {
            out.extend(OPENROUTER_APP.map(|(k, v)| (k, v.to_owned())));
        }
        if let Some(conversation) = &self.conversation {
            if at.openrouter {
                let id = ot_base::js::head(conversation, OPENROUTER_SESSION_MAX);
                out.push((OPENROUTER_SESSION, id.to_owned()));
            } else if providers::is_opencode(&self.route.base_url) {
                out.push(("x-opencode-session", conversation.clone()));
            }
        }
        out
    }

    /// Sends the request, retrying what may succeed later until a reply starts. A reply that breaks after
    /// that is the caller's to resume.
    pub async fn stream(
        &self,
        request: &Request,
        cancel: &CancellationToken,
        retry: &RetryOptions,
    ) -> Result<EventStream, ModelError> {
        let body = self.endpoint().body(request);
        let bytes = serde_json::to_vec(&body).map_err(|e| ModelError::new(e.to_string()))?;
        let headers = header_map(self.headers(request))?;
        let size = || {
            let tools: Vec<Value> = request
                .tools
                .iter()
                .map(|t| json!({ "name": t.name, "description": t.description, "inputSchema": t.input_schema }))
                .collect();
            let messages = serde_json::to_value(&request.messages).unwrap_or_default();
            tokens::tokens_of(&messages) + tokens::estimate(&ot_base::js::stringify(&tools.into()))
        };
        with_retries(
            || self.send(bytes.clone(), headers.clone(), cancel),
            size,
            cancel,
            retry,
        )
        .await
    }

    async fn send(
        &self,
        body: Vec<u8>,
        headers: HeaderMap,
        cancel: &CancellationToken,
    ) -> Result<EventStream, ModelError> {
        requests::admit(&ModelRequest {
            provider: self.target.provider.id.clone(),
            model: self.target.model.clone(),
            conversation: self.conversation.clone(),
        })?;
        let send = http().post(self.url()).headers(headers).body(body).send();
        let response = tokio::select! {
            () = cancel.cancelled() => return Err(ModelError::aborted()),
            response = send => response.map_err(|e| ModelError::network(&e, None))?,
        };
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let headers = response.headers().clone();
            let body = tokio::select! {
                () = cancel.cancelled() => return Err(ModelError::aborted()),
                body = response.text() => body.unwrap_or_default(),
            };
            return Err(ModelError::from_response(status, &headers, body));
        }
        let served_by = response
            .headers()
            .get(SERVED_BY)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        Ok(EventStream {
            served_by,
            status,
            bytes: response.bytes_stream().map(|c| c.map(|b| b.to_vec())).boxed(),
            cancelled: Box::pin(cancel.clone().cancelled_owned()),
            decoder: Decoder::default(),
            parser: self.endpoint().parser(),
            ready: VecDeque::new(),
            halves: false,
            joiner: Joiner::default(),
            done: false,
        })
    }

    /// The whole reply at once, for side requests. `timeout` covers the retries too.
    pub async fn generate(
        &self,
        request: &Request,
        cancel: &CancellationToken,
        retry: &RetryOptions,
        timeout: Option<Duration>,
    ) -> Result<Reply, ModelError> {
        let work = async {
            let mut stream = self.stream(request, cancel, retry).await?;
            let mut reply = Reply {
                served_by: stream.served_by.clone(),
                ..Reply::default()
            };
            while let Some(event) = stream.next().await {
                reply.add(event?);
            }
            Ok(reply)
        };
        match timeout {
            None => work.await,
            Some(limit) => tokio::time::timeout(limit, work).await.unwrap_or_else(|_| {
                Err(ModelError::named(
                    TIMEOUT,
                    "The operation was aborted due to timeout",
                ))
            }),
        }
    }
}

fn header_map(headers: Vec<(&'static str, String)>) -> Result<HeaderMap, ModelError> {
    headers
        .into_iter()
        .map(|(name, value)| {
            // The value may be a key: never put it in the message.
            let value = HeaderValue::from_str(&value).map_err(|_| {
                ModelError::new(format!(
                    "Giá trị header {name} có ký tự không hợp lệ (kiểm tra API key)."
                ))
            })?;
            Ok((HeaderName::from_static(name), value))
        })
        .collect()
}

/// A complete reply.
#[derive(Clone, Debug, Default)]
pub struct Reply {
    pub text: String,
    pub reasoning: String,
    pub calls: Vec<ReplyCall>,
    /// Pages a provider-run search read: address and title.
    pub sources: Vec<(String, Option<String>)>,
    pub finish: Option<Finish>,
    pub served_by: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReplyCall {
    pub id: String,
    pub name: String,
    pub input: String,
    pub meta: Options,
}

impl Reply {
    fn add(&mut self, event: Event) {
        match event {
            Event::TextDelta { text, .. } => self.text.push_str(&text),
            Event::ReasoningDelta { text, .. } => self.reasoning.push_str(&text),
            Event::ToolCall {
                id,
                name,
                input,
                meta,
            } => self.calls.push(ReplyCall {
                id,
                name,
                input,
                meta,
            }),
            Event::Source { url, title } => self.sources.push((url, title)),
            Event::Finish(finish) => self.finish = Some(*finish),
            _ => {}
        }
    }
}

/// The events of one reply. The last is [`Event::Finish`], or an error.
pub struct EventStream {
    /// The provider OpenRouter routed to, if it said.
    pub served_by: Option<String>,
    status: u16,
    bytes: BoxStream<'static, Result<Vec<u8>, reqwest::Error>>,
    cancelled: Pin<Box<dyn Future<Output = ()> + Send>>,
    decoder: Decoder,
    parser: Box<dyn Parser>,
    ready: VecDeque<Result<Event, ModelError>>,
    done: bool,
    /// Half an emoji came: from then on the texts are put together.
    halves: bool,
    joiner: Joiner,
}

impl EventStream {
    fn read(&mut self, data: &str) {
        if self.done || data.trim() == "[DONE]" || data.trim().is_empty() {
            return;
        }
        let mut out = Vec::new();
        let result = match ot_base::js::parse_piece(data) {
            Ok((value, halves)) => {
                self.halves |= halves;
                self.parser.event(&value, &mut out)
            }
            // Not the connection's fault: sending it again would fail alike.
            Err(_) => Err(ModelError {
                status_code: Some(self.status),
                ..ModelError::new(format!(
                    "JSON parsing failed: Text: {}",
                    ot_base::js::head(data, 200)
                ))
            }),
        };
        self.settle(out, result);
    }

    /// An emoji split over two pieces is put together again.
    fn whole(&mut self, event: Event) -> Event {
        let once = |text: String| {
            let mut joiner = Joiner::default();
            joiner.push(&text) + joiner.end()
        };
        match event {
            Event::TextDelta { id, text } => Event::TextDelta {
                id,
                text: self.joiner.push(&text),
            },
            Event::ReasoningDelta { id, text } => Event::ReasoningDelta {
                id,
                text: self.joiner.push(&text),
            },
            Event::ToolInputDelta { id, delta } => Event::ToolInputDelta {
                id,
                delta: self.joiner.push(&delta),
            },
            Event::ToolCall {
                id,
                name,
                input,
                meta,
            } => Event::ToolCall {
                id,
                name,
                input: once(input),
                meta,
            },
            other => other,
        }
    }

    fn settle(&mut self, mut out: Vec<Event>, result: Result<(), ModelError>) {
        if self.halves {
            out = out.into_iter().map(|event| self.whole(event)).collect();
        }
        self.ready.extend(out.into_iter().map(Ok));
        if let Err(error) = result {
            self.done = true;
            self.ready.push_back(Err(error));
        }
    }
}

impl Stream for EventStream {
    type Item = Result<Event, ModelError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if !self.done && self.cancelled.as_mut().poll(cx).is_ready() {
                self.done = true;
                self.ready.clear();
                return Poll::Ready(Some(Err(ModelError::aborted())));
            }
            if let Some(event) = self.ready.pop_front() {
                return Poll::Ready(Some(event));
            }
            if self.done {
                return Poll::Ready(None);
            }
            match self.bytes.as_mut().poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(Ok(chunk))) => {
                    for data in self.decoder.push(&chunk) {
                        self.read(&data);
                    }
                }
                Poll::Ready(Some(Err(error))) => {
                    let error = ModelError::network(&error, Some(self.status));
                    self.settle(Vec::new(), Err(error));
                }
                Poll::Ready(None) => {
                    if let Some(data) = self.decoder.finish() {
                        self.read(&data);
                    }
                    if !self.done {
                        let mut out = Vec::new();
                        let result = self.parser.finish(&mut out);
                        self.settle(out, result);
                        self.done = true;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_comes_first_and_ipv6_stays() {
        let of = |list: &[&str]| -> Vec<SocketAddr> { list.iter().map(|a| a.parse().unwrap()).collect() };
        assert_eq!(
            ipv4_first(of(&["[2606::1]:0", "[2606::2]:0", "1.1.1.1:0", "1.0.0.1:0"])),
            of(&["1.1.1.1:0", "1.0.0.1:0", "[2606::1]:0", "[2606::2]:0"])
        );
    }
}
