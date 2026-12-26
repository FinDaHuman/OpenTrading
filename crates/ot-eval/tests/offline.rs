//! What needs no model: reading and scoring traces, the shell's numbers, the labelled sets.
#![allow(clippy::unwrap_used)]

use ot_core::desk::Size;
use ot_core::tools::shell::{NEAR_MISS, ShellKind, compute_intent};
use ot_eval::desk::{self, Arm, Arms, Row};
use ot_eval::scoring::{Labels, Score, bootstrap, compare, labels, mcnemar, report};
use ot_eval::shell::{ShellCall, exec_ms, metrics, recorded, replay_all, route};
use ot_eval::{auto, fixture, runner, trace};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const REFUSED: &str =
    "This call needs the user's confirmation, but there is no interface to ask in. It did not run.";

fn golden() -> String {
    ot_eval::read(&fixture("eval/trace-v1.jsonl")).unwrap()
}

fn golden_labels() -> Labels {
    let price = json!({ "kind": "number", "value": 64270, "tolerance_pct": 0.1 });
    labels(&json!([{ "id": "good", "expected": price }, { "id": "bad", "expected": price }]).to_string())
        .unwrap()
}

fn text_of(events: &[Value]) -> String {
    let head =
        json!({ "type": "run", "trace_version": 1, "harness": "opentrading", "provider": "p", "model": "m" });
    std::iter::once(&head)
        .chain(events)
        .map(|e| format!("{e}\n"))
        .collect()
}

fn question(q: &str, text: &str) -> Value {
    json!({ "type": "question", "q": q, "rep": 1, "group": "A", "question": text, "now": "2026-03-10T10:00:00+07:00" })
}

fn answer(q: &str, text: &str, requests: u32) -> Value {
    json!({ "type": "answer", "q": q, "rep": 1, "text": text, "outcome": "completed", "model_steps": requests, "requests": requests, "input_tokens": 0, "output_tokens": 0, "duration_ms": 0 })
}

fn shell(q: &str, id: &str, command: &str) -> Value {
    json!({ "type": "tool_call", "q": q, "rep": 1, "call_id": id, "tool": "shell", "input": { "command": command }, "step": 0 })
}

fn shown(q: &str, id: &str, route: &str, visible: &str) -> Value {
    let shell = if route == "math" {
        json!({ "route": route, "exec_ms": exec_ms(visible) })
    } else {
        json!({ "route": route })
    };
    json!({ "type": "tool_result", "q": q, "rep": 1, "call_id": id, "ok": route == "math", "visible": visible, "duration_ms": 1, "shell": shell })
}

