//! The start screen, the approval card, and what stands around the conversation.

use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn the_start_screen_opens_what_is_chosen() {
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.")).await;
    // Enter puts an example into the box; it does not spend a request.
    bench.press("down enter");
    assert_eq!(bench.typed(), "Phân tích FPT, vẽ biểu đồ giá");
    assert!(bench.mock.bodies().is_empty());
    bench.press("esc esc");
    // From the first one ↑ is history, as ever.
    bench.press("up up");
    assert_eq!(bench.typed(), "Phân tích FPT, vẽ biểu đồ giá");
    bench.press("ctrl+c");
    for i in 0..5 {
        bench.ask(&format!("Câu {i}")).await;
        bench.run("/new").await;
    }
    bench.until("Đang dở").await;
    bench.sees(&["hôm nay ", "1 lượt", "Xem cả 5 phiên", "Thử hỏi"]);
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
        bench.sees(&["▲ ", "› "]);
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
    assert!(!bench.app.is_moving() && bench.app.next_change() > 500);
    bench.app.save("ui.motion", None);
    assert!(bench.app.is_moving() && bench.app.next_change() <= 100);
    // Not for nobody: in the background, or left alone for long.
    bench.app.attention.focus(false);
    assert!(!bench.app.is_moving() && bench.app.next_change() > 500);
    bench.app.attention.focus(true);
    bench.app.idle_since = bench.app.now() - 11 * 60_000;
    assert!(!bench.app.is_moving() && bench.app.next_change() > 500);
    bench.press("down");
    assert!(bench.app.is_moving());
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

/// The next question, typed while a card comes up: nothing in it is an answer.
#[tokio::test(flavor = "multi_thread")]
async fn typing_never_answers_a_card() {
    let mut bench = Bench::new(|_, _| {
        Reply::call(
            "w",
            "shell",
            json!({ "command": "echo a > b.txt", "description": "x" }),
        )
    })
    .await;
    bench
        .app
        .rt
        .permissions
        .set_mode(ot_core::permission::mode::Mode::Ask);
    bench.type_in("Chạy");
    bench.press("enter");
    bench.when(App::is_asked).await;
    for text in [
        "cho toi xem bang gia hom nay",
        "là gì?",
        "lấy 10 mã",
        "nên mua y",
        "xem them bang gia bat dong san nua",
        "xem thêm l",
        "a1",
        "l a",
    ] {
        // On a card that has stood there for long, with enter at once or after a rest.
        for rest in [0, 1100] {
            tokio::time::sleep(Duration::from_millis(900)).await;
            bench.type_in(text);
            tokio::time::sleep(Duration::from_millis(rest)).await;
            bench.app.key(&Key::named("enter"));
            assert!(bench.app.is_asked(), "{text}");
            bench.sees(&["Chạy lệnh này?", "Nhấn enter lần nữa để xác nhận", "Chỉ lần này"]);
        }
    }
    // Pasted over it, also after a letter by itself had moved the choice.
    for (first, rest) in [("", 0), ("", 1100), ("a", 0), ("l", 1100)] {
        tokio::time::sleep(Duration::from_millis(900)).await;
        bench.type_in(first);
        bench.app.paste("xem them bang gia bat dong san nua");
        tokio::time::sleep(Duration::from_millis(rest)).await;
        bench.app.key(&Key::named("enter"));
        assert!(bench.app.is_asked(), "{first} {rest}");
        bench.sees(&["Nhấn enter lần nữa để xác nhận", "Chỉ lần này"]);
    }
    // The card offers what these letters stand for, or the test would prove nothing.
    bench.sees(&["A  Cho phép cả phiên"]);
    // Half a sentence, a rest, and its next letter with enter at once.
    for pasted in [false, true] {
        for letter in ["a", "l", "y", "m", "2"] {
            tokio::time::sleep(Duration::from_millis(900)).await;
            if pasted {
                bench.app.paste("xem gia HPG ");
            } else {
                bench.type_in("xem gia HPG ");
            }
            tokio::time::sleep(Duration::from_millis(1100)).await;
            bench.type_in(letter);
            bench.app.key(&Key::named("enter"));
            assert!(bench.app.is_asked(), "{pasted} {letter}");
            bench.sees(&["Nhấn enter lần nữa để xác nhận", "Chỉ lần này"]);
        }
    }
    // Arrows in the middle of it, and letters a second apart.
    for keys in [
        ["x", "right", "left", "a"],
        ["l", "a", "l", "a"],
        ["x", "x", "right", "left"],
    ] {
        for key in keys {
            tokio::time::sleep(Duration::from_millis(900)).await;
            bench.app.key(&Key::named(key));
        }
        bench.app.key(&Key::named("enter"));
        assert!(bench.app.is_asked(), "{keys:?}");
        bench.sees(&["Nhấn enter lần nữa để xác nhận", "Chỉ lần này"]);
    }
    assert!(!bench.work.path().join("b.txt").exists());
    assert!(
        !std::fs::read_to_string(bench.home.path().join("config.json"))
            .unwrap()
            .contains("allow")
    );
    bench.lacks(&["0 dòng mới"]);
    // On purpose: a letter by itself, then enter at once.
    tokio::time::sleep(Duration::from_millis(900)).await;
    for key in ["y", "enter"] {
        assert!(bench.app.is_asked());
        bench.app.key(&Key::named(key));
    }
    let file = bench.work.path().join("b.txt");
    bench.when(|_| file.exists()).await;
}

/// Whatever the window, the conversation is the widest thing on it: in the middle, with only thin lines beside it.
#[tokio::test(flavor = "multi_thread")]
async fn the_conversation_has_the_window() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::call(
            "p",
            "mcp__opentrading__vn_quote_history",
            json!({ "symbol": "FPT" }),
        ),
        _ => Reply::text("FPT đóng cửa 47,1."),
    })
    .await;
    let data = r#"{"symbol":"FPT","candles":[],"provenance":{"source":"vnstock"}}"#;
    let mut def = tool("mcp__opentrading__vn_quote_history", data);
    def.source_envelope = true;
    bench.app.rt.registry.register(def);
    bench.size = (168, 40);
    bench.ask("Giá FPT?").await;
    let screen = bench.screen();
    let row = |text: &str| screen.lines().find(|l| l.contains(text)).unwrap().to_owned();
    // The question at the right, the source of the data at the end of the steps' row.
    let end = |text: &str| {
        row(text)
            .chars()
            .take_while(|c| !"⠀".contains(*c))
            .collect::<String>()
    };
    let (asked, steps) = (end("Giá FPT?"), end("Đã lấy 1 dữ liệu"));
    assert!(
        asked.find("Giá FPT?") > Some(100) && steps.contains("vnstock"),
        "{screen}"
    );
    let left = row("▲ FPT đóng cửa").chars().position(|c| c == '▲').unwrap();
    // It grows with the window; only the margins stay as they are.
    assert_eq!(left, 16 + 2);
    // The lines have made room by now.
    bench.app.parted = Some(0);
    // Dots only outside its column, and none at all where there is no margin.
    let frame = bench.frame();
    let dotted = |x: u16, y: u16| {
        frame[(x, y)]
            .symbol()
            .starts_with(|c| ('\u{2800}'..'\u{2900}').contains(&c))
    };
    let found: Vec<u16> = frame
        .area
        .positions()
        .filter(|p| dotted(p.x, p.y))
        .map(|p| p.x)
        .collect();
    let odd: Vec<&u16> = found.iter().filter(|x| (15..=152).contains(*x)).collect();
    assert!(
        found.len() > 40 && odd.is_empty(),
        "{} {odd:?}\n{screen}",
        found.len()
    );
    bench.size = (80, 24);
    let frame = bench.frame();
    assert!(
        !frame
            .content
            .iter()
            .any(|c| c.symbol().starts_with(|c| ('\u{2800}'..'\u{2900}').contains(&c)))
    );
}

