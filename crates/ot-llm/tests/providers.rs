//! Every provider against what 0.7.0 sent and read (tests/golden/providers).
#![allow(clippy::unwrap_used)]

use futures::StreamExt;
use ot_golden::plain;
use ot_llm::request::Finish;
use ot_llm::retry::RetryOptions;
use ot_llm::{CatalogProvider, Event, Message, Model, Request, Target, ToolChoice, ToolDef, Usage};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

const PROVIDERS: [&str; 18] = [
    "alibaba",
    "anthropic",
    "cerebras",
    "cohere",
    "deepinfra",
    "google",
    "groq",
    "mistral",
    "nvidia",
    "openai",
    "openai-thirdparty",
    "opencode",
    "openrouter",
    "openrouter-claude",
    "perplexity",
    "togetherai",
    "vercel",
    "xai",
];
const PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn request(name: &str) -> Request {
    let call =
        json!({"type":"tool-call","toolCallId":"call_1","toolName":"get_price","input":{"symbol":"FPT"}});
    let result = |output: Value| json!({"role":"tool","content":[{"type":"tool-result","toolCallId":"call_1","toolName":"get_price","output":output}]});
    let ask = json!({"role":"user","content":"Giá FPT?"});
    let turns = match name {
        "plain" => vec![json!({"role":"user","content":"Xin chào"})],
        "image" => vec![json!({"role":"user","content":[
            {"type":"text","text":"Ảnh gì?"},{"type":"file","data":PNG,"mediaType":"image/png"}]})],
        "tools" | "tool-choice-none" => vec![ask],
        "tool-result" => vec![
            ask,
            json!({"role":"assistant","content":[{"type":"text","text":"Để tôi xem."},call]}),
            result(json!({"type":"text","value":"100.5"})),
        ],
        "tool-error-then-user" => vec![
            ask,
            json!({"role":"assistant","content":[call]}),
            result(json!({"type":"error-text","value":"lỗi"})),
            json!({"role":"user","content":"Thử lại"}),
        ],
        "max-output" => vec![json!({"role":"user","content":"Ngắn thôi"})],
        other => panic!("{other}"),
    };
    let mut messages = vec![Message::system("Bạn là trợ lý.")];
    messages.extend(turns.into_iter().map(|t| serde_json::from_value(t).unwrap()));
    let mut request = Request {
        messages,
        ..Request::default()
    };
    if name.starts_with("tool") {
        request.tools = vec![ToolDef {
            name: "get_price".into(),
            description: "Giá".into(),
            input_schema: json!({"type":"object","properties":{"symbol":{"type":"string","description":"Mã"},
                "days":{"type":"integer","minimum":1}},"required":["symbol"],"additionalProperties":false}),
            options: Map::new(),
        }];
        let none = name == "tool-choice-none";
        request.tool_choice = Some(if none { ToolChoice::None } else { ToolChoice::Auto });
    }
    if name == "max-output" {
        request.max_output_tokens = Some(500);
        request.temperature = Some(0.0);
    }
    request
}

/// `api`: another address than the recorded one.
fn model(id: &str, golden: &Value, api: Option<String>) -> Model {
    let name = golden["model"].as_str().unwrap();
    let provider: CatalogProvider = serde_json::from_value(json!({
        "id": id, "name": id, "env": [], "npm": golden["npm"],
        "api": api.map_or(golden["api"].clone(), Value::from),
        "models": { name: {
            "id": name, "name": name, "tool_call": true, "reasoning": true,
            "limit": {"context": 200000, "output": 64000},
        } },
    }))
    .unwrap();
    Model::new(
        Target {
            provider: Arc::new(provider),
            model: name.into(),
        },
        "KEY",
    )
    .unwrap()
}

