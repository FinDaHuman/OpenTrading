//! Exa's and Parallel's public search servers, spoken to over MCP. Off unless the user turns them on (config
//! `webSearchHostedMcp`).

use super::net::{Answer, Call, Http};
use super::search::{Hit, Plan};
use ot_base::{js, re};
use serde_json::{Value, json};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hosted {
    Exa,
    Parallel,
}

impl Hosted {
    pub fn name(self) -> &'static str {
        match self {
            Self::Exa => "exa-mcp",
            Self::Parallel => "parallel-mcp",
        }
    }

    fn hits(self, text: &str) -> Result<Vec<Hit>, String> {
        match self {
            Self::Exa => Ok(exa_hits(text)),
            Self::Parallel => parallel_hits(text),
        }
    }
}

fn exa_hits(text: &str) -> Vec<Hit> {
    let hit = |section: &str| {
        let take = |found: Option<ot_base::Captures>| found.map(|m| m[1].to_owned());
        Some(Hit {
            url: take(re!(r"(?m)^URL: (https?://\S+)").captures(section))?,
            title: take(re!("(?m)^Title: (.+)").captures(section)),
            date: take(re!("(?m)^Published: ([0-9]{4}-[0-9]{2}-[0-9]{2})").captures(section)),
            snippet: take(re!(r"(?s)(?:Highlights|Text):\s*(.*)").captures(section)),
        })
    };
    text.split("\n---\n").filter_map(hit).collect()
}

fn parallel_hits(text: &str) -> Result<Vec<Hit>, String> {
    let parsed: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let of = |item: &Value| {
        let text = |key: &str| item[key].as_str().map(str::to_owned);
        let excerpts = item["excerpts"].as_array().map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" … ")
        });
        Some(Hit {
            url: text("url")?,
            title: text("title"),
            date: text("publish_date").map(|d| js::head(&d, 10).to_owned()),
            snippet: excerpts,
        })
    };
    Ok(parsed["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(of)
        .collect())
}

/// The JSON-RPC message in a reply: the body itself, or the event of a stream that answers.
fn message(answer: &Answer) -> Option<Value> {
    let text = String::from_utf8_lossy(&answer.body);
    if let Ok(value) = serde_json::from_str::<Value>(&text) {
        return Some(value);
    }
    let events = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l.strip_prefix("data:")?.trim()).ok());
    events.into_iter().find(|v| v.get("id").is_some())
}

pub async fn hosted_search(http: &dyn Http, provider: Hosted, plan: &Plan) -> Result<Vec<Hit>, String> {
    let (url, tool) = match provider {
        Hosted::Exa => ("https://mcp.exa.ai/mcp", "web_search_exa"),
        Hosted::Parallel => ("https://search.parallel.ai/mcp", "web_search"),
    };
    let url = Url::parse(url).map_err(|e| e.to_string())?;
    let mut session: Vec<(&'static str, String)> = Vec::new();
    let mut post = async |body: Value| {
        let mut headers = vec![("accept", "application/json, text/event-stream".to_owned())];
        headers.extend(session.iter().cloned());
        let answer = http
            .send(Call {
                url: url.clone(),
                headers,
                json: Some(body),
                pinned: None,
            })
            .await?;
        if !answer.ok() {
            return Err(format!(
                "{} HTTP {}",
                url.host_str().unwrap_or_default(),
                answer.status
            ));
        }
        if let Some(id) = answer.header("mcp-session-id").filter(|_| session.is_empty()) {
            session.push(("mcp-session-id", id.to_owned()));
        }
        Ok(answer)
    };
    let client = json!({ "name": "opentrading", "version": env!("CARGO_PKG_VERSION") });
    let hello = json!({ "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": client });
    post(json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": hello })).await?;
    post(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await?;
    let query = plan.with_sites();
    let objective = plan.dated(&query);
    let arguments = match provider {
        Hosted::Exa => json!({ "query": objective, "objective": objective, "numResults": plan.n }),
        Hosted::Parallel => json!({ "objective": objective, "search_queries": [query] }),
    };
    let params = json!({ "name": tool, "arguments": arguments });
    let answer = post(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params })).await?;
    let reply = message(&answer).unwrap_or_default();
    let result = &reply["result"];
    if !result.is_object() || result["isError"] == true {
        return Err(format!("{} search failed", provider.name()));
    }
    let mut hits = Vec::new();
    for part in result["content"].as_array().into_iter().flatten() {
        if let Some(text) = part["text"].as_str() {
            hits.extend(provider.hits(text)?);
        }
    }
    Ok(hits)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::testing::{answer, bench};
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn each_server_in_its_own_words() {
        let b = bench(None, &[], |call| {
            let body = call.json.clone().unwrap();
            let exa = call.url.host_str() == Some("mcp.exa.ai");
            let mut reply = match body["method"].as_str().unwrap() {
                "initialize" => answer(
                    200,
                    "application/json",
                    json!({ "jsonrpc": "2.0", "id": 0, "result": {} }).to_string(),
                ),
                "tools/call" => {
                    let text = if exa {
                        "Title: Market news\nURL: https://news.example.com/exa\nPublished: 2026-11-21T00:00:00Z\nHighlights:\nNews excerpt".to_owned()
                    } else {
                        json!({ "results": [{ "title": "Market update", "url": "https://news.example.com/parallel", "publish_date": "2026-11-20", "excerpts": ["News", "excerpt"] }] }).to_string()
                    };
                    let result = json!({ "jsonrpc": "2.0", "id": 1, "result": { "content": [{ "type": "text", "text": text }] } });
                    answer(
                        200,
                        "text/event-stream",
                        format!("event: message\ndata: {result}\n\n"),
                    )
                }
                _ => answer(202, "", ""),
            };
            reply.headers.push(("mcp-session-id".into(), "s1".into()));
            (Duration::ZERO, Ok(reply))
        });
        let plan = Plan {
            query: "market news".into(),
            n: 3,
            ..Plan::default()
        };
        let hit = |title: &str, url: &str, date: &str, snippet: &str| Hit {
            title: Some(title.into()),
            url: url.into(),
            date: Some(date.into()),
            snippet: Some(snippet.into()),
        };
        let exa = hosted_search(&*b.web.http, Hosted::Exa, &plan).await.unwrap();
        assert_eq!(
            exa,
            [hit(
                "Market news",
                "https://news.example.com/exa",
                "2026-11-21",
                "News excerpt"
            )]
        );
        let parallel = hosted_search(&*b.web.http, Hosted::Parallel, &plan)
            .await
            .unwrap();
        assert_eq!(
            parallel,
            [hit(
                "Market update",
                "https://news.example.com/parallel",
                "2026-11-20",
                "News … excerpt"
            )]
        );
        let sent = b.sent.lock().unwrap();
        assert_eq!(sent.len(), 6);
        assert!(sent[1].headers.contains(&("mcp-session-id", "s1".into())) && sent[2].headers.len() == 2);
        assert_eq!(
            sent[2].json.as_ref().unwrap()["params"],
            json!({ "name": "web_search_exa", "arguments": { "query": "market news", "objective": "market news", "numResults": 3 } })
        );
        assert_eq!(
            sent[5].json.as_ref().unwrap()["params"]["arguments"],
            json!({ "objective": "market news", "search_queries": ["market news"] })
        );
    }
}
