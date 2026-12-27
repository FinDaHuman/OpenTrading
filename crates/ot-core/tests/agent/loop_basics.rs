use crate::bench::{Bench, call, failing_source, json, quick};
use ot_core::agent::{ErrorKind, Event, Outcome};
use ot_core::memory::{MemoryContext, MemoryItem, MemoryProvider};
use ot_golden::mock::Reply;
use ot_llm::Role;
use ot_llm::retry::FailureKind;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const NUDGE: &str = "If you still need data, call every independent tool at once";

#[tokio::test]
async fn calls_a_tool_feeds_the_result_back_and_answers() {
    let bench = Bench::new(|_, n| {
        if n == 0 {
            call("current_time", json!({}))
        } else {
            Reply::text("Xong.")
        }
    })
    .await;
    let ran = bench.ask("Mấy giờ rồi?").await;
    assert_eq!(
        ran.roles(),
        [Role::User, Role::Assistant, Role::Tool, Role::Assistant]
    );
    assert_eq!(
        (ran.done.outcome, ran.answer().as_str()),
        (Outcome::Completed, "Xong.")
    );
    let (ok, output) = ran.ends()[0];
    assert!(ok && output.contains("Vietnam time"));
    assert!(json(&ran.sent[1]["messages"]).contains("Vietnam time"));
    let at = |f: fn(&Event) -> bool| ran.events.iter().position(f).unwrap();
    assert!(at(|e| matches!(e, Event::ToolStart { .. })) < at(|e| matches!(e, Event::ToolEnd { .. })));
    assert!(at(|e| matches!(e, Event::ToolEnd { .. })) < at(|e| matches!(e, Event::Text(_))));
}

#[tokio::test]
async fn calls_of_one_step_run_together_and_answer_in_order() {
    let bench = Bench::new(|_, n| match n {
        0 => Reply::calls(
            "",
            &[
                ("a", "slow", json!({})),
                ("b", "current_time", json!({})),
                ("b", "slow", json!({})),
            ],
        ),
        _ => Reply::text("Xong."),
    })
    .await;
    bench.registry.register(quick("slow", |_| Ok("chậm".into())));
    let ran = bench.ask("x").await;
    let ids: Vec<&str> = ran.done.messages[2].as_parts_ids();
    assert_eq!(ids.len(), 3);
    assert_eq!(&ids[..2], ["a", "b"]);
    // An id used twice would pair both results with one call.
    assert_ne!(ids[2], "b");
}

trait Ids {
    fn as_parts_ids(&self) -> Vec<&str>;
}

impl Ids for ot_llm::Message {
    fn as_parts_ids(&self) -> Vec<&str> {
        ot_core::messages::results(self)
            .map(|r| r.tool_call_id.as_str())
            .collect()
    }
}

#[tokio::test]
async fn a_failed_or_unknown_tool_is_told_to_the_model() {
    for (tool, said) in [
        ("boom", "nguồn dữ liệu sập"),
        ("does_not_exist", "No tool \\\"does_not_exist\\\"."),
    ] {
        let bench = Bench::new(move |_, n| {
            if n == 0 {
                call(tool, json!({}))
            } else {
                Reply::text("Xong.")
            }
        })
        .await;
        let ran = bench.ask("x").await;
        assert!(!ran.ends()[0].0);
        assert!(json(&ran.sent[1]["messages"]).contains(said), "{tool}");
        assert_eq!(ran.done.outcome, Outcome::Completed);
    }
}

#[tokio::test]
async fn wrong_arguments_are_one_clear_line_each() {
    let bench = Bench::new(|_, n| match n {
        0 => call(
            "todo_write",
            json!({ "todos": [{ "content": "a", "status": "doing" }] }),
        ),
        1 => call("todo_write", json!("{\"todos\":")),
        _ => Reply::text("Xong."),
    })
    .await;
    let ran = bench.ask("x").await;
    assert!(
        ran.ends()[0]
            .1
            .starts_with("Invalid arguments for todo_write:\n- todos[0].status: must be one of")
    );
    assert!(ran.ends()[1].1.contains("are not valid JSON"));
}