#[test]
fn requests_as_before() {
    let mut wrong = Vec::new();
    for id in PROVIDERS {
        let golden = ot_golden::json(&format!("providers/{id}.json"));
        let model = model(id, &golden, None);
        for (name, want) in golden["requests"].as_object().unwrap() {
            let request = request(name);
            if want["url"] != model.url() {
                wrong.push(format!("{id}/{name}: url {} want {}", model.url(), want["url"]));
            }
            let mut headers: BTreeMap<String, Value> = model
                .headers(&request)
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.into()))
                .collect();
            // Its version is this build's; `user_agent` checks it.
            let mut expected = want["headers"].as_object().unwrap().clone();
            expected.remove("user-agent");
            headers.remove("user-agent");
            if json!(headers) != Value::Object(expected.clone()) {
                wrong.push(format!(
                    "{id}/{name}: headers {} want {}",
                    json!(headers),
                    json!(expected)
                ));
            }
            let body = plain(&model.endpoint().body(&request));
            if body != plain(&want["body"]) {
                wrong.push(format!("{id}/{name}:\n  got  {body}\n  want {}", want["body"]));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} differences\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// What matters of a reply: each block's text and metadata, the calls, the finish. Chunking and block
/// ids are free.
#[derive(Debug, Default, PartialEq)]
struct Summary {
    blocks: Vec<(String, String, Value)>,
    finish: Value,
}

fn usage(u: &Usage) -> Value {
    plain(
        &json!({ "input": u.input, "noCache": u.no_cache, "read": u.cache_read, "write": u.cache_write,
        "output": u.output, "text": u.text, "reasoning": u.reasoning, "raw": u.raw }),
    )
}

fn ours(events: Vec<Event>) -> Summary {
    let mut out = Summary::default();
    let mut text = String::new();
    for event in events {
        match event {
            Event::TextDelta { text: t, .. } | Event::ReasoningDelta { text: t, .. } => text.push_str(&t),
            Event::TextEnd { meta, .. } => {
                out.blocks
                    .push(("text".into(), std::mem::take(&mut text), meta.into()))
            }
            Event::ReasoningEnd { meta, .. } => {
                out.blocks
                    .push(("reasoning".into(), std::mem::take(&mut text), meta.into()));
            }
            Event::ToolCall {
                id,
                name,
                input,
                meta,
            } => {
                out.blocks.push((format!("call {id} {name}"), input, meta.into()));
            }
            Event::Finish(f) => {
                let Finish {
                    reason,
                    raw_reason,
                    usage: u,
                    ..
                } = *f;
                out.finish = json!({ "reason": reason.as_str(), "raw": raw_reason, "usage": usage(&u) });
            }
            _ => {}
        }
    }
    out
}

fn theirs(parts: &[Value], id: &str) -> Summary {
    let mut out = Summary::default();
    let (mut text, mut meta) = (String::new(), json!({}));
    for part in parts.iter().filter(|p| p["type"] != "custom") {
        if !part["providerMetadata"].is_null() {
            meta = part["providerMetadata"].clone();
        }
        let kind = part["type"].as_str().unwrap();
        match kind {
            "text-delta" | "reasoning-delta" => text.push_str(part["text"].as_str().unwrap()),
            "text-end" | "reasoning-end" => {
                let block = (
                    kind.trim_end_matches("-end").into(),
                    std::mem::take(&mut text),
                    meta.take(),
                );
                out.blocks.push(block);
            }
            "tool-call" => {
                // Gemini gives calls no id; the SDK's was random.
                let call = if id == "google" {
                    "?"
                } else {
                    part["toolCallId"].as_str().unwrap()
                };
                let name = format!("call {call} {}", part["toolName"].as_str().unwrap());
                out.blocks.push((name, part["input"].to_string(), meta.take()));
            }
            "finish-step" => {
                let u = &part["usage"];
                let (i, o) = (&u["inputTokenDetails"], &u["outputTokenDetails"]);
                let raw = part["rawFinishReason"].clone();
                out.finish = json!({ "reason": part["finishReason"], "raw": raw, "usage": plain(&json!({
                    "input": u["inputTokens"], "noCache": i["noCacheTokens"], "read": i["cacheReadTokens"],
                    "write": i["cacheWriteTokens"], "output": u["outputTokens"], "text": o["textTokens"],
                    "reasoning": o["reasoningTokens"], "raw": u["raw"] })) });
            }
            _ => {}
        }
        if meta.is_null() {
            meta = json!({});
        }
    }
    out
}

/// Answers one request with `head` and `body`, sent in small pieces.
async fn serve(head: &str, body: String) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let head = format!("HTTP/1.1 {head}\r\nconnection: close\r\n\r\n");
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = vec![0; 65536];
        let _ = socket.read(&mut buffer).await;
        socket.write_all(head.as_bytes()).await.unwrap();
        for piece in body.as_bytes().chunks(37) {
            let _ = socket.write_all(piece).await;
            let _ = socket.flush().await;
        }
    });
    url
}

async fn stream(model: &Model, request: &Request) -> Result<Vec<Event>, ot_llm::ModelError> {
    let retry = RetryOptions {
        max_retries: Some(0),
        ..RetryOptions::default()
    };
    let events = model.stream(request, &CancellationToken::new(), &retry).await?;
    events.collect::<Vec<_>>().await.into_iter().collect()
}

