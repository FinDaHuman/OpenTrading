//! `web_search`: the provider's own search first (Gemini grounding, Anthropic, OpenAI) in a side call, then
//! keyed APIs (Exa, Parallel, Tavily, Brave), then the hosted servers when turned on, then DuckDuckGo's page.
//! Results are numbered with domain and date, and end with a reminder to cite.

use super::Web;
use super::domains::{PRESETS, clean_domains, host_matches};
use super::hosted::{Hosted, hosted_search};
use super::net::{BROWSER, Call, Http};
use crate::prompt::assemble::LOCAL_SOURCE;
use crate::tool_schema;
use crate::tools::def::{Reply, Tool, ToolContext, ToolDef};
use crate::tools::net_dates::vn_day;
use async_trait::async_trait;
use jiff::Timestamp;
use ot_base::config::Config;
use ot_base::{js, re};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout, timeout_at};
use url::Url;

const TIMEOUT: Duration = Duration::from_secs(45);
/// The provider's search has its own budget: a slow one must leave time for the fallbacks.
const NATIVE_TIMEOUT: Duration = Duration::from_secs(15);
const HOSTED_TIMEOUT: Duration = Duration::from_secs(25);
/// Kept for DuckDuckGo after the hosted servers.
const DUCKDUCKGO_RESERVE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hit {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub query: String,
    pub n: u64,
    pub allowed: Vec<String>,
    pub blocked: Vec<String>,
    /// Results published on or after this day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// The window asked for, for backends that take a number of days or a bucket.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days: Option<u64>,
}

#[derive(Deserialize)]
struct Input {
    query: String,
    #[serde(default)]
    allowed_domains: Vec<String>,
    #[serde(default)]
    blocked_domains: Vec<String>,
    preset: Option<String>,
    recency_days: Option<u64>,
    num_results: Option<u64>,
}

fn host_of(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    let host = url.host_str()?;
    Some(host.strip_prefix("www.").unwrap_or(host).to_owned())
}

/// A window in days as the coarse buckets DuckDuckGo and Brave take, rounded up.
fn freshness(days: Option<u64>) -> Option<&'static str> {
    match days? {
        1 => Some("d"),
        2..=7 => Some("w"),
        8..=31 => Some("m"),
        32..=366 => Some("y"),
        _ => None,
    }
}

impl Plan {
    fn new(input: Input, now: Timestamp) -> Result<Self, String> {
        if !input.allowed_domains.is_empty() && !input.blocked_domains.is_empty() {
            return Err("Do not pass allowed_domains and blocked_domains together.".into());
        }
        let preset = input
            .preset
            .and_then(|name| PRESETS.iter().find(|(p, _)| *p == name))
            .map_or(&[][..], |(_, list)| list);
        let mut allowed: Vec<String> = Vec::new();
        for domain in clean_domains(&input.allowed_domains)
            .into_iter()
            .chain(preset.iter().map(|d| (*d).to_owned()))
        {
            if !allowed.contains(&domain) {
                allowed.push(domain);
            }
        }
        let days = input.recency_days.filter(|d| *d > 0);
        Ok(Self {
            query: input.query.trim().to_owned(),
            n: input.num_results.unwrap_or(8),
            allowed,
            blocked: clean_domains(&input.blocked_domains),
            since: days.map(|d| vn_day(now - Duration::from_secs(d * 86_400))),
            days,
        })
    }

    /// The query with `site:` operators, for backends without a domain filter.
    pub fn with_sites(&self) -> String {
        let sites: Vec<String> = self.allowed.iter().map(|d| format!("site:{d}")).collect();
        let allow = if sites.is_empty() {
            String::new()
        } else {
            format!(" ({})", sites.join(" OR "))
        };
        let block: String = self.blocked.iter().map(|d| format!(" -site:{d}")).collect();
        format!("{}{allow}{block}", self.query)
    }

    pub fn dated(&self, query: &str) -> String {
        self.since
            .as_ref()
            .map_or_else(|| query.to_owned(), |since| format!("{query} after:{since}"))
    }