#[tokio::test]
async fn retries_are_shown_and_only_the_failed_request_runs_again() {
    let bench = Bench::new(|_, n| match n {
        0 | 1 => Reply::rate_limited(),
        2 => call("current_time", json!({})),
        3 => Reply::error(503, json!({ "error": { "message": "overloaded" } })),
        _ => Reply::text("Xong."),
    })
    .await;
    let ran = bench.ask("x").await;
    assert_eq!((ran.sent.len(), ran.tools()), (5, vec!["current_time"]));
    assert_eq!(ran.retries(), [(1, 2), (2, 2), (1, 4)]);
    assert_eq!(ran.done.outcome, Outcome::Completed);
}

#[tokio::test]
async fn a_daily_quota_is_not_retried() {
    let bench = Bench::new(|_, _| {
        let quota = json!({ "quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier" });
        Reply::error(429, json!({ "error": { "code": 429, "message": "quota", "status": "RESOURCE_EXHAUSTED", "details": [{ "violations": [quota] }] } }))
    })
    .await;
    let ran = bench.ask("x").await;
    assert_eq!((ran.sent.len(), ran.retries().len()), (1, 0));
    assert!(ran.events.iter().any(|e| matches!(e, Event::Error { message, kind: ErrorKind::Model(FailureKind::DailyQuota) } if message.contains("hết quota trong ngày"))));
    assert_eq!(
        (ran.done.outcome, ran.answer().as_str()),
        (Outcome::Failed, "(lỗi)")
    );
}

#[tokio::test]
async fn each_round_of_results_gets_one_nudge_that_is_never_stored() {
    let bench = Bench::new(|b, _| {
        if b["tool_choice"] == "none" {
            Reply::text("Xong.")
        } else {
            call("current_time", json!({}))
        }
    })
    .await;
    let mut turn = bench.turn("x");
    turn.max_steps = Some(4);
    let ran = bench.run(turn).await;
    let nudges: Vec<usize> = ran
        .sent
        .iter()
        .map(|b| json(&b["messages"]).matches(NUDGE).count())
        .collect();
    assert_eq!(nudges, [0, 1, 1, 0]);
    assert!(ran.tools_off(3) && !ran.declared(3).is_empty());
    assert!(ran.has_notice("4 bước"));
    assert!(!ran.stored().contains(NUDGE));
}

#[tokio::test]
async fn a_route_that_refuses_words_after_results_gets_no_nudge() {
    let bench = Bench::new(|_, n| match n {
        0 => call("current_time", json!({})),
        1 => Reply::text(""),
        _ => Reply::text("Xong."),
    })
    .await;
    bench.config(json!({ "provider": "mistral" }));
    let ran = bench.ask("x").await;
    assert!(ran.tail(1).contains("Vietnam time") && ran.tail(2).contains("Vietnam time"));
    // The rescue cannot say anything there; tools off still makes the model answer.
    assert!(ran.tools_off(2));
    assert_eq!(ran.answer(), "Xong.");
}

#[tokio::test]
async fn a_data_gap_reaches_the_model_and_stays_on_record() {
    let bench = Bench::new(|_, n| {
        if n == 0 {
            call("mcp__ot__source", json!({}))
        } else {
            Reply::text("Thiếu dữ liệu.")
        }
    })
    .await;
    bench.registry.register(failing_source());
    let ran = bench.ask("x").await;
    assert!(ran.tail(1).contains("has not got data from: source") && ran.tail(1).contains(NUDGE));
    assert_eq!(ran.done.data_gaps, ["source"]);
    assert!(!ran.stored().contains("has not got data"));
}

#[tokio::test]
async fn a_run_of_failures_is_told_once_then_tools_go_off() {
    let bench = Bench::new(|b, _| {
        if b["tool_choice"] == "none" {
            Reply::text("Xong.")
        } else {
            call("boom", json!({}))
        }
    })
    .await;
    let ran = bench.ask("x").await;
    assert_eq!(ran.sent.len(), 9);
    let told = (0..9).filter(|n| {
        ran.tail(*n)
            .contains("steps in a row returned nothing but errors. Try another way")
    });
    assert_eq!(told.collect::<Vec<_>>(), [4]);
    assert!(!ran.tools_off(7) && ran.tools_off(8) && ran.tail(8).contains("tools are off for this step"));
}