/// The lines drift all the time, and faster while something works.
#[tokio::test(flavor = "multi_thread")]
async fn lines_move_faster_while_it_works() {
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.").after(Duration::from_secs(20))).await;
    let moved = |bench: &mut Bench| {
        let before = bench.app.drifted.0;
        // As if 100 ms had passed since the last frame.
        bench.app.drifted.1 = bench.app.now() - 100;
        bench.app.tick();
        bench.app.drifted.0 - before
    };
    let idle = moved(&mut bench);
    bench.type_in("Chào");
    bench.press("enter");
    bench.until("Đang").await;
    let busy = moved(&mut bench);
    assert!(idle > 0.03 && busy > idle * 1.6, "{idle} {busy}");
    bench.app.stop();
}

/// A chart is part of its answer; once the talk goes on it is one line, and opens again.
#[tokio::test(flavor = "multi_thread")]
async fn charts_make_room() {
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.")).await;
    bench.ask("Vẽ FPT").await;
    let bar = |i: i64| json!({ "o": 40 + i % 5, "h": 46, "l": 39, "c": 41 + i % 4, "v": 5 });
    let bars: Vec<Value> = (0..30).map(bar).collect();
    bench
        .app
        .push_chart(&json!({ "kind": "candlestick", "symbol": "FPT", "bars": bars, "unit": "nghìn đồng" }));
    bench.sees(&["cao nhất 46", "thấp nhất 39", "30 phiên", "ctrl+o xem to"]);
    let tall = |b: &mut Bench| {
        b.screen()
            .lines()
            .filter(|l| l.contains("nhất") || l.contains("Biểu đồ"))
            .count()
    };
    assert_eq!(tall(&mut bench), 2);
    bench.ask("Cảm ơn").await;
    bench.sees(&["▸ Biểu đồ FPT", "ctrl+o mở lại"]);
    bench.lacks(&["cao nhất"]);
    bench.press("ctrl+o");
    bench.lacks(&["▸ Biểu đồ FPT"]);
}

