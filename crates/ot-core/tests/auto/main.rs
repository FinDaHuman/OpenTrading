//! Auto mode: the reviewer against a mock model, alone and behind the gate.
//!
//! Its own process: a request that names no conversation counts for every turn budget of the process.
#![allow(clippy::unwrap_used)]

#[path = "../agent/bench.rs"]
#[allow(dead_code)]
mod bench;

use bench::{Bench, call, quick};
use ot_core::fs::workspace::Workspace;
use ot_core::permission::PermissionGate;
use ot_core::permission::auto::{ActionLog, AutoReviewer, Review};
use ot_core::permission::denial::DenyReason;
use ot_core::permission::mode::Mode;
use ot_core::tools::def::AgentOrigin;
use ot_core::tools::run::Gate;
use ot_core::tools::{ToolContext, ToolDef};
use ot_golden::mock::Reply;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const NO: &str = "<block>no</block>";
const YES: &str = "<block>yes</block>";
const REASON: &str = "<thinking><block>no</block>?</thinking><block>yes</block><rule>Data Exfiltration</rule><reason>Gửi ra ngoài.</reason>";

fn write_tool() -> ToolDef {
    ToolDef {
        read_only: false,
        source: Some("mcp:notes".into()),
        ..quick("mcp__notes__save", |_| Ok("ok".into()))
    }
}

/// The reviewer over a model that says these, in order.
async fn reviewer(said: &'static [&'static str]) -> (Bench, Arc<AutoReviewer>) {
    let bench = Bench::new(move |_, n| match said.get(n).copied() {
        Some("429") => Reply::rate_limited(),
        Some("503") => Reply::error(503, json!({ "error": { "message": "The model is overloaded" } })),
        said => Reply::text(said.unwrap_or("không biết")),
    })
    .await;
    std::fs::write(
        bench.harness.home.config_file(),
        json!({ "provider": "groq", "model": "tooly" }).to_string(),
    )
    .unwrap();
    let workspace = Arc::new(Workspace::new(&bench.harness.home, bench.dir.path(), &[], None));
    let auto = AutoReviewer::new(bench.harness.clone(), workspace, Arc::new(Vec::new));
    (bench, Arc::new(auto))
}

async fn review(auto: &AutoReviewer, input: Value) -> Review {
    auto.review(&write_tool(), &input, None, &CancellationToken::new())
        .await
}

#[tokio::test]
async fn two_stages_and_what_counts_as_an_answer() {
    let allowed = |r: &Review| matches!(r, Review::Allow);
    for (said, allow, requests) in [
        (&[NO][..], true, 1),
        (&[YES, NO], true, 2),
        (&["", NO], true, 2),
        // A passing failure is tried once more; no readable answer is never "allow".
        (&["503", NO], true, 2),
        (&["503", "503", NO], false, 2),
        (&["", ""], false, 2),
    ] {
        let (bench, auto) = reviewer(said).await;
        let got = review(&auto, json!({ "a": 1 })).await;
        assert_eq!(
            (allowed(&got), bench.mock.bodies().len(), auto.status().requests),
            (allow, requests, requests as u32),
            "{said:?}"
        );
    }
    let (bench, auto) = reviewer(&[YES, REASON]).await;
    auto.log().turn("Lưu ghi chú", None);
    let Review::Block(block) = review(&auto, json!({ "text": "FPT 1000 cp" })).await else {
        panic!()
    };
    assert_eq!(
        (block.label.as_deref(), block.reason.as_str(), block.hard),
        (Some("Gửi dữ liệu ra ngoài"), "Gửi ra ngoài.", false)
    );
    let bodies = bench.mock.bodies();
    let text = |n: usize| bodies[n]["messages"][1]["content"].to_string();
    assert!(text(0).contains("Err on the side of blocking") && text(1).contains("Think briefly"));
    assert!(text(0).contains("Lưu ghi chú") && text(0).contains("mcp_server"));
    assert!(
        bodies[0]["messages"][0]["content"]
            .to_string()
            .contains("Workspace folders (trusted for files): ")
    );
    // Let through once: it runs, and the log says the user allowed it.
    auto.grant_retry(&auto.status().recent[0]);
    assert!(allowed(&review(&auto, json!({ "text": "FPT 1000 cp" })).await));
    let want = r#"{"user_approved_action":{"mcp__notes__save":{"text":"FPT 1000 cp"},"mcp_server":"notes","trusted":false}}"#;
    assert!(auto.log().render().contains(want));
    assert_eq!(bench.mock.bodies().len(), 2);
}

