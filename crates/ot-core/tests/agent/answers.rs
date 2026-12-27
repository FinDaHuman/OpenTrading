//! Answers beside a todo list, and how a turn is sent back later.

use crate::bench::{Bench, call};
use ot_golden::mock::Reply;
use ot_llm::Role;
use serde_json::{Value, json};

fn todos(items: &[(&str, &str)]) -> Value {
    json!({ "todos": items.iter().map(|(content, status)| json!({ "content": content, "status": status })).collect::<Vec<_>>() })
}

fn closing(text: &str) -> Reply {
    Reply::calls(
        text,
        &[("call_t", "todo_write", todos(&[("Lấy dữ liệu", "completed")]))],
    )
}

#[tokio::test]
async fn answering_and_closing_the_list_ends_the_turn() {
    let bench = Bench::new(|_, n| {
        if n == 0 {
            closing("Phân tích 3 mã xong.")
        } else {
            Reply::text("VCB: đi sâu.")
        }
    })
    .await;
    let one = bench.ask("Phân tích 3 mã").await;
    assert_eq!(
        (one.sent.len(), one.roles()),
        (1, vec![Role::User, Role::Assistant, Role::Tool])
    );
    // Next turn it is sent after its tool result, as providers want it.
    let mut turn = bench.turn("Đi sâu vào VCB");
    turn.history = one.done.messages;
    let two = bench.run(turn).await;
    let sent = two.sent[1]["messages"].as_array().unwrap();
    let roles: Vec<&str> = sent[1..].iter().filter_map(|m| m["role"].as_str()).collect();
    assert_eq!(roles, ["user", "assistant", "tool", "assistant", "user"]);
    assert!(sent[4]["content"].to_string().contains("Phân tích 3 mã xong."));
}

#[tokio::test]
async fn invented_figures_beside_a_closing_list_go_but_the_call_stays() {
    let bench = Bench::new(|_, n| match n {
        0 => closing("Tôi đã lấy dữ liệu tài chính của FPT.\n\nNguồn: `financial_ratios` · 05/11/2026.\n\nP/E 19,5 lần, ROE 27,2%."),
        _ => Reply::text("Chưa có dữ liệu FPT trong lượt này."),
    })
    .await;
    let ran = bench.ask("Phân tích FPT").await;
    assert!(!ran.stored().contains("19,5") && ran.stored().contains("call_t"));
}

#[tokio::test]
async fn a_list_left_open_is_retired_not_marked_done() {
    let open = todos(&[("Lấy giá", "in_progress"), ("Kết luận", "pending")]);
    let bench = Bench::new(move |_, n| {
        if n == 0 {
            call("todo_write", open.clone())
        } else {
            Reply::text("Câu trả lời thật.")
        }
    })
    .await;
    let ran = bench.ask("x").await;
    // While it is open, the nudge after the results lists it.
    assert!(ran.tail(1).contains("Open tasks:") && ran.tail(1).contains("Lấy giá"));
    assert_eq!(ran.done.retired_todos, 2);
    assert!(ran.answer().contains("Câu trả lời thật.") && !ran.stored().contains("completed"));
}

#[tokio::test]
async fn a_step_cap_ends_in_a_summary_that_stands() {
    for (first, last) in [
        (
            call("current_time", json!({})),
            "Tôi cần tra cứu thêm BCTC quý 3.",
        ),
        (Reply::text(""), "Xong."),
    ] {
        let bench = Bench::new(move |_, n| if n == 0 { first.clone() } else { Reply::text(last) }).await;
        bench.config(json!({ "maxSteps": 2 }));
        let ran = bench.ask("x").await;
        assert!(ran.sent.len() == 2 && ran.tools_off(1) && ran.has_notice("2 bước"));
        assert_eq!((ran.answer().as_str(), ran.done.unanswered), (last, false));
    }
}
