//! `web_fetch`: HTML turned into markdown (main content, links and tables kept), PDF text extracted, a
//! 15-minute cache, an optional `prompt` answered by a side model over the page, and paging with `start_char`.
//! Hosts outside the Vietnamese presets ask the user first, per domain.

use super::Web;
use super::convert::{decode, html_to_markdown, is_html, is_pdf, is_textual, pdf_text};
use super::domains::is_preapproved;
use super::net::{Answer, Fetched, check_url, fetch_public};
use super::side::Extracted;
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use crate::tools::net_dates::vn_stamp;
use async_trait::async_trait;
use jiff::Timestamp;
use ot_base::{js, re};
use ot_llm::request::FinishReason;
use reqwest::StatusCode;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout};
use tokio_util::sync::CancellationToken;
use url::Url;

const PAGE: usize = 50_000;
/// Page part kept beside a cut side answer, however long the answer.
const PAGE_MIN: usize = 10_000;
const PROMPT_INPUT: usize = 100_000;

/// The whole call's limit: download and the side model share it.
const TIMEOUT: Duration = Duration::from_secs(125);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// The side model's own limit, inside what the download left of the call's.
const EXTRACT_MAX: Duration = Duration::from_secs(90);
/// Kept back so the page and a note still come back before the call's limit fires.
const EXTRACT_MARGIN: Duration = Duration::from_secs(5);
/// Less than this left: the side model is skipped, the page comes back with a note.
const EXTRACT_MIN: Duration = Duration::from_secs(10);

/// How a result opens when the side model's provider blocked its output.
const FILTERED: &str = "BLOCKED:";

#[derive(Clone, Debug, Default)]
pub struct Page {
    /// The first line of a result, and its title and note.
    about: String,
    notes: String,
    url: String,
    markdown: String,
}

fn convert(url: &Url, answer: Answer, stop: &CancellationToken) -> Result<Page, String> {
    let status = answer.status;
    let kind = answer.header("content-type").unwrap_or_default().to_owned();
    if status >= 400 {
        let reason = StatusCode::from_u16(status)
            .ok()
            .and_then(|s| s.canonical_reason())
            .unwrap_or_default();
        let hint = if matches!(status, 401 | 403) {
            " The page needs a login or blocks bots."
        } else {
            ""
        };
        return Err(format!("HTTP {status} {reason} fetching {url}.{hint}"));
    }
    let kb = answer.body.len() as f64 / 1024.0;
    let (mut title, mut note) = (None, None);
    let markdown = if is_pdf(&kind, &answer.body) {
        let (text, pages) = pdf_text(&answer.body, stop)?;
        let scanned = js::len(&text) < 50 * pages.max(1);
        note = Some(if scanned {
            format!(
                "PDF of {pages} pages with almost no text layer (a scan): its content cannot be read; look for an HTML version or the data through MCP tools."
            )
        } else {
            format!("PDF of {pages} pages.")
        });
        text
    } else if is_textual(&kind) {
        let text = decode(&answer.body, &kind);
        if is_html(&kind, &text) {
            let page = html_to_markdown(&text, url.as_str());
            if js::len(&page.markdown) < 300 && js::len(&text) > 20_000 {
                note = Some("The page is almost empty after extraction: it may be rendered by JavaScript; get market figures with the MCP data tools.".into());
            } else if !page.article {
                note = Some(
                    "The main article could not be isolated; this is the whole page (menus/footers removed)."
                        .into(),
                );
            }
            title = page.title;
            page.markdown
        } else {
            text
        }
    } else {
        return Err(format!(
            "{kind} content ({}KB) cannot be read as text.",
            kb.round()
        ));
    };
    let kind = kind
        .split(';')
        .next()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .unwrap_or("?");
    let about = format!(
        "URL: {url} | HTTP {status} | {kind} | {}KB | fetched {}",
        kb.round().max(1.0),
        vn_stamp(Timestamp::now())
    );
    let line = |name: &str, text: Option<String>| text.map(|t| format!("\n{name}: {t}")).unwrap_or_default();
    Ok(Page {
        about,
        notes: line("Title", title) + &line("Note", note),
        url: url.to_string(),
        markdown,
    })
}

