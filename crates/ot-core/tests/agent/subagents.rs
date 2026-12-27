//! Subagents through the main agent's tools, with one mock provider for both.

use crate::bench::{Bench, call, quick};
use ot_core::memory::stored::StoredMemory;
use ot_core::notices::agent_notice;
use ot_core::subagents::tools::{message_tools, spawn_subagent};
use ot_core::subagents::types::parse_agent;
use ot_core::subagents::{
    AgentSource, AgentType, Change, Manager, SessionRef, Setup, StartSpec, Status, View,
};
use ot_core::tools::ToolDef;
use ot_core::tools::def::Caller;
use ot_golden::mock::Reply;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

fn agent(front: &str) -> AgentType {
    parse_agent(&format!("---\ndescription: x\n{front}\n---\nCHỈ DẪN RIÊNG")).unwrap()
}

/// The manager wired to a bench as the runtime does it, and the notices of finished background runs.
fn wire(bench: &Bench, agents: Vec<AgentType>) -> (Arc<Manager>, mpsc::UnboundedReceiver<View>) {
    let source = AgentSource::default();
    *source.write().unwrap() = Arc::new(agents);
    let manager = Manager::new(Setup {
        harness: bench.harness.clone(),
        registry: Arc::downgrade(&bench.registry),
        skills: Arc::default(),
        agents: source,
        instructions: Arc::new(Vec::new),
        constraints: Some(Arc::new(StoredMemory::new(&bench.harness.home))),
    });
    bench.registry.register(spawn_subagent(manager.clone()));
    message_tools(manager.clone())
        .into_iter()
        .for_each(|def| bench.registry.register(def));
    let (tell, finished) = mpsc::unbounded_channel();
    manager.on_change(move |change| {
        if let Change::Finished(view) = change {
            tell.send(view.clone()).unwrap();
        }
    });
    (manager, finished)
}

fn spawn(what: &str, more: Value) -> Reply {
    call("spawn_subagent", brief(what, more))
}

fn brief(what: &str, more: Value) -> Value {
    let mut input = json!({ "description": what, "task": format!("Việc {what}"), "purpose": "trả lời", "questions": ["Số nào?"], "output": "ngắn" });
    input
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    input
}

fn is_child(body: &Value) -> bool {
    !body["messages"][0].to_string().contains("CHILD") && body["messages"][1].to_string().contains("mức kỹ")
}

/// The end of the conversation: some models get a reminder after each tool result.
fn last(body: &Value) -> String {
    let messages = body["messages"].as_array().unwrap();
    json!(messages[messages.len().saturating_sub(2)..]).to_string()
}

fn spec(what: &str) -> StartSpec {
    StartSpec {
        kind: "nghien-cuu".into(),
        description: what.into(),
        prompt: format!("{what} (mức kỹ: vừa)."),
        caller: Arc::new(Caller {
            conversation: Some(what.into()),
            ..Caller::default()
        }),
        ..StartSpec::default()
    }
}

fn session(bench: &Bench) -> SessionRef {
    SessionRef {
        id: "s1".into(),
        dir: bench.dir.path().join("sessions").join("s1"),
    }
}

