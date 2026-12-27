//! Claude over the Messages API: deferred tools go out the native way, so the tool list, and with it the
//! prompt cache, never changes within a conversation.

use crate::bench::{Bench, quick};
use ot_core::agent::Event;
use ot_core::tools::builtin::tool_search;
use ot_golden::mock::Reply;
use ot_llm::Message;
use ot_llm::effort::Effort;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

async fn bench(reply: impl Fn(&Value, usize) -> Reply + Send + Sync + 'static) -> Bench {
    let b = Bench::new(reply).await;
    let home = &b.harness.home;
    let model = json!({ "id": "claude-haiku-5-5", "name": "Haiku", "tool_call": true, "limit": { "context": 200_000, "output": 64_000 }, "modalities": { "input": ["text"], "output": ["text"] } });
    let catalog = json!({ "anthropic": { "id": "anthropic", "name": "Anthropic", "env": [], "npm": "@ai-sdk/anthropic", "api": b.mock.url, "models": { "claude-haiku-5-5": model } } });
    std::fs::write(home.catalog_cache_file(), catalog.to_string()).unwrap();
    std::fs::write(
        home.auth_file(),
        json!({ "anthropic": { "type": "api", "key": "k" } }).to_string(),
    )
    .unwrap();
    b.config(json!({ "provider": "anthropic", "model": "claude-haiku-5-5", "toolSearch": "on" }));
    b.registry.register(tool_search(
        Arc::downgrade(&b.registry),
        Arc::new(Vec::new),
        Default::default(),
    ));
    for i in 0..40 {
        let mut def = quick(&format!("mcp__ot__t{i:03}"), |input| Ok(input.to_string()));
        (def.source, def.deferrable, def.priority, def.read_only) =
            (Some("mcp:ot".into()), true, Some(0), true);
        b.registry.register(def);
    }
    b
}

#[tokio::test]
async fn deferred_tools_go_out_once_and_are_loaded_by_reference() {
    let b = bench(|_, n| match n {
        0 => Reply::messages("", Some(("a", "tool_search", json!({ "query": "select:t007" })))),
        1 => Reply::messages("", Some(("b", "mcp__ot__t007", json!({ "symbol": "FPT" })))),
        _ => Reply::messages("FPT 120.000.", None),
    })
    .await;
    let mut turn = b.turn("Giá FPT?");
    turn.effort = Some(Effort::Medium);
    let ran = b.run(turn).await;
    assert_eq!(ran.answer(), "FPT 120.000.");
    assert_eq!(ran.sent.len(), 3);
    let lists: BTreeSet<String> = ran.sent.iter().map(|b| b["tools"].to_string()).collect();
    assert_eq!(lists.len(), 1, "the tool list changed");
    let tools = ran.sent[0]["tools"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .any(|t| t["name"] == "mcp__ot__t007" && t["defer_loading"] == true)
    );
    let loaded = json!({ "type": "tool_reference", "tool_name": "mcp__ot__t007" }).to_string();
    assert!(
        ran.sent[1]["messages"].to_string().contains(&loaded),
        "{}",
        ran.sent[1]["messages"]
    );
    assert_eq!(ran.sent[0]["output_config"], json!({ "effort": "medium" }));
    assert!(
        ran.ends().iter().all(|(ok, _)| *ok)
            && ran
                .events
                .iter()
                .filter(|e| matches!(e, Event::Step { .. }))
                .count()
                == 3
    );
}

/// A session saved when Claude was reached through Chat Completions: its thinking goes back signed.
#[tokio::test]
async fn old_thinking_keeps_its_signature() {
    let b = bench(|_, _| Reply::messages("HPG 27.000.", None)).await;
    let signature = "CAQSpAkKEAgUGAI4AUIIdGhpbmtpbm";
    let details = json!([{ "type": "reasoning.text", "text": "Cần lấy giá.", "format": "anthropic-claude-v1", "index": 0, "signature": signature }]);
    let mut turn = b.turn("Còn HPG?");
    turn.history = vec![
        Message::user("Giá FPT?"),
        serde_json::from_value(json!({ "role": "assistant", "content": [
            { "type": "reasoning", "text": "Cần lấy giá.", "providerOptions": { "openrouter": { "reasoning_details": details } } },
            { "type": "text", "text": "FPT 120.000." }
        ] }))
        .unwrap(),
    ];
    let ran = b.run(turn).await;
    let sent = &ran.sent[0]["messages"];
    let thinking = json!({ "type": "thinking", "thinking": "Cần lấy giá.", "signature": signature });
    assert!(
        sent.as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"].as_array().is_some_and(|c| c.contains(&thinking))),
        "{sent}"
    );
}
