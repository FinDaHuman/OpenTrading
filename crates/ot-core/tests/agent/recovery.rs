//! The stop gate: a turn never ends without an answer.

use crate::bench::{Bench, call, failing_source, quick};
use ot_core::turn::stop_gate::RecoveryKind::{
    self, Empty, Length, Malformed, NudgeEcho, Promise, QuestionEcho, TextCall, Unfetched,
};
use ot_golden::mock::Reply;
use ot_llm::Role;
use serde_json::json;

const INVENTED: &str = "Tôi đã lấy dữ liệu tài chính của FPT.\n\nNguồn: `financial_ratios` · 05/11/2026.\n\nP/E 19,5 lần, ROE 27,2%.";
const ECHOED_NUDGE: &str = "If no data is available for any part, state clearly what is missing.";
const BLOCK: &str = "<nhac_nho>\nDanh sách việc của bạn:\n- [in_progress] Lấy giá HPG\n</nhac_nho>";

/// Answers in order; the last one repeats.
fn script(replies: Vec<Reply>) -> impl Fn(&serde_json::Value, usize) -> Reply + Send + Sync {
    move |_, n| replies[n.min(replies.len() - 1)].clone()
}

fn clock() -> Reply {
    call("current_time", json!({}))
}

#[tokio::test]
async fn an_empty_answer_after_a_tool_is_asked_again_with_tools_off() {
    let bench = Bench::new(script(vec![
        Reply::calls("Mình sẽ xem giờ trước.", &[("c", "current_time", json!({}))]),
        Reply::text(""),
        Reply::text("Xong."),
    ]))
    .await;
    let ran = bench.ask("x").await;
    assert!(ran.sent.len() == 3 && ran.tools_off(2));
    assert_eq!(
        ran.roles(),
        [Role::User, Role::Assistant, Role::Tool, Role::Assistant]
    );
    assert_eq!(
        (ran.done.recoveries.as_slice(), ran.answer().as_str()),
        (&[Empty][..], "Xong.")
    );
    // What history lost, the screen loses too: the preamble beside the call before the empty request.
    assert_eq!(
        (ran.retracts(), ran.stored().contains("xem giờ trước")),
        (vec![2], false)
    );
    assert!(ran.has_notice("dừng khi chưa viết câu trả lời"));
}

#[tokio::test]
async fn a_model_that_stays_silent_gets_a_notice() {
    for (silent, why) in [
        (Reply::text(""), None),
        (Reply::thoughts("đang nghĩ"), Some("chỉ có phần suy luận")),
    ] {
        let bench = Bench::new(script(vec![clock(), silent])).await;
        let ran = bench.ask("x").await;
        let off: Vec<bool> = (2..5).map(|n| ran.tools_off(n)).collect();
        assert_eq!((ran.sent.len(), off), (5, vec![true, false, true]));
        assert!(ran.done.unanswered && ran.has_notice("không trả lời sau khi gọi tool"));
        assert_eq!(ran.has_notice("Lý do từ provider"), why.is_some());
        assert!(
            ran.answer().starts_with("(không có câu trả lời")
                && ran.answer().contains(why.unwrap_or_default())
        );
        assert_eq!(
            ran.roles(),
            [Role::User, Role::Assistant, Role::Tool, Role::Assistant]
        );
    }
}

/// First reply, the recovery it earns, whether tools stay on, what the nudge says, what must not be stored.
#[tokio::test]
async fn broken_answers_are_sent_back_once() {
    let dsml = "<｜DSML｜ calls>\n<｜DSML｜ invoke name=\"shell\">\n<｜DSML｜ parameter name=\"command\" string=\"true\">awk 1</｜DSML｜ parameter>\n</｜DSML｜ invoke>\n</｜DSML｜ calls>";
    let cases: [(Reply, RecoveryKind, &str, &str); 6] = [
        (
            Reply::text("\n*(Đã hoàn thành các việc cần làm)*"),
            Empty,
            "have not written",
            "Đã hoàn thành",
        ),
        (Reply::text(BLOCK), Empty, "have not written", "Lấy giá HPG"),
        (Reply::text(dsml), TextCall, "written out as text", "DSML"),
        (
            Reply::ending("", "MALFORMED_FUNCTION_CALL"),
            Malformed,
            "malformed",
            "MALFORMED",
        ),
        (
            Reply::text("Mình sẽ lấy giờ hiện tại:"),
            Promise,
            "without any tool call",
            "Mình sẽ lấy giờ",
        ),
        (Reply::text(INVENTED), Unfetched, "No tool has run", "19,5"),
    ];
    for (first, kind, nudge, gone) in cases {
        let bench = Bench::new(script(vec![first, clock(), Reply::text("HPG giảm.")])).await;
        let ran = bench.ask("Giá HPG?").await;
        assert_eq!((ran.sent.len(), ran.done.recoveries.as_slice()), (3, &[kind][..]));
        assert!(
            !ran.tools_off(1) && ran.tail(1).contains(nudge),
            "{kind:?}: {}",
            ran.tail(1)
        );
        assert!(!ran.stored().contains(gone), "{kind:?}");
        assert_eq!(
            (ran.answer().as_str(), ran.tools(), ran.retracts()),
            ("HPG giảm.", vec!["current_time"], vec![1])
        );
    }
}

