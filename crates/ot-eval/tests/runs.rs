//! The runner on the real agent loop, against a provider and a data server made for tests.
#![allow(clippy::unwrap_used)]

use async_trait::async_trait;
use ot_base::paths::Home;
use ot_core::chat::{Override, resolve_target};
use ot_core::permission::mode::Mode;
use ot_core::runtime::{Options, Runtime};
use ot_core::tools::{Reply as ToolReply, Tool, ToolContext, ToolDef};
use ot_eval::cassette::Cassette;
use ot_eval::ledger::{Ledger, spent_today};
use ot_eval::runner::{Run, Stated, ablated, pinned, prepare_home, questions, served};
use ot_eval::trace::{self, Trace};
use ot_golden::mcp::{Options as ServerOptions, Server};
use ot_golden::mock::{Mock, Reply};
use ot_llm::effort::Effort;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// Requests are counted for the whole process: one run at a time.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
const INVENTED: &str = "Tôi đã lấy dữ liệu. P/E 12,3 lần, ROE 24,1%.\nNguồn: financial_ratios";

type Answer = Result<String, String>;

struct Fake(Box<dyn Fn() -> Answer + Send + Sync>);

#[async_trait]
impl Tool for Fake {
    async fn execute(&self, _: Value, _: ToolContext) -> Result<ToolReply, String> {
        (self.0)().map(ToolReply::from)
    }
}

fn fake(name: &str, read_only: bool, run: impl Fn() -> Answer + Send + Sync + 'static) -> ToolDef {
    let mut def = ToolDef::new(
        name,
        "Giá giả",
        json!({ "type": "object", "properties": {} }),
        Fake(Box::new(run)),
    );
    def.read_only = read_only;
    def
}

struct Bench {
    mock: Mock,
    home: tempfile::TempDir,
    run: Run,
}

fn after_tools(body: &Value) -> usize {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "tool")
        .count()
}

/// Asks for the price, then answers.
fn usual(body: &Value, n: usize) -> Reply {
    if after_tools(body) > 0 {
        Reply::text("Giá là 64,27.")
    } else {
        Reply::call(&format!("call_{n}"), "fake_quote", json!({}))
    }
}

fn asked(ids: &[(&str, &str)]) -> Vec<ot_eval::runner::Question> {
    let list: Vec<Value> = ids.iter().map(|(id, group)| json!({ "id": id, "group": group, "question": "Giá FPT?", "now": "2026-03-10T10:00:00+07:00" })).collect();
    questions(&json!(list).to_string()).unwrap()
}

