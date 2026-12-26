//! Questions and answers.

use super::*;
use crate::chat::Item;
use ot_core::permission::mode::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn a_question_and_its_answer() {
    let mut bench = Bench::new(|_, _| Reply::text("Xin **chào** bạn.").usage(1200, 30)).await;
    bench.sees(&[
        "Harness AI phân tích chứng khoán Việt Nam",
        "Hỏi về thị trường",
        "Groq · openai/gpt-oss-120b",
    ]);
    bench.ask("Chào").await;
    bench.sees(&["Chào", "Xin chào bạn.", "ctx 1%", "Định giá FPT"]);
    bench.lacks(&["**", "Harness AI phân tích"]);
    assert_eq!(bench.typed(), "");
    assert_eq!(bench.app.history.len(), 2);
    // What is on screen is on disk, and opens again.
    let id = bench.app.session.id.clone();
    bench.app.new_session();
    bench.rest().await;
    bench.lacks(&["Xin chào bạn."]);
    bench.app.resume(id[..id.len() - 1].to_owned());
    bench.until("Xin chào bạn.").await;
    assert_eq!((bench.app.history.len(), &bench.app.session.id), (2, &id));
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_and_reasoning_show_what_was_done() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::calls(
            "Để tôi xem giờ.",
            &[("a", "current_time", json!({})), ("b", "demo", json!({}))],
        ),
        _ => Reply::text("Xong rồi."),
    })
    .await;
    let long: String = (1..=40).map(|i| format!("dòng {i}\n")).collect();
    bench.app.rt.registry.register(tool("demo", &long));
    bench.ask("Mấy giờ?").await;
    bench.sees(&["Để tôi xem giờ.", "current_time", "demo", "dòng 1", "Xong rồi."]);
    bench.lacks(&["dòng 38"]);
    bench.press("ctrl+o");
    bench.app.chat.go_to_end();
    bench.sees(&["dòng 38", "Xong rồi."]);
    bench.press("ctrl+o");
    bench.lacks(&["dòng 38"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn escape_stops_and_gives_back_what_waited() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::text("Không bao giờ tới").after(Duration::from_secs(60)),
        _ => Reply::text("Trả lời lại."),
    })
    .await;
    bench.type_in("câu một");
    bench.press("enter");
    bench.sees(&["đang trả lời…", "esc dừng"]);
    bench.asked(1).await;
    bench.type_in("câu hai");
    bench.press("enter");
    bench.sees(&["câu hai", "gửi khi câu trả lời xong"]);
    bench.press("esc");
    bench.rest().await;
    bench.sees(&["Đã dừng.", "Tin đang chờ đã được trả về ô nhập"]);
    assert_eq!(bench.typed(), "câu hai");
    bench.press("enter");
    bench.rest().await;
    bench.sees(&["Trả lời lại."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_waits_goes_next_one_at_a_time() {
    let mut bench = Bench::new(|body, _| {
        Reply::text(&format!(
            "Đáp: {}",
            last_user(body).lines().last().unwrap_or_default()
        ))
        .after(Duration::from_millis(60))
    })
    .await;
    for text in ["một", "hai", "ba"] {
        bench.type_in(text);
        bench.press("enter");
    }
    assert_eq!(bench.app.queue.len(), 2);
    // ↑ takes them back, to be edited.
    bench.press("up");
    assert_eq!((bench.typed().as_str(), bench.app.queue.len()), ("hai\nba", 0));
    bench.press("ctrl+c");
    for text in ["bốn", "năm"] {
        bench.type_in(text);
        bench.press("enter");
    }
    bench.when(|app| app.queue.is_empty()).await;
    bench.rest().await;
    let asked: Vec<String> = bench
        .app
        .chat
        .entries()
        .iter()
        .filter_map(|e| {
            if let Item::User { text, .. } = &e.item {
                Some(text.clone())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(asked, ["một", "bốn", "năm"]);
    bench.sees(&["Đáp:"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_says_what_to_do_and_keeps_the_question() {
    let mut bench = Bench::new(|_, _| Reply::error(401, json!({ "error": { "message": "bad key" } }))).await;
    bench.ask("Chào").await;
    bench.sees(&["API key", "/connect"]);
    bench.press("up");
    assert_eq!(bench.typed(), "Chào");
}

#[tokio::test(flavor = "multi_thread")]
async fn approving_a_write() {
    let mut bench = Bench::new(|_, n| match n % 2 {
        0 => Reply::call(
            "w",
            "write_file",
            json!({ "path": format!("f{n}.md"), "content": "FPT\nVCB\n" }),
        ),
        _ => Reply::text("Xong."),
    })
    .await;
    bench.type_in("Ghi");
    bench.press("enter");
    bench.when(crate::app::App::is_asked).await;
    bench.sees(&[
        "Cần xác nhận",
        "f0.md",
        "+ FPT",
        "Đang chờ bạn xác nhận…",
        "1. Có",
        "3. Không",
    ]);
    bench.press("1");
    bench.rest().await;
    assert_eq!(
        std::fs::read_to_string(bench.work.path().join("f0.md")).unwrap(),
        "FPT\nVCB\n"
    );
    bench.sees(&["Đã cho phép lần này", "Xong."]);
    bench.type_in("Nữa");
    bench.press("enter");
    bench.when(crate::app::App::is_asked).await;
    bench.press("esc");
    bench.rest().await;
    assert!(!bench.work.path().join("f2.md").exists());
    bench.type_in("/undo");
    bench.press("enter enter");
    bench.sees(&["write_file", "f0.md"]);
    bench.type_in("/undo 1");
    bench.press("enter");
    assert!(!bench.work.path().join("f0.md").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mode_goes_round_and_auto_asks_first() {
    let mut bench = Bench::new(|_, _| Reply::text("")).await;
    let mode = |b: &Bench| ot_core::tools::run::Gate::mode(b.app.rt.permissions.as_ref());
    bench.sees(&["‖ chỉ đọc (shift+tab đổi)"]);
    bench.press("shift+tab");
    assert_eq!(mode(&bench), Mode::Ask);
    bench.press("alt+m");
    assert_eq!(mode(&bench), Mode::Ask);
    bench.sees(&["Bật chế độ ▸▸ tự động?", "(chờ xác nhận)"]);
    bench.press("shift+tab");
    assert_eq!(mode(&bench), Mode::ReadOnly);
    bench.press("shift+tab shift+tab 1");
    assert_eq!(mode(&bench), Mode::Auto);
    assert!(!bench.app.is_asked());
    // Said once: from now on it is only a stop on the way.
    bench.press("shift+tab shift+tab shift+tab");
    assert_eq!(mode(&bench), Mode::Auto);
}