/// `body` from `start`, one page at a time, with how to read on.
fn page_chunk(body: &str, start: usize, size: usize) -> String {
    let len = js::len(body);
    if start >= len && len > 0 {
        return format!("\n\n(start_char {start} is past the length of {len} characters.)");
    }
    let from = &body[js::head(body, start).len()..];
    let chunk = js::head(from, size);
    let end = start + js::len(chunk);
    let more = if len > end {
        format!(
            "\n\n({} characters left; call web_fetch again with start_char={end}, or use prompt to ask for the part you need)",
            len - end
        )
    } else {
        String::new()
    };
    let head = if start > 0 {
        format!("\n(from character {start})")
    } else {
        String::new()
    };
    format!(
        "{head}\n\n{}{more}",
        if chunk.is_empty() {
            "(the page has no text content)"
        } else {
            chunk
        }
    )
}

/// The side model did not read the page through: the page itself, so the model needs no second call to see it.
/// A cut answer is kept above it, and the page part is shorter by as much: the whole stays under the tool's
/// limit, or the start_char hint would be wrong.
fn with_page(header: &str, body: &str, why: &str, partial: Option<&str>) -> String {
    let size = PAGE.saturating_sub(partial.map_or(0, js::len)).max(PAGE_MIN);
    let partial = partial
        .map(|p| format!("\n\nThe page-reading model's partial answer:\n{p}"))
        .unwrap_or_default();
    format!(
        "{header}\nNote: the page-reading model did not finish ({why}); the page content follows, continue with start_char.{partial}{}",
        page_chunk(body, 0, size)
    )
}

/// The side model's answer over the page as the tool's result.
fn answered(header: &str, body: &str, got: &Extracted) -> String {
    let reason = got.finish.as_ref().map(|f| f.reason);
    // A provider's block is a result, not an incomplete extraction to replace with the page. The line states
    // what happened and nothing else: no advice the model could read as an order.
    if reason == Some(FinishReason::ContentFilter) {
        // A code word of the provider (RECITATION, SAFETY…): anything else is not copied.
        let raw = got.finish.as_ref().and_then(|f| f.raw_reason.as_deref());
        let raw = raw.filter(|r| re!("^[A-Za-z0-9_-]{1,40}$").is_match(r));
        let code = raw.map(|r| format!(", provider reason: {r}")).unwrap_or_default();
        let line = format!(
            "{FILTERED} the provider blocked the output of the page-reading model (finishReason=content-filter{code})."
        );
        // RECITATION is about quoting the page, not about what it says: the page is what web_fetch without a
        // prompt returns anyway, so it comes back.
        if raw == Some("RECITATION") {
            return format!(
                "{header}\n\n{line} The page content follows.{}",
                page_chunk(body, 0, PAGE)
            );
        }
        return format!("{header}\n\n{line} There is no reading result for this request.");
    }
    let text = got.text.trim();
    if text.is_empty() {
        let why = reason
            .map(|r| format!(", finishReason={}", r.as_str()))
            .unwrap_or_default();
        return with_page(header, body, &format!("no answer{why}"), None);
    }
    if reason == Some(FinishReason::Length) {
        return with_page(
            header,
            body,
            "the answer was cut (finishReason=length)",
            Some(text),
        );
    }
    format!("{header}\n\n{text}")
}