    /// Inside the allow list, outside the block list, not dated before the window: backends do not all honour
    /// them. An undated hit is kept, and its date is said to be unknown.
    fn takes(&self, hit: &Hit) -> bool {
        let Some(host) = host_of(&hit.url) else {
            return false;
        };
        let on = |list: &[String]| list.iter().any(|d| host_matches(&host, d));
        // Brave's "2 days ago" is not a day.
        let day = hit
            .date
            .as_deref()
            .filter(|d| re!("^[0-9]{4}-[0-9]{2}-[0-9]{2}").is_match(d))
            .map(|d| &d[..10]);
        (self.allowed.is_empty() || on(&self.allowed))
            && !on(&self.blocked)
            && !self
                .since
                .as_deref()
                .zip(day)
                .is_some_and(|(since, day)| day < since)
    }

    fn filter(&self, mut hits: Vec<Hit>) -> Vec<Hit> {
        hits.retain(|h| self.takes(h));
        hits
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    Exa,
    Parallel,
    Tavily,
    Brave,
    Hosted(Hosted),
    DuckDuckGo,
}

const KEYS: [(Backend, &[&str]); 4] = [
    (Backend::Exa, &["EXA_API_KEY"]),
    (Backend::Parallel, &["PARALLEL_API_KEY"]),
    (Backend::Tavily, &["TAVILY_API_KEY"]),
    (Backend::Brave, &["BRAVE_API_KEY", "BRAVE_SEARCH_API_KEY"]),
];

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

fn day(v: &Value) -> Option<String> {
    text(v).map(|d| js::head(&d, 10).to_owned())
}

fn joined(v: &Value) -> Option<String> {
    let list = v.as_array()?;
    Some(
        list.iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" … "),
    )
}

fn untagged(v: &Value) -> Option<String> {
    text(v).map(|t| re!("<[^>]+>").replace_all(&t, "").into_owned())
}

async fn read(http: &dyn Http, call: Call, name: &str) -> Result<Vec<u8>, String> {
    let answer = http.send(call).await?;
    if answer.ok() {
        Ok(answer.body)
    } else {
        Err(format!("{name} HTTP {}", answer.status))
    }
}