#[tokio::test]
async fn a_child_works_on_its_own_and_hands_back_a_report() {
    let bench = Bench::new(|body, n| match (is_child(body), n) {
        (false, 0) => spawn("Định giá FPT", json!({})),
        (true, 1) => call("mcp__ot__source", json!({})),
        (true, _) => Reply::text("FPT P/E 20 lần.").usage(1000, 50),
        _ => Reply::text("Tóm lại: 20 lần."),
    })
    .await;
    bench.registry.register(crate::bench::failing_source());
    bench.registry.register(ToolDef {
        main_agent_only: true,
        ..quick("phien_cu", |_| Ok("x".into()))
    });
    bench.registry.register(ToolDef {
        source: Some("memory:notebook".into()),
        ..quick("memory_read", |_| Ok("x".into()))
    });
    let (manager, _) = wire(&bench, vec![agent("name: nghien-cuu")]);
    manager.attach_session(Some(session(&bench)));
    let store =
        ot_memory::Store::open(&bench.dir.path().join("memory.db"), ot_memory::Options::default()).unwrap();
    store
        .write(|w| {
            w.add_constraint(
                ot_memory::types::ConstraintKind::Constraint,
                "Không margin",
                ot_memory::types::Source::Manual,
            )
        })
        .unwrap();
    let ran = bench.ask("Định giá FPT giúp tôi").await;
    let child = &ran.sent[1];
    let system = child["messages"][0].to_string();
    // Its own prompt, type and the user's constraints; nothing of the conversation or of memory.
    assert!(
        system.contains("CHỈ DẪN RIÊNG")
            && system.contains("Không margin")
            && !child.to_string().contains("giúp tôi"),
        "{system}"
    );
    let tools = child["tools"].to_string();
    for name in [
        "spawn_subagent",
        "todo_write",
        "send_message",
        "phien_cu",
        "memory_read",
    ] {
        assert!(!tools.contains(&format!("\"{name}\"")), "{name}");
    }
    let report = last(&ran.sent[3]);
    assert!(
        report.contains("FPT P/E 20 lần.")
            && report.contains("failed sources not recovered")
            && report.contains("<subagent_meta>"),
        "{report}"
    );
    let view = &manager.list()[0];
    assert_eq!(
        (
            view.status,
            view.requests,
            view.tool_count,
            view.tokens.input,
            view.model.as_str()
        ),
        (Status::Completed, 2, 1, 1000, "groq · tooly")
    );
    let saved = std::fs::read_to_string(
        session(&bench)
            .dir
            .join("subagents")
            .join(format!("agent-{}.jsonl", view.id)),
    )
    .unwrap();
    let kinds: Vec<Value> = saved
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["type"].clone())
        .collect();
    assert_eq!(
        kinds,
        [
            "agent_meta",
            "message",
            "message",
            "message",
            "message",
            "agent_end"
        ]
    );
}

#[tokio::test]
async fn slots_types_and_bad_calls() {
    let bench = Bench::new(|_, _| Reply::text("Xong.").after(Duration::from_millis(40))).await;
    let (manager, _) = wire(
        &bench,
        vec![
            agent("name: nghien-cuu\ntools: [\"current_time\"]\nmaxSteps: 3"),
            agent("name: an\nlisted: false"),
        ],
    );
    bench.config(json!({ "subagents": { "maxConcurrent": 2 } }));
    let most = Arc::new(Mutex::new(0));
    let (watch, seen) = (Arc::downgrade(&manager), most.clone());
    manager.on_change(move |_| {
        let running = watch.upgrade().map_or(0, |m| {
            m.list().iter().filter(|v| v.status == Status::Running).count()
        });
        let mut most = seen.lock().unwrap();
        *most = running.max(*most);
    });
    let runs: Vec<_> = (0..5)
        .map(|i| {
            manager
                .start(StartSpec {
                    agent: manager.agent_type("nghien-cuu"),
                    ..spec(&format!("slot-{i}"))
                })
                .unwrap()
        })
        .collect();
    for run in runs {
        assert_eq!(run.done.await.unwrap().status, Status::Completed);
    }
    assert_eq!(*most.lock().unwrap(), 2);
    let tools = bench.mock.bodies()[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].clone())
        .collect::<Vec<_>>();
    assert_eq!(tools, ["current_time", "load_skill"]);

    let def = bench.registry.get("spawn_subagent").unwrap();
    assert!(
        def.description.contains("- nghien-cuu: x")
            && def
                .description
                .ends_with("Other types (call by name when a skill asks): an.")
    );
    let ctx = ot_core::tools::ToolContext::new("c");
    let unknown = def
        .tool
        .execute(brief("x", json!({ "subagent_type": "la" })), ctx)
        .await
        .unwrap_err();
    assert!(
        unknown.contains("- nghien-cuu: x (Tools: current_time)") && unknown.ends_with("Other types: an."),
        "{unknown}"
    );
    let nothing = manager.start(StartSpec {
        agent: Some(Arc::new(agent("name: k\ntools: [\"khong_co\"]"))),
        ..spec("k")
    });
    assert!(nothing.err().unwrap().contains("has no tools"));
}

