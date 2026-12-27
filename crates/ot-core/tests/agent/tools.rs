//! Which tools a request offers, and what a call by another name does.

use crate::bench::{Bench, call, json, quick};
use ot_core::tools::ToolDef;
use ot_core::tools::builtin::tool_search;
use ot_golden::mock::Reply;
use serde_json::json;
use std::sync::Arc;

/// tool_search and `n` tools of the MCP server "big".
fn fill(bench: &Bench, n: usize) {
    bench.registry.register(tool_search(
        Arc::downgrade(&bench.registry),
        Arc::new(Vec::new),
        Arc::default(),
    ));
    for i in 0..n {
        let name = format!("mcp__big__t{i:03}");
        let def = quick(&name, |input| Ok(format!("chạy {input}")));
        bench.registry.register(ToolDef {
            description: if i == 7 {
                "Lịch sử giá cổ phiếu theo ngày".into()
            } else {
                "x".into()
            },
            schema: json!({ "type": "object", "properties": { "symbol": { "type": "string" } } }),
            source: Some("mcp:big".into()),
            priority: Some(0),
            deferrable: true,
            checked: false,
            ..def
        });
    }
}

#[tokio::test]
async fn a_loaded_tool_can_be_called_at_the_next_step_and_turn() {
    let bench = Bench::new(|_, n| match n {
        0 => call("tool_search", json!({ "query": "select:t001,big/t002" })),
        1 => call("mcp__big__t001", json!({ "symbol": "FPT" })),
        _ => Reply::text("Xong."),
    })
    .await;
    fill(&bench, 130);
    let one = bench.ask("giá FPT").await;
    assert!(!one.declared(0).iter().any(|n| n.starts_with("mcp__big__")));
    assert!(json(&one.sent[0]["messages"][0]).contains("big (130): t000, t001"));
    assert!(one.has_notice("Đang hoãn 130 tool (130 MCP của big)"));
    assert_eq!(
        &one.declared(1)[one.declared(1).len() - 2..],
        ["mcp__big__t001", "mcp__big__t002"]
    );
    assert_eq!(one.ends()[1], (true, "chạy {\"symbol\":\"FPT\"}"));
    let mut turn = bench.turn("còn VCB?");
    turn.history = one.done.messages.clone();
    let two = bench.run(turn).await;
    // Sent in the same order, so the provider's prompt cache holds; the notice is not repeated.
    assert_eq!(two.declared(3), one.declared(2));
    assert!(!two.has_notice("Đang hoãn"));
}

#[tokio::test]
async fn a_deferred_tool_is_loaded_by_the_call_itself() {
    let bench = Bench::new(|_, n| match n {
        0 => call("t005", json!({ "symbol": 5 })),
        1 => call("t005", json!({ "symbol": "HPG" })),
        _ => Reply::text("Xong."),
    })
    .await;
    fill(&bench, 60);
    let ran = bench.ask("x").await;
    let (ok, output) = ran.ends()[0];
    assert!(
        !ok && output.starts_with("Tools loaded: mcp__big__t005\n") && output.contains("## mcp__big__t005")
    );
    assert!(ran.declared(1).contains(&"mcp__big__t005"));
    assert_eq!((ran.ends()[1].0, ran.tools()[1]), (true, "mcp__big__t005"));
}

#[tokio::test]
async fn tools_past_the_limit_are_hidden_and_told_once() {
    let bench = Bench::new(|_, _| Reply::text("Xong.")).await;
    fill(&bench, 130);
    bench.config(json!({ "toolSearch": "off" }));
    let one = bench.ask("chào").await;
    assert!(one.declared(0).len() == 128 && one.declared(0).contains(&"current_time"));
    assert!(one.has_notice("tối đa 128 tool") && one.has_notice("7 tool của big"));
    assert!(!bench.ask("chào").await.has_notice("tối đa"));
}

#[tokio::test]
async fn a_model_without_tools_gets_none() {
    let bench = Bench::new(|_, _| Reply::text("Xong.")).await;
    bench.config(json!({ "model": "plain" }));
    let ran = bench.ask("x").await;
    assert!(ran.sent[0].get("tools").is_none() && ran.has_notice("không hỗ trợ tool"));
}

#[tokio::test]
async fn the_context_view_shows_what_would_be_sent() {
    let bench = Bench::new(|_, _| Reply::text("Xong.")).await;
    fill(&bench, 60);
    let ran = bench.ask("một").await;
    let mut turn = bench.turn("");
    turn.history = ran.done.messages;
    let view = ot_core::agent::preview(&turn).await.unwrap();
    let kinds: Vec<String> = view.sections.iter().map(|s| format!("{:?}", s.kind)).collect();
    assert_eq!(kinds, ["System", "Tools", "Messages"]);
    assert_eq!(
        (
            view.model.as_str(),
            view.history.turns,
            view.deferred[0].tools.len()
        ),
        ("groq · tooly", 1, 60)
    );
    assert!(
        view.sections[1].rows[0]
            .text
            .as_ref()
            .unwrap()
            .contains("tool_search")
    );
    assert_eq!(
        view.sections[2].rows.last().map(|r| (r.id.as_str(), r.pending)),
        Some(("input", true))
    );
}