impl Backend {
    fn name(self) -> &'static str {
        match self {
            Self::Exa => "exa",
            Self::Parallel => "parallel",
            Self::Tavily => "tavily",
            Self::Brave => "brave",
            Self::Hosted(provider) => provider.name(),
            Self::DuckDuckGo => "duckduckgo",
        }
    }

    /// The API's address, and the request's body when it is sent with POST.
    fn request(self, plan: &Plan) -> (&'static str, Option<Value>) {
        let mut body = match self {
            Self::Exa => json!({ "query": plan.query, "numResults": plan.n, "type": "auto",
                "contents": { "highlights": { "numSentences": 3 }, "text": { "maxCharacters": 600 } } }),
            Self::Parallel => {
                json!({ "objective": plan.query, "search_queries": [plan.query], "max_results": plan.n })
            }
            Self::Tavily => json!({ "query": plan.query, "max_results": plan.n, "search_depth": "basic" }),
            Self::Brave => return ("https://api.search.brave.com/res/v1/web/search", None),
            _ => return ("https://html.duckduckgo.com/html/", None),
        };
        let mut set = |path: &[&str], value: Value| {
            let at = path.iter().fold(&mut body, |at, key| &mut at[*key]);
            *at = value;
        };
        let (url, allowed, blocked, since): (_, &[&str], &[&str], &[&str]) = match self {
            Self::Exa => (
                "https://api.exa.ai/search",
                &["includeDomains"],
                &["excludeDomains"],
                &["startPublishedDate"],
            ),
            Self::Parallel => (
                "https://api.parallel.ai/v1beta/search",
                &["source_policy", "include_domains"],
                &["source_policy", "exclude_domains"],
                &["source_policy", "after_date"],
            ),
            _ => (
                "https://api.tavily.com/search",
                &["include_domains"],
                &["exclude_domains"],
                &["days"],
            ),
        };
        if !plan.allowed.is_empty() {
            set(allowed, json!(plan.allowed));
        }
        if !plan.blocked.is_empty() {
            set(blocked, json!(plan.blocked));
        }
        if let Some(day) = &plan.since {
            match self {
                Self::Exa => set(since, format!("{day}T00:00:00.000Z").into()),
                Self::Tavily => {
                    set(&["topic"], "news".into());
                    set(since, plan.days.into());
                }
                _ => set(since, day.as_str().into()),
            }
        }
        (url, Some(body))
    }

    async fn run(self, http: &dyn Http, plan: &Plan, key: &str) -> Result<Vec<Hit>, String> {
        if let Self::Hosted(provider) = self {
            return hosted_search(http, provider, plan).await;
        }
        let (url, body) = self.request(plan);
        let mut url = Url::parse(url).map_err(|e| e.to_string())?;
        let bucket = freshness(plan.days);
        let headers = match self {
            Self::DuckDuckGo => {
                url.query_pairs_mut()
                    .append_pair("q", &plan.with_sites())
                    .append_pair("kl", "vn-vi")
                    .extend_pairs(bucket.map(|b| ("df", b)));
                vec![("user-agent", BROWSER.to_owned())]
            }
            Self::Brave => {
                // Longer than a year has no bucket: the filter on dates does the rest.
                let fresh = bucket.map(|b| ("freshness", format!("p{b}")));
                url.query_pairs_mut()
                    .append_pair("q", &plan.with_sites())
                    .append_pair("count", &plan.n.min(20).to_string())
                    .extend_pairs(fresh);
                vec![
                    ("accept", "application/json".into()),
                    ("x-subscription-token", key.to_owned()),
                ]
            }
            Self::Tavily => vec![("authorization", format!("Bearer {key}"))],
            _ => vec![("x-api-key", key.to_owned())],
        };
        let name = match self {
            Self::DuckDuckGo => "DuckDuckGo".to_owned(),
            Self::Brave => "Brave".to_owned(),
            _ => url.host_str().unwrap_or_default().to_owned(),
        };
        let reply = read(
            http,
            Call {
                url,
                headers,
                json: body,
                pinned: None,
            },
            &name,
        )
        .await?;
        if self == Self::DuckDuckGo {
            let hits = parse_duckduckgo(&String::from_utf8_lossy(&reply), plan.n as usize);
            return if hits.is_empty() {
                Err("DuckDuckGo returned no readable results (it may be blocked)".into())
            } else {
                Ok(hits)
            };
        }
        let data: Value = ot_base::js::parse_bytes(&reply).map_err(|e| format!("{name}: {e}"))?;
        let results = if self == Self::Brave {
            &data["web"]["results"]
        } else {
            &data["results"]
        };
        let hit = |r: &Value| Hit {
            url: r["url"].as_str().unwrap_or_default().to_owned(),
            title: if self == Self::Brave {
                untagged(&r["title"])
            } else {
                text(&r["title"])
            },
            snippet: match self {
                Self::Exa => joined(&r["highlights"]).or_else(|| text(&r["text"])),
                Self::Parallel => joined(&r["excerpts"]).or_else(|| text(&r["content"])),
                Self::Brave => untagged(&r["description"]),
                _ => text(&r["content"]),
            },
            date: match self {
                Self::Exa => day(&r["publishedDate"]),
                Self::Parallel => day(&r["publish_date"]),
                Self::Brave => day(&r["page_age"]).or_else(|| text(&r["age"])),
                _ => day(&r["published_date"]),
            },
        };
        Ok(results.as_array().into_iter().flatten().map(hit).collect())
    }
}

