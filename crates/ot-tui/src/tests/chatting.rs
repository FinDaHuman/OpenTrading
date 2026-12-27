//! The conversation on screen: places, folds, reasoning, compaction, questions, held turns.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn the_place_stays_when_rows_open() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::calls("", &[("a", "demo", json!({})), ("b", "demo", json!({ "x": 1 }))]),
        _ => Reply::text(&(1..=50).map(|i| format!("- mục {i}\n")).collect::<String>()),
    })
    .await;
    bench.app.rt.registry.register(tool(
        "demo",
        &(1..=30).map(|i| format!("kết quả {i}\n")).collect::<String>(),
    ));
    bench.ask("Chạy").await;
    bench.press("pageup");
    bench.screen();
    let top = |b: &mut Bench| b.screen().lines().nth(4).unwrap().to_owned();
    let before = top(&mut bench);
    assert!(before.contains("mục"), "{before}");
    bench.press("ctrl+o");
    assert_eq!(top(&mut bench), before);
    bench.press("ctrl+o");
    assert_eq!(top(&mut bench), before);
    bench.type_in("tiếp");
    bench.press("enter");
    bench.rest().await;
    bench.sees(&["mục 50"]);
    assert!(bench.app.chat.away().is_none());
}

fn thinking(first: &str, answer: &str) -> Reply {
    // Reasoning and the answer in one reply.
    let (a, b) = (Reply::thoughts(first), Reply::text(answer));
    a.then(b)
}

