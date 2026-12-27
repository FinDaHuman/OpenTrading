//! One call of a server's tool: waiting for the connection, the queue, trying again, and what the model reads
//! when it fails.

use super::connect::auth_hint;
use super::manager::{McpManager, ServerState, Shared};
use crate::tools::def::{Image, Reply, Tool, ToolContext};
use async_trait::async_trait;
use jiff::ZonedDateTime;
use ot_base::{js, re};
use ot_mcp::breaker::Admitted;
use ot_mcp::config::Remote;
use ot_mcp::content;
use ot_mcp::errors::{MAX_MODEL, for_model};
use ot_mcp::{Client, Error};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::sync::{PoisonError, Weak};
use std::time::Duration;
use tokio::time::{Instant, sleep, sleep_until};

/// Longest wait a server may ask of one call; past it the call fails at once.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);
const PING_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_DESCRIPTION: usize = 2048;

pub struct ToolInfo {
    pub manager: Weak<McpManager>,
    pub server: String,
    pub tool: String,
    /// The server says it only reads. Only such calls are tried again: a write may already have run.
    pub reads: bool,
    /// ▸▸ reviews it although it says it only reads.
    pub review: bool,
    pub remote: Option<Remote>,
    pub timeout: Duration,
    /// How long a call waits for a reconnect.
    pub patience: Duration,
}

pub struct McpTool(pub ToolInfo);

/// A failure already worded for the model, or a raw one.
pub enum Failure {
    Said(String),
    Raw(Error),
}

/// Whatever went wrong as one short English line that keeps its codes.
pub fn worded(server: Option<&str>, failure: Failure) -> String {
    match failure {
        Failure::Said(text) => text,
        Failure::Raw(error) => {
            let prefix = match server {
                Some(server) => format!("MCP server \"{}\" failed: ", js::head(server, 40)),
                None => "MCP resources failed: ".into(),
            };
            let text = for_model(&error.to_string(), error.status(), MAX_MODEL - js::len(&prefix));
            prefix + &text
        }
    }
}

/// What tool search reads from a tool.
pub struct Fields {
    /// A server marks its core tools to skip deferral.
    pub deferrable: bool,
    pub search_hint: Option<String>,
    pub description: String,
}

pub fn tool_fields(server: &str, tool: &Value, always_load: bool) -> Fields {
    let hint = tool["_meta"]["anthropic/searchHint"]
        .as_str()
        .map(|h| re!(r"\s+").replace_all(h, " ").trim().to_owned());
    let about = tool["description"].as_str().map(str::to_owned);
    let about = about.unwrap_or_else(|| {
        format!(
            "Tool {} of MCP server {server}.",
            tool["name"].as_str().unwrap_or_default()
        )
    });
    Fields {
        deferrable: !always_load && tool["_meta"]["anthropic/alwaysLoad"] != true,
        search_hint: hint
            .map(|h| js::head(&h, 200).to_owned())
            .filter(|h| !h.is_empty()),
        description: js::head(&about, MAX_DESCRIPTION).to_owned(),
    }
}

pub fn compact_args(input: &Value) -> String {
    let text = if input.is_null() {
        "{}".into()
    } else {
        js::stringify(input)
    };
    if text == "{}" { String::new() } else { text }
}

/// A server's result as a tool's reply.
pub fn reply_of(result: &Value) -> Result<Reply, String> {
    let (output, pictures) = content::result(result)?;
    let images = pictures
        .into_iter()
        .map(|p| Image {
            data: p.data,
            media_type: p.media_type,
        })
        .collect();
    Ok(Reply {
        output,
        images,
        ..Reply::default()
    })
}

#[async_trait]
impl Tool for McpTool {
    fn auto_review(&self, _: &Value) -> bool {
        self.0.review
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        Some(format!(
            "{} · {}({})",
            self.0.server,
            self.0.tool,
            compact_args(input)
        ))
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let result = self
            .0
            .run(input)
            .await
            .map_err(|failure| worded(Some(&self.0.server), failure))?;
        // An error the tool itself reports is an answer, not a dead connection, whatever its text says.
        reply_of(&result)
    }
}