#[tokio::test]
async fn markup_is_never_shown() {
    let bench = Bench::new(script(vec![Reply::text(
        "<todo_write>{\"todos\":[]}</todo_write>\nHPG đóng cửa 27.500 đồng.\n<thought>xong</thought>",
    )]))
    .await;
    let ran = bench.ask("Giá HPG?").await;
    let mut tags = ran.done.markup.clone();
    tags.sort();
    assert_eq!(
        (ran.shown().trim(), tags),
        (
            "HPG đóng cửa 27.500 đồng.",
            vec!["thought".to_owned(), "todo_write".into()]
        )
    );
    assert_eq!(ran.answer().trim(), "HPG đóng cửa 27.500 đồng.");
    let mut turn = bench.turn("Giá HPG?");
    turn.off = ot_core::ablation::Ablations::parse(["strip-markup"]).unwrap();
    assert!(bench.run(turn).await.answer().contains("<thought>"));
}

#[tokio::test]
async fn a_cut_answer_is_joined_with_the_rest() {
    let bench = Bench::new(script(vec![
        Reply::ending("Phần đầu, ", "length"),
        Reply::text("phần sau."),
    ]))
    .await;
    let ran = bench.ask("x").await;
    assert_eq!(
        (ran.roles(), ran.answer().as_str()),
        (vec![Role::User, Role::Assistant], "Phần đầu, phần sau.")
    );
    assert_eq!(
        (ran.done.recoveries.as_slice(), ran.retracts()),
        (&[Length][..], vec![])
    );
    assert!(ran.tail(1).contains("cut off"));
}

#[tokio::test]
async fn a_repeated_question_is_no_answer() {
    let input = "VN-Index bắt đầu được tính từ ngày nào với giá trị gốc bao nhiêu điểm?";
    let source = || quick("mcp__ot__source", |_| Ok("28/07/2000, 100 điểm".into()));
    let data = || call("mcp__ot__source", json!({}));
    let bench = Bench::new(script(vec![
        data(),
        Reply::text(input),
        Reply::text("Ngày 28/07/2000 với 100 điểm."),
    ]))
    .await;
    bench.registry.register(source());
    let ran = bench.ask(input).await;
    assert_eq!(
        (ran.done.recoveries.as_slice(), ran.done.unanswered),
        (&[QuestionEcho][..], false)
    );
    let bench = Bench::new(script(vec![data(), Reply::text(input)])).await;
    bench.registry.register(source());
    let mut turn = bench.turn(input);
    turn.max_steps = Some(2);
    let ran = bench.run(turn).await;
    assert!(ran.done.unanswered && !ran.answer().contains(input) && ran.retracts() == [1]);
}

#[tokio::test]
async fn with_every_source_down_the_harness_says_what_is_missing() {
    let bench = Bench::new(script(vec![
        call("mcp__ot__source", json!({})),
        Reply::text(""),
        Reply::text(""),
        Reply::text(BLOCK),
    ]))
    .await;
    bench.registry.register(failing_source());
    let ran = bench.ask("Giá HPG?").await;
    assert_eq!(ran.sent.len(), 4);
    // One reminder, not the gap rescue and the failure reminder both naming the source.
    assert_eq!(ran.tail(2).matches("<nhac_nho>").count(), 1);
    assert!(
        ran.tail(2).contains("returned no data this turn: source") && ran.tools_off(2) && !ran.tools_off(3)
    );
    assert!(ran.done.unanswered && ran.done.fallback);
    assert!(
        ran.answer().contains("chưa lấy được dữ liệu cần thiết: source")
            && ran.shown().contains(&ran.answer())
    );
    assert!(!ran.shown().contains(|c: char| c.is_ascii_digit()));
}

#[tokio::test]
async fn an_echoed_instruction_is_never_the_answer() {
    for steps in [10, 3] {
        let bench = Bench::new(script(vec![
            call("mcp__ot__ratios", json!({})),
            Reply::text(""),
            Reply::text(ECHOED_NUDGE),
        ]))
        .await;
        bench.registry.register(quick("mcp__ot__ratios", |_| {
            Err("[replay] Không có trong bản ghi".into())
        }));
        let mut turn = bench.turn("So sánh P/E của VCB với BID.");
        turn.max_steps = Some(steps);
        let ran = bench.run(turn).await;
        let kinds: &[RecoveryKind] = if steps == 3 { &[Empty] } else { &[Empty, NudgeEcho] };
        assert_eq!(ran.done.recoveries, kinds);
        assert!(
            ran.done.fallback
                && !ran.stored().contains(ECHOED_NUDGE)
                && ran.answer().contains("tool báo lỗi")
        );
        // Not a lost source: no gap line for the UI.
        assert!(ran.done.data_gaps.is_empty() && !ran.retracts().is_empty());
    }
}

#[tokio::test]
async fn a_provider_filter_costs_no_second_request() {
    let bench = Bench::new(script(vec![Reply::ending("", "content_filter")])).await;
    let ran = bench.ask("x").await;
    assert!(ran.sent.len() == 1 && ran.done.unanswered && ran.has_notice("rỗng"));
}

#[tokio::test]
async fn figures_still_unfetched_after_the_retry_stay_with_a_warning() {
    let bench = Bench::new(script(vec![Reply::text(INVENTED)])).await;
    let ran = bench.ask("Phân tích FPT").await;
    assert_eq!(
        (ran.sent.len(), ran.done.recoveries.as_slice()),
        (2, &[Unfetched][..])
    );
    assert!(ran.has_notice("chưa được kiểm chứng") && ran.answer().contains("19,5"));
    // The same figures from an earlier turn are no invention.
    let mut turn = bench.turn("Nhắc lại số vừa rồi");
    turn.history = vec![
        ot_llm::Message::user("Phân tích FPT"),
        ot_llm::Message::assistant("P/E 19,5 lần, ROE 27,2% (Vietstock)."),
    ];
    assert_eq!(bench.run(turn).await.sent.len(), 3);
}