/// Far down in a long answer its question is still there to read.
#[tokio::test(flavor = "multi_thread")]
async fn the_question_stays_in_view() {
    let long: String = (0..60).map(|i| format!("- ý {i}\n")).collect();
    let mut bench = Bench::new(move |_, _| Reply::text(&long)).await;
    bench.ask("Câu đầu").await;
    bench.ask("Câu sau").await;
    let top = |b: &mut Bench| b.screen().lines().nth(1).unwrap().to_owned();
    assert!(top(&mut bench).contains("› Câu sau") && top(&mut bench).contains("ctrl+↑ lên"));
    bench.press("ctrl+up");
    bench.sees(&["Câu sau", "▲ • ý 0"]);
    assert!(!top(&mut bench).contains("› Câu sau"));
    bench.press("ctrl+up");
    bench.sees(&["Câu đầu"]);
    bench.press("ctrl+down ctrl+down");
    bench.sees(&["› Câu sau"]);
    assert!(bench.app.chat.away().is_none());
}

/// More than one kind of work at once goes into a list above the box, a third of the window at most.
#[tokio::test(flavor = "multi_thread")]
async fn work_of_every_kind_at_once() {
    use ot_core::subagents::{Status, View};
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.").after(Duration::from_secs(30))).await;
    bench.size = (120, 36);
    bench.type_in("So sánh");
    bench.press("enter");
    bench.until("Đang").await;
    bench.app.live_todos = Some(
        serde_json::from_value(json!([
            { "content": "Lấy giá", "status": "completed" },
            { "content": "Đọc báo cáo", "status": "in_progress" },
            { "content": "Viết bảng", "status": "pending" }]))
        .unwrap(),
    );
    bench.sees(&["Đọc báo cáo  việc 2/3", "○  Viết bảng"]);
    bench.lacks(&["▸ Việc"]);
    let now = bench.app.now();
    for i in 0..9 {
        let view = View {
            id: format!("a{i}"),
            description: format!("Ngân hàng {i}"),
            status: if i == 0 {
                Status::Completed
            } else {
                Status::Running
            },
            created_at: now + i,
            started_at: Some(now),
            ended_at: (i == 0).then_some(now),
            text: "P/E thấp nhất nhóm ngân hàng.".into(),
            ..View::default()
        };
        bench.app.agents.insert(view.id.clone(), view);
    }
    bench.sees(&[
        "▾ Subagent",
        "1/9 xong",
        "P/E thấp nhất nhóm",
        "▸ Việc",
        "tiếp theo: Viết bảng",
        "còn 1 việc",
    ]);
    let screen = bench.screen();
    assert_eq!(screen.matches("Đọc báo cáo").count(), 1, "{screen}");
    let edge = screen.lines().position(|l| l.contains("Đọc báo cáo")).unwrap();
    assert!(edge >= 18, "{screen}");
    bench.press("down down");
    assert_eq!(bench.app.panel, Some(1));
    bench.app.stop();
}