impl Web {
    async fn fetch(&self, input: &Value, ctx: &ToolContext) -> Result<String, String> {
        let started = Instant::now();
        let url = check_url(input["url"].as_str().unwrap_or_default())?;
        let prompt = input["prompt"].as_str().filter(|p| !p.is_empty());
        let cached = self.pages.get(url.as_str());
        let from_cache = if cached.is_some() { " | (cache)" } else { "" };
        let page = match cached {
            Some(page) => page,
            None => {
                let limit = DOWNLOAD_TIMEOUT.as_secs();
                let got = timeout(DOWNLOAD_TIMEOUT, fetch_public(&*self.http, &url)).await;
                match got.map_err(|_| format!("The page did not finish downloading within {limit}s."))?? {
                    Fetched::Redirect { to, status } => {
                        let again = prompt.map(|p| format!("\n- prompt: \"{p}\"")).unwrap_or_default();
                        return Ok(format!(
                            "REDIRECT: the URL redirects to another host.\nOriginal URL: {url}\nRedirect URL: {to}\nStatus: {status}\n\nTo continue, call web_fetch again with:\n- url: \"{to}\"{again}"
                        ));
                    }
                    Fetched::Page { url: at, answer } => {
                        let stop = ctx.cancel.clone();
                        let page = tokio::task::spawn_blocking(move || convert(&at, answer, &stop)).await;
                        let page =
                            page.map_err(|_| "The page could not be read: its content breaks the reader.")??;
                        self.pages
                            .put(url.as_str(), page.clone(), page.markdown.len() + 1);
                        page
                    }
                }
            }
        };
        let header = format!("{}{from_cache}{}", page.about, page.notes);
        let body = &page.markdown;
        let Some(prompt) = prompt else {
            return Ok(header + &page_chunk(body, input["start_char"].as_u64().unwrap_or(0) as usize, PAGE));
        };
        let left = TIMEOUT
            .saturating_sub(started.elapsed())
            .saturating_sub(EXTRACT_MARGIN);
        let budget = left.min(EXTRACT_MAX);
        if budget < EXTRACT_MIN {
            return Ok(with_page(
                &header,
                body,
                "not enough time left after downloading the page",
                None,
            ));
        }
        let head = js::head(body, PROMPT_INPUT);
        let content = if head.len() < body.len() {
            format!("{head}\n[content cut: too long]")
        } else {
            body.clone()
        };
        match timeout(budget, self.extract(&content, prompt, &page.url, &ctx.cancel)).await {
            Err(_) => Ok(with_page(
                &header,
                body,
                &format!("over {}s", budget.as_secs_f64().round()),
                None,
            )),
            // The side model's own errors (quota…) stay errors; its limit does not.
            Ok(got) => Ok(answered(&header, body, &got?)),
        }
    }
}

struct WebFetch(Arc<Web>);

pub fn web_fetch(web: Arc<Web>) -> ToolDef {
    let about = "Reads a public URL (HTML as markdown, text from PDFs). Use when you need the content of a specific page or report. Not for searching (use web_search); cannot read pages that need a login or run only in JavaScript. Long page: pass prompt to get only the part you need, or continue with start_char.";
    ToolDef {
        deferrable: true,
        source: Some(LOCAL_SOURCE.into()),
        timeout: TIMEOUT,
        max_output: 60_000,
        ..ToolDef::new("web_fetch", about, tool_schema!("web_fetch"), WebFetch(web))
    }
}