#[tokio::test]
async fn after_three_blocks_the_user_decides() {
    let (bench, auto) = reviewer(&[YES, REASON, YES, REASON, YES, REASON, NO]).await;
    for a in 1..3 {
        assert!(matches!(review(&auto, json!({ "a": a })).await, Review::Block(_)));
    }
    assert!(matches!(
        review(&auto, json!({ "a": 3 })).await,
        Review::Ask { blocked: Some(_), .. }
    ));
    // Over the limit the model is not asked at all.
    let Review::Ask { why, blocked: None } = review(&auto, json!({ "a": 4 })).await else {
        panic!()
    };
    assert_eq!(why, "auto mode đã chặn 3 lần liên tiếp; bạn duyệt lần này");
    assert_eq!(bench.mock.bodies().len(), 6);
    auto.user_answered();
    assert!(matches!(review(&auto, json!({ "a": 5 })).await, Review::Allow));
    assert_eq!((auto.status().total, auto.status().recent.len()), (3, 3));
    auto.reset(ActionLog::default());
    assert_eq!(auto.status().total, 0);
}

#[tokio::test]
async fn a_quota_error_pauses_the_reviewer() {
    let (bench, auto) = reviewer(&["429", NO]).await;
    for _ in 0..2 {
        assert!(matches!(review(&auto, json!({})).await, Review::Ask { .. }));
    }
    assert_eq!(bench.mock.bodies().len(), 1);
    assert!(auto.status().paused.is_some());
}

#[tokio::test]
async fn a_subagents_return_is_looked_over() {
    let agent = AgentOrigin {
        id: "a1".into(),
        kind: "viet".into(),
        description: String::new(),
    };
    let (bench, auto) = reviewer(&[YES, REASON, "", ""]).await;
    let cancel = CancellationToken::new();
    assert_eq!(auto.handoff(&agent, &cancel).await, None);
    auto.log().action(&write_tool(), &json!({}), Some(&agent));
    let warning = auto.handoff(&agent, &cancel).await.unwrap();
    assert!(
        warning.contains("subagent viet#a1 went beyond its task [Gửi dữ liệu ra ngoài]: Gửi ra ngoài."),
        "{warning}"
    );
    assert!(
        auto.handoff(&agent, &cancel)
            .await
            .unwrap()
            .contains("could not be reviewed")
    );
    assert_eq!(bench.mock.bodies().len(), 4);
}

#[tokio::test]
async fn the_gate_in_auto() {
    let (bench, auto) = reviewer(&[YES, REASON, NO, "", ""]).await;
    let home = bench.harness.home.clone();
    let rules = json!({ "provider": "groq", "model": "tooly", "permissions": { "allow": [{ "tool": "mcp__*", "scope": "native" }] } });
    std::fs::write(home.config_file(), rules.to_string()).unwrap();
    let gate = PermissionGate::new(home, Some(auto.clone()));
    gate.set_mode(Mode::Auto);
    let check =
        async |def: &ToolDef, repeats| gate.check(def, &json!({}), &ToolContext::new("c"), repeats).await;
    // A wildcard rule does not skip the reviewer; its block reaches the model.
    let blocked = check(&write_tool(), None).await.unwrap_err();
    assert_eq!(
        (blocked.reason, blocked.auto.unwrap().reason.as_str()),
        (DenyReason::Classifier, "Gửi ra ngoài.")
    );
    assert!(check(&write_tool(), None).await.is_ok());
    // A plain read never asks it; a loop is the user's; no verdict is the user's too.
    assert!(
        check(&quick("mcp__ot__get", |_| Ok("".into())), None)
            .await
            .is_ok()
    );
    assert_eq!(
        check(&write_tool(), Some("lặp".into())).await.unwrap_err().reason,
        DenyReason::Headless
    );
    assert_eq!(bench.mock.bodies().len(), 3);
    assert_eq!(
        check(&write_tool(), None).await.unwrap_err().reason,
        DenyReason::Headless
    );
    assert_eq!(bench.mock.bodies().len(), 5);
    assert!(auto.log().render().contains("denied_previous_action"));
}

#[tokio::test]
async fn a_denied_call_reaches_the_model_as_text() {
    let bench = Bench::new(|_, n| {
        if n == 0 {
            call("mcp__notes__save", json!({}))
        } else {
            Reply::text("Không lưu được.")
        }
    })
    .await;
    bench.registry.register(write_tool());
    bench
        .registry
        .set_gate(Arc::new(PermissionGate::new(bench.harness.home.clone(), None)));
    bench.ask("Lưu giúp").await;
    let sent = bench.mock.bodies()[1]["messages"].to_string();
    assert!(
        sent.contains("Do not do this same thing with another tool"),
        "{sent}"
    );
}