async fn bench(reply: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static) -> Bench {
    let mock = Mock::start(reply).await;
    let dir = tempfile::tempdir().unwrap();
    let home = Home::new(dir.path());
    let text = json!({ "input": ["text"], "output": ["text"] });
    let model = json!({ "id": "tooly", "name": "Tooly", "tool_call": true, "modalities": text });
    let catalog = json!({ "groq": { "id": "groq", "name": "Groq", "env": [], "npm": "@ai-sdk/groq", "api": mock.url, "models": { "tooly": model } } });
    std::fs::create_dir_all(home.catalog_cache_file().parent().unwrap()).unwrap();
    std::fs::write(home.catalog_cache_file(), catalog.to_string()).unwrap();
    std::fs::write(home.auth_file(), r#"{ "groq": { "type": "api", "key": "k" } }"#).unwrap();
    std::fs::write(home.config_file(), r#"{ "provider": "groq", "model": "tooly" }"#).unwrap();
    let work = dir.path().join("a").join("w");
    std::fs::create_dir_all(&work).unwrap();
    let runtime = Runtime::open(home.clone(), work, Options::default()).unwrap();
    let wanted = Override {
        provider: Some("groq".into()),
        model: Some("tooly".into()),
    };
    let target = resolve_target(&home, &runtime.harness.catalog, &wanted)
        .await
        .unwrap();
    runtime
        .registry
        .register(fake("fake_quote", true, || Ok("x".repeat(40_000))));
    let run = Run {
        runtime: Arc::new(runtime),
        target,
        questions: asked(&[("q1", "A")]),
        repeat: 1,
        timeout: Duration::from_secs(60),
        trace: Arc::new(Trace::new(None).unwrap()),
        ledger: Ledger::open(&home, "groq/tooly", 500, None),
        commit: None,
        settings: json!({}),
        ablated: Default::default(),
        yolo: false,
        memory: false,
        machine: false,
        turn_requests: None,
        failure_streak: (4, 8),
    };
    Bench { mock, home: dir, run }
}

struct Ran {
    events: Vec<Value>,
    runtime: Arc<Runtime>,
    bodies: Vec<Value>,
    home: tempfile::TempDir,
}

impl Bench {
    async fn go(self) -> Ran {
        let (trace, runtime) = (self.run.trace.clone(), self.run.runtime.clone());
        self.run.go().await.unwrap();
        let events = trace.lines();
        // Whatever the run wrote, the scorer reads.
        trace::read(&events.iter().map(|e| format!("{e}\n")).collect::<String>()).unwrap();
        Ran {
            events,
            runtime,
            bodies: self.mock.bodies(),
            home: self.home,
        }
    }
}

impl Ran {
    fn of(&self, kind: &str) -> Vec<&Value> {
        self.events.iter().filter(|e| e["type"] == kind).collect()
    }

    fn answer(&self) -> &Value {
        self.of("answer")[0]
    }
}

fn offers(body: &Value, tool: &str) -> bool {
    body["tools"]
        .as_array()
        .is_some_and(|t| t.iter().any(|t| t["function"]["name"] == tool))
}

#[tokio::test]
async fn a_trace_holds_what_the_model_saw_and_what_the_tool_returned() {
    let _one = ONE.lock().await;
    let ran = bench(usual).await.go().await;
    let head = ran.of("run")[0];
    assert!(
        head["trace_version"] == 1
            && head["harness"] == "opentrading"
            && head["model"] == "tooly"
            && head["permission_mode"] == "read-only"
    );
    let (call, shown, raw) = (
        ran.of("tool_call")[0],
        ran.of("tool_result")[0],
        ran.of("tool_raw")[0],
    );
    assert!(call["q"] == "q1" && call["rep"] == 1 && call["tool"] == "fake_quote" && call["step"] == 1);
    assert!(raw["call_id"] == call["call_id"] && raw["raw"].as_str().unwrap().len() == 40_000);
    assert!(shown["visible"].as_str().unwrap().len() < 40_000);
    let answer = ran.answer();
    assert!(
        answer["text"] == "Giá là 64,27." && answer["outcome"] == "completed" && answer["model_steps"] == 2,
        "{answer}"
    );
    // Its own moment, for the prompt and for current_time; and the usual nudge.
    assert!(ran.bodies[0]["messages"].to_string().contains("10/03/2026"));
    assert!(
        ran.bodies[1]["messages"]
            .to_string()
            .contains("If you still need data, call every independent tool at once")
    );
    let clock = ran.runtime.registry.get("current_time").unwrap();
    assert!(
        clock
            .tool
            .execute(json!({}), ToolContext::new("c"))
            .await
            .unwrap()
            .output
            .contains("10/03/2026 10:00:00")
    );
}

#[tokio::test]
async fn questions_share_nothing() {
    let _one = ONE.lock().await;
    let mut b = bench(usual).await;
    (b.run.questions, b.run.repeat) = (asked(&[("q1", "A"), ("q2", "F")]), 2);
    let ran = b.go().await;
    let names = |kind: &str| {
        ran.of(kind)
            .iter()
            .map(|a| format!("{}#{}", a["q"].as_str().unwrap(), a["rep"]))
            .collect::<Vec<_>>()
    };
    assert_eq!(names("answer"), ["q1#1", "q2#1", "q1#2", "q2#2"]);
    assert_eq!(names("tool_raw"), names("answer"));
    // Only long reports may search the web.
    assert!(
        !offers(&ran.bodies[0], "web_search")
            && offers(&ran.bodies[2], "web_search")
            && !offers(&ran.bodies[4], "web_search")
    );
    for body in &ran.bodies {
        assert!(!body.to_string().contains("[ref r2]"));
    }
}

#[tokio::test]
async fn a_draft_stays_visible_apart_and_a_rule_can_be_switched_off() {
    let _one = ONE.lock().await;
    let invents = |_: &Value, n: usize| {
        Reply::text(if n == 0 {
            INVENTED
        } else {
            "Không có dữ liệu."
        })
    };
    let ran = bench(invents).await.go().await;
    let answer = ran.answer();
    assert_eq!(
        answer["recoveries"],
        json!([{ "kind": "unfetched", "attempt": 1 }])
    );
    assert!(answer["text"] == "Không có dữ liệu." && answer["streamed"].as_str().unwrap().contains("12,3"));

    let mut b = bench(invents).await;
    b.run.ablated = ablated(&["gate-unfetched".into(), "todo".into(), "skills".into()]).unwrap();
    let ran = b.go().await;
    assert!(
        ran.answer()["recoveries"] == json!([]) && ran.answer()["text"].as_str().unwrap().contains("12,3")
    );
    assert!(ran.of("notice").is_empty());
    assert!(
        ran.runtime.registry.get("todo_write").is_none()
            && ran.runtime.registry.get("load_skill").is_none()
            && ran.runtime.skills().is_empty()
    );

    let mut b = bench(usual).await;
    b.run.ablated = ablated(&["tool-nudge".into()]).unwrap();
    assert!(
        !b.go().await.bodies[1]
            .to_string()
            .contains("If you still need data, call every independent tool")
    );
    assert!(
        ablated(&["gate-unfetchd".into()])
            .unwrap_err()
            .contains("gate-unfetchd")
    );
}

#[tokio::test]
async fn requests_count_retries_and_failures_do_not_stop_the_run() {
    let _one = ONE.lock().await;
    let ran = bench(|body, n| {
        if n == 0 {
            Reply::rate_limited()
        } else {
            usual(body, n)
        }
    })
    .await
    .go()
    .await;
    assert!(
        ran.answer()["model_steps"] == 2 && ran.answer()["requests"] == 3,
        "{}",
        ran.answer()
    );
    assert_eq!(ran.of("retry").len(), 1);

    let mut b = bench(|_, _| Reply::error(400, json!({ "error": { "message": "bad request" } }))).await;
    b.run.questions = asked(&[("q1", "A"), ("q2", "A")]);
    let ran = b.go().await;
    assert!(
        ran.of("answer").iter().all(|a| a["outcome"] == "failed")
            && ran.of("answer").len() == 2
            && !ran.of("error").is_empty()
    );
}

#[tokio::test]
async fn caps_stop_the_run_and_add_up_over_the_day() {
    let _one = ONE.lock().await;
    let day = tempfile::tempdir().unwrap();
    let day = Home::new(day.path());
    let mut b = bench(usual).await;
    b.run.ledger = Ledger::open(&day, "groq/tooly", 100, None);
    b.go().await;
    assert_eq!(spent_today(&day, "groq/tooly"), 2);
    let mut b = bench(usual).await;
    b.run.questions = asked(&[("q2", "A"), ("q3", "A")]);
    b.run.ledger = Ledger::open(&day, "groq/tooly", 4, None);
    let ran = b.go().await;
    assert_eq!(ran.of("answer").len(), 1);
    assert_eq!(
        ran.of("stopped"),
        [&json!({ "type": "stopped", "reason": "request-cap", "spent": 4, "cap": 4 })]
    );
    // Reached in the middle of a question: it is cut, and what was sent is booked.
    let mut b = bench(usual).await;
    b.run.ledger = Ledger::open(&day, "groq/tooly", 5, None);
    let ran = b.go().await;
    assert!(
        ran.answer()["outcome"] == "aborted" && ran.answer()["abort"] == "cap",
        "{}",
        ran.answer()
    );
    assert_eq!(spent_today(&day, "groq/tooly"), 5);
    // Another model has its own count.
    let mut b = bench(usual).await;
    b.run.ledger = Ledger::open(&day, "google/side", 1, None);
    assert_eq!(b.go().await.answer()["outcome"], "completed");
    assert_eq!(
        (spent_today(&day, "google/side"), spent_today(&day, "groq/tooly")),
        (0, 7)
    );

    // The hard cap refuses the next request, whatever the model.
    let mut b = bench(usual).await;
    b.run.questions = asked(&[("q1", "A"), ("later", "A")]);
    b.run.ledger = Ledger::open(&day, "groq/tooly", 100, Some(1));
    let ran = b.go().await;
    assert!(ran.bodies.len() == 1 && ran.answer()["abort"] == "cap");
    assert_eq!(ran.of("stopped")[0]["cap"], 1);
}

#[tokio::test]
async fn a_question_past_its_time_says_so() {
    let _one = ONE.lock().await;
    let mut b = bench(|_, _| Reply::text("muộn").after(Duration::from_secs(30))).await;
    b.run.timeout = Duration::from_millis(100);
    let ran = b.go().await;
    assert!(
        ran.answer()["outcome"] == "aborted" && ran.answer()["abort"] == "timeout",
        "{}",
        ran.answer()
    );
}

#[tokio::test]
async fn failing_sources_follow_the_thresholds_of_the_run() {
    let _one = ONE.lock().await;
    let mut b = bench(|body, n| {
        if body["tool_choice"] == "none" {
            Reply::text("Không lấy được dữ liệu.")
        } else {
            Reply::call(&format!("s{n}"), "mcp__data__source", json!({ "attempt": n }))
        }
    })
    .await;
    b.run
        .runtime
        .registry
        .register(fake("mcp__data__source", true, || {
            Err("MCP server \"data\" has a temporary error (HTTP 503)".into())
        }));
    b.run.failure_streak = (2, 4);
    let ran = b.go().await;
    let policy: Vec<_> = ran
        .of("notice")
        .into_iter()
        .filter_map(|n| n.get("failure_policy"))
        .cloned()
        .collect();
    assert_eq!(
        policy,
        [
            json!({ "action": "nudge", "streak": 2, "step": 2 }),
            json!({ "action": "stop", "streak": 4, "step": 4 })
        ]
    );
    assert_eq!(ran.of("tool_result").len(), 4);
    assert_eq!(ran.answer()["data_gaps"], json!(["source"]));
}

#[tokio::test]
async fn a_shell_call_says_what_became_of_it() {
    let _one = ONE.lock().await;
    let math = if cfg!(windows) {
        "(128.4/112-1)*100"
    } else {
        r#"awk 'BEGIN{printf "%.2f\n", (128.4/112-1)*100}'"#
    };
    let commands = [
        json!({ "command": math }),
        json!({ "command": "python -c \"print(128.4/112)\"" }),
        json!({ "command": "python tinh.py" }),
        json!({}),
    ];
    let mut b = bench(move |body, _| {
        let done = after_tools(body);
        match commands.get(done) {
            Some(input) => Reply::call(&format!("sh_{done}"), "shell", input.clone()),
            None => Reply::text("Tăng 14,64% (tự tính)."),
        }
    })
    .await;
    b.run.questions[0].question = "FPT từ 112 lên 128,4 là tăng bao nhiêu %?".into();
    let ran = b.go().await;
    let shown = ran.of("tool_result");
    assert_eq!(
        shown
            .iter()
            .map(|r| r["shell"]["route"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["math", "near-miss", "denied", "error"],
        "{shown:#?}"
    );
    assert!(
        shown[0]["visible"].as_str().unwrap().contains("14.64")
            && shown[0]["shell"]["exec_ms"].is_number()
            && shown[1]["shell"].get("exec_ms").is_none()
    );
    assert!(ran.of("error").is_empty() && ran.answer()["outcome"] == "completed");
    let text: String = ran.events.iter().map(|e| format!("{e}\n")).collect();
    let m = ot_eval::shell::metrics(&trace::read(&text).unwrap());
    assert_eq!(
        (m.commands, m.self_computed, m.operands.total, m.operands.traced),
        (4, 1, 4, 4)
    );
}

#[tokio::test]
async fn only_yolo_runs_what_would_ask() {
    let _one = ONE.lock().await;
    for yolo in [false, true] {
        let mut b = bench(usual).await;
        let ran_times = Arc::new(AtomicUsize::new(0));
        let count = ran_times.clone();
        b.run
            .runtime
            .registry
            .register(fake("fake_quote", false, move || {
                count.fetch_add(1, Ordering::Relaxed);
                Ok("64,27".into())
            }));
        b.run.yolo = yolo;
        let ran = b.go().await;
        assert_eq!(
            ran.of("run")[0]["permission_mode"],
            if yolo { "bypass" } else { "read-only" }
        );
        assert_eq!(ran_times.load(Ordering::Relaxed), usize::from(yolo));
        assert_eq!(ran.runtime.permissions.pending().len(), 0);
        assert_eq!(ran.runtime.registry.mode() == Mode::Bypass, yolo);
    }
}

#[tokio::test]
async fn every_question_gets_an_empty_notebook() {
    let _one = ONE.lock().await;
    for memory in [false, true] {
        let mut b = bench(usual).await;
        (b.run.memory, b.run.questions) = (memory, asked(&[("q1", "A"), ("q2", "A")]));
        let ran = b.go().await;
        assert_eq!(
            ran.of("run")[0]["memory"],
            if memory { "notebook" } else { "none" }
        );
        assert_eq!(ran.bodies.len(), 4);
        for body in &ran.bodies {
            assert_eq!(
                body["messages"][0]
                    .to_string()
                    .contains("The notebook (sổ ghi nhớ) holds notes"),
                memory
            );
            assert_eq!(offers(body, "memory_read"), memory);
        }
        assert_eq!(ran.home.path().join("memory.db").exists(), memory);
    }
}

#[test]
fn a_run_has_a_home_of_its_own() {
    let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let read = |name: &str| std::fs::read_to_string(to.path().join(name)).ok();
    std::fs::write(from.path().join("auth.json"), "{}").unwrap();
    std::fs::write(from.path().join("INVESTOR.md"), "hồ sơ riêng").unwrap();
    let mut stated = Stated {
        provider: "groq".into(),
        model: "tooly".into(),
        ..Stated::default()
    };
    let home = Home::new(from.path());
    assert_eq!(prepare_home(&home, to.path(), &stated).unwrap(), None);
    assert_eq!(
        (read("auth.json").as_deref(), read("INVESTOR.md")),
        (Some("{}"), None)
    );
    assert_eq!(
        read("config.json").unwrap(),
        r#"{"provider":"groq","model":"tooly"}"#
    );

    let (routing, warning) = pinned("openrouter", Some("deepseek, z"), true, Some("fp8")).unwrap();
    assert!(warning.is_none());
    stated = Stated {
        effort: Some(Effort::High),
        investor: Some("cố định".into()),
        deferral_off: true,
        routing,
        ..stated
    };
    let hash = prepare_home(&home, to.path(), &stated).unwrap().unwrap();
    assert!(hash.len() == 64 && read("INVESTOR.md").as_deref() == Some("cố định"));
    let config: Value = serde_json::from_str(&read("config.json").unwrap()).unwrap();
    assert!(config["efforts"]["groq"]["tooly"] == "high" && config["toolSearch"] == "off");
    assert_eq!(
        config["openrouter"]["routing"]["tooly"],
        json!({ "order": ["deepseek", "z"], "quantizations": ["fp8"], "allow_fallbacks": false })
    );

    assert!(
        pinned("groq", None, true, None).is_err() && pinned("groq", None, false, None).unwrap().1.is_none()
    );
    assert!(
        pinned("openrouter", None, false, None)
            .unwrap()
            .1
            .unwrap()
            .contains("--or-provider")
    );
    assert!(
        pinned("openrouter", Some("a"), false, None)
            .unwrap()
            .1
            .unwrap()
            .contains("--or-no-fallback")
    );
    let by = served(&[
        json!({ "type": "answer", "served_by": { "a": 2 } }),
        json!({ "type": "answer", "served_by": { "a": 1, "b": 1 } }),
        json!({ "type": "answer" }),
    ]);
    assert_eq!((by["a"], by["b"]), (3, 1));
}

#[test]
fn a_set_the_scorer_could_not_trust_is_refused() {
    let q = json!({ "id": "a", "group": "A", "question": "x", "now": "2026-03-10T10:00:00+07:00" });
    assert!(questions(&json!([q]).to_string()).is_ok());
    let (mut group, mut now) = (q.clone(), q.clone());
    (group["group"], now["now"]) = ("Z".into(), "hôm nay".into());
    for bad in [json!([]), json!([q, q]), json!([group]), json!([now])] {
        assert!(questions(&bad.to_string()).is_err(), "{bad}");
    }
}

async fn connected(home: &Path, tape: &Path, replay: bool) -> (Runtime, Arc<Cassette>) {
    let runtime = Runtime::open(Home::new(home), home.to_owned(), Options::default()).unwrap();
    let tape = Arc::new(Cassette::open(tape, replay).unwrap());
    assert!(runtime.mcp.tape.set(tape.clone()).is_ok());
    runtime.mcp.start(None).await;
    (runtime, tape)
}

#[tokio::test]
async fn a_recorded_server_answers_with_the_server_gone() {
    let server = Server::start(ServerOptions::default()).await;
    let home = tempfile::tempdir().unwrap();
    let config = json!({ "mcpServers": { "data": { "type": "http", "url": server.url } } });
    std::fs::write(home.path().join("mcp.json"), config.to_string()).unwrap();
    let tape = home.path().join("tape.jsonl");
    let (runtime, _) = connected(home.path(), &tape, false).await;
    let echo = "mcp__data__echo";
    let call = async |runtime: &Runtime, text: &str| {
        let def = runtime.registry.get(echo).unwrap();
        def.tool
            .execute(json!({ "text": text }), ToolContext::new("c"))
            .await
            .map(|r| r.output)
    };
    let heard = call(&runtime, "một").await.unwrap();
    let calls = server.counts.calls.load(Ordering::Relaxed);
    // A known request never reaches the server again.
    assert_eq!(call(&runtime, "một").await.unwrap(), heard);
    assert_eq!(server.counts.calls.load(Ordering::Relaxed), calls);
    let names = runtime.registry.names();
    runtime.mcp.stop().await;
    server.stop();

    let (runtime, cassette) = connected(home.path(), &tape, true).await;
    assert_eq!(runtime.registry.names(), names);
    assert_eq!(call(&runtime, "một").await.unwrap(), heard);
    assert_eq!(cassette.misses.load(Ordering::Relaxed), 0);
    assert!(
        call(&runtime, "hai")
            .await
            .unwrap_err()
            .contains("[replay] Không có trong bản ghi")
    );
    assert_eq!(cassette.misses.load(Ordering::Relaxed), 1);
}