#[tokio::test]
async fn replies_as_before() {
    for id in PROVIDERS {
        let golden = ot_golden::json(&format!("providers/{id}.json"));
        for (name, recorded) in golden["streams"].as_object().unwrap() {
            let sse = recorded["sse"].as_str().unwrap().to_owned();
            let url = serve("200 OK\r\ncontent-type: text/event-stream", sse).await;
            // The parser depends on the route, so only the address may change. Claude on OpenRouter is
            // recognised by its host: there the plain Anthropic format reads the same stream.
            let mut golden = golden.clone();
            if id == "openrouter-claude" {
                golden["npm"] = "@ai-sdk/anthropic".into();
            }
            // An address of its own would turn OpenAI into a third party.
            let events = if id == "openai" {
                let mut parser = model(id, &golden, None).endpoint().parser();
                let mut out = Vec::new();
                let mut decoder = ot_llm::sse::Decoder::default();
                for data in decoder.push(recorded["sse"].as_str().unwrap().as_bytes()) {
                    parser
                        .event(&serde_json::from_str(&data).unwrap(), &mut out)
                        .unwrap();
                }
                parser.finish(&mut out).unwrap();
                out
            } else {
                stream(&model(id, &golden, Some(url)), &request("plain"))
                    .await
                    .unwrap()
            };
            let mut got = ours(events);
            let mut want = theirs(recorded["parts"].as_array().unwrap(), id);
            if id == "google" {
                for block in &mut got.blocks {
                    if block.0.starts_with("call ") {
                        block.0 = "call ? get_price".into();
                    }
                }
            }
            // The SDK read Groq's usage only from `x_groq`; the plain field counts too now.
            if id == "groq" {
                got.finish["usage"].take();
                want.finish["usage"].take();
            }
            assert_eq!(got, want, "{id}/{name}");
        }
    }
}

#[tokio::test]
async fn errors_say_what_the_provider_said() {
    let golden = ot_golden::json("providers/nvidia.json");
    let body = json!({"error":{"message":"slow down"}}).to_string();
    let head = format!(
        "429 Too Many Requests\r\nretry-after: 7\r\ncontent-length: {}",
        body.len()
    );
    let error = stream(
        &model("nvidia", &golden, Some(serve(&head, body).await)),
        &request("plain"),
    )
    .await
    .unwrap_err();
    assert_eq!((error.status_code, error.text()), (Some(429), "slow down"));
    assert_eq!(ot_llm::retry::classify(&error).delay_ms, Some(7000.0));

    // The body stops before the length it promised.
    let sse = golden["streams"]["text"]["sse"].as_str().unwrap()[..200].to_owned();
    let url = serve("200 OK\r\ncontent-length: 5000", sse).await;
    let error = stream(&model("nvidia", &golden, Some(url)), &request("plain"))
        .await
        .unwrap_err();
    assert_eq!(
        ot_llm::retry::classify(&error).label,
        "kết nối bị ngắt giữa chừng",
        "{error:?}"
    );

    let gone = model("nvidia", &golden, Some("http://127.0.0.1:1".into()));
    let error = stream(&gone, &request("plain")).await.unwrap_err();
    assert_eq!(
        ot_llm::retry::classify(&error).kind.as_str(),
        "network",
        "{error:?}"
    );
}