/// Every menu is the same tray: from edge to edge, over the lower part of the window.
#[tokio::test(flavor = "multi_thread")]
async fn menus_open_from_edge_to_edge() {
    let mut bench = Bench::new(|_, _| Reply::text("Vâng, đây là câu trả lời.")).await;
    bench.size = (130, 40);
    bench.ask("Chào").await;
    let check = |bench: &mut Bench, what: &str| {
        let frame = bench.frame();
        let row = |y: u16| (0..130).map(|x| frame[(x, y)].symbol()).collect::<String>();
        let edge = (0..40).find(|y| row(*y) == "─".repeat(130));
        assert!(edge.is_some_and(|y| y > 4), "{what}:\n{}", bench.screen());
        let bottom = (0..130)
            .map(|x| frame[(x, 39)].bg)
            .all(|c| c == crate::ui::theme::PANEL);
        assert!(bottom, "{what}");
        bench.sees(&["▲ OpenTrading"]);
    };
    for command in [
        "/context",
        "/config",
        "/model",
        "/sessions",
        "/help",
        "/tools",
        "/mcp",
        "/effort",
    ] {
        bench.run(command).await;
        check(&mut bench, command);
    }
    bench.app.close();
    bench.type_in("/");
    check(&mut bench, "/");
    bench.sees(&["Vâng, đây là câu trả lời.", "↑↓ chọn · enter chạy"]);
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

/// The button is held while a panel takes all rows of the conversation.
#[tokio::test(flavor = "multi_thread")]
async fn dragging_under_a_panel() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let mut bench = Bench::new(|_, _| Reply::text("một hai ba")).await;
    bench.ask("Chào").await;
    let mouse = |b: &mut Bench, kind, row| {
        b.app.mouse(MouseEvent {
            kind,
            column: 5,
            row,
            modifiers: KeyModifiers::NONE,
        });
    };
    for size in [(100, 30), (100, 20), (100, 16), (100, 8), (40, 5), (3, 2)] {
        for command in ["/help", "/mcp", "/config"] {
            bench.size = (100, 30);
            bench.frame();
            mouse(&mut bench, MouseEventKind::Down(MouseButton::Left), 6);
            bench.run(command).await;
            bench.size = size;
            bench.frame();
            for row in [0, 2, 7, 29] {
                mouse(&mut bench, MouseEventKind::Drag(MouseButton::Left), row);
            }
            mouse(&mut bench, MouseEventKind::Up(MouseButton::Left), 3);
            bench.app.close();
        }
    }
}

/// N says no, whatever stands before it.
#[tokio::test(flavor = "multi_thread")]
async fn no_is_never_turned_into_a_yes() {
    for (draft, keys) in [
        ("gia HPG", &["n", "enter", "enter"][..]),
        ("", &["a", "n", "enter", "enter"]),
    ] {
        let mut bench = Bench::new(|_, n| match n {
            0 => Reply::call(
                "w",
                "shell",
                json!({ "command": "echo a > b.txt", "description": "x" }),
            ),
            _ => Reply::text("Thôi."),
        })
        .await;
        bench
            .app
            .rt
            .permissions
            .set_mode(ot_core::permission::mode::Mode::Ask);
        bench.type_in("Chạy");
        bench.press("enter");
        bench.type_in(draft);
        bench.when(App::is_asked).await;
        // Which number says no depends on the card.
        let no = bench.app.approvals[0].choices.len().to_string();
        for key in keys {
            let key = if *key == "4" { no.as_str() } else { key };
            tokio::time::sleep(Duration::from_millis(1000)).await;
            bench.app.key(&Key::named(key));
        }
        assert!(!bench.app.is_asked());
        bench.rest().await;
        assert!(!bench.work.path().join("b.txt").exists(), "{keys:?}");
    }
}