/// DuckDuckGo's HTML results page.
fn parse_duckduckgo(html: &str, n: usize) -> Vec<Hit> {
    let clean = |s: &str| {
        let s = re!("<[^>]+>").replace_all(s, "");
        let code = |digits: &str, base| {
            u32::from_str_radix(digits, base)
                .ok()
                .and_then(char::from_u32)
                .map(String::from)
                .unwrap_or_default()
        };
        let s = re!("(?i)&#x([0-9a-f]+);").replace_all(&s, |m: &ot_base::Captures| code(&m[1], 16));
        let s = re!("&#([0-9]+);").replace_all(&s, |m: &ot_base::Captures| code(&m[1], 10));
        s.replace("&quot;", "\"").replace("&amp;", "&").trim().to_owned()
    };
    let result = re!(
        r#"(?is)<a[^>]*class="result__a"[^>]*href="([^"]+)"[^>]*>(.*?)</a>.*?<a[^>]*class="result__snippet"[^>]*>(.*?)</a>"#
    );
    let hit = |m: ot_base::Captures| {
        let url = clean(&m[1]);
        // Its links go through a redirect page.
        let to = url.split_once('?').and_then(|(_, query)| {
            url::form_urlencoded::parse(query.as_bytes())
                .find(|(k, _)| k == "uddg")
                .map(|(_, v)| v.into_owned())
        });
        Hit {
            url: to.unwrap_or(url),
            title: Some(clean(&m[2])),
            snippet: Some(clean(&m[3])),
            date: None,
        }
    };
    result.captures_iter(html).take(n).map(hit).collect()
}

const CITE: &str = "REMINDER: cite with a markdown link [Title](URL) right next to each figure/claim taken from the results; end the answer with a \"Nguồn:\" section. Give the publication date for news. Check prices and market indices with the MCP data tools when available.";

struct Found<'a> {
    backend: &'a str,
    hits: &'a [Hit],
    summary: Option<&'a str>,
    note: Option<String>,
}

fn format_results(plan: &Plan, found: &Found, day: &str) -> String {
    let mut lines = vec![format!(
        "Search results for \"{}\" (source: {} · {day})",
        plan.query, found.backend
    )];
    lines.extend(found.note.clone());
    for (i, h) in found.hits.iter().enumerate() {
        // With a recency window, an undated hit says so: it passed the date filter unchecked.
        let unknown = plan.since.as_ref().map(|_| "date unknown".to_owned());
        let about: String = host_of(&h.url)
            .into_iter()
            .chain(h.date.clone().or(unknown))
            .map(|part| format!(" — {part}"))
            .collect();
        let title = h
            .title
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or("(untitled)");
        let snippet = h
            .snippet
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| format!("\n    {}", js::head(&re!(r"\s+").replace_all(s, " "), 300)))
            .unwrap_or_default();
        lines.push(format!("[{}] {title}{about}\n    {}{snippet}", i + 1, h.url));
    }
    if let Some(summary) = found.summary.filter(|s| !s.is_empty()) {
        lines.extend([
            String::new(),
            format!("Search engine summary: {}", js::head(summary, 1500)),
        ]);
    }
    lines.extend([String::new(), CITE.into()]);
    lines.join("\n")
}

