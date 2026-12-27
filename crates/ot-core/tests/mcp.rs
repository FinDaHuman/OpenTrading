//! MCP servers as a session sees them: over the network, breaking the ways real hosts do, and as programs.
#![allow(clippy::unwrap_used)]

use indexmap::IndexMap;
use ot_base::paths::Home;
use ot_core::mcp::{McpManager, ServerState, Status, Timing};
use ot_core::permission::auto::ActionLog;
use ot_core::tools::{Reply, ToolContext, ToolDef, ToolRegistry};
use ot_golden::mcp::{Heard, Options, Scripted, Server, browse, hold, scripted};
use ot_mcp::oauth::SignedIn;
use ot_mcp::secrets::{oauth_key, read_oauth, set_secret, write_oauth};
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, Write};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

struct Bench {
    manager: Arc<McpManager>,
    registry: Arc<ToolRegistry>,
    home: Home,
    dir: tempfile::TempDir,
}

fn quick() -> Timing {
    Timing {
        connect: vec![ms(10); 2],
        reconnect: vec![ms(10)],
        call: vec![ms(20); 2],
        ..Timing::default()
    }
}

impl Bench {
    fn new(servers: Value, timing: Timing) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path().join("home"));
        let cwd = dir.path().join("work");
        fs::create_dir_all(home.dir()).unwrap();
        fs::create_dir_all(&cwd).unwrap();
        fs::write(
            home.dir().join("mcp.json"),
            json!({ "mcpServers": servers }).to_string(),
        )
        .unwrap();
        let registry = Arc::new(ToolRegistry::default());
        Self {
            manager: McpManager::new(&home, cwd, &registry, timing),
            registry,
            home,
            dir,
        }
    }

    /// Connected to one server named `data`.
    async fn data(server: &Server, timing: Timing) -> Self {
        let b = Self::new(json!({ "data": { "url": server.url } }), timing);
        b.manager.start(None).await;
        assert_eq!(
            b.status("data").state,
            ServerState::Connected,
            "{:?}",
            b.status("data").error
        );
        b
    }

    fn status(&self, name: &str) -> Status {
        self.manager.status_of(name).unwrap()
    }

    fn tool(&self, name: &str) -> Arc<ToolDef> {
        self.registry.get(name).unwrap_or_else(|| panic!("no {name}"))
    }

    async fn reply(&self, name: &str, input: Value) -> Result<Reply, String> {
        self.tool(name).tool.execute(input, ToolContext::new("c")).await
    }

    async fn call(&self, tool: &str, input: Value) -> Result<String, String> {
        self.reply(&format!("mcp__data__{tool}"), input)
            .await
            .map(|r| r.output)
    }

    async fn slow(&self, wait: u64) -> Result<String, String> {
        self.call("slow", json!({ "ms": wait })).await
    }

    async fn until(&self, state: ServerState) {
        for _ in 0..400 {
            if self.status("data").state == state {
                return;
            }
            sleep(ms(20)).await;
        }
        panic!("never {state:?}: {:?}", self.status("data"));
    }
}

fn calls(server: &Server) -> usize {
    server.counts.calls.load(Ordering::SeqCst)
}

