//! A model provider that speaks Chat Completions, for tests that run whole turns.

use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// How the provider answers one request.
#[derive(Clone, Debug)]
pub struct Reply {
    status: u16,
    content_type: &'static str,
    body: String,
    wait: Duration,
    /// The connection breaks after the body, before the reply is complete.
    broken: bool,
}

fn chunk(delta: Value, finish: Option<&str>) -> String {
    let choice = json!({ "index": 0, "delta": delta, "finish_reason": finish });
    let chunk = json!({ "id": "c", "object": "chat.completion.chunk", "created": 1, "model": "m", "choices": [choice] });
    format!("data: {chunk}\n\n")
}

impl Reply {
    fn sse(body: String) -> Self {
        Self {
            status: 200,
            content_type: "text/event-stream",
            body,
            wait: Duration::ZERO,
            broken: false,
        }
    }

    pub fn text(text: &str) -> Self {
        Self::ending(text, "stop")
    }

    pub fn ending(text: &str, finish: &str) -> Self {
        let body =
            chunk(json!({ "role": "assistant", "content": text }), None) + &chunk(json!({}), Some(finish));
        Self::sse(body + "data: [DONE]\n\n")
    }

    /// Several calls in one step, after `text`.
    pub fn calls(text: &str, calls: &[(&str, &str, Value)]) -> Self {
        let mut body = String::new();
        if !text.is_empty() {
            body += &chunk(json!({ "role": "assistant", "content": text }), None);
        }
        for (index, (id, name, input)) in calls.iter().enumerate() {
            // A string goes out as it is, for arguments that are not valid JSON.
            let input = input.as_str().map_or_else(|| input.to_string(), str::to_owned);
            let call = json!({ "index": index, "id": id, "type": "function", "function": { "name": name, "arguments": input } });
            body += &chunk(json!({ "role": "assistant", "tool_calls": [call] }), None);
        }
        Self::sse(body + &chunk(json!({}), Some("tool_calls")) + "data: [DONE]\n\n")
    }

    pub fn call(id: &str, name: &str, input: Value) -> Self {
        Self::calls("", &[(id, name, input)])
    }

    /// One step in Anthropic's Messages format: a call, or without one a text.
    pub fn messages(text: &str, call: Option<(&str, &str, Value)>) -> Self {
        let event = |kind: &str, mut data: Value| {
            data["type"] = kind.into();
            format!("event: {kind}\ndata: {data}\n\n")
        };
        let (block, delta, stop) = match call {
            Some((id, name, input)) => (
                json!({ "type": "tool_use", "id": id, "name": name, "input": {} }),
                json!({ "type": "input_json_delta", "partial_json": input.to_string() }),
                "tool_use",
            ),
            None => (
                json!({ "type": "text", "text": "" }),
                json!({ "type": "text_delta", "text": text }),
                "end_turn",
            ),
        };
        let usage = json!({ "input_tokens": 1, "output_tokens": 1 });
        let start = json!({ "message": { "id": "m", "type": "message", "role": "assistant", "model": "m", "content": [], "usage": usage } });
        let end = json!({ "delta": { "stop_reason": stop }, "usage": { "output_tokens": 1 } });
        Self::sse(
            event("message_start", start)
                + &event(
                    "content_block_start",
                    json!({ "index": 0, "content_block": block }),
                )
                + &event("content_block_delta", json!({ "index": 0, "delta": delta }))
                + &event("content_block_stop", json!({ "index": 0 }))
                + &event("message_delta", end)
                + &event("message_stop", json!({})),
        )
    }

    pub fn thoughts(text: &str) -> Self {
        Self::sse(
            chunk(json!({ "role": "assistant", "reasoning": text }), None) + &chunk(json!({}), Some("stop")),
        )
    }

    /// The start of this reply, and then the other one, as one.
    pub fn then(self, rest: Self) -> Self {
        let first = self.body.split_inclusive("\n\n").next().unwrap_or_default();
        Self {
            body: format!("{first}{}", rest.body),
            ..rest
        }
    }

    /// The connection drops after these words.
    pub fn dropped(text: &str) -> Self {
        let body = chunk(json!({ "role": "assistant", "content": text }), None);
        Self {
            broken: true,
            ..Self::sse(body)
        }
    }

    pub fn error(status: u16, body: Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            ..Self::sse(body.to_string())
        }
    }

    pub fn rate_limited() -> Self {
        Self::error(429, json!({ "error": { "message": "rate limited" } }))
    }

    /// Token counts on the last chunk, as Groq sends them.
    pub fn usage(mut self, input: u64, output: u64) -> Self {
        let usage = json!({ "id": "c", "object": "chat.completion.chunk", "created": 1, "model": "m", "choices": [],
            "x_groq": { "usage": { "prompt_tokens": input, "completion_tokens": output } } });
        self.body = self
            .body
            .replace("data: [DONE]", &format!("data: {usage}\n\ndata: [DONE]"));
        self
    }

    pub fn after(self, wait: Duration) -> Self {
        Self { wait, ..self }
    }
}

type Handler = Arc<dyn Fn(&Value, usize) -> Reply + Send + Sync>;

pub struct Mock {
    pub url: String,
    bodies: Arc<Mutex<Vec<Value>>>,
}

impl Mock {
    /// `reply`: from a request's body and its number, from 0.
    pub async fn start(reply: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
        let url = format!("http://{}", listener.local_addr().expect("a bound port"));
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let (seen, reply): (_, Handler) = (bodies.clone(), Arc::new(reply));
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, seen.clone(), reply.clone()));
            }
        });
        Self { url, bodies }
    }

    /// The bodies of the requests so far.
    pub fn bodies(&self) -> Vec<Value> {
        self.bodies.lock().expect("not poisoned").clone()
    }
}

async fn serve(mut socket: TcpStream, seen: Arc<Mutex<Vec<Value>>>, reply: Handler) -> Option<()> {
    let mut request = Vec::new();
    let (head, length) = loop {
        socket.read_buf(&mut request).await.ok().filter(|n| *n > 0)?;
        if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&request[..end]).to_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok());
            break (end + 4, length.unwrap_or(0));
        }
    };
    while request.len() < head + length {
        socket.read_buf(&mut request).await.ok().filter(|n| *n > 0)?;
    }
    let body: Value = serde_json::from_slice(&request[head..]).unwrap_or_default();
    let reply = {
        let mut seen = seen.lock().expect("not poisoned");
        seen.push(body);
        reply(&seen[seen.len() - 1], seen.len() - 1)
    };
    tokio::time::sleep(reply.wait).await;
    let Reply {
        status,
        content_type,
        body,
        broken,
        ..
    } = reply;
    // A broken reply promises more than it sends.
    let length = body.len() + if broken { 100 } else { 0 };
    let head = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: {content_type}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n"
    );
    socket.write_all(head.as_bytes()).await.ok()?;
    socket.write_all(body.as_bytes()).await.ok()?;
    socket.shutdown().await.ok()
}
