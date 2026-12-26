//! Ultradesk with a stand-in for the agents: the playbooks against what 0.7.0 did, then the engine's own rules.
#![allow(clippy::unwrap_used)]

use async_trait::async_trait;
use ot_base::paths::Home;
use ot_core::desk::approval::{Approvals, Decision};
use ot_core::desk::journal::recorded_runs;
use ot_core::desk::keyword::OptIn;
use ot_core::desk::notice::desk_notice;
use ot_core::desk::tool::{Deps, desk_run};
use ot_core::desk::{
    AgentStatus, Call, Cut, Desk, DeskError, Engine, Estimate, Meta, Playbook, RunStatus, RunView, Size,
    Start, Starter, playbooks,
};
use ot_core::permission::mode::Mode;
use ot_core::skills::loader::Root;
use ot_core::subagents::types::load_agents;
use ot_core::subagents::{AgentResult, AgentSource, Failure, Handle, SessionRef, StartSpec, Status, Tokens};
use ot_core::tools::ToolContext;
use ot_core::tools::def::Caller;
use ot_golden::plain;
use ot_llm::effort::Effort;
use ot_llm::retry::FailureKind;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{oneshot, watch};

type Answer = Arc<dyn Fn(&StartSpec, usize) -> AgentResult + Send + Sync>;

/// Answers instead of a model, after a wait; a cancelled one ends as stopped.
#[derive(Clone)]
struct Fake {
    started: Arc<Mutex<Vec<StartSpec>>>,
    /// Now, and the most at once.
    running: Arc<Mutex<(usize, usize)>>,
    answer: Answer,
    wait: Duration,
}

fn answered(value: Value) -> AgentResult {
    let base = AgentResult {
        status: Status::Completed,
        requests: 2,
        tokens: Tokens { input: 10, output: 5 },
        ..AgentResult::default()
    };
    match value {
        Value::String(text) => AgentResult { text, ..base },
        Value::Null => failed(FailureKind::Fatal),
        data => AgentResult {
            data: Some(data),
            ..base
        },
    }
}

fn failed(kind: FailureKind) -> AgentResult {
    AgentResult {
        status: Status::Failed,
        error: Some("hỏng".into()),
        failure: Some(Failure::Model(kind)),
        requests: 1,
        ..AgentResult::default()
    }
}

impl Fake {
    fn new(wait: u64, answer: impl Fn(&StartSpec, usize) -> AgentResult + Send + Sync + 'static) -> Self {
        Self {
            started: Arc::default(),
            running: Arc::default(),
            answer: Arc::new(answer),
            wait: Duration::from_millis(wait),
        }
    }

    fn count(&self) -> usize {
        self.started.lock().unwrap().len()
    }
}

impl Starter for Fake {
    fn start(&self, spec: StartSpec) -> Result<Handle, String> {
        let n = {
            let mut started = self.started.lock().unwrap();
            started.push(spec.clone());
            started.len() - 1
        };
        {
            let mut running = self.running.lock().unwrap();
            running.0 += 1;
            running.1 = running.1.max(running.0);
        }
        let (tell, done) = oneshot::channel();
        let answered = watch::Sender::new(false);
        let handle = Handle {
            id: format!("ag-{n}"),
            done,
            answered: answered.subscribe(),
        };
        let (fake, result) = (self.clone(), (self.answer)(&spec, n));
        tokio::spawn(async move {
            let cancel = spec.cancel.unwrap_or_default();
            let result = tokio::select! {
                biased;
                () = cancel.cancelled() => AgentResult { status: Status::Stopped, ..AgentResult::default() },
                () = tokio::time::sleep(fake.wait) => result,
            };
            fake.running.lock().unwrap().0 -= 1;
            answered.send_replace(true);
            let _ = tell.send(result);
        });
        Ok(handle)
    }
}

struct Bench {
    engine: Arc<Engine>,
    fake: Fake,
    dir: tempfile::TempDir,
}