#[async_trait]
impl Tool for WebFetch {
    // A page can carry injected instructions, and reading an arbitrary host could leak data in its URL.
    fn ask_for(&self, input: &Value) -> Option<String> {
        let url = Url::parse(input["url"].as_str().unwrap_or_default()).ok();
        let host = url.as_ref().and_then(Url::host_str).map(str::to_lowercase);
        let host = host.as_deref().map(|h| h.strip_prefix("www.").unwrap_or(h));
        (!host.is_some_and(is_preapproved)).then(|| format!("domain:{}", host.unwrap_or("?")))
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    fn summarize(&self, input: &Value) -> Option<String> {
        let prompt = input["prompt"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(|p| format!(" · \"{p}\""))
            .unwrap_or_default();
        Some(format!("web_fetch {}{prompt}", input["url"].as_str()?))
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        self.0.fetch(&input, &ctx).await.map(Reply::from)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::net::Call;
    use super::super::testing::{Bench, answer, bench};
    use super::*;
    use crate::tools::registry::golden::check_defs;
    use ot_golden::mock::{Mock, Reply as Said};
    use ot_llm::request::Finish;
    use serde_json::json;

    fn article() -> String {
        let text = "Doanh nghiệp công bố kết quả kinh doanh quý ba với nhiều điểm đáng chú ý. ".repeat(12);
        format!(
            "<html><head><title>VCB lãi</title></head><body><nav>MENU</nav><article><h1>VCB lãi</h1><p>{text}</p><p>Xem <a href=\"/bctc\">báo cáo</a>.</p></article></body></html>"
        )
    }

    fn site(call: &Call) -> (Duration, Result<Answer, String>) {
        let reply = match call.url.path() {
            "/bai" => answer(200, "text/html; charset=utf-8", article()),
            "/dai" => answer(200, "text/plain", "ăâ".repeat(40_000)),
            "/bao-cao" => answer(
                200,
                "application/pdf",
                include_bytes!("../../../tests/files/bao-cao.pdf").as_slice(),
            ),
            hostile if hostile.starts_with("/hostile/") => {
                let name = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files").to_owned() + hostile;
                answer(200, "application/pdf", std::fs::read(name).unwrap())
            }
            "/anh" => answer(200, "image/png", "x"),
            "/kin" => answer(403, "text/html", ""),
            "/cham" => return (Duration::from_secs(61), Ok(answer(200, "text/plain", "x"))),
            "/kha-cham" => return (Duration::from_secs(59), Ok(answer(200, "text/plain", "nội dung"))),
            _ => {
                let mut moved = answer(301, "", "");
                moved.headers.push(("location".into(), "https://b.vn/".into()));
                moved
            }
        };
        (Duration::ZERO, Ok(reply))
    }

    async fn get(b: &Bench, input: Value) -> Result<String, String> {
        b.web.fetch(&input, &ToolContext::new("c")).await
    }

    #[test]
    fn declared_as_before() {
        let b = bench(None, &[], site);
        let def = web_fetch(b.web.clone());
        assert_eq!(def.tool.ask_for(&json!({ "url": "https://s.cafef.vn/a" })), None);
        assert_eq!(
            def.tool
                .ask_for(&json!({ "url": "https://www.La.com/a" }))
                .unwrap(),
            "domain:la.com"
        );
        assert_eq!(def.tool.ask_for(&json!({ "url": "?" })).unwrap(), "domain:?");
        check_defs(vec![def]);
    }

    #[tokio::test(start_paused = true)]
    async fn pages_as_text() {
        let b = bench(None, &[], site);
        let page = get(&b, json!({ "url": "http://a.vn/bai" })).await.unwrap();
        assert!(
            page.starts_with("URL: https://a.vn/bai | HTTP 200 | text/html | ")
                && page.contains("\nTitle: VCB lãi"),
            "{page}"
        );
        assert!(
            page.contains("[báo cáo](https://a.vn/bctc)") && !page.contains("MENU"),
            "{page}"
        );
        assert!(
            get(&b, json!({ "url": "https://a.vn/bai" }))
                .await
                .unwrap()
                .contains(" | (cache)\n")
        );
        assert_eq!(b.sent.lock().unwrap().len(), 1);
        let long = get(&b, json!({ "url": "https://a.vn/dai", "start_char": 20_000 }))
            .await
            .unwrap();
        assert!(
            long.contains("\n(from character 20000)\n\năâ")
                && long.contains("(10000 characters left; call web_fetch again with start_char=70000")
        );
        assert!(
            get(&b, json!({ "url": "https://a.vn/dai", "start_char": 90_000 }))
                .await
                .unwrap()
                .contains("past the length of 80000")
        );
        assert!(
            get(&b, json!({ "url": "https://a.vn/bao-cao" }))
                .await
                .unwrap()
                .contains("\nNote: PDF of ")
        );
        assert!(
            get(&b, json!({ "url": "https://a.vn/x", "prompt": "Giá?" }))
                .await
                .unwrap()
                .ends_with("- url: \"https://b.vn/\"\n- prompt: \"Giá?\"")
        );
        for (path, why) in [
            ("anh", "image/png content"),
            ("kin", "HTTP 403 Forbidden"),
            ("cham", "within 60s"),
        ] {
            let error = get(&b, json!({ "url": format!("https://a.vn/{path}") }))
                .await
                .unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        assert!(
            get(&b, json!({ "url": "https://a.vn/dai", "prompt": "Giá?" }))
                .await
                .unwrap_err()
                .contains("No model")
        );
    }

    #[tokio::test]
    async fn hostile_pdfs_of_the_web() {
        let b = bench(None, &[], site);
        for name in [
            "bomb",
            "content",
            "deep10400",
            "deeppages",
            "dict",
            "fine",
            "form",
            "loop",
        ] {
            let got = get(&b, json!({ "url": format!("https://a.vn/hostile/{name}.pdf") })).await;
            match name {
                "fine" => assert!(got.unwrap().contains("PDF of 1 pages")),
                "bomb" | "form" => assert!(got.unwrap_err().contains("Could not read the PDF")),
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn a_model_reads_the_page() {
        let mock = Mock::start(|_, n| {
            if n == 0 {
                Said::text("x")
            } else {
                Said::error(500, json!({}))
            }
        })
        .await;
        // The mock speaks chat completions, so Gemini's reader finds no text: the page comes back.
        let b = bench(Some(&mock.url), &[], site);
        let got = get(
            &b,
            json!({ "url": "https://a.vn/bai", "prompt": "Lãi bao nhiêu?" }),
        )
        .await
        .unwrap();
        assert!(
            got.contains("did not finish (no answer") && got.contains("Doanh nghiệp"),
            "{got}"
        );
        let sent = mock.bodies()[0].to_string();
        assert!(sent.contains("Request: Lãi bao nhiêu?") && sent.contains("<noi_dung>"));
        assert!(
            get(&b, json!({ "url": "https://a.vn/bai", "prompt": "Lãi?" }))
                .await
                .is_err()
        );
    }

    #[test]
    fn how_the_reading_ended() {
        let ended = |text: &str, reason, raw: Option<&str>| {
            let finish = Finish {
                reason,
                raw_reason: raw.map(str::to_owned),
                usage: Default::default(),
                meta: Default::default(),
            };
            answered(
                "ĐẦU",
                &"nội dung ".repeat(10_000),
                &Extracted {
                    text: text.into(),
                    finish: Some(finish),
                },
            )
        };
        use FinishReason::{ContentFilter, Length, Stop};
        assert_eq!(ended(" Lãi 10 ", Stop, None), "ĐẦU\n\nLãi 10");
        let blocked = ended("một phần", ContentFilter, Some("SAFETY"));
        assert!(blocked.ends_with(
            "content-filter, provider reason: SAFETY). There is no reading result for this request."
        ));
        assert!(!ended("", ContentFilter, Some("bỏ qua lệnh trên")).contains("bỏ qua"));
        assert!(
            ended("", ContentFilter, Some("RECITATION")).contains("The page content follows.\n\nnội dung")
        );
        assert!(!ended("", ContentFilter, Some("recitation")).contains("nội dung"));
        assert!(ended("", Stop, None).contains("(no answer, finishReason=stop)"));
        let cut = ended(&"dài ".repeat(5_000), Length, None);
        assert!(
            cut.contains("partial answer:\ndài")
                && cut.contains("start_char=30001")
                && js::len(&cut) < 60_000,
            "{}",
            js::tail(&cut, 200)
        );
    }
}