impl Web {
    async fn search(&self, input: Value, ctx: &ToolContext) -> Result<String, String> {
        let input: Input = serde_json::from_value(input).map_err(|e| e.to_string())?;
        let plan = Plan::new(input, Timestamp::now())?;
        let deadline = Instant::now() + TIMEOUT;
        let hosted = Config::load(&self.harness.home).flag("webSearchHostedMcp") == Some(true);
        let key = format!("{plan:?}{hosted}");
        if let Some(cached) = self.searches.get(&key) {
            return Ok(format!("{cached}\n(cached result, up to 5 minutes old)"));
        }
        let done = |found: &Found| {
            let out = format_results(&plan, found, &vn_day(Timestamp::now()));
            self.searches.put(&key, out.clone(), out.len());
            out
        };
        let mut failures: Vec<String> = Vec::new();
        // Not every provider's search filters domains or dates: the query carries operators too, and the
        // sources are filtered again afterwards.
        let query = plan.dated(&plan.with_sites());
        let native = timeout(
            NATIVE_TIMEOUT,
            self.native_search(&query, &plan.allowed, &plan.blocked, &ctx.cancel),
        )
        .await;
        match native.unwrap_or_else(|_| Err(format!("no answer within {}s", NATIVE_TIMEOUT.as_secs()))) {
            Err(why) => failures.push(format!("model search: {}", js::head(&why, 120))),
            Ok(Some(native)) if !native.sources.is_empty() => {
                let all = native.sources.len();
                let kept = plan.filter(
                    native
                        .sources
                        .into_iter()
                        .map(|(url, title)| Hit {
                            url,
                            title,
                            ..Hit::default()
                        })
                        .collect(),
                );
                if kept.is_empty() {
                    failures.push("model search: every source was removed by the domain filter".into());
                } else {
                    // The summary may quote any source it used: once one is filtered out, the summary goes too.
                    let dropped = kept.len() < all;
                    let note = dropped.then(|| "(Sources outside the domain filter were dropped, and so was the search engine summary, since it may quote them.)".to_owned());
                    let hits = &kept[..kept.len().min(plan.n as usize)];
                    return Ok(done(&Found {
                        backend: native.backend,
                        hits,
                        summary: (!dropped).then_some(native.text.as_str()),
                        note,
                    }));
                }
            }
            Ok(_) => {}
        }
        let keyed = KEYS
            .iter()
            .filter_map(|(backend, names)| Some((*backend, names.iter().find_map(|name| (self.env)(name))?)));
        let mut backends: Vec<(Backend, String)> = keyed.collect();
        if hosted {
            backends.extend([Hosted::Exa, Hosted::Parallel].map(|h| (Backend::Hosted(h), String::new())));
        }
        backends.push((Backend::DuckDuckGo, String::new()));
        let mut hosted_until = None;
        for (backend, api_key) in backends {
            let mut until = deadline;
            if let Backend::Hosted(provider) = backend {
                let now = Instant::now();
                let end =
                    *hosted_until.get_or_insert((deadline - DUCKDUCKGO_RESERVE).min(now + HOSTED_TIMEOUT));
                let left = end.saturating_duration_since(now);
                if left.is_zero() {
                    failures.push(format!(
                        "{}: hosted MCP search time budget exhausted",
                        backend.name()
                    ));
                    continue;
                }
                // Parallel gets the time Exa leaves, even when Exa times out.
                until = now + if provider == Hosted::Exa { left / 2 } else { left };
            }
            let got = timeout_at(until, backend.run(&*self.http, &plan, &api_key)).await;
            match got.unwrap_or_else(|_| Err("timeout".into())) {
                Err(why) => failures.push(format!("{}: {}", backend.name(), js::head(&why, 120))),
                Ok(hits) => {
                    let mut hits = plan.filter(hits);
                    hits.truncate(plan.n as usize);
                    if hits.is_empty() {
                        failures.push(format!("{}: no results", backend.name()));
                        continue;
                    }
                    let note = (!failures.is_empty()).then(|| format!("(tried: {})", failures.join("; ")));
                    return Ok(done(&Found {
                        backend: backend.name(),
                        hits: &hits,
                        summary: None,
                        note,
                    }));
                }
            }
        }
        Err(format!(
            "No results for \"{}\". Tried: {}. Set EXA_API_KEY, TAVILY_API_KEY or BRAVE_API_KEY for steadier search, or loosen the domain/date filters.",
            plan.query,
            failures.join("; ")
        ))
    }
}

struct WebSearch(Arc<Web>);

