//! The tools as a session wires them: real files, the machine's real shell, the permission gate.
#![allow(clippy::unwrap_used)]

use ot_base::paths::Home;
use ot_core::permission::mode::Mode;
use ot_core::runtime::{Options, Runtime};
use ot_core::tools::ToolContext;
use ot_core::tools::run::run_tool;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;

struct Bench {
    runtime: Runtime,
    work: PathBuf,
    data: PathBuf,
    _dir: tempfile::TempDir,
}

fn bench(config: Value, options: Options) -> Bench {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    // Two levels down: a folder right under the root of a drive is no workspace.
    let (work, data) = (root.join("a").join("w"), root.join("data"));
    fs::create_dir_all(work.join("tin")).unwrap();
    fs::create_dir_all(&data).unwrap();
    fs::write(work.join("tin").join("tệp.txt"), "x").unwrap();
    fs::write(data.join("config.json"), config.to_string()).unwrap();
    // Nothing here may ask the network for the list of models.
    let models = Home::new(&data).catalog_cache_file();
    fs::create_dir_all(models.parent().unwrap()).unwrap();
    fs::write(
        models,
        r#"{ "groq": { "id": "groq", "name": "Groq", "env": [], "npm": "@ai-sdk/groq", "models": {} } }"#,
    )
    .unwrap();
    let work = PathBuf::from(work.to_string_lossy().trim_start_matches(r"\\?\"));
    let runtime = Runtime::open(Home::new(&data), work.clone(), options).unwrap();
    Bench {
        runtime,
        work,
        data,
        _dir: dir,
    }
}

impl Bench {
    async fn call(&self, tool: &str, input: Value) -> Result<String, String> {
        let registry = &self.runtime.registry;
        let def = registry.get(tool).unwrap();
        run_tool(registry, &def, input, ToolContext::new("c1"))
            .await
            .map(|r| r.output)
    }

    async fn shell(&self, command: &str) -> Result<String, String> {
        self.call("shell", json!({ "command": command })).await
    }
}

#[tokio::test]
async fn numbers_and_listings_run_with_nobody_to_ask() {
    let b = bench(json!({}), Options::default());
    let sum = if cfg!(windows) {
        "$g = 2.5e12/3; \"g = \" + ($g/1e9)"
    } else {
        "awk 'BEGIN{ g = 2.5e12/3; print g/1e9 }'"
    };
    let got = b.shell(sum).await.unwrap();
    // A point, whatever the machine's language.
    assert!(got.contains("exit code 0") && got.contains("833.3333"), "{got}");
    let commands: &[&str] = if cfg!(windows) {
        &["dir tin", "ls -Name tin", "Get-ChildItem -Force -Path .\\tin"]
    } else {
        &["ls tin", "ls -la tin", "ls \"tin\""]
    };
    for command in commands {
        let got = b.shell(command).await.unwrap();
        assert!(
            got.contains("exit code 0") && got.contains("tệp.txt"),
            "{command}: {got}"
        );
    }
    for command in ["ls ..", "echo x", "python3 x.py"] {
        assert!(b.shell(command).await.is_err(), "{command}");
    }
    let near = b.shell("python3 -c 'print(1+2)'").await.unwrap_err();
    assert!(near.contains("rewritten in that form it runs at once"), "{near}");
}

#[tokio::test]
#[cfg(windows)]
async fn powershell_errors_are_text() {
    let b = bench(json!({}), Options::default());
    b.runtime.permissions.allow_bypass();
    b.runtime.permissions.set_mode(Mode::Bypass);
    let got = b
        .shell("Write-Output 'Đồng'; Get-Item khong-co-file")
        .await
        .unwrap();
    assert!(
        got.contains("Đồng")
            && got.contains("ERROR: ")
            && got.contains("exit code 1")
            && !got.contains("CLIXML"),
        "{got}"
    );
    assert!(b.shell("cmd /c exit 7").await.unwrap().contains("exit code 7"));
    let slow = b
        .call(
            "shell",
            json!({ "command": "Start-Sleep 30", "timeout_ms": 1500 }),
        )
        .await
        .unwrap();
    assert!(slow.contains("stopped after 2s"), "{slow}");
}

#[tokio::test]
async fn the_temp_folder_is_the_agents_own() {
    let b = bench(
        json!({}),
        Options {
            scratch: true,
            ..Options::default()
        },
    );
    let (gate, scratch) = (
        &b.runtime.permissions,
        b.runtime.workspace.scratch.clone().unwrap(),
    );
    scratch.attach("phien-1");
    let dir = scratch.ensure().unwrap();
    let write = async |name: &str| {
        b.call(
            "write_file",
            json!({ "path": dir.join(name).to_string_lossy(), "content": "x" }),
        )
        .await
    };
    assert!(write("a.py").await.is_err());
    // No model is set up: a question to the reviewer would end in a denial.
    for mode in [Mode::Ask, Mode::Auto] {
        gate.set_mode(mode);
        write(&format!("{mode:?}.py")).await.unwrap();
        assert!(write(".env").await.is_err());
    }
    gate.set_mode(Mode::Auto);
    b.call("write_file", json!({ "path": "moi.md", "content": "x" }))
        .await
        .unwrap();
    let note = b
        .runtime
        .registry
        .file_access_note(&["write_file".into()], false)
        .unwrap();
    assert!(note.contains(&*dir.to_string_lossy()), "{note}");
    assert_eq!(
        b.runtime
            .registry
            .file_access_note(&["current_time".into()], false),
        None
    );
    ot_core::fs::scratch::remove_tree(&scratch.project).unwrap();
}

#[tokio::test]
async fn data_results_become_files_where_a_script_may_read_them() {
    let note = |b: &Bench| {
        b.runtime
            .registry
            .file_access_note(&["shell".into()], false)
            .unwrap()
    };
    let inside = bench(
        json!({ "results": { "exportDir": "ket-qua" } }),
        Options::default(),
    );
    assert!(note(&inside).contains("have the full JSON at ket-qua/rN.json"));
    let outside = bench(
        json!({ "results": { "exportDir": "../ngoai" } }),
        Options::default(),
    );
    assert!(!note(&outside).contains("rN.json"));
    let temp = bench(
        json!({}),
        Options {
            scratch: true,
            ..Options::default()
        },
    );
    temp.runtime.workspace.scratch.as_ref().unwrap().attach("p");
    assert!(!note(&temp).contains("rN.json"));
    temp.runtime.permissions.allow_bypass();
    temp.runtime.permissions.set_mode(Mode::Bypass);
    assert!(note(&temp).contains("rN.json"));
}

/// Bubblewrap or sandbox-exec, where it works: CI makes sure it does.
#[tokio::test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn a_sandboxed_command_stays_inside() {
    use ot_core::tools::shell::sandbox::Sandbox;
    let b = bench(json!({ "shell": { "sandbox": true } }), Options::default());
    assert!(b.runtime.sandbox);
    if !matches!(Sandbox::here(), Sandbox::Ready { .. }) {
        assert!(
            std::env::var_os("OT_REQUIRE_SANDBOX").is_none(),
            "{:?}",
            Sandbox::here()
        );
        assert!(
            b.shell("awk 'BEGIN{print 1}'")
                .await
                .unwrap_err()
                .contains("the shell sandbox is on but")
        );
        return;
    }
    b.runtime.permissions.allow_bypass();
    b.runtime.permissions.set_mode(Mode::Bypass);
    assert!(b.shell("awk 'BEGIN{print 6*7}'").await.unwrap().ends_with("42"));
    let inside = b.shell("echo 1 > a.txt; exit 3").await.unwrap();
    assert!(
        inside.contains("exit code 3") && b.work.join("a.txt").exists(),
        "{inside}"
    );
    // The data folder is in the temp folder here, which is writable: it stays read-only all the same.
    let data = b.data.to_string_lossy().into_owned();
    let refused = b.shell(&format!("echo x > {data}/moi")).await.unwrap();
    assert!(
        !b.data.join("moi").exists() && !refused.contains("exit code 0"),
        "{refused}"
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let network = b
        .shell(&format!("exec 3<>/dev/tcp/127.0.0.1/{port} && echo vào"))
        .await
        .unwrap();
    assert!(
        !network.contains("vào\n") && !network.contains("exit code 0"),
        "{network}"
    );
}
