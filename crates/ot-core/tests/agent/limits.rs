//! Request budgets, pruning near the context limit, final tools and compaction.

use crate::bench::{Bench, call, json, quick};
use ot_core::agent::{ErrorKind, Event, FinalTool, Outcome, summarize};
use ot_golden::mock::Reply;
use ot_llm::Message;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Never answers on its own.
fn restless(b: &Value, _: usize) -> Reply {
    if b["tool_choice"] == "none" {
        Reply::text("Tổng kết.")
    } else {
        call("current_time", json!({}))
    }
}

#[tokio::test]
async fn a_budget_ends_in_the_summary_before_it_runs_out() {
    for (max, sent) in [(6, 5), (1, 1)] {
        let bench = Bench::new(restless).await;
        let mut turn = bench.turn("Giá HPG?");
        turn.max_requests = Some(max);
        let ran = bench.run(turn).await;
        assert!(ran.sent.len() == sent && ran.tools_off(sent - 1) && ran.shown().contains("Tổng kết"));
        assert!(ran.has_notice(&format!("Gần chạm trần {max} request")));
    }
}

#[tokio::test]
async fn retries_spend_the_budget_and_nothing_passes_it() {
    let bench = Bench::new(|b, n| {
        if b["tool_choice"] == "none" {
            Reply::rate_limited()
        } else {
            restless(b, n)
        }
    })
    .await;
    let mut turn = bench.turn("Giá HPG?");
    turn.max_requests = Some(4);
    let ran = bench.run(turn).await;
    assert_eq!((ran.sent.len(), ran.done.outcome), (4, Outcome::Failed));
    // A later turn without a budget is not limited by the one before.
    let mut turn = bench.turn("x");
    turn.max_steps = Some(7);
    assert_eq!(bench.run(turn).await.sent.len(), 4 + 6 + 3);
}

#[tokio::test]
async fn a_dropped_stream_is_not_sent_again_past_the_budget() {
    let bench = Bench::new(|_, n| {
        if n == 0 {
            call("current_time", json!({}))
        } else {
            Reply::dropped("Kết")
        }
    })
    .await;
    let mut turn = bench.turn("x");
    turn.max_requests = Some(3);
    let ran = bench.run(turn).await;
    assert_eq!(
        (ran.sent.len(), ran.retries().len(), ran.done.outcome),
        (3, 1, Outcome::Failed)
    );
}

#[tokio::test]
async fn no_budget_at_all_is_a_setup_error() {
    let bench = Bench::new(restless).await;
    let mut turn = bench.turn("x");
    turn.max_requests = Some(0);
    let error = bench.try_run(turn, |_| {}).await.err().unwrap();
    assert!(error.to_string().contains("maxRequests") && bench.mock.bodies().is_empty());
}

#[tokio::test]
async fn near_the_limit_old_results_go_out_pruned_and_history_keeps_them() {
    let old = |i: usize| {
        let call =
            json!({ "type": "tool-call", "toolCallId": format!("o{i}"), "toolName": "big", "input": {} });
        let result = json!({ "type": "tool-result", "toolCallId": format!("o{i}"), "toolName": "big", "output": { "type": "text", "value": "CU ".repeat(4000) } });
        [
            json!({ "role": "user", "content": "hỏi" }),
            json!({ "role": "assistant", "content": [call] }),
            json!({ "role": "tool", "content": [result] }),
            json!({ "role": "assistant", "content": "đáp" }),
        ]
    };
    let history: Vec<Message> = serde_json::from_value((0..3).flat_map(old).collect()).unwrap();
    let bench = Bench::new(|_, n| match n {
        0 => call("current_time", json!({})).usage(9_000, 100),
        _ => Reply::text("Xong.").usage(2_000, 10),
    })
    .await;
    bench.registry.register(quick("big", |_| Ok("x".into())));
    let mut turn = bench.turn("x");
    (turn.history, turn.compact_at) = (history, Some(9_000));
    let ran = bench.run(turn).await;
    let copies: Vec<usize> = ran
        .sent
        .iter()
        .map(|b| json(&b["messages"]).matches("CU CU").count())
        .collect();
    assert!(copies[1] < copies[0], "{copies:?}");
    assert!(ran.has_notice("Context gần ngưỡng tự nén giữa lượt"));
    // What the prune kept out of the request still counts: the next turn compacts.
    assert!(ran.done.context_tokens > 2_010 + 2_000 && !ran.done.estimated);
}