fn bench(config: Value, fake: Fake, playbooks: Vec<Arc<dyn Playbook>>) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config.json"),
        json!({ "desk": config }).to_string(),
    )
    .unwrap();
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../agents");
    let agents = AgentSource::default();
    *agents.write().unwrap() = Arc::new(
        load_agents(&[Root {
            dir: shipped,
            source: ot_core::skills::schema::Source::Bundled,
        }])
        .0,
    );
    let engine = Engine::new(fake.clone(), agents, playbooks, Home::new(dir.path()));
    engine.attach_session(Some(session(&dir)));
    Bench { engine, fake, dir }
}

fn session(dir: &tempfile::TempDir) -> SessionRef {
    SessionRef {
        id: "s".into(),
        dir: dir.path().join("s"),
    }
}

impl Bench {
    async fn run(&self, name: &str, args: &Value, start: Start) -> RunView {
        self.engine
            .start(name, args, start, Arc::default())
            .unwrap()
            .done
            .await
            .unwrap()
    }

    async fn resume(&self, id: &str) -> RunView {
        self.engine
            .resume(id, Arc::default())
            .unwrap()
            .done
            .await
            .unwrap()
    }

    fn config(&self, config: Value) {
        std::fs::write(
            self.dir.path().join("config.json"),
            json!({ "desk": config }).to_string(),
        )
        .unwrap();
    }
}

const SCHEMAS: [&str; 6] = ["scorecard", "verdict", "claims", "check", "scope", "gaps"];

fn schema_name(schema: &Value) -> &'static str {
    SCHEMAS
        .into_iter()
        .find(|name| {
            let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/desk/schemas/{name}.json"));
            serde_json::from_str::<Value>(&std::fs::read_to_string(file).unwrap()).unwrap() == *schema
        })
        .unwrap()
}