pub fn web_search(web: Arc<Web>) -> ToolDef {
    let today = vn_day(Timestamp::now());
    let month = js::head(&today, 7);
    let about = format!(
        "Searches the web and returns numbered results (title, URL, date, snippet). Use for news (tin tức, thời sự), announcements and recent events; the current month is {month}, so put the current year in queries for recent news. Search when information may have changed (people, regulations, corporate events) instead of answering from memory. Do not use when a data tool already covers the market figures. Prefer primary sources (HOSE/HNX, SBV, GSO, company IR). Read details with web_fetch. The answer cites sources with markdown links next to each claim and ends with a \"Nguồn:\" section."
    );
    ToolDef {
        deferrable: true,
        // "tin tức" must find web_search, not send_message ("thông tin"), on a score tie.
        search_hint: Some("tin tức thời sự báo chí sự kiện news headlines".into()),
        source: Some(LOCAL_SOURCE.into()),
        ..ToolDef::new("web_search", about, tool_schema!("web_search"), WebSearch(web))
    }
}

#[async_trait]
impl Tool for WebSearch {
    fn summarize(&self, input: &Value) -> Option<String> {
        let preset = input["preset"]
            .as_str()
            .map(|p| format!(" · {p}"))
            .unwrap_or_default();
        let days = input["recency_days"]
            .as_u64()
            .map(|d| format!(" · {d} ngày"))
            .unwrap_or_default();
        Some(format!(
            "web_search \"{}\"{preset}{days}",
            input["query"].as_str()?
        ))
    }

    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String> {
        self.0.search(input, &ctx).await.map(Reply::from)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::net::Answer;
    use super::super::testing::{Bench, answer, bench};
    use super::*;
    use ot_golden::{calls, check_plain, plain};

    fn result(call: &Call, hits: Value) -> Answer {
        let html = "<a class=\"result__a\" href=\"//duckduckgo.com/l/?uddg=https%3A%2F%2Fcafef.vn%2Fa\">Từ DDG</a><a class=\"result__snippet\" href=\"#\">x</a>";
        if call.url.host_str().unwrap().contains("duckduckgo") {
            answer(200, "text/html", html)
        } else {
            answer(200, "application/json", json!({ "results": hits }).to_string())
        }
    }

    async fn search(b: &Bench, input: Value) -> Result<String, String> {
        b.web.search(input, &ToolContext::new("c")).await
    }

    #[test]
    fn as_before() {
        let module = "core/tools/web/search";
        let plan = |v: &Value| serde_json::from_value::<Plan>(v.clone()).unwrap();
        check_plain(module, "withSiteOperators", |a| plan(&a[0]).with_sites().into());
        check_plain(module, "freshnessBucket", |a| freshness(a[0].as_u64()).into());
        check_plain(module, "filterHits", |a| {
            json!(plan(&a[1]).filter(serde_json::from_value(a[0].clone()).unwrap()))
        });
        check_plain(module, "parseDuckDuckGo", |a| {
            json!(parse_duckduckgo(
                a[0].as_str().unwrap(),
                a[1].as_u64().unwrap() as usize
            ))
        });
        for case in calls(module, "planSearch") {
            let args = plain(&case.args.clone().into());
            // Without a time in the arguments the recency window depends on the day it was recorded.
            let at = case.args.get(1).and_then(|t| t["v"].as_i64());
            if at.is_none() && args[0].get("recency_days").is_some() {
                continue;
            }
            let now = at.map_or_else(Timestamp::now, |ms| Timestamp::from_millisecond(ms).unwrap());
            let got = Plan::new(serde_json::from_value(args[0].clone()).unwrap(), now);
            match case.outcome {
                Ok(want) => assert_eq!(json!(got.unwrap()), plain(&want), "{args}"),
                Err(why) => assert_eq!(got.unwrap_err(), why),
            }
        }
        for case in calls(module, "formatResults") {
            let a = plain(&case.args.into());
            let want = case.outcome.unwrap().as_str().unwrap().to_owned();
            let day = re!(r"· ([0-9-]{10})\)").captures(&want).unwrap()[1].to_owned();
            let hits: Vec<Hit> = serde_json::from_value(a[2].clone()).unwrap();
            let plan = Plan {
                query: a[0].as_str().unwrap().into(),
                since: a.get(5).and_then(text),
                ..Plan::default()
            };
            let note = a.get(4).and_then(|n| text(&n[0]));
            let found = Found {
                backend: a[1].as_str().unwrap(),
                hits: &hits,
                summary: a.get(3).and_then(Value::as_str),
                note,
            };
            assert_eq!(format_results(&plan, &found, &day), want);
        }
    }

    #[test]
    fn declared_as_before() {
        let b = bench(None, &[], |call| (Duration::ZERO, Ok(result(call, json!([])))));
        let mut def = web_search(b.web.clone());
        def.description = re!("month is [0-9-]+")
            .replace(&def.description, "month is 2026-12")
            .into_owned();
        crate::tools::registry::golden::check_defs(vec![def]);
    }

    #[tokio::test]
    async fn keyed_backends_in_order_then_duckduckgo() {
        let b = bench(None, &["PARALLEL_API_KEY", "TAVILY_API_KEY"], |call| {
            let reply = if call.url.host_str() == Some("api.tavily.com") {
                answer(500, "", "")
            } else {
                result(
                    call,
                    json!([{ "url": "https://cafef.vn/cu", "publish_date": "2020-01-15" }]),
                )
            };
            (Duration::ZERO, Ok(reply))
        });
        let out = search(&b, json!({ "query": "FPT", "recency_days": 7 }))
            .await
            .unwrap();
        assert!(
            out.contains("(source: duckduckgo")
                && out.contains("[1] Từ DDG — cafef.vn — date unknown\n    https://cafef.vn/a"),
            "{out}"
        );
        assert!(out.contains("(tried: parallel: no results; tavily: api.tavily.com HTTP 500)"));
        let sent = b.sent.lock().unwrap().clone();
        let since = vn_day(Timestamp::now() - Duration::from_secs(7 * 86_400));
        assert_eq!(
            sent[0].json.as_ref().unwrap()["source_policy"],
            json!({ "after_date": since })
        );
        assert_eq!(
            (
                &sent[1].json.as_ref().unwrap()["days"],
                sent[1].headers[0].1.as_str()
            ),
            (&json!(7), "Bearer key")
        );
        assert!(sent[2].url.query().unwrap().ends_with("&df=w"));
        assert!(
            search(&b, json!({ "query": " FPT ", "recency_days": 7 }))
                .await
                .unwrap()
                .ends_with("(cached result, up to 5 minutes old)")
        );
        assert_eq!(b.sent.lock().unwrap().len(), 3);
        let none = search(
            &b,
            json!({ "query": "HPG", "allowed_domains": ["https://www.vsd.vn/x"] }),
        )
        .await
        .unwrap_err();
        assert!(
            none.starts_with("No results for \"HPG\". Tried: parallel: no results;"),
            "{none}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn slow_hosted_servers_leave_time_for_duckduckgo() {
        let b = bench(None, &[], |call| {
            let wait = if call.url.host_str().unwrap().contains("duckduckgo") {
                1
            } else {
                100
            };
            (Duration::from_secs(wait), Ok(result(call, json!([]))))
        });
        std::fs::write(b.home.config_file(), "{\"webSearchHostedMcp\": true}").unwrap();
        // Read from here, or the download of a new one counts.
        let catalog = b.home.catalog_cache_file();
        std::fs::create_dir_all(catalog.parent().unwrap()).unwrap();
        std::fs::write(
            catalog,
            r#"{"x":{"id":"x","name":"x","env":["OT_NO_SUCH_KEY"],"models":{}}}"#,
        )
        .unwrap();
        let started = Instant::now();
        let out = search(&b, json!({ "query": "FPT" })).await.unwrap();
        assert!(
            out.contains("(tried: exa-mcp: timeout; parallel-mcp: timeout)"),
            "{out}"
        );
        assert_eq!(started.elapsed().as_secs(), 26);
        std::fs::write(b.home.config_file(), "{}").unwrap();
        assert!(
            !search(&b, json!({ "query": "FPT" }))
                .await
                .unwrap()
                .contains("mcp")
        );
    }
}
