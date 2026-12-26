//! /memory, the notebook's forms, and the cards the model suggests.

use super::*;
use ot_memory::types::{ConstraintKind, ThesisState};
use ot_memory::{Options as StoreOptions, Store};

fn quiet() -> impl Fn(&Value, usize) -> Reply + Send + Sync + 'static {
    |_, _| Reply::text("Vâng.")
}

async fn noted() -> Bench {
    let mut bench = Bench::with(json!({ "memory": { "provider": "notebook" } }), quiet()).await;
    bench.size = (110, 44);
    bench
}

/// What is stored, read as another window would.
fn stored(bench: &Bench) -> Vec<ot_core::memory::notebook::admin::Entry> {
    bench.app.rt.memory().unwrap().entries().unwrap()
}

/// Down the form to its confirm button.
fn confirm(bench: &mut Bench) {
    for _ in 0..30 {
        if bench.picked().starts_with("Xác nhận") {
            bench.press("enter");
            return;
        }
        bench.press("tab");
    }
    panic!("no confirm in:\n{}", bench.screen());
}

/// To the field with this name.
fn to(bench: &mut Bench, field: &str) {
    for _ in 0..30 {
        if bench.picked().starts_with(field) {
            return;
        }
        bench.press("tab");
    }
    panic!("no field {field} in:\n{}", bench.screen());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_constraint_from_the_box_to_the_model() {
    let mut bench = noted().await;
    bench.run("/nho Không vay margin").await;
    bench.sees(&[
        "Ghi nhớ",
        "Không vay margin",
        "Ràng buộc",
        "Cách trình bày",
        "Chọn ngăn trước khi xác nhận.",
    ]);
    assert_eq!(bench.typed(), "");
    // Enter in the text goes on, it never saves.
    bench.press("enter");
    assert!(stored(&bench).is_empty());
    bench.press("1");
    bench.sees(&["Tổng ràng buộc sau khi lưu: 16/1.500 ký tự"]);
    confirm(&mut bench);
    bench.lacks(&["Chọn ngăn"]);
    assert_eq!(stored(&bench)[0].text.as_deref(), Some("Không vay margin"));
    bench.ask("Chào").await;
    let body = bench.mock.bodies()[0].to_string();
    assert!(body.contains("Không vay margin"));
    let history = std::fs::read_to_string(bench.home.path().join("prompt-history.jsonl")).unwrap();
    assert!(!history.contains("margin"));
    // The same words again: warned, and saved only when they say so.
    bench.run("/nho không vay  margin").await;
    bench.press("tab 1");
    confirm(&mut bench);
    bench.sees(&["Trước khi lưu:", "Vẫn lưu"]);
    bench.press("esc");
    bench.press("esc");
    bench.sees(&["Bỏ nội dung đang sửa?"]);
    // Enter keeps the draft.
    bench.press("enter");
    bench.sees(&["không vay  margin"]);
    bench.press("ctrl+c");
    bench.sees(&["Bỏ nội dung đang sửa?"]);
    bench.press("1");
    assert_eq!(stored(&bench).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn too_long_or_secret_is_refused() {
    let mut bench = noted().await;
    bench.run("/nho").await;
    bench.app.paste(&"dài ".repeat(200));
    bench.press("tab 1");
    bench.sees(&["vượt giới hạn"]);
    for _ in 0..4 {
        bench.press("tab");
        bench.press("enter");
    }
    assert!(stored(&bench).is_empty());
    bench.press("esc 1");
    bench
        .run(&format!(
            "/nho key của tôi là sk-{}",
            "abcdefghijklmnopqrstuvwxyz0123456789"
        ))
        .await;
    bench.press("tab 1");
    confirm(&mut bench);
    assert!(
        stored(&bench).is_empty() && bench.app.pane.is_some(),
        "{}",
        bench.screen()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thesis_is_written_changed_and_closed() {
    let mut bench = noted().await;
    bench.run("/luandiem").await;
    bench.sees(&["Mã hoặc tên chủ đề"]);
    bench.type_in("hpg");
    bench.press("enter");
    bench.sees(&["Luận điểm mới HPG", "Chủ đề mới", "Bí danh khác"]);
    to(&mut bench, "Ngành");
    bench.type_in("Thép");
    to(&mut bench, "Văn bản");
    bench.type_in("Chu kỳ thép hồi phục");
    to(&mut bench, "Điều kiện 1");
    bench.type_in("Sai nếu biên gộp dưới 10%");
    to(&mut bench, "Thêm điều kiện");
    bench.press("enter");
    assert!(bench.picked().starts_with("Điều kiện 2"));
    to(&mut bench, "Hạn xem lại");
    bench.type_in("31-12");
    bench.sees(&["phải là ngày dạng DD/MM/YYYY"]);
    bench.press("ctrl+u");
    bench.type_in("31/12/2027");
    confirm(&mut bench);
    let entry = &stored(&bench)[0];
    assert_eq!((entry.title.as_str(), entry.version), ("HPG", Some(1)));
    // Changed elsewhere while this window has it open.
    bench.run("/luandiem HPG").await;
    bench.sees(&["Đang sửa từ bản 1", "Chu kỳ thép hồi phục"]);
    let store = Store::open(&bench.home.path().join("memory.db"), StoreOptions::default()).unwrap();
    store
        .write(|w| {
            let input = ot_memory::types::ThesisInput {
                text: "Bản của cửa sổ khác".into(),
                ..Default::default()
            };
            w.save_thesis(entry.id, Some(1), &input)
        })
        .unwrap();
    to(&mut bench, "Văn bản");
    bench.type_in(" mạnh");
    confirm(&mut bench);
    bench.sees(&["Chỗ khác nhau so với bản 1:", "Xác nhận lưu"]);
    bench.press("1");
    bench.sees(&[
        "vừa được sửa ở nơi khác (đang là bản 2)",
        "Bản của cửa sổ khác",
        "Bỏ bản của tôi, xem bản 2",
    ]);
    bench.press("2");
    bench.sees(&["Đang sửa từ bản 2", "Bản của cửa sổ khác"]);
    bench.press("esc");
    // Closed from /memory, without a new version.
    bench.run("/memory").await;
    bench.sees(&["Luận điểm (1)"]);
    bench.press("enter t 3");
    bench.sees(&["Đổi trạng thái sang"]);
    bench.press("enter");
    let state = store
        .read(|r| Ok(r.subject(entry.id)?.unwrap().thesis_state))
        .unwrap();
    assert_eq!((state, stored(&bench)[0].version), (ThesisState::Closed, Some(2)));
    bench.press("enter d");
    bench.sees(&["Xoá luận điểm này (đang xem bản 2)?"]);
    bench.press("esc");
    assert_eq!(stored(&bench).len(), 1);
    bench.press("d enter");
    assert!(stored(&bench).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn decisions_stay_here_and_lessons_become_rules() {
    let mut bench = noted().await;
    bench.run("/quyetdinh FPT").await;
    bench.sees(&["không bao giờ được gửi cho model", "FPT chưa có trong sổ"]);
    to(&mut bench, "Việc");
    bench.type_in("Mua thêm");
    to(&mut bench, "Lý do");
    bench.type_in("Định giá thấp");
    to(&mut bench, "Mức tự tin");
    bench.press("2");
    confirm(&mut bench);
    bench.ask("Chào").await;
    assert!(!bench.mock.bodies()[0].to_string().contains("Định giá thấp"));
    bench.run("/baihoc Không bao giờ bắt đáy").await;
    to(&mut bench, "Tóm tắt");
    bench.type_in("Chờ xác nhận xu hướng");
    to(&mut bench, "Áp dụng cho");
    bench.type_in("Bất động sản");
    confirm(&mut bench);
    bench.sees(&["Trước khi lưu:", "Lưu thành ràng buộc (chỉ giữ câu này)"]);
    bench.press("2");
    bench.sees(&["Tạo chủ đề ngành «Bất động sản»?"]);
    bench.press("1");
    let kinds: Vec<_> = stored(&bench).iter().map(|e| e.group.name()).collect();
    assert_eq!(kinds, ["Bài học", "Quyết định"]);
    bench.run("/baihoc Không bao giờ bắt đáy").await;
    to(&mut bench, "Tóm tắt");
    bench.type_in("x");
    confirm(&mut bench);
    bench.press("1");
    bench.sees(&["Ghi nhớ", "◉ 1. Ràng buộc", "Mở từ form bài học"]);
    confirm(&mut bench);
    bench.press("1");
    let rules = stored(&bench)
        .iter()
        .filter(|e| e.group.name() == "Ràng buộc")
        .count();
    assert_eq!(rules, 1);
    // A copy to keep, decisions left out.
    bench.run("/memory").await;
    bench.press("ctrl+x");
    bench.sees(&["Xuất sổ ghi nhớ ra Markdown"]);
    to(&mut bench, "Xuất");
    bench.press("enter");
    let exports = bench.home.path().join("exports");
    let file = std::fs::read_dir(exports)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains("Không bao giờ bắt đáy") && !text.contains("Định giá thấp"));
}

#[tokio::test(flavor = "multi_thread")]
async fn switched_on_and_off_from_the_settings() {
    let mut bench = Bench::new(quiet()).await;
    bench.run("/memory").await;
    bench.sees(&["Memory đang tắt."]);
    bench.press("right");
    bench.pick("Sổ ghi nhớ");
    bench.press("enter");
    bench.sees(&["Đã bật sổ ghi nhớ", "Cho phép thẻ gợi ý"]);
    assert_eq!(bench.config()["memory"]["provider"], "notebook");
    assert!(bench.home.path().join("memory.db").exists());
    let kept = bench.app.rt.memory().unwrap();
    bench.press("enter");
    bench.sees(&["không đổi gì"]);
    assert!(Arc::ptr_eq(&kept, &bench.app.rt.memory().unwrap()));
    kept.save_constraint(
        &ot_core::memory::notebook::drafts::ConstraintDraft {
            kind: Some(ConstraintKind::Constraint),
            text: "Không lướt sóng".into(),
        },
        None,
        ot_memory::types::Source::Manual,
    )
    .unwrap();
    drop(kept);
    bench.pick("Tắt");
    bench.press("enter");
    assert!(bench.app.rt.memory().is_none());
    // Constraints hold all the same, and the panel says so.
    bench.until("1 ràng buộc").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_waits_for_a_yes() {
    let card = "Vâng.\n\n<the_goi_y loai=\"rang_buoc\">\nnoi_dung: Không mua cổ phiếu ngành thép\ncau_goc: đừng bao giờ gợi ý thép cho tôi\n</the_goi_y>";
    let mut bench = Bench::with(json!({ "memory": { "provider": "notebook" } }), move |_, n| {
        Reply::text(if n == 0 { card } else { "Rõ." })
    })
    .await;
    bench.size = (110, 44);
    bench.ask("đừng bao giờ gợi ý thép cho tôi nhé").await;
    bench.sees(&["Không mua cổ phiếu ngành thép"]);
    bench.lacks(&["the_goi_y", "cau_goc"]);
    assert!(stored(&bench).is_empty());
    bench.ask("x là gì").await;
    assert_eq!(bench.app.pending_cards().len(), 1);
    bench.run("/memory").await;
    bench.sees(&["Gợi ý (1)", "Bạn đã nói: \"đừng bao giờ gợi ý thép cho tôi\""]);
    // It was on screen long enough for an Enter to mean it.
    tokio::time::sleep(Duration::from_millis(450)).await;
    bench.press("enter");
    bench.sees(&["Mở từ thẻ gợi ý của model"]);
    to(&mut bench, "Ngăn");
    bench.press("1");
    confirm(&mut bench);
    assert_eq!(stored(&bench).len(), 1);
    assert!(bench.app.pending_cards().is_empty());
}

/// What the user deletes leaves the open conversation at once, and stays out of it when it opens again.
#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_thesis_leaves_the_conversation() {
    let mut bench = noted().await;
    let memory = bench.app.rt.memory().unwrap();
    let subject = ot_core::memory::notebook::drafts::SubjectChoice::New(
        ot_core::memory::notebook::drafts::NewSubject {
            kind: ot_memory::types::SubjectKind::Ticker,
            alias: "HPG".into(),
            sector: None,
            other_aliases: Vec::new(),
            uppercase_only: false,
        },
    );
    let draft = ot_core::memory::notebook::drafts::ThesisDraft {
        text: "Lò cao Dung Quất hai".into(),
        ..Default::default()
    };
    memory.save_thesis(&subject, None, &draft).unwrap();
    bench.ask("HPG thế nào?").await;
    let sent = |b: &Bench| {
        b.mock
            .bodies()
            .iter()
            .rfind(|b| !b["tools"].is_null())
            .unwrap()
            .to_string()
    };
    assert!(sent(&bench).contains("Dung Quất"), "{}", sent(&bench));
    bench.run("/memory").await;
    bench.press("enter d enter");
    bench.sees(&["Đã xoá luận điểm"]);
    bench.press("esc");
    bench.rest().await;
    bench.ask("Còn gì nữa?").await;
    assert!(!sent(&bench).contains("Dung Quất"));
    let id = bench.app.session.id.clone();
    bench.run("/new").await;
    bench.app.resume(id);
    bench.until("Còn gì nữa?").await;
    bench.ask("Tiếp").await;
    assert!(!sent(&bench).contains("Dung Quất"));
}
