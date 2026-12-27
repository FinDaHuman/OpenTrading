//! Subagents and ultradesk: rows under the prompt, their panels, results that come later.

use super::*;

fn is_child(body: &Value) -> bool {
    body["messages"].to_string().contains("mức kỹ")
}

fn brief(what: &str, behind: bool) -> Value {
    json!({ "description": what, "task": format!("Việc {what}"), "purpose": "trả lời", "questions": ["Số nào?"], "output": "ngắn", "run_in_background": behind })
}

#[tokio::test(flavor = "multi_thread")]
async fn agents_side_by_side() {
    let count = std::sync::atomic::AtomicUsize::new(0);
    let mut bench = Bench::new(move |body, _| {
        if is_child(body) {
            return Reply::text("BÁO CÁO: P/E 20 lần.").after(Duration::from_millis(400));
        }
        match count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => Reply::calls(
                "",
                &[
                    ("a", "spawn_subagent", brief("Định giá FPT", false)),
                    ("b", "spawn_subagent", brief("Định giá HPG", false)),
                ],
            ),
            _ => Reply::text("Tổng hợp xong."),
        }
    })
    .await;
    bench.type_in("So sánh");
    bench.press("enter");
    bench.when(|app| app.agents.len() == 2).await;
    // At the end of the conversation, one line each.
    bench.until("0 / 2 subagent xong").await;
    bench.sees(&["Định giá FPT", "Định giá HPG"]);
    bench.lacks(&["▾ Subagent"]);
    bench.press("down");
    bench.sees(&["▾ Subagent", "0/2 xong", "↑↓ chọn · enter xem · x x dừng"]);
    bench.press("enter");
    // A conversation of its own, and the other one beside it.
    bench.sees(&[
        "/  Subagent Định giá",
        "● ",
        "← → đổi subagent",
        "esc về cuộc trò chuyện",
    ]);
    let head = |b: &mut Bench| {
        b.screen().lines().find(|l| l.contains('‹')).unwrap()[..]
            .split(" giá ")
            .nth(1)
            .unwrap()[..3]
            .to_owned()
    };
    let first = head(&mut bench);
    bench.press("right");
    assert_ne!(first, head(&mut bench));
    bench.press("esc");
    assert!(bench.app.pane.is_none());
    bench.press("down");
    bench.type_in("xyz");
    // One x only asks; the next letter goes to the prompt.
    assert_eq!(bench.typed(), "yz");
    bench.press("ctrl+c");
    bench.rest().await;
    bench.sees(&["Tổng hợp xong."]);
    bench.lacks(&["BÁO CÁO"]);
    bench.press("ctrl+o");
    bench.sees(&["BÁO CÁO: P/E 20 lần."]);
    bench.press("ctrl+o");
    // A session opened again shows them from its folder.
    let id = bench.app.session.id.clone();
    bench.run("/new").await;
    bench.app.resume(id);
    bench.until("Tổng hợp xong.").await;
    bench.run("/tasks").await;
    bench.until("Định giá HPG").await;
    bench.press("enter");
    bench.sees(&["▲ BÁO CÁO: P/E 20 lần."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_result_from_behind_gets_a_turn_of_its_own() {
    let count = std::sync::atomic::AtomicUsize::new(0);
    let mut bench = Bench::new(move |body, _| {
        if is_child(body) {
            return Reply::text("Lãi suất 4,5%.").after(Duration::from_millis(300));
        }
        match count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => Reply::call("a", "spawn_subagent", brief("Lãi suất", true)),
            1 => Reply::text("Đang chạy nền."),
            _ => Reply::text("Đã có: 4,5%."),
        }
    })
    .await;
    bench.type_in("Tìm lãi suất");
    bench.press("enter");
    bench.until("Đang chạy nền.").await;
    bench.sees(&["1 subagent"]);
    bench.until("Đã có: 4,5%.").await;
    bench.sees(&["Subagent nền nghien-cuu (Lãi suất) · xong"]);
    let asked: Vec<Value> = bench.mock.bodies();
    assert!(last_user(asked.iter().rfind(|b| !b["tools"].is_null()).unwrap()).contains("Lãi suất 4,5%."));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_conversation_leaves_them_behind() {
    let count = std::sync::atomic::AtomicUsize::new(0);
    let mut bench = Bench::new(move |body, _| {
        if is_child(body) {
            return Reply::text("Muộn").after(Duration::from_millis(500));
        }
        match count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => Reply::call("a", "spawn_subagent", brief("Lâu", true)),
            _ => Reply::text("Xong."),
        }
    })
    .await;
    bench.ask("Chạy").await;
    bench.run("/new").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    bench.rest().await;
    assert!(bench.app.agents.is_empty() && bench.app.results.is_empty() && bench.app.chat.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_types_there_are() {
    let mut bench = Bench::unstarted(json!({}), |_, _| Reply::text("")).await;
    write(
        bench.work.path(),
        ".opentrading/agents/rieng.md",
        "---\nname: rieng\ndescription: Của dự án\n---\nx",
    );
    write(bench.home.path(), "agents/hong.md", "---\nname: Hỏng Tên\n---\nx");
    bench.app.start(None, false);
    // The folder's own waits for a yes.
    bench.sees(&["Thư mục này có skill/agent riêng", "1 agent"]);
    bench.press("2");
    bench.size = (100, 44);
    bench.run("/agents").await;
    bench.sees(&["Có sẵn", "nghien-cuu", "chưa nạp", "Lỗi file (1):"]);
    bench.lacks(&["rieng "]);
    write(
        bench.home.path(),
        "agents/moi.md",
        "---\nname: moi\ndescription: Vừa thêm\n---\nCHỈ DẪN",
    );
    bench.press("ctrl+r");
    bench.type_in("moi");
    bench.press("enter");
    bench.sees(&["Subagent · moi", "Người dùng", "Tool có (", "CHỈ DẪN"]);
    bench.lacks(&["session_list"]);
    bench.press("esc esc");
    bench.run("/skills").await;
    let name = bench
        .picked()
        .trim_start_matches(['●', '○', ' '])
        .split("  ")
        .next()
        .unwrap()
        .trim()
        .to_owned();
    bench.press("enter");
    assert_eq!(bench.app.sticky, std::slice::from_ref(&name));
    bench.sees(&[name.as_str()]);
    bench.run(&format!("/skill {name}")).await;
    assert!(bench.app.sticky.is_empty());
    bench.run("/skill khong-co").await;
    bench.sees(&["Không có skill \"khong-co\""]);
}

#[tokio::test(flavor = "multi_thread")]
async fn ultradesk_asks_what_it_may_cost() {
    let text = "Doanh thu FPT năm 2025 đạt 70.000 tỷ đồng, tăng 20% so với năm trước.";
    let mut bench = Bench::new(move |body, _| {
        let all = body.to_string();
        if body["tools"].to_string().contains("desk_run") && !all.contains("\"role\":\"tool\"") {
            return Reply::call("d", "desk_run", json!({ "kiem_chung": { "noi_dung": text } }));
        }
        Reply::text("Đã kiểm chứng.")
    })
    .await;
    bench.size = (110, 40);
    bench.type_in("Kiểm chứng ultradesk giúp tôi");
    bench.sees(&["Được chạy ultradesk"]);
    bench.press("enter");
    bench.when(crate::app::App::is_asked).await;
    bench.sees(&["kiem-chung", "agent", "request"]);
    bench.press("esc");
    bench.rest().await;
    assert!(bench.app.runs.is_empty());
    bench.run("/desk").await;
    bench.sees(&["Chưa có run ultradesk nào"]);
    bench.press("esc");
    bench.run("/desk on").await;
    bench.sees(&["Ultradesk bật"]);
    bench.run("/desk off").await;
    bench.lacks(&["Ultradesk bật"]);
    bench.run("/desk resume dk-khong-co").await;
    bench.run("/desk bay").await;
    bench.sees(&["Dùng: /desk, /desk on"]);
    bench.run("/kiem-chung Doanh thu 70.000 tỷ").await;
}