#[tokio::test(flavor = "multi_thread")]
async fn reasoning_folds() {
    let mut bench = Bench::new(|_, _| thinking("Nghĩ về FPT.\nRồi nghĩ thêm.", "Giá ổn.")).await;
    bench.ask("FPT?").await;
    // In full unless told otherwise.
    bench.sees(&["Giá ổn.", "Rồi nghĩ thêm."]);
    bench.app.save("ui.thinking", Some("collapsed".into()));
    bench.lacks(&["Rồi nghĩ thêm."]);
    bench.press("ctrl+o");
    bench.sees(&["Rồi nghĩ thêm."]);
    bench.press("ctrl+o");
    bench.app.save("ui.thinking", Some("full".into()));
    bench.sees(&["Rồi nghĩ thêm."]);
    bench.app.save("ui.thinking", Some("hidden".into()));
    bench.press("ctrl+o");
    bench.lacks(&["Rồi nghĩ thêm."]);
    bench.press("ctrl+o");
    // Opened again it is still there; an export leaves it out.
    let id = bench.app.session.id.clone();
    bench.app.save("ui.thinking", Some("full".into()));
    bench.run("/new").await;
    bench.app.resume(id);
    bench.until("Rồi nghĩ thêm.").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calls_in_groups() {
    let mut bench = Bench::with(json!({ "ui": { "toolCalls": "grouped" } }), |_, n| match n {
        0 => Reply::calls(
            "",
            &[
                ("a", "demo", json!({ "i": 1 })),
                ("b", "demo", json!({ "i": 2 })),
                ("c", "khong_co", json!({})),
            ],
        ),
        _ => Reply::text("Xong."),
    })
    .await;
    bench.app.rt.registry.register(tool("demo", "kết quả thử"));
    bench.ask("Chạy").await;
    // The one that failed keeps its own row.
    bench.sees(&["khong_co", "Xong."]);
    bench.lacks(&["kết quả thử"]);
    bench.press("ctrl+o");
    bench.sees(&["kết quả thử"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn compacting_keeps_the_conversation_going() {
    let mut bench = Bench::new(|body, _| {
        if last_user(body).contains("## Yêu cầu của người dùng") {
            return Reply::text("<analysis>x</analysis><summary>Tóm tắt: hỏi FPT.</summary>");
        }
        Reply::text(&"câu trả lời dài ".repeat(400))
    })
    .await;
    bench.run("/compact").await;
    bench.sees(&["Chưa có hội thoại để nén."]);
    for i in 0..5 {
        bench.ask(&format!("câu {i}")).await;
    }
    let before = bench.app.history.len();
    bench.run("/compact giữ các con số").await;
    let screen = bench.screen();
    assert!(bench.app.history.len() < before, "{screen}");
    bench.sees(&["Đang tóm tắt hội thoại (dùng 1 request)…"]);
    bench.press("ctrl+o");
    bench.app.chat.go_to_end();
    bench.sees(&["Tóm tắt: hỏi FPT."]);
    bench.press("ctrl+o");
    let asked = bench
        .mock
        .bodies()
        .iter()
        .filter(|b| b.to_string().contains("giữ các con số"))
        .count();
    assert!(asked >= 1);
    bench.ask("tiếp").await;
    assert!(
        bench
            .mock
            .bodies()
            .last()
            .unwrap()
            .to_string()
            .contains("Tóm tắt: hỏi FPT.")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn left_alone_a_big_conversation_is_summed_up_once() {
    let mut bench = Bench::with(
        json!({ "idleCompact": { "minutes": 15, "minTokens": 100 } }),
        |body, _| {
            if last_user(body).contains("## Yêu cầu của người dùng") {
                Reply::text("<summary>Tóm.</summary>")
            } else {
                Reply::text(&"dài ".repeat(900))
            }
        },
    )
    .await;
    for i in 0..5 {
        bench.ask(&format!("câu {i}")).await;
    }
    let sent = bench.mock.bodies().len();
    bench.app.idle_since -= 14 * 60_000;
    bench.app.tick();
    assert!(!bench.app.is_busy());
    bench.app.idle_since -= 2 * 60_000;
    bench.app.tick();
    assert!(bench.app.is_busy());
    bench.rest().await;
    bench.sees(&["Bạn vắng 15 phút"]);
    assert_eq!(bench.mock.bodies().len(), sent + 1);
    bench.app.idle_since -= 60 * 60_000;
    bench.app.tick();
    assert!(!bench.app.is_busy());
}

/// Esc while room is made for a message: it did not go, so it is back in the box. An earlier question with the same
/// words stays where it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_stopped_while_compacting_comes_back() {
    let mut bench = Bench::with(
        json!({ "autoCompactTokens": 1000, "compactWindow": 3000 }),
        |body, _| {
            if last_user(body).contains("## Yêu cầu của người dùng") {
                std::thread::sleep(std::time::Duration::from_millis(600));
                return Reply::text("<summary>Tóm.</summary>");
            }
            Reply::text(&"câu trả lời dài ".repeat(200))
        },
    )
    .await;
    for i in 0..3 {
        bench.ask(&format!("câu {i}")).await;
    }
    bench.app.context.tokens = Some(200_000.0);
    bench.app.context.floor = None;
    let asked = |bench: &Bench| {
        let entries = bench.app.chat.entries();
        let questions = entries
            .iter()
            .filter(|e| matches!(e.item, crate::chat::Item::User { .. }));
        questions.count()
    };
    let before = asked(&bench);
    bench.type_in("câu 2");
    bench.press("enter");
    bench.until("đang tóm tắt").await;
    bench.press("esc");
    bench.rest().await;
    assert_eq!(bench.typed(), "câu 2");
    assert_eq!(asked(&bench), before);
    assert!(!bench.app.is_busy());
}

/// What the model was told, without the questions it had asked itself.
fn answered(bench: &Bench) -> (String, String) {
    let body = &bench.mock.bodies()[1];
    let messages = body["messages"].as_array().unwrap();
    let said = messages.iter().rfind(|m| m["role"] == "tool").unwrap()["content"].to_string();
    let said = said.replace("\\\"", "\"");
    let of = |question: &str| {
        let after = said
            .split_once(&format!("\"{question}\"=\""))
            .map(|(_, rest)| rest);
        after
            .and_then(|a| a.split('"').next())
            .unwrap_or(&said)
            .to_owned()
    };
    (of("Khung thời gian?"), of("Ngành nào?"))
}

/// Digits and space answer one question after another, fast or slow, also with something unsent in the prompt.
#[tokio::test(flavor = "multi_thread")]
async fn questions_take_every_key() {
    for keys in [
        &["2", "1", "2", "right", "enter"][..],
        &["2", " ", "down", " ", "right", "enter"],
    ] {
        for (wait, draft) in [(200, ""), (1000, ""), (200, "gia HPG"), (1000, "gia HPG")] {
            let mut bench = Bench::new(|_, n| match n {
                0 => Reply::call("q", "ask_user", json!({ "questions": [
                    { "question": "Khung thời gian?", "header": "Khung", "options": [{ "label": "Ngắn hạn", "description": "" }, { "label": "Dài hạn", "description": "" }] },
                    { "question": "Ngành nào?", "header": "Ngành", "multiSelect": true, "options": [{ "label": "Thép", "description": "" }, { "label": "Bank", "description": "" }] } ] })),
                _ => Reply::text("Rõ."),
            })
            .await;
            bench.type_in("Tư vấn");
            bench.press("enter");
            bench.type_in(draft);
            bench.when(crate::app::App::is_asked).await;
            tokio::time::sleep(Duration::from_millis(900)).await;
            for key in keys {
                bench.app.key(&Key::named(key));
                tokio::time::sleep(Duration::from_millis(wait)).await;
            }
            bench.asked(2).await;
            let said = answered(&bench);
            assert_eq!(
                said,
                ("Dài hạn".into(), "Thép, Bank".into()),
                "{keys:?} {wait} {draft}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn questions_of_the_model() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::call("q", "ask_user", json!({ "questions": [
            { "question": "Khung thời gian?", "header": "Khung", "options": [{ "label": "Ngắn hạn", "description": "dưới 3 tháng" }, { "label": "Dài hạn", "description": "trên 1 năm" }] },
            { "question": "Ngành nào?", "header": "Ngành", "multiSelect": true, "options": [{ "label": "Thép", "description": "" }, { "label": "Bank", "description": "" }] } ] })),
        1 => Reply::call("w", "ask_user", json!({ "questions": [{ "question": "Chắc chứ?", "header": "Chắc", "options": [{ "label": "Có", "description": "" }, { "label": "Không", "description": "" }] }] })),
        _ => Reply::text("Rõ."),
    })
    .await;
    bench.type_in("Tư vấn");
    bench.press("enter");
    bench.when(crate::app::App::is_asked).await;
    bench.sees(&[
        "Khung thời gian?",
        "Ngắn hạn",
        "dưới 3 tháng",
        "Đang chờ bạn trả lời…",
    ]);
    bench.type_in("2");
    bench.sees(&["Ngành nào?"]);
    bench.type_in("1");
    bench.type_in("2");
    bench.press("right");
    bench.press("enter");
    bench.asked(2).await;
    assert_eq!(answered(&bench), ("Dài hạn".into(), "Thép, Bank".into()));
    bench.until("Chắc chứ?").await;
    // Esc skips it; the answer goes on.
    bench.press("esc");
    bench.rest().await;
    bench.sees(&["Rõ."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_without_the_users_profile_is_held() {
    let mut bench = Bench::new(|_, _| Reply::text("Đã trả lời.")).await;
    // A folder where the file should be: it cannot be read.
    std::fs::create_dir(bench.home.path().join("INVESTOR.md")).unwrap();
    bench.type_in("Có nên mua FPT?");
    bench.press("enter");
    bench.when(crate::app::App::is_asked).await;
    bench.sees(&["Chưa gửi câu hỏi", "1. Thử lại", "3. Huỷ"]);
    assert!(bench.mock.bodies().is_empty());
    bench.press("esc");
    bench.rest().await;
    assert_eq!(bench.typed(), "Có nên mua FPT?");
    bench.press("enter");
    bench.when(crate::app::App::is_asked).await;
    bench.press("2");
    bench.rest().await;
    bench.sees(&["Đã trả lời."]);
    // Only for that turn.
    bench.type_in("Nữa");
    bench.press("enter");
    bench.when(crate::app::App::is_asked).await;
    std::fs::remove_dir(bench.home.path().join("INVESTOR.md")).unwrap();
    bench.press("1");
    bench.rest().await;
    assert_eq!(
        bench
            .mock
            .bodies()
            .iter()
            .filter(|b| !b["tools"].is_null())
            .count(),
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_answer_shows_once() {
    let mut bench = Bench::new(|_, n| {
        if n == 0 {
            Reply::dropped("Nửa câu bị c")
        } else {
            Reply::text("Câu trả lời đủ.")
        }
    })
    .await;
    bench.ask("Chào").await;
    bench.sees(&["Câu trả lời đủ."]);
    bench.lacks(&["Nửa câu"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn paths_become_links_only_where_a_terminal_opens_them() {
    let mut bench = Bench::new(|_, _| Reply::text("Xem `bao-cao.md` và khong-co.md.")).await;
    write(bench.work.path(), "bao-cao.md", "x");
    bench.app.chat.links.on = true;
    bench.ask("Ở đâu?").await;
    let buffer = bench.frame();
    let linked: String = buffer
        .content()
        .iter()
        .filter(|c| crate::ui::links::url_of(c.underline_color).is_some())
        .map(|c| c.symbol())
        .collect();
    assert_eq!(linked, "bao-cao.md");
}

/// A turn that could not be saved is said, and said again once it was.
#[tokio::test]
async fn a_session_that_cannot_be_saved() {
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.")).await;
    let sessions = bench.home.path().join("sessions");
    // A file where the folder should be.
    std::fs::write(&sessions, "").unwrap();
    bench.ask("một").await;
    bench.until("Chưa lưu được lượt 1").await;
    std::fs::remove_file(&sessions).unwrap();
    bench.ask("hai").await;
    bench.until("Đã lưu bù lượt 1").await;
}

/// The start screen draws no conversation: rows of the old one must not be asked for.
#[tokio::test]
async fn keys_after_a_new_session() {
    let long = "dòng\n\n".repeat(80);
    let mut bench = Bench::new(move |_, _| Reply::text(&long)).await;
    bench.ask("dài").await;
    bench.screen();
    bench.press("pageup");
    bench.run("/new").await;
    for key in ["pageup", "ctrl+o", "ctrl+home", "pagedown", "ctrl+o"] {
        bench.press(key);
        bench.screen();
    }
}

/// The "(" of a label right where the row is cut.
#[tokio::test]
async fn a_long_tool_label_is_cut_anywhere() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::call(
            "a",
            "glob_files",
            json!({ "pattern": format!("{}(x)", "a".repeat(76)) }),
        ),
        _ => Reply::text("Xong."),
    })
    .await;
    bench.ask("tìm").await;
    for wide in 60..140 {
        bench.size.0 = wide;
        bench.screen();
    }
}
