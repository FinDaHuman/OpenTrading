//! The start screen, the approval card and the right column.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn the_start_screen_opens_what_is_chosen() {
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.")).await;
    // Enter puts an example into the box; it does not spend a request.
    bench.press("down enter");
    assert_eq!(bench.typed(), "Lọc cổ phiếu ngân hàng P/B dưới 1, ROE trên 15%");
    assert!(bench.mock.bodies().is_empty());
    bench.press("esc esc");
    // From the first one ↑ is history, as ever.
    bench.press("up up");
    assert_eq!(bench.typed(), "Lọc cổ phiếu ngân hàng P/B dưới 1, ROE trên 15%");
    bench.press("ctrl+c");
    for i in 0..5 {
        bench.ask(&format!("Câu {i}")).await;
        bench.run("/new").await;
    }
    bench.until("Tiếp tục").await;
    bench.sees(&["hôm nay ", "1 lượt", "Xem cả 5 phiên", "Hỏi thử"]);
    bench.app.home.at = 0;
    bench.press("enter");
    bench.until("Câu 4").await;
    bench.run("/new").await;
    bench.until("Xem cả 5 phiên").await;
    bench.app.home.at = 3;
    bench.press("enter");
    assert!(bench.app.pane.is_some());
    bench.press("esc");
    for size in [(120, 34), (70, 24), (60, 16), (40, 10), (168, 40)] {
        bench.size = size;
        bench.sees(&["OpenTrading"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_moves_when_told_so() {
    let mut bench = Bench::unstarted(json!({ "ui": { "motion": false } }), |_, _| Reply::text("")).await;
    bench.start(None).await;
    let before = bench.screen();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let after = bench.screen();
    assert_eq!(before, after);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_only_to_what_was_shown() {
    let long: String = (0..60).map(|i| format!("dòng {i}\n")).collect();
    let mut bench = Bench::new(move |_, n| match n {
        0 => Reply::call("w", "write_file", json!({ "path": "a.md", "content": long })),
        _ => Reply::text("Xong."),
    })
    .await;
    bench.type_in("Ghi");
    bench.press("enter");
    bench.when(App::is_asked).await;
    bench.size = (100, 30);
    bench.sees(&["Tạo file a.md?", "+ dòng 0", "pgdn xem tiếp"]);
    bench.press("pagedown pagedown pagedown pagedown pagedown pagedown pagedown pagedown");
    bench.sees(&["+ dòng 59"]);
    // Too low for any of it: no yes.
    bench.size = (100, 8);
    bench.screen();
    bench.press("enter");
    assert!(bench.app.is_asked());
    bench.size = (100, 30);
    bench.screen();
    bench.press("enter");
    bench.rest().await;
    assert!(bench.work.path().join("a.md").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wide_window_has_a_column_of_its_own() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::call("p", "mcp__opentrading__vn_quote", json!({ "symbol": "FPT" })),
        1 => Reply::text("FPT đóng cửa 47,1 [1].\n\nNguồn: opentrading · nến ngày tới 25/12"),
        2 => Reply::call(
            "w",
            "write_file",
            json!({ "path": "ghi-chu/fpt.md", "content": "x" }),
        ),
        _ => Reply::text("Đã ghi."),
    })
    .await;
    bench.app.rt.registry.register(tool(
        "mcp__opentrading__vn_quote",
        r#"{"symbol":"FPT","close":47100,"change_pct":3.52,"date":"2026-12-25"}"#,
    ));
    bench.size = (168, 40);
    bench.ask("Giá FPT?").await;
    bench.sees(&[
        "Mã trong phiên này",
        "47,10",
        "25/12",
        "+3,52%",
        "Nguồn của câu trả lời",
    ]);
    bench.type_in("Ghi lại");
    bench.press("enter");
    bench.when(App::is_asked).await;
    bench.screen();
    bench.press("1");
    bench.rest().await;
    bench.sees(&["File đã đổi", "ghi-chu/fpt.md"]);
    bench.size = (149, 40);
    bench.lacks(&["Mã trong phiên này"]);
    // Opened again it has the same.
    let id = bench.app.session.id.clone();
    bench.size = (168, 40);
    bench.run("/new").await;
    bench.lacks(&["Mã trong phiên này"]);
    bench.app.resume(id);
    bench.until("File đã đổi").await;
    bench.sees(&["47,10"]);
}