#[tokio::test]
async fn background_runs_go_on_and_take_more_work() {
    let bench = Bench::new(|body, _| {
        let last = last(body);
        let reply = |text: &str| Reply::text(text).after(Duration::from_millis(60));
        if last.contains("Thêm quý 3") {
            reply("Quý 3 ổn.")
        } else if last.contains("Nốt quý 4") {
            reply("Quý 4 ổn.")
        } else {
            reply("Quý 2 ổn.")
        }
    })
    .await;
    let (manager, mut finished) = wire(&bench, vec![]);
    manager.attach_session(Some(session(&bench)));
    let tool = |name: &str, input: Value| {
        let def = bench.registry.get(name).unwrap();
        async move {
            def.tool
                .execute(input, ot_core::tools::ToolContext::new("c"))
                .await
                .map(|r| r.output)
        }
    };
    let ctx = ot_core::tools::ToolContext::new("c");
    let parent = ctx.cancel.clone();
    let spawn = bench.registry.get("spawn_subagent").unwrap();
    let started = spawn
        .tool
        .execute(brief("quét", json!({ "run_in_background": true })), ctx)
        .await
        .unwrap()
        .output;
    // Esc on the main answer does not stop what runs behind it.
    parent.cancel();
    let id = manager.list()[0].id.clone();
    assert!(started.starts_with(&format!("Subagent {id} started in the background")));
    let queued = tool("send_message", json!({ "to": id, "message": "Thêm quý 3" }))
        .await
        .unwrap();
    assert!(queued.starts_with("Message queued"));
    let view = finished.recv().await.unwrap();
    assert_eq!((view.text.as_str(), view.requests), ("Quý 3 ổn.", 2));
    assert!(agent_notice(&view).contains(&format!(
        "agent_id: {id} · type: nghien-cuu · description: quét · status: done"
    )));
    // Finished: it goes on with its conversation.
    assert!(
        tool("send_message", json!({ "to": id, "message": "Nốt quý 4" }))
            .await
            .unwrap()
            .contains("continuing in the background")
    );
    assert_eq!(finished.recv().await.unwrap().text, "Quý 4 ổn.");
    assert!(bench.mock.bodies()[2].to_string().contains("Quý 2 ổn."));
    assert_eq!(
        tool("stop_agent", json!({ "id": id })).await.unwrap(),
        format!("Subagent {id} is no longer running (status: completed).")
    );

    // The app started again: rebuilt from its transcript.
    let (manager, mut finished) = wire(&bench, vec![]);
    assert!(
        tool("send_message", json!({ "to": id, "message": "x" }))
            .await
            .unwrap_err()
            .starts_with(&format!("No subagent \"{id}\""))
    );
    manager.attach_session(Some(session(&bench)));
    tool("send_message", json!({ "to": id, "message": "Thêm quý 3" }))
        .await
        .unwrap();
    assert_eq!(finished.recv().await.unwrap().text, "Quý 3 ổn.");
    assert!(bench.mock.bodies()[3].to_string().contains("Quý 4 ổn."));
    // Another session is open when it ends: nobody is told.
    tool("send_message", json!({ "to": id, "message": "Nốt quý 4" }))
        .await
        .unwrap();
    manager.attach_session(None);
    assert!(
        tokio::time::timeout(Duration::from_millis(300), finished.recv())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn stopping() {
    let bench = Bench::new(|body, _| {
        if is_child(body) {
            call("hang", json!({}))
        } else {
            spawn("chờ", json!({}))
        }
    })
    .await;
    let (manager, mut finished) = wire(&bench, vec![]);
    let turn = bench.turn("x");
    let (cancel, watch) = (turn.cancel.clone(), manager.clone());
    let stop = tokio::spawn(async move {
        while watch.list().first().is_none_or(|v| v.tool_count == 0) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        cancel.cancel();
    });
    bench.run(turn).await;
    stop.await.unwrap();
    while manager.list()[0].status.is_active() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(
        (manager.list()[0].status, manager.list()[0].tools[0].ok),
        (Status::Stopped, Some(false))
    );

    let run = manager
        .start(StartSpec {
            background: true,
            ..spec("nền")
        })
        .unwrap();
    let mut answered = run.answered.clone();
    answered.wait_for(|a| *a).await.unwrap();
    assert!(manager.stop(&run.id) && run.done.await.unwrap().status == Status::Stopped);
    assert_eq!(finished.recv().await.unwrap().status, Status::Stopped);
    // Waiting for a slot.
    bench.config(json!({ "subagents": { "maxConcurrent": 1 } }));
    let (one, two) = (
        manager.start(spec("một")).unwrap(),
        manager.start(spec("hai")).unwrap(),
    );
    assert!(manager.stop(&two.id));
    assert_eq!(
        (two.done.await.unwrap().status, manager.stop_all()),
        (Status::Stopped, 1)
    );
    drop(one);
}

#[tokio::test]
async fn a_structured_result_is_asked_for_until_it_comes() {
    let good = Arc::new(Mutex::new(true));
    let answers = good.clone();
    let bench = Bench::new(move |body, n| {
        let forced = body["tool_choice"].is_object();
        match n {
            0 => call("tra_ket_qua", json!({ "gia": "sai kiểu" })),
            _ if forced && *answers.lock().unwrap() => call("tra_ket_qua", json!({ "gia": 12.5 })),
            _ => Reply::text("Giá là 12,5."),
        }
    })
    .await;
    let (manager, _) = wire(&bench, vec![]);
    let schema =
        json!({ "type": "object", "properties": { "gia": { "type": "number" } }, "required": ["gia"] });
    let start = || {
        manager
            .start(StartSpec {
                schema: Some(schema.clone()),
                max_steps: Some(3),
                ..spec("giá")
            })
            .unwrap()
            .done
    };
    let result = start().await.unwrap();
    assert_eq!(
        (result.status, result.data),
        (Status::Completed, Some(json!({ "gia": 12.5 })))
    );
    assert!(
        bench
            .mock
            .bodies()
            .iter()
            .any(|b| last(b).contains("You have not called tra_ket_qua"))
    );
    *good.lock().unwrap() = false;
    let failed = start().await.unwrap();
    assert_eq!(
        (failed.status, failed.failure.map(|f| f.as_str())),
        (Status::Failed, Some("invalid-output"))
    );
    assert!(failed.error.unwrap().contains("after 5 turns"));
}

#[tokio::test]
async fn models_effort_and_silence() {
    let bench = Bench::new(|body, _| {
        if last(body).contains("im lặng") {
            Reply::text("…").after(Duration::from_millis(4000))
        } else {
            Reply::text("Xong.")
        }
    })
    .await;
    let (manager, _) = wire(&bench, vec![]);
    let run = async |config: Value, spec: StartSpec| {
        bench.config(config);
        let run = manager.start(spec).unwrap();
        let result = run.done.await.unwrap();
        (result, manager.get(&run.id).unwrap())
    };
    let (_, view) = run(
        json!({ "subagents": { "provider": "mistral", "model": "tooly" } }),
        spec("a"),
    )
    .await;
    assert_eq!((view.model.as_str(), view.notice), ("mistral · tooly", None));
    let (result, view) = run(
        json!({ "subagents": { "provider": "openai", "model": "gpt" } }),
        spec("b"),
    )
    .await;
    assert!(result.status == Status::Completed && view.notice.unwrap().contains("dùng model của phiên"));
    let (_, view) = run(json!({ "subagents": { "model": "auto" } }), spec("c")).await;
    assert!(view.model == "groq · tooly" && view.notice.unwrap().contains("Không tìm thấy model lite"));
    let (result, _) = run(
        json!({ "subagents": { "provider": "groq", "model": "plain" } }),
        spec("d"),
    )
    .await;
    assert!(result.status == Status::Failed && result.error.unwrap().contains("does not support tool calls"));
    let (result, _) = run(json!({ "subagents": { "idleMs": 1000 } }), spec("im lặng")).await;
    assert_eq!(
        (result.status, result.error.as_deref()),
        (
            Status::Stopped,
            Some("The subagent made no progress for 1 s, so it was stopped.")
        )
    );
}

#[tokio::test]
async fn children_share_the_turns_budget() {
    let bench = Bench::new(|body, n| match (is_child(body), n) {
        (false, 0) => spawn("một", json!({})),
        (false, _) => Reply::text("Trả lời."),
        _ => call("current_time", json!({})),
    })
    .await;
    wire(&bench, vec![]);
    let capped = |max| {
        let mut turn = bench.turn("x");
        turn.max_requests = Some(max);
        turn
    };
    let ran = bench.run(capped(8)).await;
    assert!(
        ran.answer() == "Trả lời." && ran.sent.len() <= 8,
        "{}",
        ran.sent.len()
    );
    let bench = Bench::new(|_, n| {
        if n == 0 {
            spawn("một", json!({}))
        } else {
            Reply::text("Tự làm.")
        }
    })
    .await;
    wire(&bench, vec![]);
    let mut turn = bench.turn("x");
    turn.max_requests = Some(5);
    let ran = bench.run(turn).await;
    assert!(
        last(&ran.sent[1]).contains("Not started: 2 model requests are left") && ran.answer() == "Tự làm."
    );
}

/// Two at once: each running child keeps its three requests, so only one of them fits.
#[tokio::test]
async fn a_batch_shares_the_room() {
    let bench = Bench::new(|body, n| match (is_child(body), n) {
        (false, 0) => Reply::calls(
            "",
            &[
                ("a", "spawn_subagent", brief("một", json!({}))),
                ("b", "spawn_subagent", brief("hai", json!({}))),
            ],
        ),
        (false, _) => Reply::text("Trả lời."),
        _ => Reply::text("Báo cáo.").after(Duration::from_millis(100)),
    })
    .await;
    wire(&bench, vec![]);
    let mut turn = bench.turn("x");
    turn.max_requests = Some(8);
    let ran = bench.run(turn).await;
    let ends = ran.ends();
    assert_eq!(ends.iter().filter(|e| e.0).count(), 1, "{ends:?}");
    let refused = ends.iter().find(|e| !e.0).unwrap().1;
    assert!(
        refused.contains("Not started: 2 model requests are left for another subagent"),
        "{refused}"
    );
}

/// An agent of an ultradesk run may only read, also when it is taken up again after a restart.
#[tokio::test]
async fn a_desk_agent_stays_read_only_after_a_restart() {
    let bench = Bench::new(|_, _| Reply::text("Ổn.")).await;
    let mut writes = quick("writes", |_| Ok("đã ghi".into()));
    writes.read_only = false;
    bench.registry.register(writes);
    let mut reads = quick("reads", |_| Ok("số".into()));
    reads.read_only = true;
    bench.registry.register(reads);
    let (manager, _finished) = wire(&bench, vec![]);
    manager.attach_session(Some(session(&bench)));
    let mut ids = Vec::new();
    for (what, desk) in [("thường", None), ("desk", Some("dk-1".to_owned()))] {
        let started = manager
            .start(StartSpec {
                agent: Some(Arc::new(agent("name: moi\ntools: [\"*\"]"))),
                kind: "moi".into(),
                read_only: desk.is_some(),
                desk_run: desk,
                ..spec(what)
            })
            .unwrap();
        ids.push(started.id);
        started.done.await.unwrap();
    }
    let (manager, mut finished) = wire(&bench, vec![agent("name: moi\ntools: [\"*\"]")]);
    manager.attach_session(Some(session(&bench)));
    for id in &ids {
        let def = bench.registry.get("send_message").unwrap();
        let input = json!({ "to": id, "message": "tiếp" });
        def.tool
            .execute(input, ot_core::tools::ToolContext::new("c"))
            .await
            .unwrap();
        finished.recv().await.unwrap();
    }
    let has = |n: usize, tool: &str| bench.mock.bodies()[n]["tools"].to_string().contains(tool);
    assert_eq!([has(2, "writes"), has(3, "writes")], [true, false]);
    assert!(has(0, "writes") && !has(1, "writes") && has(3, "reads"));
}