impl ToolInfo {
    async fn run(&self, input: Value) -> Result<Value, Failure> {
        let gone = || Failure::Said(format!("MCP server \"{}\" is not connected.", self.server));
        let manager = self.manager.upgrade().ok_or_else(gone)?;
        let shared = manager
            .servers()
            .get(&self.server)
            .map(|s| s.shared.clone())
            .ok_or_else(gone)?;
        let arguments = if input.is_object() { input } else { json!({}) };
        let params = json!({ "name": self.tool, "arguments": arguments });
        if self.remote.is_none() {
            let live = manager.ready(&self.server, self.patience).await?;
            return live
                .request("tools/call", params, self.timeout)
                .await
                .map_err(Failure::Raw);
        }
        let admitted = shared.breaker.admit().map_err(|left| {
            Failure::Said(format!("MCP server \"{}\" is failing to connect repeatedly, so this call was not sent. Try again after {} seconds; for now do not call this server's tools — answer with the data you have and state what is missing.", self.server, left.as_secs_f64().ceil()))
        })?;
        let mut delays = manager.timing.call.iter().copied().filter(|_| self.reads);
        for attempt in 0.. {
            let live = match manager.ready(&self.server, self.patience).await {
                Ok(live) => live,
                Err(failure) => {
                    // Still down after the wait, not a server that needs the user.
                    if shared.reconnecting.load(Ordering::SeqCst) {
                        admitted.failed();
                    }
                    return Err(failure);
                }
            };
            let error = match self.send(&live, &shared, params.clone()).await {
                Ok(result) => {
                    admitted.answered();
                    return Ok(result);
                }
                Err(error) => error,
            };
            if error.status() == Some(404) && attempt == 0 {
                // The server forgot our session (a restart, a long pause): a new one, once.
                manager.renew(&self.server, &live, &shared).await;
                continue;
            }
            self.after(
                &manager,
                &live,
                &shared,
                &admitted,
                &error,
                attempt,
                delays.next(),
            )
            .await?;
        }
        Err(gone())
    }

    /// At most so many calls at once; waiting for a turn is not call time.
    async fn send(&self, live: &Client, shared: &Shared, params: Value) -> Result<Value, Error> {
        let cooldown = || *shared.cooldown.lock().unwrap_or_else(PoisonError::into_inner);
        let _slot = loop {
            // The server asked for a pause: waited out without holding a slot, so parallel calls do not each
            // spend a try on the same refusal.
            if let Some(until) = cooldown().filter(|until| *until > Instant::now()) {
                sleep_until(until).await;
            }
            let slot = shared.slots.acquire().await.map_err(|_| Error::Cancelled)?;
            // It may have asked while we were queued.
            if cooldown().is_none_or(|until| until <= Instant::now()) {
                break slot;
            }
        };
        // Not checked against the tool's output schema: a mismatch would fail a call that already ran.
        live.request("tools/call", params, self.timeout).await
    }

    /// A failed try: waits for the next one, or ends the call with what the model should know.
    #[allow(clippy::too_many_arguments)]
    async fn after(
        &self,
        manager: &McpManager,
        live: &Client,
        shared: &Shared,
        admitted: &Admitted<'_>,
        error: &Error,
        attempt: u32,
        delay: Option<Duration>,
    ) -> Result<(), Failure> {
        let name = &self.server;
        let said = |text: String| Err(Failure::Said(text));
        let status = error.status();
        if let Some(remote) = self.remote.as_ref().filter(|_| error.is_auth()) {
            let hint = auth_hint(name, remote, error);
            manager.set(name, |s| {
                (s.state, s.error) = (ServerState::NeedsAuth, Some(hint))
            });
            let code = status.map(|s| format!(" (HTTP {s})")).unwrap_or_default();
            return said(format!(
                "MCP server \"{name}\" rejected the credentials{code}: the user must sign in again or fix the token in /mcp. Do not call this server's tools again this turn; answer with the data you have and state what is missing."
            ));
        }
        let wait = error.retry_after();
        if error.is_quota() {
            admitted.answered();
            let reset = wait
                .map(|w| {
                    format!(
                        " (around {} local time)",
                        (ZonedDateTime::now() + w).strftime("%H:%M")
                    )
                })
                .unwrap_or_default();
            return said(format!(
                "MCP server \"{name}\": the daily quota is exhausted; no automatic retry. Call again after the quota resets{reset}."
            ));
        }
        if !error.is_passing() {
            return Err(Failure::Raw(error.clone()));
        }
        let short = wait.filter(|w| *w <= MAX_RETRY_AFTER);
        if let Some(wait) = short {
            let mut cooldown = shared.cooldown.lock().unwrap_or_else(PoisonError::into_inner);
            *cooldown = (*cooldown).max(Some(Instant::now() + wait));
        }
        // The connection itself died: it comes back in the background, and the next try waits for it. A 503 that
        // says how long to wait is a live server shedding load.
        if error.is_lost() {
            live.lose("Connection closed");
        } else if matches!(status, Some(502..=504)) && wait.is_none() {
            manager.ping(live, shared).await;
        }
        if let Some(delay) = delay.filter(|_| wait.is_none() || short.is_some()) {
            sleep(wait.unwrap_or(delay)).await;
            return Ok(());
        }
        // A rate limit, or a pause asked for, comes from a server that is up.
        if status == Some(429) || wait.is_some() {
            admitted.answered()
        } else {
            admitted.failed()
        }
        let why = status.map_or_else(
            || for_model(&error.to_string(), None, 120),
            |s| format!("HTTP {s}"),
        );
        let what = if status == Some(429) {
            format!("is rate-limited ({why})")
        } else {
            format!("has a temporary error ({why}) — it may be restarting or overloaded")
        };
        let later = wait
            .map(|w| {
                format!(
                    " The server asks to wait {} seconds before calling again.",
                    w.as_secs_f64().ceil()
                )
            })
            .unwrap_or_default();
        let next = if wait.is_none() {
            " Calling again at once rarely helps; use another source or answer with the data you have and state what is missing."
        } else {
            ""
        };
        let tail = match (attempt, self.reads, wait) {
            (1.., ..) => format!(" Retried {attempt} times.{next}"),
            (0, true, _) => next.into(),
            (0, false, None) => " This tool may write data, so it is not retried automatically; check its effects before calling again.".into(),
            // Refused before the tool ran: nothing was written to check.
            (0, false, Some(_)) => " This tool may write data, so it is not retried automatically; the server refused before running it, so it can be called again after waiting.".into(),
        };
        said(format!("MCP server \"{name}\" {what}.{later}{tail}"))
    }
}