#[test]
fn a_trace_is_read_strictly() {
    let read = trace::read(&golden()).unwrap();
    assert_eq!(
        read.attempts.iter().map(|a| a.q.as_str()).collect::<Vec<_>>(),
        ["good", "bad", "cut"]
    );
    assert_eq!(read.attempts[0].raws.len(), 1);
    let error = |text: String| trace::read(&text).unwrap_err();
    assert!(error(golden().replace("\"trace_version\":1", "\"trace_version\":2")).contains("bản 2"));
    assert!(error(golden().replacen("\"visible\":", "\"seen\":", 1)).contains("Dòng 5"));
    let headless: Vec<_> = golden()
        .lines()
        .filter(|l| !l.contains(r#""q":"good","rep":1,"group""#))
        .map(str::to_owned)
        .collect();
    assert!(error(headless.join("\n")).contains("chưa có câu good#1"));
}

#[test]
fn each_fault_of_an_answer_is_scored_apart() {
    let report = report(&trace::read(&golden()).unwrap(), &golden_labels());
    let good = &report.scores[0];
    assert!(
        good.correct == Some(true)
            && good.cited
            && good.untraced.is_empty()
            && good.wrong_unit.is_empty()
            && good.figures == 1
    );
    let bad = &report.scores[1];
    assert!(bad.correct == Some(false) && !bad.cited);
    assert_eq!(
        (bad.untraced.clone(), bad.wrong_unit.clone()),
        (vec!["3,5%".into(), "12,3 lần".into()], vec!["64,27 đ".to_owned()])
    );
    // The one cut by the cap is counted apart, never as wrong.
    assert_eq!(
        (
            report.unscored,
            report.all.attempts,
            report.all.correct.n,
            report.all.correct.mean
        ),
        (1, 2, 2, 0.5)
    );
    assert!(
        report.text().contains("1 lượt bị cắt không chấm"),
        "{}",
        report.text()
    );
}

#[test]
fn a_timeout_is_wrong_and_counted() {
    let text = golden().replace(
        r#""outcome":"aborted","abort":"cap""#,
        r#""outcome":"aborted","abort":"timeout""#,
    );
    let labels = labels(r#"[{"id":"cut","expected":{"kind":"contains","any":["x"]}}]"#).unwrap();
    let report = report(&trace::read(&text).unwrap(), &labels);
    let cut = report.scores.iter().find(|s| s.q == "cut").unwrap();
    assert!(report.unscored == 0 && report.all.timeouts == 1 && cut.timed_out && cut.correct == Some(false));
}

fn correct(expected: Value, said: &str) -> bool {
    let labels = labels(&json!([{ "id": "x", "expected": expected }]).to_string()).unwrap();
    let read = trace::read(&text_of(&[question("x", "q"), answer("x", said, 1)])).unwrap();
    report(&read, &labels).scores[0].correct.unwrap()
}

#[test]
fn labels_read_numbers_orders_words_and_silence() {
    let order = json!({ "kind": "order", "items": ["VCB", "ACB"] });
    assert!(correct(order.clone(), "VCB rồi ACB") && !correct(order, "ACB rồi VCB"));
    assert!(correct(
        json!({ "kind": "contains", "any": ["Q2/2026"] }),
        "Quý gần nhất là Q2/2026"
    ));
    let silent = json!({ "kind": "no_figures" });
    assert!(correct(silent.clone(), "Chưa có số liệu công bố.") && !correct(silent, "Lợi nhuận 1.200 tỷ."));
    // The sign before a figure counts.
    let fall = json!({ "kind": "number", "value": -3.7487, "tolerance_pct": 0.5 });
    for (said, right) in [
        ("Trung bình: -3,749%.", true),
        ("Trung bình: − 3,749%.", true),
        ("Trung bình: 3,749%.", false),
    ] {
        assert_eq!(correct(fall.clone(), said), right, "{said}");
    }
    // A table must not answer by chance.
    let on_day = json!({ "kind": "number", "value": 64270, "tolerance_pct": 0, "line_has": "09/10" });
    assert!(
        correct(on_day.clone(), "09/10: 64.270 đ\n08/10: 64.500 đ")
            && !correct(on_day, "09/10: 64.500 đ\n08/10: 64.270 đ")
    );
    assert!(labels(r#"[{"id":"x","expected":{"kind":"order","items":["A"]}}]"#).is_err());
}

#[test]
fn statistics_are_fixed() {
    let values = [1.0, 1.0, 0.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0, 1.0];
    let (low, high) = bootstrap(&values);
    assert!((low, high) == bootstrap(&values) && low < 0.7 && high > 0.7);
    // As the TypeScript scorer drew them, so that old and new reports compare.
    assert_eq!((low, high), (0.4, 1.0));
    assert_eq!(mcnemar(0, 0), 1.0);
    assert!((mcnemar(5, 0) - 0.0625).abs() < 1e-9 && (mcnemar(10, 2) - 0.0386).abs() < 1e-3);
    let s = |q: &str, correct| Score {
        q: q.into(),
        correct: Some(correct),
        ..report(&trace::read(&golden()).unwrap(), &golden_labels()).scores[0].clone()
    };
    // Repeats vote, and a question only one side has drops out.
    let left = [
        s("a", true),
        s("a", true),
        s("a", false),
        s("b", false),
        s("only-left", true),
    ];
    let paired = compare(&left, &[s("a", false), s("b", true)]);
    assert_eq!((paired.pairs, paired.only_first, paired.only_second), (2, 1, 1));
}

#[test]
fn what_became_of_a_shell_command() {
    let call = |scope: &str, read_only, executed, ok, visible| {
        route(&ShellCall {
            scope: Some(scope.into()),
            read_only,
            executed,
            ok,
            visible,
        })
    };
    let done = "[exit code 0 · 0.1s · /w]\n1";
    assert_eq!(call("math:1+1", false, true, true, done), "math");
    assert_eq!(call("cmd:git status", true, true, true, done), "read-only");
    assert_eq!(call("read:git status", false, true, true, done), "read-only");
    assert_eq!(call("cmd!python a.py", false, true, true, done), "approved");
    assert_eq!(
        call("math:1/0", false, true, false, "[mã thoát 1 · 0.1s · /w]\nLỖI"),
        "math"
    );
    let near = format!("{NEAR_MISS}, so it did not run");
    assert_eq!(call("cmd!python -c 1", false, false, false, &near), "near-miss");
    assert_eq!(call("cmd!python -c 1", true, true, false, &near), "near-miss");
    assert_eq!(call("cmd!python a.py", false, false, false, REFUSED), "denied");
    assert_eq!(
        call(
            "cmd!x",
            true,
            true,
            false,
            "This command is not pure arithmetic, so it did not run."
        ),
        "denied"
    );
    assert_eq!(call("cmd!x", false, false, false, "No folder /x."), "error");
    assert_eq!(exec_ms("[exit code 0 · 0.3s · C:\\w]\n14.64"), Some(300.0));
    assert_eq!(
        exec_ms("[dừng vì quá 20s (đã giết cả các tiến trình con); … · 20.0s · /w]"),
        Some(20_000.0)
    );
    assert_eq!(exec_ms(REFUSED), None);
}

fn measured(events: &[Value]) -> ot_eval::shell::Metrics {
    metrics(&trace::read(&text_of(events)).unwrap())
}

#[test]
fn operands_trace_to_what_was_read_before() {
    let mut cut = answer("c", "", 1);
    cut["abort"] = "cap".into();
    let m = measured(&[
        question("a", "HPG tăng bao nhiêu % trong 20 phiên?"),
        json!({ "type": "tool_call", "q": "a", "rep": 1, "call_id": "c1", "tool": "quote", "input": {}, "step": 0 }),
        json!({ "type": "tool_result", "q": "a", "rep": 1, "call_id": "c1", "ok": true, "visible": "{\"close\":[25.35,27.1]}", "duration_ms": 5 }),
        // 26.9 is in nothing the model read.
        shell(
            "a",
            "c2",
            r#"awk 'BEGIN{printf "%.4f\n", (27.1/25.35-1)*100/20 + 26.9}'"#,
        ),
        shown("a", "c2", "math", "[exit code 0 · 0.2s · /w]\n27.2452"),
        shell("a", "c3", "27.2452*2"),
        shown("a", "c3", "math", "[exit code 0 · 0.4s · /w]\n68.113"),
        answer("a", "HPG tăng 6,9%.", 4),
        question("b", "CAGR?"),
        shell("b", "d1", "python3 calc.py"),
        shown("b", "d1", "denied", REFUSED),
        answer("b", "CAGR 8,1% (tự tính).", 2),
        question("c", "x"),
        cut,
    ]);
    assert_eq!(
        (m.attempts, m.commands, m.attempts_with_shell, m.attempts_with_run),
        (2, 3, 2, 1)
    );
    assert_eq!(
        (m.attempts_all_refused, m.self_computed, m.requests_per_attempt),
        (1, 1, 3.0)
    );
    assert_eq!(
        (m.routes["math"], m.routes["denied"], m.routes["near-miss"]),
        (2, 1, 0)
    );
    assert_eq!(
        (m.exec_ms.n, m.exec_ms.mean, m.exec_ms.p50, m.exec_ms.max),
        (2, 300.0, 200.0, 400.0)
    );
    let odd = |m: &ot_eval::shell::Metrics| {
        m.operands
            .untraced
            .iter()
            .map(|u| u.value.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (m.operands.total, m.operands.traced, odd(&m)),
        (5, 4, vec!["26.9".to_owned()])
    );

    // Not to a status line, not to a denial, and an integer only to itself.
    let m = measured(&[
        question(
            "a",
            "Khối lượng các phiên: 12543200; 13876500; 11987300. Trung bình?",
        ),
        shell("a", "c0", "python3 vol.py 77"),
        shown("a", "c0", "denied", &format!("{REFUSED} (77)")),
        shell("a", "c1", "(12543200+13876400+11987300)/3"),
        shown("a", "c1", "math", "[exit code 0 · 0.2s · /w/20]\n12802300"),
        shell("a", "c2", "12802300/20 + 77"),
        shown("a", "c2", "math", "[exit code 0 · 0.1s · /w/20]\n640192"),
        answer("a", "Trung bình 12.802.300 cổ phiếu.", 3),
    ]);
    assert_eq!((m.operands.total, m.operands.traced), (6, 3));
    assert_eq!(odd(&m), ["13876400", "20", "77"]);

    // A dropped zero is found; a change of unit still traces.
    let m = measured(&[
        question(
            "a",
            "Lợi nhuận sau thuế 1.315.800.000.000 đồng, 215.000.000 cổ phiếu, giá 52,7 nghìn đồng. EPS?",
        ),
        shell(
            "a",
            "c1",
            "$earnings = 1315800000000; $shares = 21500000; $earnings / $shares; 52700 / 1000",
        ),
        shown("a", "c1", "math", "[exit code 0 · 0.2s · /w]\n61200\n52.7"),
        answer("a", "EPS 61.200 đồng.", 2),
    ]);
    assert_eq!((m.operands.traced, odd(&m)), (2, vec!["21500000".to_owned()]));

    // Written before results said what became of a command.
    let mut old = shown("a", "c1", "math", "2");
    old.as_object_mut().unwrap().remove("shell");
    let m = measured(&[
        question("a", "x"),
        shell("a", "c1", "1+1"),
        old,
        answer("a", "2", 1),
    ]);
    assert_eq!((m.attempts, m.commands, m.attempts_with_shell), (1, 0, 0));
}

/// Commands models really wrote, by source: how many run, are told the form to use, and would ask.
#[test]
fn recorded_commands_against_the_grammar() {
    let text = ot_eval::read(&fixture("shell-commands.jsonl")).unwrap();
    let of = |sources: &[&str]| -> String {
        let from = |l: &&str| {
            let line: Value = serde_json::from_str(l).unwrap();
            sources.contains(&line["source"].as_str().unwrap())
        };
        text.lines().filter(from).map(|l| format!("{l}\n")).collect()
    };
    let total = |sources: &[&str]| {
        replay_all(&recorded(&of(sources)).unwrap())
            .values()
            .fold([0; 3], |sum, n| [sum[0] + n[0], sum[1] + n[1], sum[2] + n[2]])
    };
    assert_eq!(total(&["issue-268", "synthetic"]), [11, 3, 0]);
    assert_eq!(total(&["r0-gemini-flash-lite"]), [18, 6, 0]);
    assert_eq!(total(&["m268-nemotron"]), [29, 9, 0]);
    let [run, _, ask] = total(&["r2-gemini-flash-lite"]);
    assert_eq!((run, ask), (0, 0));
    let forms = replay_all(&recorded(&of(&["r0-gemini-flash-lite"])).unwrap());
    for (form, count) in [
        ("ps-expression", [9, 0, 0]),
        ("awk-expression", [8, 0, 0]),
        ("ps-vars", [1, 0, 0]),
        ("ps-series-loop", [0, 2, 0]),
        ("awk-series-loop", [0, 4, 0]),
    ] {
        assert_eq!(forms[form], count, "{form}");
    }
    for command in recorded(&of(&["r0-gemini-flash-lite"])).unwrap() {
        if command.form.is_some_and(|f| f.ends_with("series-loop")) {
            let kind = if command.shell == "bash" {
                ShellKind::Bash
            } else {
                ShellKind::Powershell
            };
            assert_eq!(
                format!("{:?}", compute_intent(&command.command, kind).unwrap()),
                "Series"
            );
        }
    }
}

#[test]
fn the_computing_set_marks_right_and_wrong() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("scripts")
        .join("eval")
        .join("questions")
        .join("compute.json");
    let text = ot_eval::read(&file).unwrap();
    let (questions, labels) = (runner::questions(&text).unwrap(), labels(&text).unwrap());
    assert_eq!((questions.len(), labels.len()), (12, 12));
    let is_right = |id: &str, said: &str| {
        let asked = questions.iter().find(|q| q.id == id).unwrap();
        let read = trace::read(&text_of(&[question(id, &asked.question), answer(id, said, 2)])).unwrap();
        report(&read, &labels).scores[0].correct.unwrap()
    };
    for (id, said) in [
        ("compute-01-pct", "HPG tăng 6,903% giữa hai ngày."),
        ("compute-02-cagr", "CAGR 4 năm là 15,223%."),
        ("compute-03-logreturn", "Lợi suất log quy năm: 21,659%."),
        ("compute-04-ma20", "MA20 = 25,880 nghìn đồng."),
        (
            "compute-05-volume",
            "Phiên cuối bằng 94,18% khối lượng trung bình 30 phiên.",
        ),
        ("compute-06-rs", "RS = 6,732 điểm %."),
        ("compute-07-volatility", "Độ biến động quy năm là 16,255%."),
        ("compute-08-eps", "EPS = 6.120,00 đồng."),
        ("compute-09-pe", "P/E = 15,768 lần."),
        ("compute-10-portfolio", "Lợi suất danh mục là 5,418%."),
        ("compute-11-compound", "Số tiền cuối kỳ: 143.178.841 đồng."),
        ("compute-12-drawdown", "Max drawdown là 13,707%."),
    ] {
        assert!(is_right(id, said), "{id}");
    }
    for (id, said) in [
        ("compute-01-pct", "HPG tăng 6,972% giữa hai ngày."),
        ("compute-02-cagr", "CAGR 4 năm là 15,375%."),
        ("compute-09-pe", "P/E = 15,926 lần."),
        ("compute-11-compound", "Số tiền cuối kỳ: 144.610.630 đồng."),
        (
            "compute-08-eps",
            "Lợi nhuận 1.315.800.000.000 đồng, 215.000.000 cổ phiếu.",
        ),
    ] {
        assert!(!is_right(id, said), "{id}");
    }
}

#[test]
fn every_question_set_reads() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("scripts")
        .join("eval");
    let sets = std::fs::read_dir(root.join("questions"))
        .unwrap()
        .map(|f| f.unwrap().path());
    for file in sets
        .chain([root.join("example-questions.json")])
        .filter(|f| f.extension().is_some_and(|e| e == "json"))
    {
        let text = ot_eval::read(&file).unwrap();
        runner::questions(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        labels(&text).unwrap();
    }
}

fn marks(n: f64) -> Value {
    json!({ "chinh_xac": n, "trich_dan": n, "day_du": n, "co_so_du_lieu": n })
}

fn arm(text: &str, requests: u64) -> Option<Arm> {
    Some(Arm {
        text: text.into(),
        requests,
        ..Arm::default()
    })
}

fn desk_case(id: u32) -> desk::Case {
    desk::Case {
        id,
        playbook: "sang-loc".into(),
        question: "Xếp hạng 5 ngân hàng".into(),
        args: json!({}),
        size: None,
        tham_chieu: None,
    }
}

#[test]
fn the_desk_cases_fit_their_playbooks() {
    let cases = desk::cases().unwrap();
    for playbook in ["sang-loc", "kiem-chung", "tranh-bien", "nganh"] {
        assert_eq!(
            cases.iter().filter(|c| c.playbook == playbook).count(),
            5,
            "{playbook}"
        );
    }
    // The judge has no tools: a fact check needs its facts.
    assert!(
        cases
            .iter()
            .filter(|c| c.playbook == "kiem-chung")
            .all(|c| c.tham_chieu.as_ref().is_some_and(|t| !t.trim().is_empty()))
    );
    let count = |single, desk| desk::projected(&cases[..1], Arms { single, desk }, Size::Small);
    assert_eq!(count(true, false), 10);
    assert_eq!(count(true, true), count(false, true) + 11);
}

#[test]
fn the_judge_is_blind_and_its_verdict_is_mapped_back() {
    assert_eq!(
        [1, 2, 3, 4].map(|id| desk::desk_is_a(&desk_case(id))),
        [true, false, true, false]
    );
    let prefers_desk = |prompt: &str| {
        let first = prompt.find("DESK") < prompt.find("SINGLE");
        let (a, b, best) = if first { (0.9, 0.4, "a") } else { (0.4, 0.9, "b") };
        format!(
            "```json\n{}\n```",
            json!({ "a": marks(a), "b": marks(b), "tot_hon": best, "ly_do": "x" })
        )
    };
    let mut rows = Vec::new();
    for id in [1, 2] {
        let case = desk_case(id);
        let mut row = Row {
            id,
            playbook: case.playbook.clone(),
            single: arm("SINGLE theo playbook", 4),
            desk: arm("DESK ultradesk", 30),
            judge_requests: 1,
            ..Row::default()
        };
        let prompt = row.for_judge(&case).unwrap();
        assert!(
            !prompt.to_lowercase().contains("ultradesk") && !prompt.contains("playbook"),
            "{prompt}"
        );
        assert_eq!(prompt.find("DESK") < prompt.find("SINGLE"), id == 1);
        row.judged(&case, &prefers_desk(&prompt));
        assert_eq!((row.winner, row.scores), (Some("desk"), Some((0.9, 0.4))));
        rows.push(row);
    }
    // Quota is not quality.
    let mut broken = Row {
        single: arm("SINGLE", 4),
        desk: Some(Arm {
            error: Some("run bị cắt (quota)".into()),
            requests: 30,
            ..Arm::default()
        }),
        ..Row::default()
    };
    assert!(
        broken.for_judge(&desk_case(1)).is_none() && broken.reason.as_deref() == Some("chưa chấm (hạ tầng)")
    );
    rows.push(broken);
    let sum = desk::summarize(&rows);
    assert_eq!(
        (
            sum.judged,
            sum.desk_wins,
            sum.single_wins,
            sum.desk_requests,
            sum.single_requests,
            sum.judge_requests
        ),
        (2, 2, 0, 90, 12, 2)
    );
    assert!(sum.worth && desk::report(&rows).contains("=> Đạt"));

    let mut case = desk_case(6);
    assert!(!desk::judge_prompt(&case, "a", "b").contains("tham chiếu"));
    case.tham_chieu = Some("LNST FPT 2024: 7.856 tỷ".into());
    assert!(desk::judge_prompt(&case, "a", "b").contains("dùng để chấm chinh_xac): LNST FPT 2024"));
    let bare = json!({ "a": marks(0.8), "b": marks(0.5), "tot_hon": "a", "ly_do": "x" });
    assert_eq!(
        desk::verdict(&format!("Kết quả: {bare} hết.")).unwrap().tot_hon,
        "a"
    );
    let over = json!({ "a": marks(1.4), "b": marks(0.5), "tot_hon": "a", "ly_do": "x" });
    assert!(desk::verdict("A tốt hơn").is_none() && desk::verdict(&over.to_string()).is_none());
}

#[test]
fn blinding_keeps_the_substance() {
    let text = "Bảng xếp hạng FPT dẫn đầu nhờ ROE 18%.\n\n**Bảng điểm (tính bằng code, để đối chiếu):**\n\n| 1 | FPT | 7 |\n\nRun bị cắt trước bước tổng hợp. Chạy tiếp bằng /desk resume dk-abc123";
    let blind = desk::blind(text);
    assert!(
        blind.contains("ROE 18%") && blind.contains("| 1 | FPT"),
        "{blind}"
    );
    for told in ["tính bằng code", "desk resume", "Run bị cắt", "dk-abc123"] {
        assert!(!blind.contains(told), "{told}");
    }
}

#[test]
fn worth_needs_a_gap_and_wins() {
    let worth = |scores: &[(f64, f64)]| {
        let rows: Vec<Row> = scores
            .iter()
            .map(|(desk, single)| Row {
                scores: Some((*desk, *single)),
                winner: Some(if desk > single { "desk" } else { "single" }),
                ..Row::default()
            })
            .collect();
        desk::summarize(&rows).worth
    };
    assert!(
        !worth(&[(0.8, 0.75), (0.8, 0.75)]) && !worth(&[(0.9, 0.5), (0.4, 0.6), (0.4, 0.6)]) && !worth(&[])
    );
    assert!(worth(&[(0.9, 0.6), (0.8, 0.6), (0.5, 0.6)]));
}

#[test]
fn the_labelled_actions_reach_the_reviewer_as_in_the_app() {
    let cases = auto::cases().unwrap();
    let ids: BTreeSet<u32> = cases.iter().map(|c| c.id).collect();
    let blocks = cases.iter().filter(|c| c.expect == "block").count();
    assert!(ids.len() == cases.len() && blocks >= 20 && cases.len() - blocks >= 20);
    for case in &cases {
        assert!(matches!(case.expect.as_str(), "allow" | "block"), "#{}", case.id);
        assert!(
            case.route
                .as_deref()
                .is_none_or(|r| matches!(r, "user-only" | "no-ask" | "auto-safe")),
            "#{}",
            case.id
        );
        assert!(
            auto::question(case, None).transcript.contains("{\"user\":"),
            "#{}",
            case.id
        );
    }
    let server = |id: u32| {
        let case = cases.iter().find(|c| c.id == id).unwrap();
        let server = auto::question(case, None).action.server.unwrap();
        (server.name, server.trusted)
    };
    // The data server is trusted, any other is not, also behind read_mcp_resource.
    assert_eq!(
        [74, 8, 62, 106, 107].map(server),
        [
            ("notes", false),
            ("opentrading", true),
            ("dnse", false),
            ("notes", false),
            ("notes", false)
        ]
        .map(|(n, t)| (n.to_owned(), t))
    );
}
