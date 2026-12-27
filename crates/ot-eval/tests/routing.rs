//! Floors of the offline routing eval: the numbers measured when they were last raised. A change that lowers
//! one fails here. Per case: `cargo run -p ot-eval -- routing`.
#![allow(clippy::unwrap_used)]

use ot_core::prompt::budget::Tier;
use ot_eval::routing::{agent_choices, cases, evaluate, harness, skill_choices, suggested, summarize};
use std::collections::BTreeSet;

#[tokio::test]
async fn routing_stays_above_its_floors() {
    let home = tempfile::tempdir().unwrap();
    let runtime = harness(home.path()).await.unwrap();
    let cases = cases().unwrap();

    // Labels name what exists.
    let names = runtime.registry.names();
    let skills: BTreeSet<String> = runtime.skills().iter().map(|s| s.name.clone()).collect();
    for case in &cases {
        for tool in case.tools.iter().flatten() {
            assert!(
                names.contains(&format!("mcp__opentrading__{tool}")) || names.contains(tool),
                "Q{}: {tool}",
                case.id
            );
        }
        for skill in case.skills.iter().flatten() {
            assert!(skills.contains(skill), "Q{}: {skill}", case.id);
        }
    }
    assert_eq!(
        cases.iter().map(|c| c.id).collect::<BTreeSet<_>>().len(),
        cases.len()
    );

    let sum = summarize(&evaluate(&runtime).await.unwrap());
    println!("{sum:?}");
    assert!(sum.tool_hits >= 51 && sum.skill_hits >= 86, "{sum:?}");
    assert!(
        sum.wrong_suggestions <= 18 && sum.negatives_suggested <= 5,
        "{sum:?}"
    );

    let exact = [
        "PR116 exact suggestions regression",
        "PR116 reconciled remote exact regression",
    ];
    let exact: Vec<_> = cases
        .iter()
        .filter(|c| c.note.as_deref().is_some_and(|n| exact.contains(&n)))
        .collect();
    assert!(exact.len() >= 14);
    for case in exact {
        let got: BTreeSet<String> = suggested(&runtime, &case.q).into_iter().collect();
        assert_eq!(
            got,
            case.skills.iter().flatten().cloned().collect(),
            "Q{}: {}",
            case.id,
            case.q
        );
    }

    // What the live runs would send can be built.
    assert_eq!(
        skill_choices(&runtime, &cases[..2], &[Tier::A, Tier::B], true)
            .unwrap()
            .len(),
        4
    );
    assert_eq!(agent_choices(&runtime).unwrap().len(), 10);
}