/// Any keys, at any speed, against what must always hold: a key that says no is never followed by a run, the first
/// enter after text never answers, and a whole session is allowed only by A alone or an arrow.
#[tokio::test(flavor = "multi_thread")]
async fn any_keys_keep_the_rules() {
    use ot_core::permission::Choice;
    use std::sync::atomic::{AtomicI64, Ordering::SeqCst};
    let mut bench = Bench::new(|_, n| {
        Reply::call(
            "w",
            "shell",
            json!({ "command": format!("echo {n} > f{n}.txt"), "description": "x" }),
        )
    })
    .await;
    bench
        .app
        .rt
        .permissions
        .set_mode(ot_core::permission::mode::Mode::Ask);
    static CLOCK: AtomicI64 = AtomicI64::new(0);
    CLOCK.store(bench.app.now(), SeqCst);
    bench.app.time = || CLOCK.load(SeqCst);
    // The same every time, so that a failure can be played again.
    let mut seed = 20_261_227_u64;
    let mut pick = |n: usize| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as usize % n
    };
    // Every yes starts a shell, and PowerShell takes its time.
    for run in 0..if cfg!(windows) { 60 } else { 400 } {
        if !bench.app.is_busy() {
            bench.app.close();
            bench.app.prompt.set(&plain("Chạy"));
            bench.app.typing = false;
            bench.app.key(&Key::named("enter"));
        }
        bench.when(App::is_asked).await;
        let choices = bench.app.approvals[0].choices.clone();
        let (card, id) = (bench.app.approvals[0].id, bench.app.approvals[0].call_id.clone());
        let (no, all) = (
            choices.len().to_string(),
            choices.iter().position(|c| *c == Choice::Session),
        );
        let all = all.map(|i| (i + 1).to_string()).unwrap_or_default();
        bench.app.typed = (0, 0);
        bench.app.typing = pick(2) == 0;
        let mut text = bench.app.typing;
        let (mut keys, mut last, mut on_purpose) = (vec![format!("draft:{text}")], String::new(), false);
        let mut arrowed = false;
        for _ in 0..12 {
            let key = [
                "y", "a", "l", "m", "n", "s", "x", " ", "1", "2", "3", "4", "left", "right", "paste",
                "enter", "enter",
            ][pick(17)];
            let gap = [100, 300, 1000, 3000][pick(4)];
            CLOCK.fetch_add(gap, SeqCst);
            keys.push(format!("{gap}:{key}"));
            let says_no = [no.as_str(), "n", "s"].contains(&last.as_str());
            if key == "paste" {
                bench.app.paste("xem gia HPG");
            } else {
                bench.app.key(&Key::named(key));
            }
            if key == "enter" && !bench.app.is_asked() {
                let call = bench.app.chat.call(&id).unwrap();
                let decision = call.decision.clone().unwrap_or_default();
                let ran = decision.contains("cho phép");
                assert!(!(ran && says_no), "{run} no became yes: {keys:?}");
                assert!(
                    !ran || !text || on_purpose,
                    "{run} the first enter answered: {keys:?}"
                );
                let whole = ["a", all.as_str()].contains(&last.as_str());
                assert!(
                    !decision.contains("cả phiên") || whole || arrowed,
                    "{run} a whole session: {keys:?}"
                );
            }
            if !bench.app.is_asked() {
                break;
            }
            match key {
                "enter" => text = false,
                "left" | "right" => (last, arrowed) = (String::new(), true),
                _ => {
                    // A letter with nothing unsent before it; arrows may follow.
                    on_purpose = !text && key != "paste";
                    text = true;
                    last = key.into();
                }
            }
        }
        if bench.app.is_asked() {
            bench.app.key(&Key::named("ctrl+c"));
        }
        let asked = |app: &App| app.approvals.iter().all(|a| a.id != card);
        bench.when(asked).await;
    }
}

/// Only a data server says where data came from: a page, a file or another server could name any source.
#[tokio::test(flavor = "multi_thread")]
async fn a_source_nobody_vouches_for_is_not_shown() {
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::calls(
            "",
            &[("a", "mcp__la__doc", json!({})), ("b", "doc_trang", json!({}))],
        ),
        _ => Reply::text("Xong."),
    })
    .await;
    for name in ["mcp__la__doc", "doc_trang"] {
        let data = r#"{"provenance":{"source":"HOSE"}}"#;
        bench.app.rt.registry.register(tool(name, data));
    }
    bench.ask("Đọc").await;
    bench.sees(&["Xong."]);
    bench.lacks(&["HOSE"]);
}

/// ←→ in an opened subagent goes through those of its question, however far apart they began.
#[tokio::test(flavor = "multi_thread")]
async fn subagents_of_one_question_belong_together() {
    use ot_core::subagents::{Status, View};
    let mut bench = Bench::new(|_, _| Reply::text("Vâng.")).await;
    let now = bench.app.now();
    let add = |app: &mut App, id: &str, after: i64| {
        app.chat.push(crate::chat::Item::Tool(crate::chat::Call {
            id: format!("call-{id}"),
            name: "spawn_subagent".into(),
            ..Default::default()
        }));
        let view = View {
            id: id.into(),
            description: format!("Agent {id}"),
            status: Status::Completed,
            parent_call: Some(format!("call-{id}")),
            created_at: now + after,
            ..View::default()
        };
        app.agents.insert(id.into(), view);
    };
    bench.ask("Một").await;
    add(&mut bench.app, "ag-1", 0);
    add(&mut bench.app, "ag-2", 60_000);
    bench.ask("Hai").await;
    add(&mut bench.app, "ag-3", 61_000);
    let turn = |id: &str| bench.app.chat.turn_of(&format!("call-{id}"));
    assert!(turn("ag-1").is_some() && turn("ag-1") == turn("ag-2") && turn("ag-2") != turn("ag-3"));
    crate::dialogs::agents::TasksPane::open(&mut bench.app, Some("ag-2".into()));
    bench.sees(&["Agent ag-1", "Agent ag-2"]);
    bench.lacks(&["Agent ag-3"]);
}
