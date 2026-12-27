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
        // All of it: closing with unread bytes resets the connection.
        let mut request = Vec::new();
        let mut piece = [0; 8192];
        let complete = |request: &[u8]| {
            let text = String::from_utf8_lossy(request);
            let Some((head, body)) = text.split_once("\r\n\r\n") else {
                return false;
            };
            let head = head.to_lowercase();
            let length = head
                .split("content-length: ")
                .nth(1)
                .and_then(|l| l.lines().next()?.parse().ok());
            body.len() >= length.unwrap_or(0)
        };
        while !complete(&request) {
            let n = socket.read(&mut piece).unwrap();
            assert!(n > 0, "the request ended early");
            request.extend_from_slice(&piece[..n]);
        }
        let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        socket.write_all(format!("{head}{sse}").as_bytes()).unwrap();
        String::from_utf8_lossy(&request).into_owned()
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

fn setup(home: &std::path::Path, url: &str) {
    let cache = ot_base::paths::Home::new(home).catalog_cache_file();
    std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let catalog = json!({ "groq": { "id": "groq", "name": "Groq", "env": ["OT_TEST_KEY"], "npm": "@ai-sdk/groq",
        "api": url, "models": { "m": { "id": "m", "name": "m", "tool_call": true } } } });
    std::fs::write(cache, catalog.to_string()).unwrap();
}

fn ask(home: &std::path::Path, args: &[&str]) -> std::process::Output {
    ask_in(home, home, args)
}

