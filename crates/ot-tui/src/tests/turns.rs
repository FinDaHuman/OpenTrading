//! Questions and answers.

use super::*;
use crate::chat::Item;
use ot_core::permission::mode::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn a_question_and_its_answer() {
    let mut bench = Bench::new(|_, _| Reply::text("Xin **chào** bạn.").usage(1200, 30)).await;
    bench.sees(&[
        "▲ OpenTrading",
        "Mình giúp gì được cho bạn?",
        "Hỏi bất cứ điều gì",
        "GPT OSS 120B",
    ]);
    bench.ask("Chào").await;
    bench.sees(&["Chào", "▲ Xin chào bạn.", "bộ nhớ 1%"]);
    bench.lacks(&["**", "Thử hỏi"]);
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
    // One line says it all, until it is asked for.
    bench.sees(&["Xong rồi.", "ctrl+o"]);
    bench.lacks(&["current_time", "dòng 1", "Để tôi xem giờ."]);
    bench.press("ctrl+o");
    bench.app.chat.go_to_end();
    bench.sees(&["dòng 38", "Xong rồi."]);
    bench.press("ctrl+o");
    bench.lacks(&["dòng 38", "current_time"]);
    bench.app.save("ui.toolCalls", Some("full".into()));
    bench.sees(&["dòng 38", "Xong rồi."]);
    bench.app.save("ui.toolCalls", Some("list".into()));
    bench.sees(&["Xem giờ", "Xong rồi."]);
    bench.lacks(&["dòng 1", "current_time"]);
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
    bench.sees(&["esc dừng"]);
    bench.until("Đang").await;
    bench.asked(1).await;
    bench.type_in("câu hai");
    bench.press("enter");
    bench.sees(&["chờ gửi · ↑ để sửa   câu hai"]);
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
    bench.until("Đang").await;
    // ↑ changes the last one, and once more the one before; they keep their places.
    bench.press("up");
    assert_eq!((bench.typed().as_str(), bench.app.queue.len()), ("ba", 2));
    bench.sees(&["đang sửa bên dưới", "enter lưu · esc giữ như cũ"]);
    bench.press("up");
    assert_eq!(bench.typed(), "hai");
    bench.type_in(" rưỡi");
    // What is being changed does not go out under the user's hands.
    bench.when(|app| !app.is_busy()).await;
    assert_eq!(bench.app.queue.len(), 2);
    bench.press("enter");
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
    assert_eq!(asked, ["một", "hai rưỡi", "ba"]);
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
        "Tạo file f0.md?",
        "+ FPT",
        "Đang chờ bạn xác nhận…",
        "Y  Tạo file",
        "N  Không",
    ]);
    // The number only moves there.
    bench.press("1");
    assert!(bench.app.is_asked());
    bench.press("enter");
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
    bench.sees(&["Chỉ đọc"]);
    bench.press("shift+tab");
    assert_eq!(mode(&bench), Mode::Ask);
    bench.press("alt+m");
    assert_eq!(mode(&bench), Mode::Ask);
    bench.sees(&["Bật chế độ Tự động?", "chờ xác nhận"]);
    bench.press("shift+tab");
    assert_eq!(mode(&bench), Mode::ReadOnly);
    bench.press("shift+tab shift+tab 1");
    assert_eq!(mode(&bench), Mode::Auto);
    assert!(!bench.app.is_asked());
    // Said once: from now on it is only a stop on the way.
    bench.press("shift+tab shift+tab shift+tab");
    assert_eq!(mode(&bench), Mode::Auto);
}

/// With half a question in the prompt the numbers still work, a moment after typing.
#[tokio::test(flavor = "multi_thread")]
async fn a_draft_does_not_block_the_numbers() {
    let mut bench = Bench::new(|_, _| Reply::text("")).await;
    bench.type_in("gia HPG");
    for key in ["shift+tab", "shift+tab"] {
        bench.app.key(&Key::named(key));
    }
    bench.sees(&["Bật chế độ Tự động?"]);
    tokio::time::sleep(Duration::from_millis(900)).await;
    bench.app.key(&Key::named("1"));
    let mode = ot_core::tools::run::Gate::mode(bench.app.rt.permissions.as_ref());
    assert_eq!((mode, bench.typed().as_str()), (Mode::Auto, "gia HPG"));
}

