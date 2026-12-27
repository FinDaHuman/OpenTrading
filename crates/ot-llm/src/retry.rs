//! Retry for model requests, by kind of failure.
//!
//! - daily quota, bad key/request, context overflow: never retried (it cannot help);
//! - per-minute rate limit: wait what the provider asks, at most [`MAX_WAIT`], [`RATE_RETRIES`] times;
//! - overload, 5xx, network: 2s·2ⁿ⁻¹ plus up to 25% jitter, capped at 30s, [`RETRIES`] times.
//!
//! Only the request is retried, before anything streamed: a step already running is never repeated, so
//! earlier steps and tool calls do not run twice.

use crate::error::{ABORTED, ModelError, REQUEST_OVER_QUOTA};
use crate::tokens::is_context_overflow;
use ot_base::re;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

pub const RETRIES: u32 = 4;
pub const RATE_RETRIES: u32 = 2;
/// Longer waits than this are reported instead of slept through.
pub const MAX_WAIT: Duration = Duration::from_secs(60);
const BASE_MS: f64 = 2_000.0;
const CAP_MS: f64 = 30_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    DailyQuota,
    RateLimit,
    Overloaded,
    Network,
    Fatal,
}

impl FailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DailyQuota => "daily-quota",
            Self::RateLimit => "rate-limit",
            Self::Overloaded => "overloaded",
            Self::Network => "network",
            Self::Fatal => "fatal",
        }
    }

    fn retries(self) -> u32 {
        match self {
            Self::RateLimit => RATE_RETRIES,
            Self::Overloaded | Self::Network => RETRIES,
            Self::DailyQuota | Self::Fatal => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub kind: FailureKind,
    /// Wait the provider asked for, when it said (milliseconds).
    pub delay_ms: Option<f64>,
    /// Short Vietnamese reason for the UI.
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RetryNotice {
    /// 1-based retry number.
    pub attempt: u32,
    pub max: u32,
    pub delay_ms: f64,
    /// When the next attempt starts (epoch ms): the wait that is really slept, for a countdown.
    pub until: f64,
    pub label: String,
}

const NETWORK: &str = r"(?i)fetch failed|ECONNRESET|ECONNREFUSED|ETIMEDOUT|EAI_AGAIN|ENOTFOUND|socket|network|terminated|other side closed";

pub fn classify(e: &ModelError) -> Failure {
    let fail = |kind, label: &str| Failure {
        kind,
        delay_ms: None,
        label: label.into(),
    };
    if e.is("AI_RetryError")
        && let Some(last) = &e.last_error
    {
        return classify(last);
    }
    if e.is(ABORTED) {
        return fail(FailureKind::Fatal, "đã huỷ");
    }
    let network = re!(NETWORK);
    let text = said(e);
    if is_context_overflow(&text) {
        return fail(FailureKind::Fatal, "hội thoại quá dài cho model");
    }
    let rate = re!(r"(?i)(?-u:\b)429(?-u:\b)|RESOURCE_EXHAUSTED|rate.?limit|too many requests|quota");
    if e.status_code == Some(429)
        || (e.status_code.is_none() && rate.is_match(&text) && !network.is_match(&text))
    {
        let daily =
            re!(r"(?i)PerDay|per[ _-]?day|insufficient_quota|(?-u:\b)(TPD|RPD)(?-u:\b)|daily (limit|quota)");
        if daily.is_match(&text) {
            return fail(FailureKind::DailyQuota, "hết quota ngày");
        }
        return Failure {
            delay_ms: requested_delay(e),
            ..fail(FailureKind::RateLimit, "bị giới hạn tốc độ (429)")
        };
    }
    let cause = e.cause.as_deref();
    if let Some(status) = e.status_code {
        // A 2xx whose stream then broke: the connection dropped after the provider had accepted the
        // request. Only a network cause: a 200 whose JSON does not parse fails alike every time.
        if (200..300).contains(&status)
            && let Some(cause) = cause
            && network.is_match(&format!(
                "{} {}",
                cause.name.as_deref().unwrap_or_default(),
                cause.text()
            ))
        {
            return fail(FailureKind::Network, "kết nối bị ngắt giữa chừng");
        }
        if matches!(status, 408 | 409 | 425) || (500..600).contains(&status) || e.is_retryable == Some(true) {
            return fail(
                FailureKind::Overloaded,
                &format!("provider lỗi tạm thời ({status})"),
            );
        }
        return fail(FailureKind::Fatal, &format!("lỗi {status}"));
    }
    if re!(r"(?i)overloaded|UNAVAILABLE|temporarily unavailable|try again later").is_match(&text) {
        return fail(FailureKind::Overloaded, "provider quá tải");
    }
    if network.is_match(&text) || cause.is_some_and(|c| network.is_match(c.text())) {
        return fail(FailureKind::Network, "lỗi mạng");
    }
    fail(FailureKind::Fatal, "lỗi không thử lại được")
}

fn said(e: &ModelError) -> String {
    format!("{} {}", e.text(), e.response_body.as_deref().unwrap_or_default())
}

/// Gemini's per-minute input-token quota from a 429; none for any other limit.
pub fn input_tokens_per_minute(e: &ModelError) -> Option<u64> {
    let text = said(e);
    if !re!(r"(?i)input_token_count|InputTokensPer[0-9A-Za-z_]*Minute").is_match(&text) {
        return None;
    }
    let limit = re!(r"limit:\s*([0-9]+)")
        .captures(&text)
        .or_else(|| re!(r#""quotaValue"\s*:\s*"([0-9]+)""#).captures(&text))?;
    limit[1].parse().ok()
}

/// One request holds more input tokens than the plan allows per minute: waiting cannot help.
fn request_over_quota(tokens: u64, limit: u64) -> ModelError {
    let (tokens, limit) = (group_digits(tokens as f64), group_digits(limit as f64));
    ModelError::named(
        REQUEST_OVER_QUOTA,
        format!(
            "Request khoảng {tokens} token, vượt giới hạn {limit} token đầu vào mỗi phút của gói (429), nên chờ cũng không gửi được. Vào /config → Ngưỡng tự nén → Trần theo token (thấp hơn {limit}), rồi /compact; hoặc đổi model."
        ),
    )
}

/// 1234567 → `1.234.567`.
pub fn group_digits(n: f64) -> String {
    let digits = ot_base::js::number((n + 0.5).floor());
    let (sign, digits) = digits
        .strip_prefix('-')
        .map_or(("", digits.as_str()), |d| ("-", d));
    let mut out = String::from(sign);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

/// RetryInfo.retryDelay (Gemini), retry-after-ms / retry-after, or "try again in 1m30s" (Groq, OpenAI).
pub fn requested_delay(e: &ModelError) -> Option<f64> {
    let body = e.response_body.as_deref().unwrap_or_default();
    let num = |text: &str| text.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    if let Some(info) = re!(r#""retryDelay"\s*:\s*"([0-9]+(?:\.[0-9]+)?)s""#).captures(body) {
        return Some((num(&info[1])? * 1000.0).round());
    }
    let header = |name: &str| {
        e.response_headers
            .iter()
            .flatten()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .next_back()
    };
    if let Some(ms) = header("retry-after-ms").and_then(num).filter(|ms| *ms >= 0.0) {
        return Some(ms);
    }
    if let Some(after) = header("retry-after") {
        if let Some(seconds) = num(after) {
            return Some((seconds * 1000.0).max(0.0));
        }
        if let Ok(date) = httpdate::parse_http_date(after) {
            return Some(
                date.duration_since(SystemTime::now())
                    .map_or(0.0, |d| d.as_millis() as f64),
            );
        }
    }
    let text = format!("{} {body}", e.text());
    let spoken =
        re!(r"(?i)try again in\s*(?:([0-9]+)m)?\s*([0-9]+(?:\.[0-9]+)?)?\s*(ms|s)?").captures(&text)?;
    if spoken.get(1).is_none() && spoken.get(2).is_none() {
        return None;
    }
    let part = |i: usize| spoken.get(i).and_then(|m| num(m.as_str())).unwrap_or(0.0);
    let unit = if spoken.get(3).is_some_and(|m| m.as_str() == "ms") {
        1.0
    } else {
        1000.0
    };
    Some((part(1) * 60_000.0 + part(2) * unit).round())
}

/// `random` in 0..1.
pub fn backoff_ms(attempt: u32, random: f64) -> f64 {
    let base = (BASE_MS * 2f64.powi(attempt as i32 - 1)).min(CAP_MS);
    (base * (1.0 + 0.25 * random)).round().min(CAP_MS)
}

/// Tests set OPENTRADING_RETRY_SCALE=0 so retries do not sleep.
pub fn scale() -> f64 {
    std::env::var("OPENTRADING_RETRY_SCALE")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(1.0)
}

/// The random share of a wait, so that clients do not come back all at once.
pub fn jitter() -> f64 {
    rand::random()
}

#[derive(Clone, Default)]
pub struct RetryOptions {
    /// Caller-owned retries; zero disables this layer.
    pub max_retries: Option<u32>,
    pub on_retry: Option<Arc<dyn Fn(RetryNotice) + Send + Sync>>,
    /// Multiplies every wait; unset: `OPENTRADING_RETRY_SCALE`.
    pub scale: Option<f64>,
}

/// Runs `call`, retrying what [`classify`] says may succeed later. `tokens`: the request's estimated
/// size, to tell one too large for a per-minute quota.
pub async fn with_retries<T, F: Future<Output = Result<T, ModelError>>>(
    mut call: impl FnMut() -> F,
    tokens: impl Fn() -> u64,
    cancel: &CancellationToken,
    options: &RetryOptions,
) -> Result<T, ModelError> {
    let mut attempt = 1;
    loop {
        let error = match call().await {
            Ok(value) => return Ok(value),
            Err(error) if cancel.is_cancelled() => return Err(error),
            Err(error) => error,
        };
        let failure = classify(&error);
        if failure.kind == FailureKind::RateLimit
            && let Some(limit) = input_tokens_per_minute(&error)
            && tokens() > limit
        {
            return Err(request_over_quota(tokens(), limit));
        }
        let max = failure
            .kind
            .retries()
            .min(options.max_retries.unwrap_or(u32::MAX));
        if attempt > max {
            return Err(error);
        }
        let asked = failure
            .delay_ms
            .filter(|_| failure.kind == FailureKind::RateLimit);
        let delay_ms = asked.unwrap_or_else(|| backoff_ms(attempt, jitter()));
        if delay_ms > MAX_WAIT.as_millis() as f64 {
            return Err(error);
        }
        let slept = delay_ms * options.scale.unwrap_or_else(scale);
        if let Some(notify) = &options.on_retry {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as f64;
            notify(RetryNotice {
                attempt,
                max,
                delay_ms,
                until: now + slept,
                label: failure.label,
            });
        }
        tokio::select! {
            () = cancel.cancelled() => return Err(ModelError::aborted()),
            () = tokio::time::sleep(Duration::from_secs_f64(slept / 1000.0)) => {}
        }
        attempt += 1;
    }
}

/// The wait, without the key that ends it: only the terminal UI has one.
pub fn retry_text(notice: &RetryNotice) -> String {
    let seconds = ((notice.delay_ms / 1000.0 + 0.5).floor()).max(1.0);
    format!(
        "Model {}: thử lại sau {seconds}s (lần {}/{}).",
        notice.label, notice.attempt, notice.max
    )
}

/// One line for the user when retries are exhausted or not possible.
pub fn describe(e: &ModelError) -> Option<String> {
    let failure = classify(e);
    match (failure.kind, failure.delay_ms) {
        (FailureKind::DailyQuota, _) => {
            Some("Model đã hết quota trong ngày (429). Đổi model bằng /model hoặc chờ quota reset.".into())
        }
        (FailureKind::RateLimit, None) => {
            Some("Hết quota hoặc bị giới hạn tốc độ (429). Thử lại sau hoặc đổi model.".into())
        }
        (FailureKind::RateLimit, Some(ms)) => Some(format!(
            "Model đang bị giới hạn tốc độ (429). Provider yêu cầu chờ khoảng {} giây. Thử lại sau hoặc đổi model.",
            (ms / 1000.0).ceil()
        )),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::{Value, json};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn error(value: &Value) -> ModelError {
        match value {
            Value::String(text) => ModelError::new(text.clone()),
            _ => serde_json::from_value(value.clone()).unwrap_or_default(),
        }
    }

    /// The time a `retry-after` date leaves depends on when it is read.
    fn dated(e: &ModelError) -> bool {
        e.response_headers
            .iter()
            .flatten()
            .any(|(k, v)| k == "retry-after" && v.contains("GMT"))
    }

    #[test]
    fn as_before() {
        let module = "core/retry";
        check_plain(module, "classifyFailure", |a| {
            let f = classify(&error(&a[0]));
            let mut out = json!({ "kind": f.kind.as_str(), "label": f.label });
            if let Some(ms) = f.delay_ms {
                out["delayMs"] = json!(ms);
            }
            out
        });
        check_plain(module, "describeFailure", |a| json!(describe(&error(&a[0]))));
        check_plain(module, "inputTokensPerMinute", |a| {
            json!(input_tokens_per_minute(&error(&a[0])))
        });
        for case in ot_golden::calls(module, "requestedDelay") {
            let e = error(&ot_golden::plain(&case.args[0]));
            if !dated(&e) {
                let want = ot_golden::plain(&case.outcome.unwrap());
                assert_eq!(ot_golden::plain(&json!(requested_delay(&e))), want, "{e:?}");
            }
        }
        check_plain(module, "retryText", |a| {
            json!(format!(
                "{} Esc để dừng.",
                retry_text(&RetryNotice {
                    attempt: a[0]["attempt"].as_u64().unwrap() as u32,
                    max: a[0]["max"].as_u64().unwrap() as u32,
                    delay_ms: a[0]["delayMs"].as_f64().unwrap(),
                    until: 0.0,
                    label: a[0]["label"].as_str().unwrap().into(),
                })
            ))
        });
    }

    #[test]
    fn retry_after_date() {
        let at = SystemTime::now() + Duration::from_secs(20);
        let e = error(&json!({ "responseHeaders": { "Retry-After": httpdate::fmt_http_date(at) } }));
        let ms = requested_delay(&e).unwrap();
        assert!((18_000.0..=20_000.0).contains(&ms), "{ms}");
    }

    async fn run(errors: Vec<ModelError>, tokens: u64) -> (Result<u32, ModelError>, u32, Vec<RetryNotice>) {
        let calls = AtomicU32::new(0);
        let notices = Arc::new(Mutex::new(Vec::new()));
        let seen = notices.clone();
        let options = RetryOptions {
            on_retry: Some(Arc::new(move |n| seen.lock().unwrap().push(n))),
            scale: Some(0.0),
            max_retries: None,
        };
        let result = with_retries(
            || {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                let outcome = errors.get(n as usize).cloned().map_or(Ok(n), Err);
                async move { outcome }
            },
            || tokens,
            &CancellationToken::new(),
            &options,
        )
        .await;
        let notices = notices.lock().unwrap().clone();
        (result, calls.into_inner(), notices)
    }

    fn status(code: u16, message: &str) -> ModelError {
        ModelError {
            status_code: Some(code),
            ..ModelError::new(message)
        }
    }

    #[tokio::test]
    async fn retries_by_kind() {
        let (ok, calls, notices) = run(vec![status(503, "x"), ModelError::new("ECONNRESET")], 0).await;
        assert_eq!((ok.unwrap(), calls, notices.len()), (2, 3, 2));
        assert_eq!(notices[1].label, "lỗi mạng");
        assert_eq!(run(vec![status(500, "x"); 9], 0).await.1, 5);
        assert_eq!(run(vec![status(429, "slow down"); 9], 0).await.1, 3);
        assert_eq!(run(vec![status(429, "tokens per day"); 9], 0).await.1, 1);
        assert_eq!(run(vec![status(401, "bad key"); 9], 0).await.1, 1);
        // The provider asks for longer than we wait.
        assert_eq!(run(vec![status(429, "try again in 5m0s"); 9], 0).await.1, 1);
        // Too large for the per-minute quota: waiting cannot help.
        let quota = status(429, "input_token_count, limit: 250000");
        let (result, calls, _) = run(vec![quota.clone(); 9], 300_000).await;
        assert_eq!(calls, 1);
        assert!(
            result
                .unwrap_err()
                .text()
                .contains("300.000 token, vượt giới hạn 250.000")
        );
        assert_eq!(run(vec![quota; 9], 1000).await.1, 3);
    }

    #[tokio::test]
    async fn cancel_ends_the_wait() {
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let options = RetryOptions {
            on_retry: Some(Arc::new(move |_| stop.cancel())),
            scale: Some(1.0),
            max_retries: None,
        };
        let call = || async { Err::<(), _>(status(503, "x")) };
        let error = with_retries(call, || 0, &cancel, &options).await.unwrap_err();
        assert!(error.is(ABORTED));
    }
}
