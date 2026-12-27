//! `opentrading --self-check`: opens what a binary must carry. Every fresh build runs it.

use ot_base::Home;
use ot_core::bundle::Bundle;
use ot_core::skills::loader::{Root, load_skills};
use ot_core::skills::schema::Source;
use ot_core::subagents::types::load_agents;
use std::process::ExitCode;

type Check = Result<String, String>;

fn loaded(count: usize, problems: usize) -> Check {
    if count == 0 || problems > 0 {
        Err(format!("{count}, {problems} lỗi"))
    } else {
        Ok(count.to_string())
    }
}

fn notebook() -> Check {
    let dir = std::env::temp_dir().join(format!("opentrading-check-{}", ot_base::unique_id()));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let store = ot_memory::Store::open(&dir.join("memory.db"), ot_memory::Options::default());
    let result = store
        .and_then(|s| s.read(|r| r.subjects()))
        .map(|_| String::new())
        .map_err(|e| e.message);
    let _ = std::fs::remove_dir_all(dir);
    result
}

/// A Word file, read by this program started once more.
fn document() -> Check {
    let file = include_bytes!("../../ot-core/tests/files/hostile/ok.docx");
    let text = ot_core::fs::documents::docx(file, &Default::default())?;
    if text == "Doanh thu" {
        Ok(String::new())
    } else {
        Err(text)
    }
}

pub fn run() -> ExitCode {
    let said = |e: std::io::Error| e.to_string();
    let bundle = match Bundle::open(&Home::from_env()) {
        Ok(bundle) => bundle,
        Err(error) => return crate::fail(&format!("FAIL files: {error}")),
    };
    println!("bundled {}", bundle.root().display());
    let root = |dir| {
        [Root {
            dir,
            source: Source::Bundled,
        }]
    };
    let checks: [(&str, Check); 7] = [
        ("skills", {
            let set = load_skills(&root(bundle.skills()));
            loaded(set.skills.len(), set.problems.len())
        }),
        ("agents", {
            let (agents, problems) = load_agents(&root(bundle.agents()));
            loaded(agents.len(), problems.len())
        }),
        (
            "prompts",
            std::fs::read_to_string(bundle.prompts().join("identity.md"))
                .map(|_| String::new())
                .map_err(said),
        ),
        (
            "calendar",
            ot_core::prompt::clock::Calendar::load(&bundle.calendar())
                .map(|c| c.exchanges.keys().cloned().collect::<Vec<_>>().join(",")),
        ),
        ("memory", notebook()),
        ("documents", document()),
        ("highlight", loaded(ot_tui::check_colours().saturating_sub(1), 0)),
    ];
    let mut ok = true;
    for (name, check) in checks {
        match check {
            Ok(detail) if detail.is_empty() => println!("ok   {name}"),
            Ok(detail) => println!("ok   {name}: {detail}"),
            Err(error) => {
                ok = false;
                println!("FAIL {name}: {error}");
            }
        }
    }
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
