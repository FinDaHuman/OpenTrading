//! The binary against a mock provider, once for each wire format.
#![allow(clippy::unwrap_used)]

use serde_json::json;
use std::io::{Read, Write};
use std::process::Command;

fn serve(sse: String) -> (String, std::thread::JoinHandle<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = vec![0; 65536];
        let n = socket.read(&mut request).unwrap();
        let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        socket.write_all(format!("{head}{sse}").as_bytes()).unwrap();
        String::from_utf8_lossy(&request[..n]).into_owned()
    });
    (url, served)
}

#[test]
fn answers_in_every_format() {
    // Responses is covered by xAI: OpenAI's own address cannot be changed.
    for id in ["nvidia", "anthropic", "google", "cohere", "xai", "perplexity"] {
        let golden = ot_golden::json(&format!("providers/{id}.json"));
        let model = golden["model"].as_str().unwrap();
        let (url, served) = serve(golden["streams"]["text"]["sse"].as_str().unwrap().into());
        let home = tempfile::tempdir().unwrap();
        let cache = ot_base::paths::Home::new(home.path()).catalog_cache_file();
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        let catalog = json!({ id: { "id": id, "name": id, "env": ["OT_TEST_KEY"], "npm": golden["npm"], "api": url,
            "models": { model: { "id": model, "name": model } } } });
        std::fs::write(cache, catalog.to_string()).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_opentrading"))
            .args(["-p", "Xin chào", "--model", &format!("{id}/{model}")])
            .env("OPENTRADING_HOME", home.path())
            .env("OT_TEST_KEY", "secret")
            .env("NO_PROXY", "127.0.0.1")
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "Xin chào\n",
            "{id}: {errors}"
        );
        assert!(served.join().unwrap().contains("secret"), "{id}");
    }
}

fn ask(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_opentrading"))
        .args(args)
        .current_dir(home)
        .env("OPENTRADING_HOME", home)
        .env("OT_TEST_KEY", "secret")
        .env("NO_PROXY", "127.0.0.1")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_as_json_is_saved_as_a_session() {
    use ot_golden::mock::{Mock, Reply};
    let mock = Mock::start(|_, n| match n {
        0 => Reply::call("c", "current_time", json!({})),
        1 => Reply::text("Bây giờ là 10:00.").usage(100, 7),
        _ => Reply::error(401, json!({ "error": { "message": "bad key" } })),
    })
    .await;
    let home = tempfile::tempdir().unwrap();
    let cache = ot_base::paths::Home::new(home.path()).catalog_cache_file();
    std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let catalog = json!({ "groq": { "id": "groq", "name": "Groq", "env": ["OT_TEST_KEY"], "npm": "@ai-sdk/groq",
        "api": mock.url, "models": { "m": { "id": "m", "name": "m", "tool_call": true } } } });
    std::fs::write(cache, catalog.to_string()).unwrap();
    let args = [
        "-p",
        "Mấy giờ rồi?",
        "--model",
        "groq/m",
        "--output-format",
        "json",
        "--profile",
        "machine",
    ];
    let result = |out: &std::process::Output| -> serde_json::Value {
        let errors = String::from_utf8_lossy(&out.stderr);
        serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{errors}"))
    };
    let out = ask(home.path(), &args);
    let answer = result(&out);
    assert!(out.status.success(), "{answer}");
    let want = json!({ "answer": "Bây giờ là 10:00.", "outcome": "completed", "unanswered": false, "provider": "groq",
        "model": "m", "permission_mode": "read-only", "requests": 2, "steps": 2, "input_tokens": 100, "errors": [] });
    for (key, value) in want.as_object().unwrap() {
        assert_eq!(&answer[key], value, "{key}");
    }
    let saved = std::fs::read_to_string(answer["session_file"].as_str().unwrap()).unwrap();
    assert!(saved.contains("Mấy giờ rồi?") && saved.lines().last().unwrap().contains("turn_end"));
    let system = mock.bodies()[0]["messages"][0].to_string();
    assert!(!system.contains("<style>") && system.contains("YYYY-MM-DD"));

    let failed = ask(home.path(), &args);
    assert!(!failed.status.success() && result(&failed)["errors"][0].as_str().unwrap().contains("API key"));
    let empty = ask(home.path(), &["-p"]);
    assert!(!empty.status.success() && String::from_utf8_lossy(&empty.stderr).contains("Thiếu câu hỏi"));
    assert_eq!(mock.bodies().len(), 3);
}

#[test]
fn version_and_mistakes() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ot"))
            .args(args)
            .output()
            .unwrap()
    };
    let version = String::from_utf8(run(&["--version"]).stdout).unwrap();
    assert!(
        version.starts_with(&format!("opentrading {}", env!("CARGO_PKG_VERSION"))),
        "{version}"
    );
    assert!(!run(&["--nope"]).status.success());
}