impl McpManager {
    /// The live connection for a call. While a remote server reconnects, or after it failed to come back, waits
    /// for it instead of failing at once: with subagents calling in parallel, instant failures just make the
    /// model try again dozens of times.
    async fn ready(&self, name: &str, patience: Duration) -> Result<Client, Failure> {
        let mut changes = self.changes.subscribe();
        let deadline = Instant::now() + patience;
        let mut woke = false;
        loop {
            {
                let servers = self.servers();
                let server = servers.get(name);
                let state = server.map(|s| s.status.state);
                if let Some(live) = server
                    .and_then(|s| s.live.clone())
                    .filter(|live| state == Some(ServerState::Connected) && !live.is_closed())
                {
                    return Ok(live);
                }
                let remote =
                    server.is_some_and(|s| s.entry.config.as_ref().is_ok_and(|c| c.remote().is_some()));
                if !remote || state.is_none_or(ServerState::needs_user) {
                    // The state, not the error: that one is written in Vietnamese for the user.
                    let state = state.map(|s| format!(" ({})", s.as_str())).unwrap_or_default();
                    return Err(Failure::Said(format!(
                        "MCP server \"{name}\" is not connected{state}; the user can see why in /mcp."
                    )));
                }
                let Some(server) = server else { continue };
                let (shared, generation) = (server.shared.clone(), server.generation);
                drop(servers);
                // Failed for good, for example it was down when the app started: start trying again.
                if state == Some(ServerState::Failed) {
                    self.reconnect(name, generation);
                }
                if !woke && shared.reconnecting.load(Ordering::SeqCst) {
                    shared.wake.notify_one();
                    woke = true;
                }
            }
            if tokio::time::timeout_at(deadline, changes.changed())
                .await
                .is_err()
            {
                return Err(Failure::Said(format!(
                    "MCP server \"{name}\" is restarting and did not reconnect within {}s. Wait a while and try again; do not call it repeatedly.",
                    patience.as_secs_f64().round()
                )));
            }
        }
    }

    /// Parallel calls that all found their session gone share one restart.
    async fn renew(&self, name: &str, old: &Client, shared: &Shared) {
        let _one = shared.restart.lock().await;
        if self.live(name).is_some_and(|live| live.is(old)) {
            self.restart(name).await;
        }
    }

    /// After a 5xx: a host's proxy answers like that while the app behind it restarts, but so does one
    /// overloaded request. A ping tells, one for all the calls that saw it; without an answer the connection
    /// counts as dead, so that they wait for one reconnect.
    async fn ping(&self, live: &Client, shared: &Shared) {
        let seen = Instant::now();
        let mut last = shared.pinged.lock().await;
        if last.is_none_or(|at| at < seen) {
            if live.request("ping", json!({}), PING_TIMEOUT).await.is_err() {
                live.lose("The server does not answer");
            }
            *last = Some(Instant::now());
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        let module = "core/mcp/manager";
        check_plain(module, "compactArgs", |a| compact_args(&a[0]).into());
        check_plain(module, "mcpToolFields", |a| {
            let f = tool_fields(a[0].as_str().unwrap(), &a[1], a.get(2) == Some(&true.into()));
            let mut out = json!({ "deferrable": f.deferrable, "description": f.description });
            if let Some(hint) = f.search_hint {
                out["searchHint"] = hint.into();
            }
            out
        });
    }
}