/// Every prompt, setting, journal key, log line and report of fourteen recorded runs.
#[tokio::test]
async fn playbooks_do_what_they_did() {
    let old = ot_golden::json("desk.json");
    for (playbook, meta) in playbooks().iter().zip(old["metas"].as_array().unwrap()) {
        let m = playbook.meta();
        let ours = json!({ "name": m.name, "version": m.version, "description": m.description, "whenToUse": m.when_to_use, "agentTypes": m.agent_types, "phases": m.phases });
        assert_eq!(ours, *meta);
    }
    for old in old["scenarios"].as_array().unwrap() {
        let (name, size) = (
            old["playbook"].as_str().unwrap(),
            Size::parse(old["size"].as_str().unwrap()).unwrap(),
        );
        let here = format!("{name} {} {}", size.as_str(), old["args"]);
        let (answers, fallback) = (old["answers"].clone(), old["fallback"].clone());
        let fake = Fake::new(0, move |spec, _| {
            let label = &spec.description;
            let by_start = || {
                fallback
                    .as_object()
                    .into_iter()
                    .flatten()
                    .find(|(start, _)| label.starts_with(*start))
                    .map(|(_, v)| plain(v))
            };
            answered(
                answers
                    .get(label)
                    .map(plain)
                    .or_else(by_start)
                    .unwrap_or_else(|| format!("Trả lời của {label}.").into()),
            )
        });
        let b = bench(json!({ "staggerMs": 0, "maxConcurrent": 100 }), fake, playbooks());
        let cost = b.engine.estimate(name, &old["args"], size).unwrap();
        assert_eq!(
            json!({ "agents": cost.agents, "requests": cost.requests }),
            old["estimate"],
            "{here}"
        );
        let view = b
            .run(
                name,
                &old["args"],
                Start {
                    size: Some(size),
                    effort: None,
                },
            )
            .await;
        let mut calls: Vec<Value> = b.fake.started.lock().unwrap().iter().map(|s| {
            assert!(s.read_only && s.desk_run.as_ref() == Some(&view.id));
            json!({ "label": s.description, "type": s.kind, "prompt": s.prompt, "schema": s.schema.as_ref().map(schema_name), "effort": s.effort.map(Effort::as_str), "maxSteps": s.max_steps })
        }).collect();
        let mut wanted = old["calls"].as_array().unwrap().clone();
        for list in [&mut calls, &mut wanted] {
            list.sort_by_key(|c| c["label"].to_string());
        }
        for (ours, theirs) in calls.iter().zip(&wanted) {
            assert_eq!(ours, theirs, "{here}");
        }
        assert_eq!(calls.len(), wanted.len(), "{here}");
        let journal = std::fs::read_to_string(
            session(&b.dir)
                .dir
                .join("desk")
                .join(&view.id)
                .join("journal.jsonl"),
        )
        .unwrap_or_default();
        let mut keys: Vec<String> = journal
            .lines()
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["key"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        keys.sort();
        assert_eq!(json!(keys), old["journal"], "{here}");
        let phases: Vec<Value> = view
            .phases
            .iter()
            .map(|p| json!({ "title": p.title, "total": p.total, "done": p.done, "failed": p.failed }))
            .collect();
        let ours = json!({ "status": view.status.as_str(), "error": view.error, "result": view.result, "logs": view.logs, "phases": phases, "args": view.args });
        assert_eq!(ours, old["view"], "{here}");
    }
}

/// Some lookups side by side, then as many again, told apart by their number.
struct Lookups {
    meta: Meta,
    same: bool,
}

fn lookups(version: &'static str, same: bool) -> Vec<Arc<dyn Playbook>> {
    let meta = Meta {
        name: "tra",
        version,
        description: "",
        when_to_use: "",
        agent_types: &["tra-cuu"],
        phases: &["tra"],
    };
    vec![Arc::new(Lookups { meta, same })]
}

#[async_trait]
impl Playbook for Lookups {
    fn meta(&self) -> &Meta {
        &self.meta
    }

    fn parse(&self, args: &Value) -> Result<Value, String> {
        args["n"]
            .is_u64()
            .then(|| args.clone())
            .ok_or_else(|| "n: must be a number".into())
    }

    fn estimate(&self, args: &Value, _: Size) -> Estimate {
        let agents = args["n"].as_u64().unwrap_or(0) as u32;
        Estimate {
            agents,
            requests: agents * 6,
        }
    }

    fn summarize(&self, _: &Value) -> String {
        "tra".into()
    }

    async fn run(&self, desk: Desk) -> Result<String, DeskError> {
        let n = desk.args["n"].as_u64().unwrap();
        let ask = async |i: u64| {
            let prompt = if self.same {
                "hỏi".into()
            } else {
                format!("hỏi {i}")
            };
            let accept: ot_core::desk::engine::Accept =
                Box::new(|v| (v == "sai").then(|| "trả lời sai".into()));
            desk.text(Call {
                prompt,
                label: format!("tra {i}"),
                accept: Some(accept),
                ..Call::default()
            })
            .await
        };
        let found = desk.all((0..n).map(ask)).await;
        Ok(found
            .into_iter()
            .map(|f| f.unwrap_or_else(|| "-".into()))
            .collect::<Vec<_>>()
            .join(","))
    }
}

fn ok() -> Fake {
    Fake::new(10, |_, n| answered(format!("a{n}").into()))
}

fn fast() -> Value {
    json!({ "staggerMs": 0 })
}

fn count(view: &RunView, status: AgentStatus) -> usize {
    view.agents.iter().filter(|a| a.status == status).count()
}

#[tokio::test]
async fn caps_and_slots() {
    let n = |n: u64| json!({ "n": n });
    let b = bench(
        json!({ "staggerMs": 0, "maxConcurrent": 2 }),
        ok(),
        lookups("1", false),
    );
    let view = b.run("tra", &n(6), Start::default()).await;
    assert_eq!(
        (
            view.status,
            view.result.as_deref(),
            b.fake.running.lock().unwrap().1
        ),
        (RunStatus::Done, Some("a0,a1,a2,a3,a4,a5"), 2)
    );
    assert_eq!(
        (
            view.counters.agents,
            view.counters.requests,
            view.counters.tokens.input
        ),
        (6, 12, 60)
    );
    assert_eq!(
        b.engine
            .start("tra", &json!({}), Start::default(), Arc::default())
            .err()
            .unwrap(),
        "Invalid arguments for playbook tra: n: must be a number"
    );
    assert!(
        b.engine
            .estimate("khac", &n(1), Size::Small)
            .unwrap_err()
            .contains("Available: tra.")
    );

    // Three at once never pass a cap of two together.
    let b = bench(
        json!({ "maxAgents": 2, "staggerMs": 50 }),
        ok(),
        lookups("1", false),
    );
    let view = b.run("tra", &n(5), Start::default()).await;
    assert_eq!(
        (
            view.status,
            view.cut,
            b.fake.count(),
            count(&view, AgentStatus::Skipped)
        ),
        (RunStatus::Partial, Some(Cut::Agents), 2, 3)
    );
    assert!(desk_notice(&view).contains(&format!("Continue: /desk resume {}", view.id)));
    // The cap as it is now, for the agents this run starts.
    let again = b.resume(&view.id).await;
    assert_eq!(
        (again.cut, again.counters.cached, b.fake.count()),
        (Some(Cut::Agents), 2, 4)
    );
    assert_eq!(
        (b.resume(&view.id).await.status, b.fake.count()),
        (RunStatus::Done, 5)
    );

    let b = bench(
        json!({ "maxRequests": 3, "maxConcurrent": 1, "staggerMs": 0 }),
        ok(),
        lookups("1", false),
    );
    let view = b.run("tra", &n(4), Start::default()).await;
    assert_eq!((view.cut, b.fake.count()), (Some(Cut::Requests), 2));
}

#[tokio::test]
async fn quotas_and_rate_limits() {
    let n = json!({ "n": 4 });
    let quota = |spec: &StartSpec, _| {
        if spec.prompt == "hỏi 1" {
            failed(FailureKind::DailyQuota)
        } else {
            answered("ok".into())
        }
    };
    let b = bench(
        json!({ "maxConcurrent": 1, "staggerMs": 0 }),
        Fake::new(1, quota),
        lookups("1", false),
    );
    let view = b.run("tra", &n, Start::default()).await;
    assert_eq!(
        (
            view.cut,
            count(&view, AgentStatus::Done),
            count(&view, AgentStatus::Failed),
            count(&view, AgentStatus::Skipped)
        ),
        (Some(Cut::Quota), 1, 1, 2)
    );
    assert!(desk_notice(&view).contains(
        "1 agents failed, 2 agents did not run (their results are \"unverified\", not \"wrong\")."
    ));

    // Once: tried again, one agent at a time from there.
    let b = bench(
        fast(),
        Fake::new(5, |_, n| {
            if n == 0 {
                failed(FailureKind::RateLimit)
            } else {
                answered("ok".into())
            }
        }),
        lookups("1", false),
    );
    let view = b.run("tra", &n, Start::default()).await;
    assert_eq!(
        (view.status, view.counters.agents, b.fake.count()),
        (RunStatus::Done, 5, 5)
    );
    // Again on the retry: the run stops.
    let b = bench(
        json!({ "maxConcurrent": 1, "staggerMs": 0 }),
        Fake::new(1, |_, _| failed(FailureKind::RateLimit)),
        lookups("1", false),
    );
    let view = b.run("tra", &n, Start::default()).await;
    assert_eq!((view.cut, b.fake.count()), (Some(Cut::Rate), 2));
}

#[tokio::test]
async fn resuming() {
    let n = json!({ "n": 3 });
    let gaps = |spec: &StartSpec, n: usize| match (spec.prompt.as_str(), n) {
        ("hỏi 1", 0..3) => failed(FailureKind::Network),
        ("hỏi 2", 0..3) => answered("sai".into()),
        ("hỏi 0", _) => AgentResult {
            data_gaps: vec!["vn_news".into()],
            ..answered(format!("a{n}").into())
        },
        _ => answered(format!("a{n}").into()),
    };
    let b = bench(
        json!({ "staggerMs": 0, "effort": "low" }),
        Fake::new(1, gaps),
        lookups("1", false),
    );
    let view = b.run("tra", &n, Start::default()).await;
    assert_eq!(
        (view.status, view.result.as_deref()),
        (RunStatus::Done, Some("a0,-,-"))
    );
    assert_eq!(
        view.agents[2].error.as_deref(),
        Some("Unusable result: trả lời sai")
    );
    let warned = "Missing data: 1 agents answered without some sources";
    assert!(desk_notice(&view).contains(warned) && desk_notice(&view).contains("tra 0 (vn_news)"));
    // Other settings meanwhile: answered agents still come back, new ones use what holds now.
    b.config(json!({ "staggerMs": 0, "effort": "high", "model": "khac" }));
    let again = b.resume(&view.id).await;
    assert_eq!(
        (again.result.as_deref(), again.counters.cached),
        (Some("a0,a3,a4"), 1)
    );
    assert!(desk_notice(&again).contains(warned));
    let last = b.fake.started.lock().unwrap().last().unwrap().clone();
    assert_eq!(
        (last.effort, last.model.model.as_deref()),
        (Some(Effort::High), Some("khac"))
    );
    assert_eq!(recorded_runs(&session(&b.dir).dir)[0].status, "done");

    // An effort chosen for the run is kept.
    let chosen = b
        .run(
            "tra",
            &json!({ "n": 1 }),
            Start {
                effort: Some(Effort::Max),
                size: None,
            },
        )
        .await;
    assert_eq!(
        (b.resume(&chosen.id).await.effort, b.fake.count()),
        (Some(Effort::Max), 6)
    );
    assert!(
        b.engine
            .resume("dk-khong", Arc::default())
            .err()
            .unwrap()
            .contains("Không tìm thấy run")
    );

    // Identical calls keep their own places; another version reuses nothing.
    let b = bench(fast(), ok(), lookups("1", true));
    let view = b.run("tra", &n, Start::default()).await;
    assert_eq!(
        (b.resume(&view.id).await.result, b.fake.count()),
        (view.result, 3)
    );
    let newer = bench(fast(), ok(), lookups("2", true));
    newer.engine.attach_session(Some(session(&b.dir)));
    let again = newer.resume(&view.id).await;
    assert!(newer.fake.count() == 3 && again.logs[0].contains("(1 → 2)"));
}

#[tokio::test]
async fn stop_and_pause() {
    let n = json!({ "n": 4 });
    let slow = || Fake::new(80, |_, n| answered(format!("a{n}").into()));
    let started = async |b: &Bench, count: usize| {
        while b.fake.count() < count {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    let b = bench(
        json!({ "staggerMs": 0, "maxConcurrent": 2 }),
        slow(),
        lookups("1", false),
    );
    let run = b
        .engine
        .start("tra", &n, Start::default(), Arc::default())
        .unwrap();
    started(&b, 2).await;
    assert!(
        b.engine
            .resume(&run.id, Arc::default())
            .err()
            .unwrap()
            .contains("vẫn đang chạy")
            && b.engine.stop(&run.id)
    );
    let view = run.done.await.unwrap();
    assert_eq!(
        (view.status, b.fake.count(), count(&view, AgentStatus::Skipped)),
        (RunStatus::Stopped, 2, 4)
    );
    assert!(!b.engine.stop(&run.id) && !desk_notice(&view).contains("Continue"));

    // Paused: those running end, the queued ones wait.
    let run = b
        .engine
        .start("tra", &n, Start::default(), Arc::default())
        .unwrap();
    started(&b, 4).await;
    assert!(b.engine.pause(&run.id, true) && !b.engine.pause(&run.id, true));
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        (b.fake.count(), b.engine.get(&run.id).unwrap().status),
        (4, RunStatus::Paused)
    );
    assert!(b.engine.pause(&run.id, false));
    assert_eq!(
        (run.done.await.unwrap().status, b.fake.count()),
        (RunStatus::Done, 6)
    );
    let run = b
        .engine
        .start("tra", &n, Start::default(), Arc::default())
        .unwrap();
    started(&b, 8).await;
    b.engine.pause(&run.id, true);
    assert_eq!(
        (b.engine.stop_all(), run.done.await.unwrap().status),
        (1, RunStatus::Stopped)
    );
}

#[tokio::test]
async fn siblings_wait_for_the_first_ones_cache() {
    let b = bench(
        json!({ "staggerMs": 5000, "maxConcurrent": 5 }),
        Fake::new(60, |_, _| answered("ok".into())),
        lookups("1", false),
    );
    let run = b
        .engine
        .start("tra", &json!({ "n": 5 }), Start::default(), Arc::default())
        .unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(b.fake.count(), 1);
    let done = tokio::time::timeout(Duration::from_secs(2), run.done).await;
    assert_eq!(
        (done.unwrap().unwrap().status, b.fake.running.lock().unwrap().1),
        (RunStatus::Done, 4)
    );
}

#[tokio::test]
async fn the_tool_asks_before_it_runs() {
    let b = bench(fast(), Fake::new(0, |_, _| answered(Value::Null)), playbooks());
    let approvals = Arc::new(Approvals::default());
    let mode = Arc::new(Mutex::new(Mode::ReadOnly));
    let seen = mode.clone();
    let home = Home::new(b.dir.path());
    let def = desk_run(Deps {
        engine: b.engine.clone(),
        approvals: approvals.clone(),
        catalog: ot_llm::catalog::CatalogStore::with_url(&home, "http://127.0.0.1:9/none"),
        home,
        mode: Arc::new(move || *seen.lock().unwrap()),
    });
    let old = ot_golden::json("tools/notebook.json");
    let old = old
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "desk_run")
        .unwrap()
        .clone();
    assert_eq!(def.description, old["description"].as_str().unwrap());
    let input = json!({ "sang_loc": { "tickers": ["fpt", "HPG"] }, "size": "medium" });
    let call = async |opt_in: Option<OptIn>, answer: Option<Decision>, input: &Value| {
        let mut ctx = ToolContext::new("c");
        ctx.caller = Arc::new(Caller {
            desk: opt_in,
            ..Caller::default()
        });
        let user = async {
            let answer = answer?;
            loop {
                if let Some(card) = approvals.head() {
                    approvals.answer(answer);
                    return Some(card);
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        let (ready, card) = tokio::join!(def.tool.prepare(input, &ctx), user);
        ctx.prepared = ready?;
        Ok::<_, String>((def.tool.execute(input.clone(), ctx).await?.output, card))
    };
    let yes = Decision {
        run: true,
        size: Size::Small,
        effort: None,
        remember: false,
    };
    let (said, card) = call(Some(OptIn::Keyword), Some(yes), &input).await.unwrap();
    let card = card.unwrap();
    assert!(
        said.contains("playbook sang-loc, size small (~3 agents, ~18 requests)"),
        "{said}"
    );
    assert!(
        card.first_time
            && card.summary == "2 mã: FPT, HPG"
            && card.size == Size::Medium
            && card.estimates.len() == 4
    );
    let (said, _) = call(Some(OptIn::Keyword), Some(Decision { run: false, ..yes }), &input)
        .await
        .unwrap();
    assert!(said.contains("did not allow playbook sang-loc"));
    // ▸▸ asks once for each; then no card, unless the request did not allow runs.
    *mode.lock().unwrap() = Mode::Auto;
    let saved = || std::fs::read_to_string(b.dir.path().join("config.json")).unwrap_or_default();
    // A yes to a run the model came up with itself is for that run alone.
    call(None, Some(yes), &input).await.unwrap();
    assert!(!saved().contains("sang-loc"), "{}", saved());
    call(Some(OptIn::Command), Some(yes), &input).await.unwrap();
    assert!(
        std::fs::read_to_string(b.dir.path().join("config.json"))
            .unwrap()
            .contains("sang-loc")
    );
    assert!(
        call(Some(OptIn::Session), None, &input)
            .await
            .unwrap()
            .0
            .contains("size medium")
    );
    let (_, card) = call(None, Some(yes), &input).await.unwrap();
    assert!(!card.unwrap().first_time);
    for bad in [
        json!({}),
        json!({ "sang_loc": { "tickers": ["FPT"] } }),
        json!({ "sang_loc": { "tickers": ["FPT", "không phải mã"] } }),
        json!({ "nganh": { "nganh": "thép" }, "tranh_bien": { "ticker": "FPT" } }),
    ] {
        assert!(call(Some(OptIn::Keyword), None, &bad).await.is_err());
    }
    // The turn ends while the card waits.
    let ctx = ToolContext::new("c");
    let cancel = ctx.cancel.clone();
    let (ready, ()) = tokio::join!(def.tool.prepare(&input, &ctx), async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel.cancel();
    });
    assert!(ready.is_err() && approvals.head().is_none());
}