#[tokio::test]
async fn stopping_mid_tool_leaves_a_history_that_can_be_sent() {
    let bench = Bench::new(|_, _| Reply::calls("Đang kiểm tra. ", &[("c", "hang", json!({}))])).await;
    let turn = bench.turn("x");
    let cancel = turn.cancel.clone();
    let ran = bench
        .try_run(turn, move |e| {
            if matches!(e, Event::ToolStart { .. }) {
                cancel.cancel();
            }
        })
        .await
        .unwrap();
    assert_eq!(
        (ran.done.outcome, ran.answer().as_str()),
        (Outcome::Aborted, "(đã dừng)")
    );
    assert_eq!(
        ran.roles(),
        [Role::User, Role::Assistant, Role::Tool, Role::Assistant]
    );
    assert_eq!(ran.stored().matches("Đang kiểm tra.").count(), 1);
    assert_eq!(
        ot_core::messages::close_dangling_calls(ran.done.messages, "").1,
        0
    );
}

#[tokio::test]
async fn a_silent_request_is_cut_but_a_long_tool_is_not() {
    let bench = Bench::new(|_, n| match n {
        0 => call("slow", json!({})),
        _ => Reply::text("Xong.").after(Duration::from_secs(5)),
    })
    .await;
    bench.registry.register(ot_core::tools::ToolDef::new(
        "slow",
        "",
        crate::bench::any(),
        Slow,
    ));
    let mut turn = bench.turn("x");
    turn.stall = Some(Duration::from_millis(250));
    let ran = bench.run(turn).await;
    assert_eq!(ran.ends(), [(true, "xong")]);
    assert!(ran.events.iter().any(|e| matches!(
        e,
        Event::Error {
            kind: ErrorKind::Stall,
            ..
        }
    )));
    assert_eq!(ran.done.outcome, Outcome::Failed);
}

struct Slow;

#[async_trait::async_trait]
impl ot_core::tools::Tool for Slow {
    async fn execute(
        &self,
        _: serde_json::Value,
        _: ot_core::tools::ToolContext,
    ) -> Result<ot_core::tools::Reply, String> {
        tokio::time::sleep(Duration::from_millis(600)).await;
        Ok("xong".into())
    }
}

#[tokio::test]
async fn a_dropped_stream_goes_on_without_running_the_tool_again() {
    let bench = Bench::new(|_, n| match n {
        0 => call("count", json!({})),
        1 => Reply::dropped("Kết quả: đang viết"),
        _ => Reply::text("Kết quả: xong."),
    })
    .await;
    let runs = Arc::new(AtomicU32::new(0));
    let count = runs.clone();
    bench.registry.register(quick("count", move |_| {
        Ok(format!("chạy lần {}", count.fetch_add(1, Ordering::SeqCst) + 1))
    }));
    let ran = bench.ask("x").await;
    assert_eq!(
        (ran.done.outcome, runs.load(Ordering::SeqCst), ran.sent.len()),
        (Outcome::Completed, 1, 3)
    );
    assert_eq!((ran.retracts(), ran.retries()), (vec![0], vec![(1, 2)]));
    assert!(ran.stored().contains("Kết quả: xong.") && !ran.stored().contains("đang viết"));
    assert!(json(&ran.sent[2]["messages"]).contains("chạy lần 1"));
}

#[tokio::test]
async fn a_stream_that_keeps_dropping_fails_the_turn() {
    let bench = Bench::new(|_, n| {
        if n == 0 {
            call("current_time", json!({}))
        } else {
            Reply::dropped("Kết")
        }
    })
    .await;
    let ran = bench.ask("x").await;
    assert_eq!(
        (ran.sent.len(), ran.retries().len(), ran.done.outcome),
        (4, 2, Outcome::Failed)
    );
    assert!(ran.events.iter().any(|e| matches!(e, Event::Error { message, .. } if message.starts_with("Kết nối tới model bị ngắt giữa chừng"))));
    assert!(ran.roles().contains(&Role::Tool));
}