/// Replies one after the other, a new connection each.
async fn script(replies: Vec<(&'static str, String)>) -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (url, count) = (
        format!("http://{}", listener.local_addr().unwrap()),
        Arc::new(AtomicUsize::new(0)),
    );
    let served = count.clone();
    tokio::spawn(async move {
        for (head, body) in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            served.fetch_add(1, Ordering::Relaxed);
            let _ = socket.read(&mut vec![0; 65536]).await;
            let reply = format!(
                "HTTP/1.1 {head}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    });
    (url, count)
}

/// Google's own words for a used up quota: per minute waits as long as it says, per day is not tried again.
#[tokio::test]
async fn gemini_quotas_and_waits() {
    let golden = ot_golden::json("providers/google.json");
    let quota = |id: &str, wait: &str| {
        let details = json!([
            { "@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [{ "quotaId": id, "quotaValue": "15" }] },
            { "@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": wait }
        ]);
        let error = json!({ "code": 429, "message": "You exceeded your current quota, please check your plan and billing details.", "status": "RESOURCE_EXHAUSTED", "details": details });
        ("429 Too Many Requests", json!({ "error": error }).to_string())
    };
    let notices = Arc::new(std::sync::Mutex::new(Vec::new()));
    let run = async |replies, scale, cancel: &CancellationToken| {
        notices.lock().unwrap().clear();
        let (url, count) = script(replies).await;
        let heard = notices.clone();
        let retry = RetryOptions {
            scale: Some(scale),
            on_retry: Some(Arc::new(move |n: ot_llm::retry::RetryNotice| {
                heard.lock().unwrap().push((n.attempt, n.delay_ms))
            })),
            ..RetryOptions::default()
        };
        let reply = model("google", &golden, Some(url))
            .generate(&request("plain"), cancel, &retry, None)
            .await;
        (
            reply,
            count.load(Ordering::Relaxed),
            notices.lock().unwrap().clone(),
        )
    };
    let minute = || quota("GenerateRequestsPerMinutePerProjectPerModel-FreeTier", "7s");
    let answer = (
        "200 OK\r\ncontent-type: text/event-stream",
        golden["streams"]["text"]["sse"].as_str().unwrap().to_owned(),
    );
    let never = CancellationToken::new();
    let (reply, count, waits) = run(vec![minute(), minute(), answer], 0.0, &never).await;
    assert_eq!(
        (reply.unwrap().text.as_str(), count, waits),
        ("Xin chào", 3, vec![(1, 7000.0), (2, 7000.0)])
    );

    let day = vec![quota("GenerateRequestsPerDayPerProjectPerModel-FreeTier", "16s")];
    let (reply, count, waits) = run(day, 0.0, &never).await;
    assert_eq!(
        (
            ot_llm::retry::classify(&reply.unwrap_err()).kind.as_str(),
            count,
            waits.len()
        ),
        ("daily-quota", 1, 0)
    );

    // Esc ends a real wait at once.
    let overloaded = (
        "503 Service Unavailable",
        json!({ "error": { "code": 503, "message": "The model is overloaded.", "status": "UNAVAILABLE" } })
            .to_string(),
    );
    let cancel = CancellationToken::new();
    let (stop, started) = (cancel.clone(), std::time::Instant::now());
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        stop.cancel();
    });
    let (reply, count, _) = run(vec![overloaded.clone(), overloaded], 1.0, &cancel).await;
    assert!(reply.is_err() && count == 1 && started.elapsed().as_millis() < 1500);
}

#[tokio::test]
async fn cancel_ends_a_stream() {
    let golden = ot_golden::json("providers/nvidia.json");
    let sse = golden["streams"]["text"]["sse"].as_str().unwrap()[..200].to_owned();
    let url = serve("200 OK\r\ncontent-length: 5000", sse).await;
    let cancel = CancellationToken::new();
    let model = model("nvidia", &golden, Some(url));
    let mut events = model
        .stream(&request("plain"), &cancel, &RetryOptions::default())
        .await
        .unwrap();
    events.next().await.unwrap().unwrap();
    cancel.cancel();
    assert!(events.next().await.unwrap().unwrap_err().is("AbortError"));
    assert!(events.next().await.is_none());
}

#[test]
fn gateways_get_the_conversation() {
    for (id, header) in [
        ("opencode", "x-opencode-session"),
        ("openrouter", "x-session-id"),
        ("openrouter-claude", "x-session-id"),
    ] {
        let mut model = model(id, &ot_golden::json(&format!("providers/{id}.json")), None);
        model.conversation = Some("c".repeat(300));
        let sent = model
            .headers(&request("plain"))
            .into_iter()
            .find(|(k, _)| *k == header)
            .unwrap()
            .1;
        assert_eq!(sent.len(), if id == "opencode" { 300 } else { 256 });
    }
    assert!(ot_llm::client::USER_AGENT.starts_with("opentrading/0.8"));
}

#[test]
fn settings_reach_the_body() {
    let body = |id: &str, options: Value, change: &dyn Fn(&mut Model, &mut Request)| {
        let mut model = model(id, &ot_golden::json(&format!("providers/{id}.json")), None);
        let mut request = request("tool-result");
        request.options = options.as_object().unwrap().clone();
        change(&mut model, &mut request);
        model.endpoint().body(&request)
    };
    let as_is = |_: &mut Model, _: &mut Request| {};
    let google = body(
        "google",
        json!({"google":{"thinkingConfig":{"thinkingLevel":"low"}}}),
        &as_is,
    );
    assert_eq!(
        google["generationConfig"]["thinkingConfig"],
        json!({"thinkingLevel":"low"})
    );
    let claude = body(
        "anthropic",
        json!({"anthropic":{"effort":"max","thinking":{"type":"disabled"}}}),
        &as_is,
    );
    assert_eq!(
        (&claude["output_config"]["effort"], &claude["thinking"]["type"]),
        (&json!("max"), &json!("disabled"))
    );
    assert_eq!(
        body("openai", json!({"openai":{"reasoningEffort":"none"}}), &as_is)["reasoning"],
        json!({"effort":"none"})
    );
    assert_eq!(
        body("groq", json!({"groq":{"reasoningEffort":"low"}}), &as_is)["reasoning_effort"],
        "low"
    );
    let reasoning = json!({"openrouter":{"reasoning":{"enabled":false}}});
    assert_eq!(
        body("openrouter", reasoning, &as_is)["reasoning"],
        json!({"enabled":false})
    );

    // The pin goes to OpenRouter in both of its formats, and nowhere else.
    let pin = |m: &mut Model, _: &mut Request| m.routing = json!({"order":["deepseek"]}).as_object().cloned();
    for (id, sent) in [
        ("openrouter", true),
        ("openrouter-claude", true),
        ("nvidia", false),
        ("anthropic", false),
    ] {
        assert_eq!(body(id, json!({}), &pin)["provider"].is_object(), sent, "{id}");
    }

    // Cache marks: on system, tool and last message; a fifth is left out.
    let marks = |_: &mut Model, r: &mut Request| {
        let mark = json!({"anthropic":{"cacheControl":{"type":"ephemeral"}}})
            .as_object()
            .cloned();
        r.tools[0].options = mark.clone().unwrap();
        r.messages.push(Message::user("một"));
        r.messages.push(Message::user("hai"));
        r.messages
            .iter_mut()
            .for_each(|m| m.provider_options = mark.clone());
    };
    let marked = body("anthropic", json!({}), &marks);
    assert_eq!(marked.to_string().matches("cache_control").count(), 4);
    assert!(
        marked["tools"][0]["cache_control"].is_object() && marked["system"][0]["cache_control"].is_object()
    );
    let routed = body("openrouter", json!({}), &marks);
    assert!(routed["messages"][0]["content"][0]["cache_control"].is_object());
}

#[test]
fn thinking_goes_back_as_each_api_wants_it() {
    let turn = |vendor: &str, options: Value| -> Vec<Message> {
        serde_json::from_value(json!([
            {"role":"user","content":"a"},
            {"role":"assistant","content":[
                {"type":"reasoning","text":"nghĩ","providerOptions":{vendor:options}},
                {"type":"text","text":"xong"}]},
            {"role":"user","content":"b"}]))
        .unwrap()
    };
    let body = |id: &str, messages: Vec<Message>| {
        let model = model(id, &ot_golden::json(&format!("providers/{id}.json")), None);
        model.endpoint().body(&Request {
            messages,
            ..Request::default()
        })
    };
    let claude = body("anthropic", turn("anthropic", json!({"signature":"s"})));
    assert_eq!(
        claude["messages"][1]["content"][0],
        json!({"type":"thinking","thinking":"nghĩ","signature":"s"})
    );
    // Unsigned thinking is dropped: the API would refuse it.
    let unsigned = body("anthropic", turn("google", json!({})));
    assert_eq!(unsigned["messages"][1]["content"].as_array().unwrap().len(), 1);
    let openai = body("openai", turn("openai", json!({"itemId":"rs_1"})));
    assert_eq!(openai["input"][1], json!({"type":"item_reference","id":"rs_1"}));
    let gemini = body("google", turn("google", json!({"thoughtSignature":"s"})));
    assert_eq!(
        gemini["contents"][1]["parts"][0],
        json!({"text":"nghĩ","thought":true,"thoughtSignature":"s"})
    );
    assert_eq!(
        body("nvidia", turn("x", json!({})))["messages"][1]["reasoning_content"],
        "nghĩ"
    );
    assert_eq!(
        body("groq", turn("x", json!({})))["messages"][1]["reasoning"],
        "nghĩ"
    );
    let details = json!({"reasoning_details":[{"type":"reasoning.text","text":"nghĩ","format":"unknown"}]});
    let routed = body("openrouter", turn("openrouter", details.clone()));
    assert_eq!(
        routed["messages"][1]["reasoning_details"],
        details["reasoning_details"]
    );
}