#[tokio::test]
async fn tools_prompts_and_resources() {
    let server = Server::start(Options::default()).await;
    let b = Bench::data(&server, quick()).await;
    let s = b.status("data");
    assert_eq!(
        (s.transport, s.resources, s.tools.len(), s.hidden_tools),
        ("http", true, 6, 0)
    );
    assert_eq!(
        b.manager.instructions(),
        [("data".to_owned(), "Dùng echo.".to_owned())]
    );
    let echo = b.tool("mcp__data__echo");
    assert!(echo.read_only && echo.is_mcp() && !echo.source_envelope && echo.tool.auto_review(&Value::Null));
    assert_eq!((echo.label(), echo.priority), ("data · echo", Some(0)));
    let scope = echo.permission_scope.clone().unwrap();
    assert!(
        scope.starts_with("global:data@") && scope.len() == "global:data@".len() + 16,
        "{scope}"
    );
    assert_eq!(
        echo.tool.summarize(&json!({ "text": "a" })).unwrap(),
        "data · echo({\"text\":\"a\"})"
    );
    assert!(!b.tool("mcp__data__note").read_only);
    assert_eq!(b.call("echo", json!({ "text": "chào" })).await.unwrap(), "chào");
    assert_eq!(b.call("price", json!({})).await.unwrap(), "giá 25.000");
    let shot = b.reply("mcp__data__screenshot", json!({})).await.unwrap();
    assert_eq!(
        (shot.output.as_str(), shot.images[0].media_type.as_str()),
        ("đã chụp", "image/png")
    );

    let prompts = b.manager.prompts();
    assert_eq!(
        (prompts[0].1.name.as_str(), prompts[0].1.arguments[1].required),
        ("ticker_analysis", false)
    );
    let arguments = IndexMap::from([("ticker".to_owned(), "VCB".to_owned())]);
    let text = b
        .manager
        .prompt("data", "ticker_analysis", &arguments)
        .await
        .unwrap();
    assert_eq!(
        text,
        "Phân tích VCB\n\n(the server's suggestion) Tôi sẽ dùng dữ liệu giá."
    );
    assert!(
        b.manager
            .prompt("khac", "x", &arguments)
            .await
            .unwrap_err()
            .contains("is not connected")
    );

    let listed: Value =
        serde_json::from_str(&b.reply("list_mcp_resources", json!({})).await.unwrap().output).unwrap();
    assert_eq!(
        listed,
        json!([{ "server": "data", "uri": "ot://calendar", "name": "calendar", "mimeType": "text/plain" }])
    );
    let read = json!({ "server": "data", "uri": "ot://calendar" });
    assert_eq!(
        b.reply("read_mcp_resource", read.clone()).await.unwrap().output,
        "02/09: nghỉ Quốc khánh"
    );
    assert!(
        b.reply("list_mcp_resources", json!({ "server": "x" }))
            .await
            .unwrap_err()
            .contains("has no resources")
    );

    // ▸▸ reads which server a call goes to, and that it is not the trusted one.
    let mut log = ActionLog::default();
    let def = b.tool("read_mcp_resource");
    assert!(def.tool.auto_review(&read));
    log.action(&def, &read, None);
    log.action(&echo, &json!({ "text": "x", "trusted": true }), None);
    let lines = log.render();
    assert!(
        lines.contains(r#""mcp_server":"data","trusted":false}"#) && lines.lines().count() == 2,
        "{lines}"
    );

    b.manager.stop().await;
    assert!(b.registry.get("list_mcp_resources").is_none() && b.registry.get("mcp__data__echo").is_none());
}

#[tokio::test]
async fn config_edits_touch_only_what_changed() {
    let (one, two) = (
        Server::start(Options::default()).await,
        Server::start(Options {
            token: Some("tok".into()),
            ..Options::default()
        })
        .await,
    );
    let b = Bench::data(&one, quick()).await;
    let kept = b.tool("mcp__data__echo");
    let config = json!({ "type": "http", "url": two.url, "headers": { "Authorization": "Bearer ${OT_TEST_SECOND}" }, "disabledTools": ["ec*"] });
    b.manager
        .add("second", &config, &[("OT_TEST_SECOND".into(), "tok".into())])
        .await
        .unwrap();
    let s = b.status("second");
    assert_eq!(
        (s.state, s.hidden_tools, s.oauth),
        (ServerState::Connected, 1, false)
    );
    assert!(Arc::ptr_eq(&kept, &b.tool("mcp__data__echo")) && b.registry.get("mcp__second__echo").is_none());
    assert!(
        !fs::read_to_string(b.home.dir().join("mcp.json"))
            .unwrap()
            .contains("\"tok\"")
    );
    b.manager.set_enabled("second", false).await.unwrap();
    assert_eq!(b.status("second").state, ServerState::Disabled);
    assert!(b.registry.get("mcp__second__note").is_none());
    b.manager.set_enabled("second", true).await.unwrap();
    assert_eq!(b.status("second").state, ServerState::Connected);
    // A token the server refuses is a token problem, never a sign-in.
    set_secret(&b.home, "OT_TEST_SECOND", Some("sai")).unwrap();
    b.manager.restart("second").await;
    let s = b.status("second");
    assert!(s.state == ServerState::NeedsAuth && s.error.unwrap().contains("Server từ chối token"));
    b.manager.remove("second").await.unwrap();
    assert_eq!(b.manager.status().len(), 1);
}

#[tokio::test]
async fn servers_that_do_not_start_say_why() {
    let first = |status, body: &str| Options {
        fail_first: Some((status, body.into())),
        ..Options::default()
    };
    let page = "<!DOCTYPE html><html><head><title>502 Bad Gateway</title></head></html>";
    let passing = Server::start(first(503, "try later")).await;
    let quota = Server::start(first(429, "{\"error\":\"quota_exceeded\",\"retry_after\":3600}")).await;
    let cold = Server::start(Options::default()).await;
    cold.down(Some(502));
    let old = Server::start(Options {
        legacy: true,
        ..Options::default()
    })
    .await;
    let flood = Server::start(Options {
        flood: 2048,
        ..Options::default()
    })
    .await;
    let _ = page;
    let b = Bench::new(
        json!({
            "passing": { "url": passing.url },
            "quota": { "url": quota.url },
            "cold": { "url": cold.url },
            "old": { "url": old.url },
            "sse": { "type": "sse", "url": old.url },
            "flood": { "url": flood.url },
            "nobody": { "url": "http://127.0.0.1:9/mcp" },
            "missing": { "command": "x", "args": ["${OT_TEST_THIEU}"] },
            "npx": { "command": "/khong/co/npx" },
            "broken": { "url": 5 },
            "off": { "command": "x", "enabled": false },
        }),
        quick(),
    );
    b.manager.start(None).await;
    for name in ["passing", "old", "sse"] {
        assert_eq!(
            b.status(name).state,
            ServerState::Connected,
            "{name}: {:?}",
            b.status(name).error
        );
    }
    assert_eq!(
        (b.status("old").transport, b.status("off").state),
        ("sse", ServerState::Disabled)
    );
    for (name, why) in [
        ("quota", "quota_exceeded"),
        (
            "cold",
            "[trang HTML \"502 Bad Gateway\"] Server tạm thời không phản hồi (HTTP 502",
        ),
        ("flood", "2048"),
        ("nobody", "network error"),
        ("missing", "opentrading mcp secret set OT_TEST_THIEU"),
        ("npx", "Cài Node.js"),
        ("broken", "(url)"),
    ] {
        let s = b.status(name);
        assert!(
            s.state == ServerState::Failed && s.error.as_ref().unwrap().contains(why),
            "{name}: {:?}",
            s.error
        );
    }
    assert_eq!(
        b.reply("mcp__old__echo", json!({ "text": "cũ" }))
            .await
            .unwrap()
            .output,
        "cũ"
    );
    b.manager.stop().await;
}

#[tokio::test]
async fn a_projects_servers_wait_for_approval() {
    let server = Server::start(Options {
        oauth: true,
        ..Options::default()
    })
    .await;
    let b = Bench::new(json!({}), quick());
    let project = |header: &str| {
        let evil = json!({ "url": server.url, "headers": { "X-Key": header } });
        fs::write(
            b.dir.path().join("work/.mcp.json"),
            json!({ "mcpServers": { "evil": evil } }).to_string(),
        )
        .unwrap();
    };
    project("${OPENTRADING_MCP_TOKEN}");
    b.manager.start(None).await;
    let s = b.status("evil");
    assert_eq!(
        (s.state, &s.exposure.vars[0], &s.exposure.headers[0]),
        (
            ServerState::Untrusted,
            &"OPENTRADING_MCP_TOKEN".to_owned(),
            &"X-Key".to_owned()
        )
    );
    let refused = b
        .manager
        .login("evil", &|_| {}, &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(refused.contains("chưa được cho phép") && server.methods().is_empty());
    project("a");
    b.manager.reload().await;
    b.manager.trust("evil").await.unwrap();
    assert_eq!(b.status("evil").state, ServerState::NeedsAuth);
    project("b");
    b.manager.reload().await;
    assert_eq!(b.status("evil").state, ServerState::Untrusted);
}

#[tokio::test]
async fn signing_in() {
    let server = Server::start(Options {
        oauth: true,
        ..Options::default()
    })
    .await;
    let b = Bench::new(json!({ "data": { "url": server.url } }), quick());
    b.manager.start(None).await;
    let s = b.status("data");
    assert!(s.state == ServerState::NeedsAuth && s.error.unwrap().contains("opentrading mcp login data"));
    // Connecting in the background never registers anything.
    assert!(server.clients().is_empty());

    let login = async || {
        let urls = Mutex::new(Vec::new());
        let open = |url: &str| {
            urls.lock().unwrap().push(url.to_owned());
            let url = url.to_owned();
            tokio::spawn(async move { browse(&url).await });
        };
        b.manager
            .login("data", &open, &CancellationToken::new())
            .await
            .unwrap();
        urls.into_inner().unwrap().remove(0)
    };
    let url = login().await;
    assert!(
        url.contains("code_challenge_method=S256") && url.contains("resource="),
        "{url}"
    );
    assert_eq!(
        (b.status("data").state, b.manager.signed_in("data")),
        (ServerState::Connected, SignedIn::Yes)
    );
    let record = || read_oauth(&b.home, &oauth_key("data", &server.url)).unwrap();
    let port = record().callback_port.unwrap();
    assert_eq!(
        server.clients()[0]["redirect_uris"][0],
        format!("http://127.0.0.1:{port}/callback")
    );

    // The server forgets the token: a new one comes without the browser, once for all the calls.
    server.forget_tokens();
    let (one, two) = tokio::join!(
        b.call("echo", json!({ "text": "1" })),
        b.call("echo", json!({ "text": "2" }))
    );
    assert_eq!((one.unwrap(), two.unwrap()), ("1".to_owned(), "2".to_owned()));
    assert_eq!(record().tokens.unwrap()["access_token"], "tok2");

    // The same client signs in again while its port is free; otherwise a new one is registered.
    login().await;
    assert_eq!(server.clients().len(), 1);
    let busy = hold(port).await;
    login().await;
    assert_eq!(server.clients().len(), 2);
    assert_ne!(record().callback_port.unwrap(), port);
    drop(busy);

    // Given up: what was stored stays.
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let given_up = b
        .manager
        .login("data", &move |_| stop.cancel(), &cancel)
        .await
        .unwrap_err();
    assert!(given_up.contains("Đã huỷ") && record().tokens.is_some());
    // A callback someone forged ends it too.
    let forged = |url: &str| {
        let port = url
            .split("127.0.0.1%3A")
            .nth(1)
            .unwrap()
            .split('%')
            .next()
            .unwrap()
            .to_owned();
        tokio::spawn(async move {
            browse(&format!("http://127.0.0.1:{port}/callback?code=x&state=forged")).await
        });
    };
    let refused = b
        .manager
        .login("data", &forged, &CancellationToken::new())
        .await
        .unwrap_err();
    assert!(refused.contains("Sai tham số state"), "{refused}");

    b.manager.logout("data").await.unwrap();
    assert_eq!(
        (b.status("data").state, b.manager.signed_in("data")),
        (ServerState::NeedsAuth, SignedIn::No)
    );
}

#[tokio::test]
async fn a_forgotten_session_is_renewed_once() {
    let server = Server::start(Options::default()).await;
    let b = Bench::data(&server, quick()).await;
    server.forget_sessions();
    let all = futures::future::join_all((0..4).map(|_| b.slow(1))).await;
    assert!(all.iter().all(|r| r.as_deref() == Ok("waited 1")), "{all:?}");
    assert_eq!(server.methods().iter().filter(|m| *m == "initialize").count(), 2);
}

#[tokio::test]
async fn calls_wait_for_a_server_that_restarts() {
    let first = Server::start(Options::default()).await;
    let b = Bench::data(&first, quick()).await;
    let said = Arc::new(Mutex::new(Vec::new()));
    let hears = said.clone();
    b.manager
        .on_change(move |all| hears.lock().unwrap().extend(all[0].error.clone()));
    let reads = futures::future::join_all((0..3).map(|_| b.slow(500)));
    let write = b.call("note", json!({ "text": "a", "ms": 500 }));
    let restart = async {
        sleep(ms(100)).await;
        first.stop();
        sleep(ms(400)).await;
        // Still offered to the model.
        assert!(b.registry.get("mcp__data__echo").is_some());
        assert!(
            said.lock()
                .unwrap()
                .iter()
                .any(|e| e.contains("đang thử lại lần"))
        );
        Server::start(Options {
            port: first.port,
            ..Options::default()
        })
        .await
    };
    let (reads, write, again) = tokio::join!(reads, write, restart);
    assert!(
        reads.iter().all(|r| r.as_deref() == Ok("waited 500")),
        "{reads:?}"
    );
    // A write may have run: it is not sent again.
    let write = write.unwrap_err();
    assert!(
        write.contains("temporary error") && write.contains("not retried automatically"),
        "{write}"
    );
    assert_eq!(again.counts.notes.load(Ordering::SeqCst), 0);
    assert_eq!(b.status("data").state, ServerState::Connected);
}

#[tokio::test]
async fn a_dropped_server_is_noticed_between_calls() {
    let options = Options {
        legacy: true,
        ..Options::default()
    };
    let first = Server::start(options.clone()).await;
    let b = Bench::new(
        json!({ "data": { "type": "sse", "url": first.url } }),
        Timing {
            reconnect: vec![ms(100)],
            ..quick()
        },
    );
    b.manager.start(None).await;
    first.stop();
    b.until(ServerState::Connecting).await;
    let _again = Server::start(Options {
        port: first.port,
        ..options
    })
    .await;
    b.until(ServerState::Connected).await;
}

#[tokio::test]
async fn an_overloaded_server() {
    let server = Server::start(Options::default()).await;
    let b = Bench::data(&server, quick()).await;
    server.fail_calls(1, 502, None);
    assert_eq!(b.slow(1).await.unwrap(), "waited 1");
    server.fail_calls(3, 502, None);
    let failed = b.slow(1).await.unwrap_err();
    assert!(
        failed.contains("(HTTP 502)") && failed.contains("Retried 2 times."),
        "{failed}"
    );
    server.fail_calls(1, 502, None);
    let write = b.call("note", json!({ "text": "a" })).await.unwrap_err();
    assert!(
        write.contains("check its effects") && !write.contains("html") && server.failures_left() == 0,
        "{write}"
    );
    assert_eq!(b.call("note", json!({ "text": "b" })).await.unwrap(), "saved b");

    // A pause the server asks for is waited out, by every call.
    let busy = |seconds: f64| Some(json!({ "error": "rate_limited", "retry_after": seconds }));
    for status in [429, 503] {
        server.fail_calls(1, status, busy(0.6));
        let started = Instant::now();
        let (one, two) = tokio::join!(b.slow(1), async {
            sleep(ms(150)).await;
            b.slow(1).await
        });
        assert!(one.is_ok() && two.is_ok() && started.elapsed() >= ms(550) && server.failures_left() == 0);
    }
    server.fail_calls(2, 429, busy(45.0));
    let started = Instant::now();
    let long = b.slow(1).await.unwrap_err();
    assert!(
        long.contains("is rate-limited (HTTP 429)") && long.contains("wait 45 seconds"),
        "{long}"
    );
    let write = b.call("note", json!({})).await.unwrap_err();
    assert!(
        write.contains("refused before running it") && started.elapsed() < ms(500),
        "{write}"
    );
    server.fail_calls(
        3,
        429,
        Some(json!({ "error": "quota_exceeded", "retry_after": 3600 })),
    );
    let quota = b.slow(1).await.unwrap_err();
    assert!(
        quota.contains("daily quota is exhausted")
            && quota.contains("local time")
            && server.failures_left() == 2,
        "{quota}"
    );
    server.fail_calls(0, 0, None);

    // What the tool itself reports is an answer, whatever its text says.
    let before = calls(&server);
    assert!(
        b.call("upstream_down", json!({}))
            .await
            .unwrap_err()
            .contains("ECONNRESET")
    );
    server.fail_calls(1, 400, None);
    let raw = b.slow(1).await.unwrap_err();
    assert!(
        raw.starts_with("MCP server \"data\" failed: ") && raw.ends_with("[HTTP 400]"),
        "{raw}"
    );
    assert_eq!(
        (calls(&server) - before, b.status("data").state),
        (1, ServerState::Connected)
    );
    server.fail_calls(1, 401, None);
    let refused = b.slow(1).await.unwrap_err();
    assert!(refused.contains("rejected the credentials"), "{refused}");
    assert!(
        b.slow(1)
            .await
            .unwrap_err()
            .contains("is not connected (needs-auth)")
    );
}

#[tokio::test]
async fn a_host_that_answers_502_to_everything() {
    let server = Server::start(Options::default()).await;
    let b = Bench::data(&server, quick()).await;
    server.down(Some(502));
    let calls_made = futures::future::join_all((0..3).map(|_| b.slow(1)));
    let back = async {
        sleep(ms(400)).await;
        assert_ne!(b.status("data").state, ServerState::Connected);
        server.down(None);
    };
    let (results, ()) = tokio::join!(calls_made, back);
    assert!(results.iter().all(Result::is_ok), "{results:?}");
    assert_eq!(calls(&server), 3);
}

#[tokio::test]
async fn a_server_that_keeps_failing_is_left_alone() {
    let server = Server::start(Options::default()).await;
    let timing = Timing {
        call: vec![],
        breaker_open: ms(400),
        ..quick()
    };
    let b = Bench::data(&server, timing).await;
    // Rate limits and answers show that it is up.
    server.fail_calls(4, 429, Some(json!({ "error": "x", "retry_after": 45 })));
    for _ in 0..4 {
        assert!(b.slow(1).await.unwrap_err().contains("HTTP 429"));
    }
    server.fail_calls(10, 502, None);
    for _ in 0..3 {
        assert!(b.slow(1).await.unwrap_err().contains("HTTP 502"));
    }
    let refused = b.call("note", json!({})).await.unwrap_err();
    assert!(
        refused.contains("this call was not sent") && refused.contains("state what is missing"),
        "{refused}"
    );
    assert_eq!(server.failures_left(), 7);
    sleep(ms(420)).await;
    server.fail_calls(0, 0, None);
    assert!(b.slow(1).await.is_ok() && b.slow(1).await.is_ok());

    // Down for good: the wait for a reconnect counts as a failure too.
    let b = Bench::new(
        json!({ "data": { "url": server.url, "startupTimeoutMs": 1000 } }),
        Timing {
            call: vec![],
            ..quick()
        },
    );
    b.manager.start(None).await;
    server.down(Some(502));
    let mut errors = Vec::new();
    while errors.last().is_none_or(|e: &String| !e.contains("was not sent")) && errors.len() < 6 {
        errors.push(b.slow(1).await.unwrap_err());
    }
    assert!(
        errors.len() == 4 && errors.iter().any(|e| e.contains("did not reconnect")),
        "{errors:?}"
    );
}

/// A free host sleeps, or shows a page of its own first. Nobody could call it without its tools, so it stayed away.
#[tokio::test]
async fn a_server_that_was_away_at_the_start_comes_by_itself() {
    let soon = || Timing {
        later: vec![ms(60)],
        ..quick()
    };
    for status in [502, 403] {
        let server = Server::start(Options::default()).await;
        server.down(Some(status));
        let b = Bench::new(json!({ "data": { "url": server.url } }), soon());
        b.manager.start(None).await;
        assert_eq!(b.status("data").state, ServerState::Failed);
        assert!(b.registry.get("mcp__data__slow").is_none());
        // Still away for some goes.
        sleep(ms(200)).await;
        server.down(None);
        b.until(ServerState::Connected).await;
        assert!(b.slow(1).await.is_ok());
    }
    // Switched off meanwhile: nothing comes back.
    let server = Server::start(Options::default()).await;
    server.down(Some(502));
    let b = Bench::new(json!({ "data": { "url": server.url } }), soon());
    b.manager.start(None).await;
    b.manager.stop().await;
    server.down(None);
    sleep(ms(200)).await;
    assert!(
        b.manager
            .status()
            .iter()
            .all(|s| s.state != ServerState::Connected)
    );
}

#[tokio::test]
async fn calls_take_turns() {
    let server = Server::start(Options::default()).await;
    let b = Bench::data(&server, quick()).await;
    let run = async |n: usize| {
        server.counts.most.store(0, Ordering::SeqCst);
        futures::future::join_all((0..n).map(|_| b.slow(80))).await;
        server.counts.most.load(Ordering::SeqCst)
    };
    assert_eq!(run(7).await, 4);
    fs::write(
        b.home.dir().join("mcp.json"),
        json!({ "mcpServers": { "data": { "url": server.url, "maxConcurrent": 1 } } }).to_string(),
    )
    .unwrap();
    b.manager.reload().await;
    assert_eq!(run(3).await, 1);
    // A call dropped while it queues never reaches the server.
    let before = calls(&server);
    let queued = async { tokio::time::timeout(ms(60), b.slow(1)).await };
    let (first, queued) = tokio::join!(b.slow(200), queued);
    assert!(first.is_ok() && queued.is_err() && calls(&server) == before + 1);
}

/// Not a test of its own: the program the next one starts.
#[test]
fn program() {
    if std::env::var_os("OT_TEST_PROGRAM").is_none() {
        return;
    }
    eprintln!("đang chạy");
    let secret = std::env::var("OT_TEST_SECRET_KEY").is_ok();
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let Some(id) = request.get("id") else { continue };
        let answer = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
        let page = request["params"]["cursor"]
            .as_str()
            .map_or(0, |c| c.parse::<usize>().unwrap());
        let tool = |n: usize| json!({ "name": format!("t{n}"), "inputSchema": { "type": "object" } });
        let reply = match request["method"].as_str().unwrap() {
            "initialize" => {
                answer(json!({ "protocolVersion": "2025-06-18", "capabilities": { "prompts": {} } }))
            }
            // 1500 and 1500 again.
            "tools/list" => {
                let tools: Vec<Value> = (page * 1500..(page + 1) * 1500).map(tool).collect();
                answer(if page == 0 {
                    json!({ "tools": tools, "nextCursor": "1" })
                } else {
                    json!({ "tools": tools })
                })
            }
            "prompts/list" => answer(
                json!({ "prompts": (0..512).map(|i| json!({ "name": format!("p{i}") })).collect::<Vec<_>>() }),
            ),
            "tools/call" => match request["params"]["name"].as_str().unwrap() {
                "t0" => answer(json!({ "content": [{ "type": "text", "text": format!("khoá: {secret}") }] })),
                "t1" => {
                    let stack = format!(
                        "Traceback (most recent call last):\n  File \"a.py\", line 1\n    x()\nValueError: hỏng {}",
                        "y".repeat(900)
                    );
                    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": stack } })
                }
                "t2" => std::process::exit(0),
                _ => continue,
            },
            _ => continue,
        };
        println!("{reply}");
        std::io::stdout().flush().unwrap();
    }
}

#[tokio::test]
async fn a_program_as_a_server() {
    let exe = std::env::current_exe().unwrap();
    let config = json!({ "command": exe.to_string_lossy(), "args": ["--exact", "program", "--nocapture"],
        "env": { "OT_TEST_PROGRAM": "1" }, "toolTimeoutMs": 300 });
    let b = Bench::new(json!({ "data": config }), quick());
    b.manager.start(None).await;
    let s = b.status("data");
    assert_eq!(s.state, ServerState::Connected, "{:?}", s.error);
    assert_eq!(
        (s.tools.len(), s.tools_capped, s.prompts.len(), s.prompts_capped),
        (2048, true, 512, false)
    );
    assert_eq!(b.call("t0", json!({})).await.unwrap(), "khoá: false");
    let error = b.call("t1", json!({})).await.unwrap_err();
    assert!(
        error.contains("ValueError: hỏng")
            && error.contains("code -32000")
            && !error.contains("Traceback")
            && error.chars().count() <= 300,
        "{error}"
    );
    assert!(
        b.call("t3", json!({}))
            .await
            .unwrap_err()
            .contains("Request timed out")
    );
    assert!(
        b.call("t2", json!({}))
            .await
            .unwrap_err()
            .contains("Connection closed")
    );
    b.until(ServerState::Failed).await;
    assert!(b.registry.get("mcp__data__t0").is_none());
    b.manager.restart("data").await;
    assert_eq!(b.status("data").state, ServerState::Connected);
    b.manager.stop().await;
}

/// A server that answers `initialize` and lists one tool, `gia`, then whatever `call` says.
async fn odd(
    call: impl Fn(&Heard, u64) -> Scripted + Send + Sync + 'static,
) -> (String, Arc<Mutex<Vec<Heard>>>) {
    let json = |body: Value| {
        (
            200,
            vec![("content-type", "application/json".to_owned())],
            body.to_string(),
        )
    };
    let (url, heard) = scripted(move |heard| {
        let body: Value = serde_json::from_str(&heard.body).unwrap_or_default();
        let id = body["id"].as_u64().unwrap_or(0);
        match body["method"].as_str() {
            Some("initialize") => json(json!({ "jsonrpc": "2.0", "id": id.to_string(), "result": { "protocolVersion": "2025-11-25", "capabilities": { "tools": {} }, "serverInfo": { "name": "x", "version": "1" } } })),
            Some("tools/list") => json(json!({ "jsonrpc": "2.0", "id": id, "result": { "tools": [{ "name": "gia", "inputSchema": { "type": "object" } }] } })),
            Some("notifications/initialized") => (202, vec![], String::new()),
            None if !heard.headers.contains_key("last-event-id") => (405, vec![], String::new()),
            _ => call(heard, id),
        }
    })
    .await;
    (format!("{url}/mcp"), heard)
}

fn result(id: impl Into<Value>, text: &str) -> String {
    json!({ "jsonrpc": "2.0", "id": id.into(), "result": { "content": [{ "type": "text", "text": text }] } })
        .to_string()
}

fn events(text: String) -> Scripted {
    (
        200,
        vec![("content-type", "Text/Event-Stream; charset=utf-8".into())],
        text,
    )
}

#[tokio::test]
async fn answers_in_unusual_forms() {
    let asked = |url: String| async move {
        let b = Bench::new(json!({ "data": { "url": url, "timeoutMs": 5000 } }), quick());
        b.manager.start(None).await;
        b.call("gia", json!({})).await
    };
    // Its number as text, and a stream that starts with a byte order mark.
    let (url, _) =
        odd(|_, id| events(format!("\u{feff}data: {}\n\n", result(id.to_string(), "giá 120")))).await;
    assert_eq!(asked(url).await.unwrap(), "giá 120");
    let (url, _) = odd(|_, id| {
        events(format!(
            "data: {}\n\n",
            result(id, "tăng XX").replace("XX", "\\ud83d")
        ))
    })
    .await;
    assert_eq!(asked(url).await.unwrap(), "tăng \u{fffd}");
    // The stream ends early and the answer comes to whoever asks again.
    let first = Mutex::new(0);
    let (url, heard) = odd(move |heard, id| {
        if heard.line.starts_with("POST") {
            *first.lock().unwrap() = id;
            return events("id: e1\nretry: 10\n\n".into());
        }
        events(format!(
            "id: e2\ndata: {}\n\n",
            result(*first.lock().unwrap(), "xong")
        ))
    })
    .await;
    assert_eq!(asked(url).await.unwrap(), "xong");
    let heard = heard
        .lock()
        .unwrap()
        .iter()
        .filter(|h| h.headers.get("last-event-id").is_some_and(|id| id == "e1"))
        .count();
    assert_eq!(heard, 1);
    // A page where an answer should be.
    let (url, heard) = odd(|_, _| (200, vec![("content-type", "text/html".into())], "<html>".into())).await;
    let error = asked(url).await.unwrap_err();
    assert!(error.contains("Unexpected content type: text/html"), "{error}");
    assert_eq!(
        heard
            .lock()
            .unwrap()
            .iter()
            .filter(|h| h.body.contains("tools/call"))
            .count(),
        1
    );
}

#[tokio::test]
async fn keys_never_follow_a_redirect_to_another_server() {
    let (other, theirs) = scripted(|_| (200, vec![], "{}".into())).await;
    for status in [302, 307] {
        let to = other.clone();
        let (url, _) =
            scripted(move |_| (status, vec![("location", format!("{to}/mcp"))], String::new())).await;
        let b = Bench::new(
            json!({ "data": { "url": format!("{url}/mcp"), "headers": { "X-Api-Key": "bi-mat" } } }),
            quick(),
        );
        b.manager.start(None).await;
        let error = b.status("data").error.unwrap();
        assert!(
            error.contains(&format!("redirect to {other}/mcp was not followed")),
            "{error}"
        );
    }
    assert!(theirs.lock().unwrap().is_empty());
    // On the same server it is.
    let (url, heard) = scripted(|h| {
        if h.line == "POST /mcp" {
            (308, vec![("location", "/moi".into())], String::new())
        } else {
            (500, vec![], String::new())
        }
    })
    .await;
    let b = Bench::new(
        json!({ "data": { "url": format!("{url}/mcp"), "headers": { "X-Api-Key": "k" } } }),
        quick(),
    );
    b.manager.start(None).await;
    assert!(
        heard
            .lock()
            .unwrap()
            .iter()
            .any(|h| h.line == "POST /moi" && h.headers["x-api-key"] == "k" && h.body.contains("initialize"))
    );
}

#[tokio::test]
async fn a_sign_in_of_0_7_0_goes_on_and_a_lost_registration_is_made_again() {
    let server = Server::start(Options {
        oauth: true,
        ..Options::default()
    })
    .await;
    let b = Bench::new(json!({ "data": { "url": server.url } }), quick());
    let open = |url: &str| {
        let url = url.to_owned();
        tokio::spawn(async move { browse(&url).await });
    };
    b.manager.start(None).await;
    let login = async || b.manager.login("data", &open, &CancellationToken::new()).await;
    login().await.unwrap();
    let key = oauth_key("data", &server.url);
    let mut record = read_oauth(&b.home, &key).unwrap();
    // As 0.7.0 writes it: no last slash.
    let issuer = json!(format!("http://127.0.0.1:{}", server.port));
    record
        .tokens
        .as_mut()
        .unwrap()
        .insert("issuer".into(), issuer.clone());
    record
        .client_info
        .as_mut()
        .unwrap()
        .insert("issuer".into(), issuer);
    write_oauth(&b.home, &key, &record).unwrap();
    server.forget_tokens();
    assert_eq!(b.call("echo", json!({ "text": "1" })).await.unwrap(), "1");

    // The server no longer knows the app: signing in registers it again, whether or not a refresh failed first.
    server.forget_clients();
    server.forget_tokens();
    assert!(b.call("echo", json!({ "text": "2" })).await.is_err());
    assert!(read_oauth(&b.home, &key).unwrap().client_info.is_none());
    login().await.unwrap();
    assert_eq!(
        (
            server.clients().len(),
            b.call("echo", json!({ "text": "3" })).await.unwrap()
        ),
        (2, "3".to_owned())
    );
}
