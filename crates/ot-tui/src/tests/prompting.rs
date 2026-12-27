//! Typing: lists, history, pastes, commands, leaving.

use super::*;

fn quiet() -> impl Fn(&Value, usize) -> Reply + Send + Sync + 'static {
    |_, _| Reply::text("Vâng.")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_command_list() {
    let mut bench = Bench::new(quiet()).await;
    bench.type_in("/");
    bench.sees(&[
        "› /connect",
        "/model",
        "↑↓ chọn · enter chạy · tab điền · esc đóng",
    ]);
    bench.press("up");
    bench.sees(&["› /exit"]);
    bench.press("down");
    bench.type_in("resum");
    // Another tool's name for it.
    bench.sees(&["› /sessions", "(/resume)"]);
    bench.press("esc");
    bench.lacks(&["› /sessions"]);
    bench.press("backspace");
    bench.sees(&["›"]);
    bench.press("esc esc esc");
    assert_eq!(bench.typed(), "");
    bench.type_in("/sang");
    bench.press("tab");
    assert_eq!(bench.typed(), "/sang-loc ");
    bench.sees(&["/sang-loc <yêu cầu>"]);
    // Without what it needs it is filled in, not run.
    bench.press("backspace enter");
    assert_eq!(bench.typed(), "/sang-loc ");
    bench.press("enter");
    bench.sees(&["Dùng: /sang-loc <yêu cầu>"]);
    bench.type_in("/");
    bench.press("esc enter");
    bench.rest().await;
    assert!(bench.mock.bodies().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_command_stays_to_be_fixed() {
    let mut bench = Bench::new(quiet()).await;
    bench.type_in("/sesions x");
    bench.press("enter");
    bench.sees(&["Không có lệnh /sesions. Có phải /sessions?"]);
    assert_eq!(bench.typed(), "/sesions x");
    assert!(bench.mock.bodies().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn earlier_prompts_come_back() {
    let mut bench = Bench::new(quiet()).await;
    bench.ask("câu đầu tiên").await;
    bench.ask("câu thứ hai").await;
    bench.type_in("nháp");
    bench.press("up");
    assert_eq!(bench.typed(), "câu thứ hai");
    bench.press("up");
    assert_eq!(bench.typed(), "câu đầu tiên");
    bench.press("down down");
    assert_eq!(bench.typed(), "nháp");
    bench.press("ctrl+r");
    bench.type_in("đầu");
    bench.sees(&["tìm trong lịch sử: đầu"]);
    assert_eq!(bench.typed(), "câu đầu tiên");
    bench.press("ctrl+c");
    assert_eq!(bench.typed(), "nháp");
    bench.press("ctrl+s");
    assert_eq!(bench.typed(), "");
    bench.ask("chen ngang").await;
    assert_eq!(bench.typed(), "nháp");
    let saved = std::fs::read_to_string(bench.home.path().join("prompt-history.jsonl")).unwrap();
    assert_eq!(saved.lines().count(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_paste_is_one_pill_and_goes_out_whole() {
    let mut bench = Bench::new(quiet()).await;
    bench.type_in("Đọc: ");
    bench.app.paste("dòng 1\r\ndòng 2\rdòng 3\ndòng 4");
    assert_eq!(bench.typed(), "Đọc: [Pasted text #1 +3 lines] ");
    bench.press("backspace backspace");
    assert_eq!(bench.typed(), "Đọc: ");
    bench.app.paste("a\nb\nc\nd");
    bench.app.paste("ngắn");
    bench.press("enter");
    bench.rest().await;
    let sent = last_user(&bench.mock.bodies()[0]);
    assert!(sent.contains("Đọc: a\nb\nc\nd ngắn"), "{sent}");
    bench.sees(&["Đọc: [Pasted text #2 +3 lines] ngắn"]);
    // A paste some terminals type out key by key.
    let keys: Vec<Key> = "một dòng dài\nvà dòng nữa\nba\nbốn"
        .chars()
        .map(|c| {
            if c == '\n' {
                Key::named("enter")
            } else {
                Key::named(&c.to_string())
            }
        })
        .collect();
    bench.app.keys(&keys);
    assert!(bench.typed().starts_with("[Pasted text #"));
    assert_eq!(
        bench
            .mock
            .bodies()
            .iter()
            .filter(|b| !b["tools"].is_null())
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn files_are_offered_and_read() {
    let mut bench = Bench::new(quiet()).await;
    write(bench.work.path(), "bao-cao/fpt.md", "ROE 28%");
    write(bench.work.path(), "ghi-chu.txt", "x");
    bench.type_in("Xem @bao");
    bench.until("› @bao-cao/").await;
    bench.press("tab");
    assert_eq!(bench.typed(), "Xem @bao-cao/");
    bench.sees(&["› @bao-cao/fpt.md"]);
    bench.press("enter");
    assert_eq!(bench.typed(), "Xem @bao-cao/fpt.md ");
    bench.press("enter");
    bench.rest().await;
    let body = bench.mock.bodies()[0].to_string();
    assert!(body.contains("ROE 28%"), "{body}");
    bench.type_in("@");
    bench.press("esc");
    bench.lacks(&["› @b", "tab điền"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn lines_and_selections() {
    let mut bench = Bench::new(quiet()).await;
    bench.type_in("một");
    bench.press("ctrl+j");
    bench.type_in("hai\\");
    bench.press("enter");
    bench.type_in("ba");
    assert_eq!(bench.typed(), "một\nhai\nba");
    bench.press("shift+left shift+left backspace");
    assert_eq!(bench.typed(), "một\nhai\n");
    bench.press("ctrl+c");
    let frame = bench.screen();
    assert!(frame.contains("Hỏi bất cứ điều gì"));
    bench.type_in(&"dài ".repeat(60));
    let rows = bench.screen().lines().filter(|l| l.contains("dài dài")).count();
    assert!(rows >= 3, "{rows} rows");
}

#[tokio::test(flavor = "multi_thread")]
async fn leaving_takes_two() {
    let mut bench = Bench::new(quiet()).await;
    bench.type_in("bản nháp");
    bench.press("ctrl+c");
    assert_eq!(bench.typed(), "");
    bench.sees(&["Nhấn Ctrl+C lần nữa để thoát"]);
    assert!(!bench.app.leaving);
    bench.press("up");
    assert_eq!(bench.typed(), "bản nháp");
    bench.press("ctrl+d");
    assert!(!bench.app.leaving);
    bench.press("esc esc ctrl+d ctrl+d");
    assert!(bench.app.leaving);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_keys_at_a_glance() {
    let mut bench = Bench::new(quiet()).await;
    bench.type_in("?");
    bench.sees(&["Phím tắt", "gắn file", "đổi chế độ quyền"]);
    bench.type_in("a?");
    assert_eq!(bench.typed(), "a?");
    bench.lacks(&["phím bất kỳ để đóng"]);
}

/// What a private note says must reach no other place than the store.
#[tokio::test(flavor = "multi_thread")]
async fn a_notebook_line_is_not_kept_in_the_history() {
    let mut bench = Bench::new(quiet()).await;
    bench.type_in("/NHO khoá bí mật");
    bench.press("enter");
    // Switched off: told so, and what was typed is still there.
    bench.sees(&["Sổ ghi nhớ đang tắt; /nho chưa lưu gì."]);
    assert_eq!(bench.typed(), "/NHO khoá bí mật");
    bench.press("esc esc");
    let saved = std::fs::read_to_string(bench.home.path().join("prompt-history.jsonl")).unwrap();
    assert!(saved.contains("/nho") && !saved.contains("mật"), "{saved}");
    assert!(bench.mock.bodies().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn small_screens_keep_what_matters() {
    let mut bench = Bench::new(quiet()).await;
    bench.size = (80, 24);
    bench.ask("Chào").await;
    for command in ["/config", "/help", "/mcp", "/model", "/tools"] {
        bench.app.pane = None;
        bench.app.enter(command);
        let screen = bench.screen();
        assert!(
            screen.contains("esc đóng") && screen.contains("bộ nhớ"),
            "{command}:\n{screen}"
        );
    }
    bench.press("esc");
    bench.app.warn("Một thông báo rất dài mà dòng chế độ không đủ chỗ để hiện hết nên phải xuống dòng riêng của nó cho đủ");
    bench.sees(&["Một thông báo rất dài", "cho đủ", "Hỏi tiếp"]);
    for size in [(20, 6), (30, 8), (1, 1), (200, 60)] {
        bench.size = size;
        bench.screen();
        bench.type_in("/");
        bench.screen();
        bench.press("backspace");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_mouse() {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let long: String = (1..=60).map(|i| format!("dòng số {i}\n\n")).collect();
    let mut bench = Bench::new(move |_, _| Reply::text(&long)).await;
    bench.ask("Chào").await;
    bench.sees(&["dòng số 60"]);
    let mouse = |b: &mut Bench, kind, x, y| {
        b.app.mouse(MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        });
    };
    mouse(&mut bench, MouseEventKind::ScrollUp, 10, 10);
    bench.sees(&["Về cuối · ctrl+end"]);
    bench.lacks(&["dòng số 60"]);
    bench.press("ctrl+home");
    bench.sees(&["dòng số 1"]);
    bench.press("ctrl+end");
    let screen = bench.screen();
    let (y, row) = screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("dòng số 58"))
        .unwrap();
    let x = row.split("dòng").next().unwrap().chars().count() as u16;
    let (left, y) = (MouseButton::Left, y as u16);
    mouse(&mut bench, MouseEventKind::Down(left), x, y);
    mouse(&mut bench, MouseEventKind::Drag(left), x + 6, y);
    mouse(&mut bench, MouseEventKind::Up(left), x + 6, y);
    bench.sees(&["Đã copy 7 ký tự"]);
    let raw = String::from_utf8(std::mem::take(&mut bench.app.raw)).unwrap();
    assert!(
        raw.contains(std::str::from_utf8(&crate::clipboard::osc52("dòng số").unwrap()).unwrap()),
        "{raw:?}"
    );
}