#[tokio::test]
async fn a_run_with_a_final_tool_ends_in_it() {
    let bench = Bench::new(|b, _| match b["tool_choice"]["function"]["name"].as_str() {
        Some(name) => call(name, json!({})),
        None => call("boom", json!({})),
    })
    .await;
    bench.registry.register(quick("submit", |_| Ok("nhận".into())));
    let last = |bench: &Bench| {
        let mut turn = bench.turn("x");
        turn.final_tool = Some(FinalTool {
            name: "submit".into(),
            prompt: None,
        });
        turn
    };
    let ran = bench.run(last(&bench)).await;
    // Eight failed steps, then the final tool rather than an answer with tools off.
    assert_eq!(
        (ran.sent.len(), ran.tools().last(), ran.declared(8)),
        (9, Some(&"submit"), vec!["submit"])
    );

    let bench = Bench::new(|_, _| Reply::text("Văn xuôi.")).await;
    bench.registry.register(quick("submit", |_| Ok("nhận".into())));
    let mut turn = last(&bench);
    turn.max_steps = Some(1);
    let ran = bench.run(turn).await;
    assert!(ran.events.iter().any(|e| matches!(
        e,
        Event::Error {
            kind: ErrorKind::ToolChoice,
            ..
        }
    )));
}

#[tokio::test]
async fn a_summary_that_is_cut_or_too_long_is_not_used() {
    let head = || {
        vec![
            Message::user("một"),
            Message::assistant("a"),
            Message::user("hai"),
            Message::assistant("b"),
        ]
    };
    let bench = Bench::new(|_, n| match n {
        0 => Reply::error(
            400,
            json!({ "error": { "message": "prompt is too long: 200000 tokens > 131072 maximum" } }),
        ),
        1 => Reply::text("Tóm tắt."),
        _ => Reply::ending("Tóm", "length"),
    })
    .await;
    assert_eq!(
        summarize(&bench.turn(""), &head(), "TÓM TẮT").await.unwrap(),
        "Tóm tắt."
    );
    let sent = bench.mock.bodies();
    let (first, second) = (json(&sent[0]), json(&sent[1]));
    assert!(first.contains("một") && !second.contains("một") && second.contains("hai"));
    assert!(
        sent[1]["tool_choice"] == "none"
            && json(sent[1]["messages"].as_array().unwrap().last().unwrap()).contains("TÓM TẮT")
    );
    assert!(
        summarize(&bench.turn(""), &head(), "")
            .await
            .unwrap_err()
            .contains("bị cắt")
    );
}

/// Some models and gateways ignore `tool_choice`: nothing may run then, and the turn must end.
#[tokio::test]
async fn calls_with_tools_off_never_run() {
    let ran = Arc::new(AtomicUsize::new(0));
    let bench = Bench::new(|_, n| Reply::call(&format!("c{n}"), "boom", json!({ "n": n }))).await;
    let count = ran.clone();
    bench.registry.register(quick("boom", move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        Err("nguồn dữ liệu sập".into())
    }));
    let turn = bench.ask("FPT?").await;
    let off = ErrorKind::ToolChoice;
    assert_eq!((turn.sent.len(), ran.load(Ordering::Relaxed)), (9, 8));
    assert!(
        turn.events
            .iter()
            .any(|e| matches!(e, Event::Error { kind, .. } if *kind == off))
    );
    assert_eq!(turn.done.outcome, Outcome::Failed);

    // Words beside such a call are the answer.
    let bench =
        Bench::new(|_, n| Reply::calls("FPT giá 100.", &[(&format!("c{n}"), "boom", json!({}))])).await;
    let mut turn = bench.turn("FPT?");
    turn.max_steps = Some(1);
    let turn = bench.run(turn).await;
    assert_eq!(
        (turn.sent.len(), turn.answer().as_str(), turn.tools().len()),
        (1, "FPT giá 100.", 0)
    );
}
