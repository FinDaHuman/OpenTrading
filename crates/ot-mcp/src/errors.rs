//! What went wrong with a server, and the two ways to say it: a line for the user, and one for the model. A
//! server's error can be a whole HTML page (a proxy in front of it), a stack trace or paragraphs of prose; the
//! model needs one short line plus the codes it acts on to decide whether to try again.

use ot_base::{js, re};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Error {
    /// The server answered with an HTTP error.
    #[error("Error POSTing to endpoint: {body}")]
    Http { status: u16, body: String },
    /// A JSON-RPC error: the server answering, whatever its text says.
    #[error("MCP error {code}: {message}")]
    Rpc { code: i64, message: String },
    /// Our own time limit.
    #[error("MCP error -32001: Request timed out")]
    Timeout,
    /// The connection could not be made or broke. `unreachable`: nothing listens there.
    #[error("{text}")]
    Lost { text: String, unreachable: bool },
    /// The program could not be started.
    #[error("{0}")]
    Spawn(String),
    #[error("Server cần đăng nhập OAuth.")]
    NeedsAuth,
    #[error("Cancelled.")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn lost(text: impl Into<String>) -> Self {
        Self::Lost {
            text: text.into(),
            unreachable: false,
        }
    }

    /// Without the URL: a query can hold a key.
    pub(crate) fn network(error: reqwest::Error) -> Self {
        let error = error.without_url();
        let mut text = format!("network error: {error}");
        let mut source = std::error::Error::source(&error);
        while let Some(inner) = source {
            text = format!("{text}: {inner}");
            source = inner.source();
        }
        Self::Lost {
            text,
            unreachable: error.is_connect(),
        }
    }

    pub fn status(&self) -> Option<u16> {
        if let Self::Http { status, .. } = self {
            Some(*status)
        } else {
            None
        }
    }

    pub fn is_auth(&self) -> bool {
        matches!(self, Self::NeedsAuth) || matches!(self.status(), Some(401 | 403)) && !self.is_guard()
    }

    /// The page of a host's guard ("Just a moment…"), not an answer of the server: no sign-in helps.
    pub fn is_guard(&self) -> bool {
        re!("(?i)<title>\\s*just a moment|challenge-platform").is_match(self.body())
    }

    /// The server is gone: it did not answer at all.
    pub fn is_lost(&self) -> bool {
        matches!(self, Self::Lost { .. })
    }

    fn body(&self) -> &str {
        if let Self::Http { body, .. } = self {
            body
        } else {
            ""
        }
    }

    /// A 429 for the day's quota: no retry helps before it resets.
    pub fn is_quota(&self) -> bool {
        self.status() == Some(429) && re!(r#""error"\s*:\s*"quota_exceeded""#).is_match(self.body())
    }

    /// How long a 429 or 503 asks us to wait, from its body (`{"error":"rate_limited","retry_after":12}`).
    pub fn retry_after(&self) -> Option<std::time::Duration> {
        self.status().filter(|s| matches!(s, 429 | 503))?;
        let seconds = re!(r#""retry_after"\s*:\s*([0-9]+(?:\.[0-9]+)?)"#).captures(self.body())?[1]
            .parse()
            .ok()?;
        std::time::Duration::try_from_secs_f64(seconds).ok()
    }

    /// The network failed or the server is overloaded or restarting: worth another try. Our own time limits
    /// are not here: trying again would only double the wait.
    pub fn is_passing(&self) -> bool {
        match self {
            Self::Lost { .. } => true,
            Self::Http { status, .. } => {
                matches!(status, 408 | 429 | 500 | 502 | 503 | 504) && !self.is_quota()
            }
            _ => false,
        }
    }
}

const MAX_USER: usize = 1000;
/// Longest error text the model reads; the codes are kept even when the text is cut.
pub const MAX_MODEL: usize = 300;

/// Where an HTML page starts, and its title.
fn html(text: &str) -> Option<(usize, Option<String>)> {
    let at = re!(r"(?i)<!doctype html|<html[\s>]").find(text)?.start();
    let title = re!("(?i)<title[^>]*>([^<]*)</title>")
        .captures(text)
        .map(|m| m[1].trim().to_owned());
    Some((at, title.filter(|t| !t.is_empty())))
}

/// One bounded line for the user: an HTML page is what precedes it plus its title.
pub fn clean(text: &str) -> String {
    let out = match html(text) {
        Some((at, title)) => {
            let title = title.map(|t| format!(" \"{t}\"")).unwrap_or_default();
            format!("{} [trang HTML{title}]", text[..at].trim())
        }
        None => text.to_owned(),
    };
    let out = re!(r"\s+").replace_all(&out, " ").trim().to_owned();
    if js::len(&out) > MAX_USER {
        format!("{}…", js::head(&out, MAX_USER))
    } else {
        out
    }
}

/// Envelope fields worth keeping, in the order they are shown.
const FIELDS: [&str; 7] = [
    "error_code",
    "error",
    "reason",
    "status",
    "retryable",
    "retry_after",
    "retry_after_s",
];

/// `"key": "short value"`, `"key": 12` or `true`, as JSON or JSON-like text writes it.
fn field(text: &str, key: &str) -> Option<String> {
    let all = re!(r#""([a-z_]+)"\s*:\s*(?:"([^"\\\n]{1,60})"|(-?[0-9]+(?:\.[0-9]+)?|true|false)(?-u:\b))"#);
    let found = all.captures_iter(text).find(|m| &m[1] == key)?;
    found.get(2).or(found.get(3)).map(|v| v.as_str().to_owned())
}

/// The codes a raw error carries, found before any cutting so none is lost.
fn codes(raw: &str, status: Option<u16>) -> Vec<String> {
    let http = status.map(|s| s.to_string()).or_else(|| {
        re!(r"(?-u:\b)HTTP ([0-9]{3})(?-u:\b)")
            .captures(raw)
            .map(|m| m[1].to_owned())
    });
    let mut out: Vec<String> = http.iter().map(|h| format!("HTTP {h}")).collect();
    out.extend(
        re!(r"(?-u:\b)MCP error (-?[0-9]+):")
            .captures(raw)
            .map(|m| format!("code {}", &m[1])),
    );
    for key in FIELDS {
        if let Some(value) = field(raw, key).filter(|v| key != "status" || http.as_ref() != Some(v)) {
            out.push(format!("{key}={value}"));
        }
    }
    out
}

/// Drops the stack frames of JavaScript (`    at f (file:1:2)`) and Python (`Traceback …`, `  File "…"`).
fn without_stacks(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut frame = false;
    for line in text.lines() {
        if re!(r"^\s+at\s+\S").is_match(line)
            || re!(r"^\s*Traceback \(most recent call last\)").is_match(line)
        {
            continue;
        }
        if re!(r#"^\s+File ""#).is_match(line) {
            frame = true;
            continue;
        }
        // The source line Python prints under each `File` line.
        if frame && re!(r"^\s{4,}\S").is_match(line) {
            continue;
        }
        frame = false;
        out.push(line);
    }
    out.join("\n")
}

/// A JSON error body reads better as its message than as JSON.
fn message_of(text: &str) -> Option<String> {
    let parsed: Value = ot_base::js::parse(text.trim()).ok()?;
    parsed.as_object()?;
    let text = |v: &Value| v.as_str().filter(|t| !t.trim().is_empty()).map(str::to_owned);
    ["message", "detail", "error_description", "error"]
        .iter()
        .find_map(|key| text(&parsed[*key]).or_else(|| text(&parsed[*key]["message"])))
}

/// One short English line for the model, cut to `max` characters with the codes after the cut
/// (`… [HTTP 502, reason=upstream_down]`).
pub fn for_model(raw: &str, status: Option<u16>, max: usize) -> String {
    let codes = codes(raw, status);
    let body = match html(raw) {
        Some((at, title)) => {
            let title = title
                .map(|t| format!(" \"{}\"", re!(r"\s+").replace_all(&t, " ")))
                .unwrap_or_default();
            format!("{} [HTML error page{title}]", raw[..at].trim())
        }
        None => raw.to_owned(),
    };
    let body = without_stacks(&re!(r"^MCP error -?[0-9]+:\s*").replace(&body, ""));
    let body = message_of(&body).unwrap_or(body);
    let body = re!(r"(?-u:\b)MCP error -?[0-9]+:\s*").replace_all(&body, "");
    let body = re!("<[^>]{1,200}>").replace_all(&body, " ");
    let mut body = re!(r"\s+").replace_all(&body, " ").trim().to_owned();
    if body.is_empty() {
        body = "the server reported an error without a message".into();
    }
    // Codes take at most half the room, so a server listing many fields still leaves a reason.
    let mut tag = if codes.is_empty() {
        String::new()
    } else {
        format!(" [{}]", codes.join(", "))
    };
    if js::len(&tag) > max / 2 {
        tag = format!("{}…]", js::head(&tag, max / 2 - 2));
    }
    let room = max - js::len(&tag);
    if js::len(&body) > room {
        body = format!("{}…", js::head(&body, room - 1).trim_end());
    }
    body + &tag
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        check_plain("core/mcp/errors", "modelErrorText", |a| {
            let options = a.get(1).cloned().unwrap_or_default();
            let max = options["max"].as_u64().map_or(MAX_MODEL, |n| n as usize);
            for_model(
                a[0].as_str().unwrap(),
                options["status"].as_u64().map(|s| s as u16),
                max,
            )
            .into()
        });
        check_plain("core/mcp/manager", "cleanErrorText", |a| {
            clean(a[0].as_str().unwrap()).into()
        });
    }

    #[test]
    fn which_errors_pass() {
        let http = |status, body: &str| Error::Http {
            status,
            body: body.into(),
        };
        let limited = http(429, "{\"error\":\"rate_limited\",\"retry_after\":1.5}");
        assert!(limited.is_passing() && limited.retry_after().unwrap().as_millis() == 1500);
        assert!(!http(429, "{\"error\": \"quota_exceeded\"}").is_passing() && !Error::Timeout.is_passing());
        assert!(http(403, "").is_auth() && http(502, "{\"retry_after\":3}").retry_after().is_none());
        // A tool's own words about a network are not our network.
        assert!(
            !Error::Rpc {
                code: 1,
                message: "ECONNRESET".into()
            }
            .is_passing()
        );
    }
}