#[tokio::test]
async fn reminders_are_kept_in_history_and_the_profile_is_not() {
    let bench = Bench::new(|_, _| Reply::text("Xong.")).await;
    std::fs::write(
        bench.dir.path().join("INVESTOR.md"),
        "# Hồ sơ\nHO-SO-MARKER: không dùng margin.",
    )
    .unwrap();
    let at = |time: &str| Some(format!("2026-09-28T{time}:00+07:00").parse().unwrap());
    let mut turn = bench.turn("câu 1");
    turn.now = at("10:00");
    let one = bench.run(turn).await;
    assert!(json(&one.sent[0]["messages"][0]).contains("HO-SO-MARKER"));
    assert!(one.stored().contains("phien_giao_dich") && !one.stored().contains("HO-SO-MARKER"));
    let mut turn = bench.turn("câu 2");
    (turn.now, turn.history, turn.prev_clock) = (at("10:05"), one.done.messages, one.done.clock);
    let two = bench.run(turn).await;
    let sent = json(&two.sent[1]["messages"]);
    // Same phase: the clock from turn 1 is still in history, no second copy is added.
    assert_eq!(
        (
            sent.matches("<phien_giao_dich>").count(),
            sent.matches("HO-SO-MARKER").count()
        ),
        (1, 1)
    );
    let roles: Vec<&str> = two.sent[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["role"].as_str())
        .collect();
    assert_eq!(roles, ["system", "user", "assistant", "user"]);
}

struct Notebook;

#[async_trait::async_trait]
impl MemoryProvider for Notebook {
    fn instructions(&self) -> Option<String> {
        Some("MEM-GUIDE".into())
    }

    async fn index(&self, _: &MemoryContext<'_>) -> Option<String> {
        Some("MEM-INDEX".into())
    }

    async fn recall(&self, _: &str, _: &MemoryContext<'_>) -> Vec<MemoryItem> {
        vec![MemoryItem {
            text: "MEM-RECALL".into(),
            title: Some("margin".into()),
        }]
    }
}

#[tokio::test]
async fn memory_reaches_the_model_and_the_user_is_told() {
    let card = "Đã rõ.\n<the_goi_y loai=\"rang_buoc\">\nnoi_dung: không dùng margin\ncau_goc: không dùng margin\n</the_goi_y>";
    let bench = Bench::new(move |_, _| Reply::text(card)).await;
    let mut turn = bench.turn("Từ giờ, không dùng margin");
    turn.memory = Some(Arc::new(Notebook));
    turn.cards = true;
    let ran = bench.run(turn).await;
    let sent = json(&ran.sent[0]);
    for part in [
        "<memory_policy>",
        "MEM-GUIDE",
        "<memory>",
        "MEM-INDEX",
        "<memory_lien_quan>",
        "MEM-RECALL",
    ] {
        assert!(sent.contains(part), "{part}");
    }
    assert!(ran.has_notice("Dùng 1 memory: margin"));
    // The card leaves the text, on screen and in history, and reaches the UI.
    assert_eq!((ran.shown().trim(), ran.answer().as_str()), ("Đã rõ.", "Đã rõ."));
    assert!(
        ran.events
            .iter()
            .any(|e| matches!(e, Event::Card(c) if c.text.as_deref() == Some("không dùng margin")))
    );
}

#[tokio::test]
async fn the_context_size_is_the_providers_count_or_an_estimate() {
    let bench = Bench::new(|_, n| {
        if n == 0 {
            Reply::text("a").usage(1200, 34)
        } else {
            Reply::text("b")
        }
    })
    .await;
    let one = bench.ask("x").await;
    assert_eq!(
        (one.done.context_tokens, one.done.estimated, one.done.billed),
        (1234, false, Some((1200, 34)))
    );
    let two = bench.ask("x").await;
    assert!(two.done.estimated && two.done.context_tokens > 500 && two.done.billed.is_none());
}
