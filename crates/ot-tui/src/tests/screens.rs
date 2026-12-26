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
    // Nothing to redraw, so nothing wakes up.
    assert!(!bench.app.home_moves() && bench.app.next_change() > 500);
    bench.app.save("ui.motion", None);
    assert!(bench.app.home_moves() && bench.app.next_change() < 100);
    bench.press("down");
    assert!(!bench.app.home_moves() && bench.app.next_change() > 500);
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
    // An enter for the half typed next question is not a yes to what has just come up.
    bench.app.prompt.set(&plain("câu tiếp"));
    bench.press("enter 1");
    assert!(bench.app.is_asked());
    bench.app.prompt.set(&plain(""));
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

#[derive(Clone, Default)]
struct Written(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Cleared for another set of characters, the screen is drawn again after it, not left empty.
#[tokio::test(flavor = "multi_thread")]
async fn other_characters_do_not_empty_the_screen() {
    use ratatui::terminal::{Terminal, TerminalOptions, Viewport};
    let mut bench = Bench::with(json!({ "ui": { "glyphs": "ascii" } }), |_, _| Reply::text("")).await;
    let written = Written::default();
    let screen = crate::ui::term::Screen::new(written.clone(), crate::ui::theme::Depth::True, false);
    let viewport = Viewport::Fixed(Rect::new(0, 0, 100, 30));
    let mut terminal = Terminal::with_options(screen, TerminalOptions { viewport }).unwrap();
    for set in ["ascii", "full"] {
        bench.app.save("ui.glyphs", Some(set.into()));
        written.0.lock().unwrap().clear();
        crate::screen::draw(&mut terminal, &mut bench.app).unwrap();
        let out = String::from_utf8(written.0.lock().unwrap().clone()).unwrap();
        let after = out.rsplit("\x1b[2J").next().unwrap();
        assert!(after.contains("OpenTrading"), "{set}: {out:?}");
        assert_eq!(after.contains('›'), set == "full");
    }
}

/// No size of window, in any place, may end the app.
#[tokio::test(flavor = "multi_thread")]
async fn every_screen_at_every_size() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::text("# A\n\n| Mã | P/E |\n|---|---:|\n| FPT | 24,8 |\n\n- một [1]\n\n```rs\nlet a = 1;\n```\nNguồn: [1] x"),
        _ => Reply::call("w", "write_file", json!({ "path": "a.md", "content": "một\n\nhai\n".repeat(20) })),
    })
    .await;
    let sizes = [
        1, 2, 3, 5, 8, 13, 20, 31, 44, 59, 70, 79, 90, 120, 149, 150, 168, 260,
    ];
    let heights = [1, 2, 3, 4, 5, 6, 8, 11, 16, 24, 34, 60];
    let all = |bench: &mut Bench| {
        for w in sizes {
            for h in heights {
                bench.size = (w, h);
                bench.frame();
            }
        }
        bench.size = (100, 30);
    };
    all(&mut bench);
    bench.ask("Chào").await;
    let bar = |c: f64| json!({ "o": 10, "h": 21, "l": 9, "c": c, "v": 5 });
    for chart in [
        json!({ "kind": "candlestick", "symbol": "FPT", "bars": [bar(20.0)], "times": ["2026-12-25"], "unit": "nghìn đồng" }),
        json!({ "kind": "candlestick", "symbol": "FPT", "bars": vec![bar(12.0); 200] }),
        json!({ "kind": "line", "series": [5, 5, 5] }),
        json!({ "kind": "compare", "series": [{ "label": "FPT", "values": [1, 2] }] }),
        json!({ "kind": "bar", "series": [5, -3.5], "labels": ["a", "b"] }),
        json!({ "kind": "pie", "series": [5, 3] }),
        json!({ "kind": "heatmap", "matrix": [[1, -0.4], [2, 1]] }),
        json!({ "kind": "boxplot", "matrix": [[3, 1, 2]] }),
        json!({ "kind": "histogram", "series": [1, 2, 3] }),
    ] {
        bench.app.push_chart(&chart);
    }
    all(&mut bench);
    bench.press("ctrl+o");
    all(&mut bench);
    bench.press("ctrl+o");
    for command in [
        "/config",
        "/help",
        "/mcp",
        "/model",
        "/tools",
        "/context",
        "/effort",
        "/sessions",
        "/permissions",
        "/connect",
        "/memory",
        "/agents",
        "/tasks",
        "/skills",
        "/desk",
        "/watchlist",
    ] {
        bench.run(command).await;
        all(&mut bench);
    }
    bench.app.close();
    bench.type_in("/");
    all(&mut bench);
    bench.press("esc esc esc");
    bench.type_in("Ghi");
    bench.press("enter");
    bench.when(App::is_asked).await;
    all(&mut bench);
    bench.press("pagedown pagedown end");
    all(&mut bench);
}
