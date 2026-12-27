//! The panels of commands.

use super::*;

fn quiet() -> impl Fn(&Value, usize) -> Reply + Send + Sync + 'static {
    |_, _| Reply::text("Vâng.")
}

/// To a setting by typing its name.
fn setting(bench: &mut Bench, name: &str) {
    bench.press(&["backspace"; 40].join(" "));
    bench.type_in(name);
    bench.pick(name);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_apply_at_once() {
    let mut bench = Bench::new(quiet()).await;
    bench.run("/config").await;
    let rows = [
        ("Tìm tool", "toolSearch", json!("on")),
        ("Tự nén hội thoại", "autoCompact", json!("off")),
        ("Suy luận của model", "ui", json!("collapsed")),
        ("Các bước làm việc", "ui", json!("list")),
        ("Biểu tượng", "ui", json!("full")),
        ("Chuyển động", "ui", json!(false)),
        ("Độ rộng", "ui", json!(88)),
        ("Tìm web qua Exa", "webSearchHostedMcp", json!(true)),
        ("Hỏi effort khi chọn model", "ui", json!(false)),
        ("Tốc độ lăn chuột", "ui", json!(8)),
    ];
    for (row, key, value) in rows {
        setting(&mut bench, row);
        bench.press("enter");
        let config = bench.config();
        let saved = &config[key];
        let has = *saved == value || saved.as_object().is_some_and(|o| o.values().any(|v| *v == value));
        assert!(has, "{row}: {config}");
    }
    // Back the way it came, with ←.
    setting(&mut bench, "Các bước làm việc");
    bench.press("left");
    assert_eq!(bench.config()["ui"]["toolCalls"], "grouped");
    // By group, without typing.
    bench.press("esc");
    bench.sees(&["Hiển thị", "Bộ nhớ hội thoại", "gõ để lọc"]);
    bench.press("tab tab");
    bench.sees(&["Chế độ quyền"]);
    setting(&mut bench, "Tốc độ lăn chuột");
    // 8 → faster the faster it spins → 3.
    bench.press("enter");
    assert_eq!(crate::dialogs::config::scroll_of(&bench.app), (8.0, true));
    bench.press("enter");
    assert_eq!(crate::dialogs::config::scroll_of(&bench.app), (3.0, false));

    setting(&mut bench, "Subagent chạy song song");
    bench.press("enter");
    bench.type_in("0");
    bench.press("enter");
    bench.sees(&["Nhập một số nguyên từ 1 trở lên."]);
    bench.press("backspace");
    bench.type_in("3");
    bench.press("enter");
    assert_eq!(
        (
            bench.config()["subagents"]["maxConcurrent"].as_u64(),
            bench.app.max_agents()
        ),
        (Some(3), 3)
    );

    setting(&mut bench, "Ngưỡng tự nén");
    bench.press("enter");
    bench.pick("80%");
    bench.press("enter");
    setting(&mut bench, "Ngưỡng tự nén");
    bench.press("enter");
    bench.pick("Trần theo token");
    bench.press("enter");
    bench.type_in("100.000");
    bench.press("enter");
    assert_eq!(bench.config()["compactWindow"], 100_000);
    let limits = bench.app.limits().unwrap();
    assert!(limits.capped && limits.window == 100_000.0 && limits.threshold < 80_000.0);

    setting(&mut bench, "Model cho subagent");
    bench.press("enter");
    bench.pick("Kimi K2");
    bench.press("enter");
    assert_eq!(bench.config()["subagents"]["model"], "moon");
    bench.press("enter");
    bench.pick("Theo model của phiên");
    bench.press("enter");
    assert!(bench.config()["subagents"]["model"].is_null());
    // Keys nobody here knows stay.
    bench.press("esc esc");
    bench.lacks(&["Cài đặt"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn choosing_a_model_and_its_effort() {
    let mut bench = Bench::new(quiet()).await;
    bench.run("/model").await;
    bench.sees(&["● GPT OSS 120B", "Kimi K2", "+ Nhập model id thủ công"]);
    bench.press("ctrl+f");
    bench.sees(&["★"]);
    bench.type_in("kimi");
    assert!(bench.picked().contains("Kimi K2"));
    bench.press("enter");
    bench.rest().await;
    assert_eq!(bench.config()["model"], "moon");
    bench.run("/model").await;
    bench.type_in("gpt");
    bench.press("enter");
    // One with several levels asks for one first; nothing is saved until then.
    bench.sees(&["low", "medium", "high"]);
    assert_eq!(bench.config()["model"], "moon");
    bench.press("esc");
    bench.sees(&["Chọn model"]);
    bench.press("enter");
    bench.pick("high");
    bench.press("enter");
    assert_eq!(bench.config()["model"], "openai/gpt-oss-120b");
    assert_eq!(bench.app.effort().map(|e| e.as_str()), Some("high"));
    bench.sees(&["GPT OSS 120B high"]);
    bench.ask("Chào").await;
    assert!(
        bench.mock.bodies()[0]
            .to_string()
            .contains("\"reasoning_effort\":\"high\"")
    );
    bench.press("ctrl+t");
    assert_eq!(bench.app.effort(), None);
    bench.run("/effort medium").await;
    assert_eq!(bench.app.effort().map(|e| e.as_str()), Some("medium"));
    bench.run("/effort max").await;
    bench.sees(&["Không đặt max"]);
    bench.run("/effort nhanh").await;
    bench.sees(&["Mức effort không hợp lệ: nhanh"]);
    // By hand, with an id that says nothing.
    bench.run("/model").await;
    bench.pick("Nhập model id");
    bench.press("enter");
    bench.type_in("groq/");
    bench.press("enter");
    assert_eq!(bench.config()["model"], "openai/gpt-oss-120b");
    assert!(bench.app.pane.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_is_typed_and_never_shown() {
    let mut bench = Bench::unstarted(json!({ "provider": null, "model": null }), quiet()).await;
    write(bench.home.path(), "auth.json", "{}");
    bench.app.start(None, false);
    bench.until("Kết nối model bằng API key").await;
    bench.ask("Chào").await;
    bench.sees(&["Chưa kết nối provider. Gõ /connect để nhập API key."]);
    bench.run("/connect").await;
    bench.type_in("groq");
    bench.press("enter");
    bench.app.paste(" gsk-bi-mat\n");
    bench.lacks(&["bi-mat"]);
    bench.press("enter");
    bench.when(|app| !app.connected.is_empty()).await;
    let saved = std::fs::read_to_string(bench.home.path().join("auth.json")).unwrap();
    assert!(saved.contains("gsk-bi-mat"));
    bench.until("Kimi K2").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_are_listed_and_opened() {
    let mut bench = Bench::new(quiet()).await;
    bench.run("/save").await;
    bench.sees(&["Chưa có lượt nào để lưu."]);
    bench.ask("Câu của phiên cũ").await;
    bench.run("/new").await;
    bench.until("Thử hỏi").await;
    bench.run("/sessions").await;
    bench.until("Định giá FPT").await;
    bench.press("enter");
    bench.until("Câu của phiên cũ").await;
    bench.run("/export luu/phien.md").await;
    bench.until("Đã lưu hội thoại (1 lượt)").await;
    let file = std::path::Path::new(&bench.app.rt.cwd).join("luu/phien.md");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.contains("Câu của phiên cũ") && text.contains("Vâng."),
        "{text}"
    );
    std::fs::write(&file, "của tôi").unwrap();
    bench.run("/export luu/phien.md").await;
    bench.until("Không xuất được hội thoại").await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "của tôi");
    bench.run("/save").await;
    bench.until("hội thoại").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_and_rules() {
    let other = tempfile::tempdir().unwrap();
    let mut bench = Bench::with(json!({ "permissions": { "deny": [{ "tool": "read_file", "pattern": "*rieng*" }], "allow": ["web_fetch"] } }), quiet()).await;
    // The folder's path is long on some systems.
    bench.size = (160, 40);
    bench.run("/add-dir").await;
    bench.sees(&["Workspace: ", "Thêm thư mục: /add-dir"]);
    bench
        .run(&format!("/add-dir {} --luu", other.path().display()))
        .await;
    assert_eq!(bench.config()["workspace"]["dirs"].as_array().unwrap().len(), 1);
    bench.run("/add-dir /khong/co/dau").await;
    assert_eq!(bench.app.rt.workspace.roots().len(), 2);
    bench.run("/permissions").await;
    bench.sees(&["read_file", "chặn · mẫu *rieng*", "web_fetch"]);
    bench.pick("web_fetch");
    bench.press("enter d");
    let rules = &bench.config()["permissions"];
    assert_eq!(
        (
            rules["allow"].as_array().unwrap().len(),
            rules["deny"].as_array().unwrap().len()
        ),
        (0, 1)
    );
    bench.press("esc");
    bench.run("/profile").await;
    bench.sees(&["Đã tạo hồ sơ nhà đầu tư mẫu"]);
    bench.run("/watchlist new dai-han vcb FPT").await;
    bench.run("/watchlist").await;
    bench.sees(&["DAI-HAN", "2 mã · FPT, VCB"]);
    bench.press("esc");
    bench.run("/watchlist rm").await;
    bench.sees(&["Dùng: /watchlist new"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_next_request_carries() {
    let mut bench = Bench::new(quiet()).await;
    bench.size = (110, 40);
    bench.ask("Chào").await;
    bench.run("/context").await;
    bench.until("Lượt tới gửi gì").await;
    bench.sees(&[
        "/context",
        "Cửa sổ của model",
        "131.072 token",
        "■  System prompt",
        "■  Tool",
        "■  Lịch sử",
    ]);
    bench.press("right");
    bench.sees(&[
        "①  System prompt",
        "②  Định nghĩa tool",
        "③  Tin nhắn",
        "Danh tính và nguyên tắc",
    ]);
    bench.press("enter");
    bench.sees(&["đúng văn bản sẽ gửi"]);
    bench.press("esc up");
    bench.sees(&["Tin nhắn bạn gõ"]);
    bench.pick("Lịch sử trò chuyện");
    bench.press("enter");
    bench.sees(&["1 lượt", "Bạn gõ", "Model trả lời"]);
    bench.size = (80, 16);
    bench.press("left");
    for _ in 0..40 {
        bench.press("down");
        bench.sees(&["›"]);
    }
    bench.press("esc");
    bench.run("/tools").await;
    bench.sees(&["ask_user", "[chỉ đọc]"]);
    bench.type_in("write_file");
    bench.press("enter");
    bench.sees(&["write_file"]);
    bench.press("esc esc");
    bench.run("/help").await;
    bench.type_in("export");
    bench.press("enter");
    bench.lacks(&["Trợ giúp"]);
}

fn serve_mcp(bench: &Bench, url: &str) {
    let config = json!({ "mcpServers": { "ot": { "type": "http", "url": url }, "hong": { "command": "khong-co-lenh-nay" } } });
    write(bench.home.path(), "mcp.json", &config.to_string());
}

/// A source that fails is told once, however often it is tried, and again after it was switched off and on.
#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_is_away_is_told_once() {
    use ot_core::mcp::ServerState;
    let mut bench = Bench::unstarted(json!({}), quiet()).await;
    serve_mcp(&bench, "http://127.0.0.1:9/mcp");
    bench.start(None).await;
    let settled = |app: &App| app.mcp.len() == 2 && app.mcp.iter().all(|s| s.state == ServerState::Failed);
    bench.when(settled).await;
    let some = bench.app.mcp[0].clone();
    let now = bench.app.now();
    let mut told = |state: ServerState| {
        let app = &mut bench.app;
        app.notes.dismiss("mcp:x", now);
        let mut server = some.clone();
        (server.name, server.state) = ("x".into(), state);
        app.on_servers(vec![server]);
        app.notes.toasts().any(|n| n.key == "mcp:x")
    };
    use ServerState::{Connected, Connecting, Disabled, Failed};
    assert!(!told(Connecting) && told(Failed));
    assert!(!told(Connecting) && !told(Failed));
    assert!(!told(Disabled) && !told(Connecting) && told(Failed));
    assert!(!told(Connected) && told(Failed));
}

#[tokio::test(flavor = "multi_thread")]
async fn data_servers() {
    let server = ot_golden::mcp::Server::start(ot_golden::mcp::Options::default()).await;
    let mut bench = Bench::unstarted(json!({}), quiet()).await;
    bench.size = (110, 40);
    serve_mcp(&bench, &server.url);
    bench.start(None).await;
    bench.until("MCP hong không kết nối được").await;
    bench
        .when(|app| app.mcp.iter().any(|s| s.name == "ot" && !s.tools.is_empty()))
        .await;
    bench.until("MCP 1/2").await;
    bench.run("/mcp").await;
    bench.sees(&[
        "Của bạn",
        "✘ hong",
        "✓ ot",
        "đã kết nối",
        "Có sẵn (đang tắt",
        "+ Thêm server tuỳ chỉnh",
    ]);
    bench.pick("ot ");
    bench.press("enter");
    bench.sees(&["Trạng thái", "1. Xem tool", "Kết nối lại", "Xoá khỏi cấu hình…"]);
    bench.press("1 enter");
    bench.sees(&["Tên đầy đủ"]);
    bench.press("esc esc esc");
    bench.pick("ot ");
    bench.type_in(" ");
    bench.until("○ ot").await;
    bench.rest().await;
    // Switched off is not missing.
    bench.until("MCP 0/1").await;
    let saved = || {
        ot_base::js::parse::<Value>(&std::fs::read_to_string(bench.home.path().join("mcp.json")).unwrap())
            .unwrap()
    };
    assert!(
        saved()["mcpServers"]["ot"].to_string().contains("false")
            || saved()["mcpServers"]["ot"]["disabled"] == true
    );
    bench.pick("hong");
    bench.press("enter");
    bench.pick("Xoá khỏi cấu hình");
    bench.press("enter 1");
    bench.until("Đã xoá MCP server").await;
    bench.pick("Thêm server");
    bench.press("enter");
    bench.type_in("ten sai");
    bench.press("tab");
    bench.type_in("npx x");
    bench.press("enter");
    bench.sees(&["Tên chỉ dùng chữ, số"]);
    bench.press("esc");
    bench.pick("github");
    bench.press("enter");
    bench.app.paste("ghp-bi-mat");
    bench.lacks(&["bi-mat"]);
    bench.press("esc esc");
    bench.run("/mcp enable ot").await;
    bench.until("MCP \"ot\": đã kết nối").await;
    bench.run("/mcp bay ot").await;
    bench.sees(&["Dùng: /mcp enable|disable|reconnect"]);
}