fn ask_in(work: &std::path::Path, home: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_opentrading"))
        .args(args)
        .current_dir(work)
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
    setup(home.path(), &mock.url);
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

#[tokio::test(flavor = "multi_thread")]
async fn writes_need_yolo() {
    use ot_golden::mock::{Mock, Reply};
    let mock = Mock::start(|_, n| match n % 2 {
        0 => Reply::call(
            "c",
            "write_file",
            json!({ "path": "ghi-chu.md", "content": "FPT" }),
        ),
        _ => Reply::text("Xong."),
    })
    .await;
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    setup(home.path(), &mock.url);
    let run = |extra: &[&str]| {
        let mut args = vec!["-p", "Ghi chú giúp tôi", "--model", "groq/m"];
        args.extend(extra);
        let mut command = Command::new(env!("CARGO_BIN_EXE_opentrading"));
        command
            .args(args)
            .current_dir(work.path())
            .env("OPENTRADING_HOME", home.path())
            .env("OT_TEST_KEY", "secret");
        command
            .env("NO_PROXY", "127.0.0.1")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let file = work.path().join("ghi-chu.md");
    let denied = String::from_utf8(run(&[]).stderr).unwrap();
    assert!(!file.exists() && denied.contains("✕ "), "{denied}");
    let done = String::from_utf8(run(&["--yolo"]).stderr).unwrap();
    assert!(done.contains("(--yolo)") && !done.contains("✕"), "{done}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "FPT");
    // What the model is told about writing follows the mode.
    let bodies = mock.bodies();
    let said = |n: usize| bodies[n]["messages"].to_string();
    assert!(said(0).contains("‖ read-only") && said(2).contains("▸▸▸ bypass"));
    assert!(said(1).contains("Do not do this same thing with another tool"));
    run(&["--profile", "machine"]);
    let tools = mock.bodies()[4]["tools"].to_string();
    assert!(tools.contains("Calculator: runs one command"), "{tools}");
}

#[tokio::test(flavor = "multi_thread")]
async fn data_servers_and_their_command_line() {
    use ot_golden::mcp::{Options, Server};
    use ot_golden::mock::{Mock, Reply};
    let server = Server::start(Options::default()).await;
    let mock = Mock::start(|_, n| match n {
        0 => Reply::call("c", "mcp__data__echo", json!({ "text": "FPT 120" })),
        _ => Reply::text("FPT 120."),
    })
    .await;
    let home = tempfile::tempdir().unwrap();
    setup(home.path(), &mock.url);
    let mcp = |args: &[&str]| {
        let mut all = vec!["mcp"];
        all.extend(args);
        let out = ask(home.path(), &all);
        let text = String::from_utf8([out.stdout, out.stderr].concat()).unwrap();
        (out.status.code().unwrap(), text)
    };
    let (code, said) = mcp(&["add", "data", &server.url, "-s", "project"]);
    assert!(code == 0 && said.contains("● data: http · 6 tool"), "{said}");
    let (code, said) = mcp(&["add", "data", &server.url, "-s", "project"]);
    assert!(code == 2 && said.contains("--force"), "{said}");
    let (_, said) = mcp(&["list"]);
    assert!(said.contains(&format!("● data  {}", server.url)), "{said}");
    let (code, said) = mcp(&["debug", "data"]);
    assert!(
        code == 0 && said.contains("HTTP 200") && said.contains("OAuth: không tìm thấy metadata"),
        "{said}"
    );
    let (_, said) = mcp(&[
        "add",
        "gh",
        "https://x.test/mcp",
        "-H",
        "Authorization: Bearer ${GITHUB_PAT}",
    ]);
    assert!(
        said.contains("opentrading mcp secret set GITHUB_PAT") && !said.contains("Đang kết nối thử"),
        "{said}"
    );
    let (code, said) = mcp(&["secret", "set", "GITHUB_PAT", "ghp_1234567890abcdef"]);
    assert!(code == 0 && !said.contains("1234567890"), "{said}");
    assert!(
        !std::fs::read_to_string(home.path().join("mcp.json"))
            .unwrap()
            .contains("ghp_")
    );
    assert!(mcp(&["get", "gh"]).1.contains("OAuth: none"));
    assert_eq!(
        (
            mcp(&["disable", "gh"]).0,
            mcp(&["add", "bad", "npx"]).0,
            mcp(&["khong"]).0
        ),
        (0, 2, 2)
    );

    let out = ask(home.path(), &["-p", "Giá FPT?", "--model", "groq/m"]);
    let errors = String::from_utf8_lossy(&out.stderr);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "FPT 120.\n", "{errors}");
    let sent = mock.bodies()[1]["messages"].to_string();
    assert!(
        sent.contains("Source: MCP data") && sent.contains("Dùng echo."),
        "{sent}"
    );
    assert_eq!((mcp(&["remove", "gh"]).0, mcp(&["remove", "gh"]).0), (0, 2));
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

/// Constraints reach the model whatever memory is chosen, and a store that cannot be read holds the turn.
#[tokio::test(flavor = "multi_thread")]
async fn memory_from_the_store_to_the_request() {
    use ot_golden::mock::{Mock, Reply};
    let mock = Mock::start(|_, n| match n {
        1 => Reply::call("c", "memory_read", json!({ "subject": "fpt" })),
        _ => Reply::text("Vâng."),
    })
    .await;
    let home = tempfile::tempdir().unwrap();
    setup(home.path(), &mock.url);
    let db = home.path().join("memory.db");
    std::fs::copy(ot_golden::path("home-0.7.0/memory.db"), &db).unwrap();
    let run = || ask(home.path(), &["-p", "FPT dạo này sao?", "--model", "groq/m"]);
    let (rule, style) = ("Không mua mã có nợ/vốn trên 1,5", "Trả lời ngắn");
    assert!(run().status.success());
    let sent = mock.bodies()[0].to_string();
    assert!(
        sent.matches(rule).count() == 1
            && !sent.contains("<memory_policy>")
            && !sent.contains("memory_read\""),
        "{sent}"
    );

    std::fs::write(
        home.path().join("config.json"),
        r#"{ "memory": { "provider": "notebook" } }"#,
    )
    .unwrap();
    let said = String::from_utf8(run().stderr).unwrap();
    assert!(said.contains("Dùng 1 memory: FPT bản 2"), "{said}");
    let bodies = mock.bodies();
    let sent = bodies[1].to_string();
    assert!(
        sent.matches(rule).count() == 1 && sent.contains(&format!("[#2 · bản 1] {style}")),
        "{sent}"
    );
    for part in [
        "[Sổ ghi nhớ · mục lục",
        "[Memory · luận điểm · FPT · bản 2",
        "\"memory_read\"",
    ] {
        assert!(sent.contains(part), "{part}");
    }
    assert!(bodies[2]["messages"].to_string().contains("Chi tiết: Chi tiết"));
    assert!(
        !mock
            .bodies()
            .iter()
            .any(|b| b.to_string().contains("Định giá hợp lý")),
        "a decision left the machine"
    );

    std::fs::write(&db, "hỏng ".repeat(400)).unwrap();
    let held = run();
    let errors = String::from_utf8(held.stderr).unwrap();
    assert!(
        !held.status.success() && errors.contains("Chưa gửi câu hỏi") && errors.contains("chuyển file trên"),
        "{errors}"
    );
    assert_eq!(mock.bodies().len(), 3);
}

/// A source that fails to read stops the turn before a provider is even looked for: none is set up here.
#[test]
fn an_unreadable_source_holds_the_turn() {
    let home = tempfile::tempdir().unwrap();
    let run = || {
        let out = ask(home.path(), &["-p", "HPG thế nào?"]);
        assert!(!out.status.success());
        String::from_utf8(out.stderr).unwrap()
    };
    // Nothing may ask the network for the list of models.
    setup(home.path(), "http://127.0.0.1:9");
    std::fs::write(
        home.path().join("config.json"),
        r#"{ "provider": "groq", "model": "m" }"#,
    )
    .unwrap();
    std::fs::create_dir(home.path().join("INVESTOR.md")).unwrap();
    let said = run();
    assert!(said.contains("Chưa gửi câu hỏi: không đọc được hồ sơ nhà đầu tư (INVESTOR.md): đường dẫn là thư mục, không phải file."), "{said}");
    std::fs::remove_dir(home.path().join("INVESTOR.md")).unwrap();

    // From a newer version: told, and left alone. The version is 4 bytes at 60 of an SQLite file.
    let db = home.path().join("memory.db");
    let mut bytes = std::fs::read(ot_golden::path("home-0.7.0/memory.db")).unwrap();
    bytes[60..64].copy_from_slice(&99u32.to_be_bytes());
    std::fs::write(&db, &bytes).unwrap();
    let said = run();
    assert!(
        said.contains("kho do phiên bản OpenTrading mới hơn tạo")
            && said.contains("OpenTrading không tự xoá hay sửa file này."),
        "{said}"
    );
    assert_eq!(std::fs::read(&db).unwrap(), bytes);
}

#[test]
fn an_emoji_split_over_two_pieces_comes_out_whole() {
    let piece = |text: &str| {
        let chunk = json!({ "id": "c", "object": "chat.completion.chunk", "created": 1, "model": "m", "choices": [{ "index": 0, "delta": { "content": "TEXT" } }] });
        format!("data: {}\n\n", chunk.to_string().replace("TEXT", text))
    };
    let end = json!({ "id": "c", "object": "chat.completion.chunk", "created": 1, "model": "m", "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }] });
    let (url, served) =
        serve(piece("tang \\ud83d") + &piece("\\udcc8 roi") + &format!("data: {end}\n\ndata: [DONE]\n\n"));
    let home = tempfile::tempdir().unwrap();
    setup(home.path(), &url);
    let out = ask(home.path(), &["-p", "x", "--model", "groq/m"]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "tang 📈 roi\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    served.join().unwrap();
}

/// Files built to break readers: each comes back as text or as an error, and the turn goes on to its answer.
#[tokio::test(flavor = "multi_thread")]
async fn hostile_documents_end_nothing() {
    use ot_golden::mock::{Mock, Reply};
    let files = concat!(env!("CARGO_MANIFEST_DIR"), "/../ot-core/tests/files/hostile");
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let mut names = Vec::new();
    for entry in std::fs::read_dir(files).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        std::fs::copy(entry.path(), work.path().join(&name)).unwrap();
        names.push(name);
    }
    names.sort();
    assert_eq!(names.len(), 17);
    let asked = names.clone();
    let mock = Mock::start(move |_, n| {
        if n > 0 {
            return Reply::text("Đọc xong.");
        }
        let calls: Vec<_> = asked
            .iter()
            .map(|name| (name.as_str(), "read_file", json!({ "path": name })))
            .collect();
        Reply::calls("", &calls)
    })
    .await;
    setup(home.path(), &mock.url);
    let out = ask_in(
        work.path(),
        home.path(),
        &["-p", "Đọc các file này", "--model", "groq/m"],
    );
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{errors}");
    assert_eq!(String::from_utf8_lossy(&out.stdout), "Đọc xong.\n", "{errors}");
    let body = &mock.bodies()[1];
    for name in &names {
        let mut messages = body["messages"].as_array().unwrap().iter();
        let said = messages.find(|m| m["tool_call_id"] == name.as_str()).unwrap()["content"].to_string();
        assert!(!said.contains("No file or directory"), "{said}");
        let honest = ["fine.pdf", "ok.docx"].contains(&name.as_str());
        assert!(
            !said.is_empty() && (!honest || !said.contains("Could not read")),
            "{name}: {said}"
        );
        println!("{name}: {}", said.chars().take(150).collect::<String>());
        if ["form.pdf", "bomb.pdf", "tables.docx"].contains(&name.as_str()) {
            assert!(said.contains("Could not read"), "{said}");
        }
    }
}

/// The helper by itself: one question, one answer, no matter what comes.
#[test]
fn the_document_helper() {
    let run = |input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ot"))
            .arg("--read-document")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    };
    let nothing = run(b"");
    assert!(!nothing.status.success() && nothing.stdout.is_empty());
    let odd = run(b"\"Docx\"\nkhong phai zip");
    let said = String::from_utf8(odd.stdout).unwrap();
    assert!(
        odd.status.success() && said.contains("{\"Err\":\"not a valid ZIP file"),
        "{said}"
    );
}