#[tokio::test(flavor = "multi_thread")]
async fn yolo_warns_first() {
    let mut bench = Bench::unstarted(json!({}), |_, _| Reply::text("")).await;
    bench.app.start(None, true);
    let mode = |b: &Bench| ot_core::tools::run::Gate::mode(b.app.rt.permissions.as_ref());
    bench.sees(&["CẢNH BÁO", "Không, thoát", "chờ xác nhận"]);
    assert_eq!(mode(&bench), Mode::ReadOnly);
    bench.press("2");
    assert_eq!(mode(&bench), Mode::Bypass);
    bench.sees(&["Bỏ qua quyền"]);
    bench.press("shift+tab");
    assert_eq!(mode(&bench), Mode::ReadOnly);
    // Enter alone never switches it on: it leaves.
    let mut bench = Bench::unstarted(json!({}), |_, _| Reply::text("")).await;
    bench.app.start(None, true);
    bench.press("enter");
    assert!(bench.app.leaving && mode(&bench) == Mode::ReadOnly);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_busy_provider_is_waited_for_on_the_working_row() {
    let mut bench = Bench::new(|_, n| {
        if n == 0 {
            Reply::rate_limited()
        } else {
            Reply::text("Đã thông.")
        }
    })
    .await;
    bench.type_in("Chào");
    bench.press("enter");
    bench.until("thử lại").await;
    bench.sees(&["esc dừng", "(lần 1/"]);
    bench.rest().await;
    bench.sees(&["Đã thông."]);
    bench.lacks(&["thử lại"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subagent_asks_through_the_main_window() {
    let mut bench = Bench::new(|body, _| {
        let all = body["messages"].to_string();
        let child = all.contains("mức kỹ");
        match (child, all.contains("\"role\":\"tool\"")) {
            (true, false) => Reply::call("w", "write_file", json!({ "path": "tep-con.md", "content": "x" })),
            (true, true) => Reply::text("Đã ghi tep-con.md."),
            (false, false) => Reply::call("a", "spawn_subagent", json!({ "description": "Ghi file", "task": "Ghi", "purpose": "p", "questions": ["q"], "output": "o" })),
            _ => Reply::text("Xong cả."),
        }
    })
    .await;
    bench.type_in("Ghi đi");
    bench.press("enter");
    bench.when(crate::app::App::is_asked).await;
    bench.sees(&["nghien-cuu", "tep-con.md"]);
    // It came by itself: an Enter right away was meant for the prompt.
    bench.press("enter");
    bench.press("1");
    assert!(bench.app.is_asked());
    tokio::time::sleep(Duration::from_millis(450)).await;
    bench.press("enter");
    bench.rest().await;
    bench.sees(&["Xong cả."]);
    assert!(bench.work.path().join("tep-con.md").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_folders_own_skills_after_a_yes() {
    let mut bench = Bench::unstarted(json!({}), |_, _| Reply::text("")).await;
    write(
        bench.work.path(),
        ".opentrading/skills/rieng/SKILL.md",
        "---\nname: rieng\ndescription: Của dự án\n---\nCHỈ DẪN RIÊNG",
    );
    bench.app.start(None, false);
    bench.sees(&["1 skill"]);
    assert!(!bench.app.rt.skills().iter().any(|s| s.name == "rieng"));
    bench.press("enter");
    assert!(bench.app.rt.skills().iter().any(|s| s.name == "rieng"));
    bench.sees(&["Đã nạp skill/agent của thư mục"]);
}

/// Esc leaves a waiting message as it was; an empty one is not sent at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_message_can_be_left_or_dropped() {
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.").after(Duration::from_millis(400))).await;
    for text in ["một", "hai", "ba"] {
        bench.type_in(text);
        bench.press("enter");
    }
    bench.press("up");
    bench.type_in(" nữa");
    bench.press("esc");
    assert!(bench.app.is_busy() && bench.app.amended.is_none() && bench.typed().is_empty());
    assert_eq!(bench.app.queue[1].display, "ba");
    bench.press("up up backspace backspace backspace enter");
    let left: Vec<&str> = bench.app.queue.iter().map(|m| m.display.as_str()).collect();
    assert_eq!(left, ["ba"]);
    // Stopped, what was typed over it comes back with it.
    bench.press("up");
    bench.type_in(" thêm");
    bench.app.stop();
    bench.rest().await;
    assert_eq!(bench.typed(), "ba thêm");
}

/// Whatever takes the box while a waiting message is in it, the message itself is never lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_message_is_never_lost() {
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.").after(Duration::from_millis(500))).await;
    let left = |b: &Bench| b.app.queue.iter().map(|m| m.display.clone()).collect::<Vec<_>>();
    bench.type_in("đầu");
    bench.press("enter");
    bench.type_in("câu A");
    bench.press("enter");
    // Cleared, and something new typed.
    bench.press("up ctrl+c");
    assert!(bench.app.amended.is_none() && bench.typed().is_empty());
    bench.type_in("câu B");
    bench.press("enter");
    assert_eq!(left(&bench), ["câu A", "câu B"]);
    // Nor do keys that would bring another text into the box.
    bench.press("up");
    bench.press("ctrl+s ctrl+r down");
    assert_eq!((bench.typed().as_str(), bench.app.amended), ("câu B", Some(1)));
    // A command in its place: typed whole, or taken from the list.
    for keys in ["enter", "esc enter"] {
        if bench.app.amended.is_none() {
            bench.press("up");
        }
        bench.app.prompt.set(&plain("/help"));
        bench.press(keys);
        assert!(bench.app.pane.is_some() && bench.app.amended.is_none(), "{keys}");
        assert_eq!(left(&bench), ["câu A", "câu B"]);
        bench.press("esc");
    }
    bench.when(|app| app.queue.is_empty()).await;
    bench.rest().await;
    let asked: Vec<String> = bench
        .mock
        .bodies()
        .iter()
        .filter(|b| !b["tools"].is_null())
        .map(last_user)
        .collect();
    let has = |text: &str| asked.iter().filter(|a| a.contains(text)).count();
    assert_eq!((has("câu A"), has("câu B")), (1, 1), "{asked:?}");
}

/// The turn ends while a command replaces the message: it goes at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_whose_turn_came_goes_when_the_box_is_left() {
    for keys in ["ctrl+c", "esc"] {
        let mut bench = Bench::new(|_, _| Reply::text("Vâng.").after(Duration::from_millis(100))).await;
        bench.type_in("đầu");
        bench.press("enter");
        bench.type_in("câu A");
        bench.press("enter up");
        bench.when(|app| !app.is_busy()).await;
        assert_eq!(bench.app.queue.len(), 1);
        bench.press(keys);
        assert!(bench.app.is_busy() && bench.app.queue.is_empty(), "{keys}");
        bench.rest().await;
    }
}

/// Review R14-4: a result from the background waited for the next message once the only waiting one was removed.
#[tokio::test(flavor = "multi_thread")]
async fn a_background_result_goes_when_the_last_waiting_message_is_removed() {
    let mut bench = Bench::new(|_, _| Reply::text("xong")).await;
    bench.ask("đầu").await;
    bench.app.work = Some(crate::turn::Work::new(bench.app.now()));
    bench.type_in("hai");
    bench.press("enter up");
    assert_eq!((bench.typed().as_str(), bench.app.amended), ("hai", Some(0)));
    bench.app.work = None;
    bench.app.results.push("agent-1 đã xong: 42".into());
    bench.press("ctrl+u enter");
    bench.rest().await;
    assert!(
        bench.app.queue.is_empty(),
        "queue, amended {:?} box {:?}",
        bench.app.amended,
        bench.typed()
    );
    assert!(
        bench.app.results.is_empty(),
        "results, waits {}",
        bench.app.results_wait
    );
    let sent = bench.mock.bodies();
    assert!(sent.iter().any(|b| b.to_string().contains("agent-1 đã xong: 42")));
}

/// Review R14-3: a long error pushed the command of an approval card out of view.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_error_leaves_room() {
    let mut bench = Bench::new(|_, _| Reply::text("xong")).await;
    bench.size = (80, 24);
    bench
        .app
        .say(crate::notify::Level::Error, "lỗi rất dài ".repeat(80));
    let rows = bench
        .screen()
        .lines()
        .filter(|l| l.contains("lỗi rất dài"))
        .count();
    assert!((1..=2).contains(&rows), "{}", bench.screen());
    bench.sees(&["(còn nữa)"]);
}
