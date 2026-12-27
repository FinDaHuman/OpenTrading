//! Pictures of the interface, for a person to look at: `OT_SHOTS=<folder> cargo test -p ot-tui shots`.

use super::*;
use ot_core::subagents::{Status, Tokens, ToolView, View};

fn save(bench: &mut Bench, name: &str) {
    let Some(dir) = std::env::var_os("OT_SHOTS") else {
        return;
    };
    let area = Rect::new(0, 0, bench.size.0, bench.size.1);
    let mut buffer = Buffer::empty(area);
    bench.app.tick();
    let cursor = bench.app.draw(area, &mut buffer);
    write(
        Path::new(&dir),
        &format!("{name}.html"),
        &shot::html(&buffer, cursor),
    );
}

const ANSWER: &str = "## FPT: tăng trưởng còn tốt, định giá đã hợp lý

Giá đóng cửa phiên gần nhất **142.500 đồng** (+2,15%), cao hơn trung bình 50 phiên `6,4%`. Khối ngoại mua ròng 5 phiên liên tiếp.

| Chỉ tiêu | FPT | CMG | Trung vị ngành |
|---|---:|---:|---:|
| P/E (lần) | 24,8 | 21,3 | 19,6 |
| ROE | 28,1% | 14,9% | 16,2% |
| Tăng trưởng LN | +20,4% | +11,0% | +9,8% |
| Biên ròng | 14,2% | 6,1% | 7,7% |

- **Điểm mạnh:** mảng xuất khẩu phần mềm tăng `+31%` so với cùng kỳ
- **Rủi ro:** tỷ giá JPY và chi phí nhân sự
  - Biên gộp giảm 0,8 điểm phần trăm

> Đây là thông tin tham khảo, không phải khuyến nghị mua bán.
";

#[tokio::test(flavor = "multi_thread")]
async fn design() {
    if std::env::var_os("OT_SHOTS").is_none() {
        return;
    }
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::calls(
            "Tôi lấy giá và chỉ số tài chính của FPT trước, rồi so với ngành.",
            &[
                ("a", "vn_equity_price", json!({ "symbol": "FPT", "days": 120 })),
                (
                    "b",
                    "vn_financials",
                    json!({ "symbol": "FPT", "period": "2026Q3" }),
                ),
                (
                    "t",
                    "todo_write",
                    json!({ "todos": [
                    { "content": "Lấy giá và khối lượng FPT", "status": "completed" },
                    { "content": "So sánh P/E, ROE với ngành", "status": "in_progress" },
                    { "content": "Viết kết luận kèm rủi ro", "status": "pending" }] }),
                ),
            ],
        )
        .usage(31_200, 420),
        1 => Reply::text(ANSWER).usage(42_800, 910),
        2 => Reply::call(
            "w",
            "write_file",
            json!({ "path": "ghi-chu/fpt.md", "content": "# FPT\n\n- Giá 142.500\n- P/E 24,8\n" }),
        )
        .usage(44_000, 90),
        _ => Reply::text("Đã ghi.").after(Duration::from_secs(30)),
    })
    .await;
    bench.size = (120, 34);
    let price = |i: i64| {
        let v = 118.0 + (i as f64 * 0.21) + (i as f64 / 7.0).sin() * 5.0;
        (v * 10.0).round() / 10.0
    };
    for name in ["vn_equity_price", "vn_financials"] {
        bench.app.rt.registry.register(tool(
            name,
            "{\"symbol\":\"FPT\",\"close\":142500,\"change_pct\":2.15}",
        ));
    }
    save(&mut bench, "1-home");
    bench.type_in("/m");
    save(&mut bench, "2-commands");
    bench.press("esc backspace backspace");
    bench
        .ask("Phân tích FPT giúp tôi: giá, định giá so với ngành, rủi ro chính")
        .await;
    save(&mut bench, "3-answer");
    let bar = |i: i64| {
        let (open, close) = (price(i), price(i + 1) + ((i * 7) % 5) as f64 * 0.4 - 0.8);
        json!({ "o": open, "c": close, "h": open.max(close) + 1.2, "l": open.min(close) - 1.1, "v": 2_000_000 + (i * 791_900) % 3_000_000 })
    };
    let bars: Vec<Value> = (0..84).map(bar).collect();
    bench.app.push_chart(&json!({ "kind": "candlestick", "symbol": "FPT", "title": "FPT · 84 phiên", "bars": bars, "times": (0..84).map(|i| format!("{:02}/{:02}", 1 + i % 30, 9 + i / 30)).collect::<Vec<_>>(), "unit": "nghìn đồng" }));
    save(&mut bench, "5-chart");
    let line = |name: &str, k: f64| json!({ "label": name, "values": (0..60).map(|i| 100.0 + (price(i) - 118.0) * k).collect::<Vec<_>>() });
    bench.app.push_chart(&json!({ "kind": "compare", "title": "So sánh 60 phiên (%)", "series": [line("FPT", 1.4), line("VCB", 0.5), line("HPG", -0.6)] }));
    bench.app.push_chart(&json!({ "kind": "bar", "title": "Doanh thu theo quý (nghìn tỷ)", "labels": ["Q1", "Q2", "Q3", "Q4", "Q1", "Q2", "Q3"], "series": [14.1, 15.2, 15.9, 17.6, 16.1, 17.2, 18.4] }));
    save(&mut bench, "6-charts");
    for (name, size) in [
        ("w-wide", (168, 40)),
        ("w-narrow", (70, 24)),
        ("w-small", (50, 16)),
    ] {
        bench.size = size;
        save(&mut bench, name);
        bench.app.chat.go_to_end();
    }
    bench.size = (120, 34);
    bench.type_in("Ghi lại vào ghi-chu/fpt.md");
    bench.press("enter");
    bench.until("ghi-chu").await;
    bench.when(|app| app.is_asked()).await;
    save(&mut bench, "4-approval");
    bench.press("1 enter");
    bench.when(|app| !app.is_asked()).await;
    let now = bench.app.now();
    let agent = |id: &str, kind: &str, about: &str, call: &str, status, ago: i64| View {
        id: id.into(),
        kind: kind.into(),
        description: about.into(),
        status,
        background: true,
        created_at: now - ago,
        started_at: Some(now - ago),
        ended_at: (status == Status::Completed).then_some(now),
        tokens: Tokens {
            input: 40_000,
            output: ago as u64 / 9,
        },
        tools: vec![ToolView {
            call_id: String::new(),
            name: String::new(),
            label: call.into(),
            ok: None,
            millis: None,
            decision: None,
        }],
        ..View::default()
    };
    for (i, view) in [
        agent(
            "a1",
            "nghien-cuu",
            "Định giá FPT so với ngành",
            "valuation_run(FPT)",
            Status::Running,
            53_000,
        ),
        agent(
            "a2",
            "vi-mo",
            "Lãi suất và tỷ giá",
            "web_search(lãi suất điều hành)",
            Status::Running,
            31_000,
        ),
        agent(
            "a3",
            "kiem-chung",
            "Kiểm số liệu báo cáo",
            "",
            Status::Completed,
            72_000,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        bench.app.agents.insert(format!("{i}"), view);
    }
    bench.app.live_todos = Some(
        serde_json::from_value(json!([
        { "content": "Lấy giá và khối lượng FPT", "status": "completed" },
        { "content": "So sánh P/E, ROE với ngành", "status": "in_progress" },
        { "content": "Viết kết luận kèm rủi ro", "status": "pending" }]))
        .unwrap(),
    );
    bench.type_in("Thêm cả VNM vào so sánh nhé");
    bench.press("enter");
    save(&mut bench, "7-working");
    bench.press("esc");
    bench.rest().await;
    bench.app.agents.clear();
    bench.press("ctrl+c");
    for (name, command) in [
        ("8-config", "/config"),
        ("9-model", "/model"),
        ("10-context", "/context"),
        ("11-help", "/help"),
        ("12-mcp", "/mcp"),
        ("13-nho", "/nho Không vay margin"),
        ("14-effort", "/effort"),
        ("15-tools", "/tools"),
        ("16-sessions", "/sessions"),
        ("17-permissions", "/permissions"),
        ("18-connect", "/connect"),
        ("19-memory", "/memory"),
    ] {
        bench.app.pane = None;
        bench.app.prompt.set(&plain(command));
        bench.app.prompt.dismiss();
        bench.press("enter");
        tokio::time::sleep(Duration::from_millis(150)).await;
        bench.rest().await;
        save(&mut bench, name);
        if name == "8-config" {
            bench.size = (70, 24);
            save(&mut bench, "w-config");
            bench.size = (120, 34);
        }
    }
}

/// The two pictures of the README. The figures are made up.
#[tokio::test(flavor = "multi_thread")]
async fn readme() {
    if std::env::var_os("OT_SHOTS").is_none() {
        return;
    }
    const SAID: &str =
        "**FPT đóng cửa 142,5 nghìn đồng, tăng 3,98%, cao nhất 56 phiên** [1]. Định giá đã cao hơn ngành.

- **P/E** 24,8 lần, trung vị ngành 19,6 lần
- **Lợi nhuận** tăng 20,4%, gấp đôi mức 9,8% của ngành
- **Rủi ro:** giá đã phản ánh phần lớn tăng trưởng

Nguồn: [1] số liệu ví dụ, nến ngày tới 25/12";
    let mut bench = Bench::new(|_, n| match n {
        0 => Reply::calls(
            "",
            &[
                (
                    "a",
                    "mcp__opentrading__vn_quote_history",
                    json!({ "symbol": "FPT", "days": 84 }),
                ),
                (
                    "b",
                    "mcp__opentrading__financial_ratios",
                    json!({ "symbol": "FPT" }),
                ),
            ],
        )
        .usage(31_200, 420),
        _ => Reply::text(SAID).usage(42_800, 910),
    })
    .await;
    bench.size = (120, 34);
    for name in [
        "mcp__opentrading__vn_quote_history",
        "mcp__opentrading__financial_ratios",
    ] {
        bench.app.rt.registry.register(tool(
            name,
            "{\"symbol\":\"FPT\",\"close\":142.5,\"change_pct\":2.15}",
        ));
    }
    save(&mut bench, "readme-home");
    bench.type_in("Vẽ biểu đồ giá FPT và so định giá với ngành");
    bench.press("enter");
    bench.when(|app| !app.chat.is_empty()).await;
    let price =
        |i: i64| 118.0 + (i as f64 * 0.25) + (i as f64 / 7.0).sin() * 5.0 + ((i * 13) % 7) as f64 * 0.3;
    let bar = |i: i64| {
        let (open, close) = (price(i), if i == 55 { 142.5 } else { price(i + 1) });
        json!({ "o": open, "c": close, "h": open.max(close) + 1.0, "l": open.min(close) - 0.9, "v": 2_000_000 + (i * 791_900) % 3_000_000 })
    };
    let bars: Vec<Value> = (0..56).map(bar).collect();
    let day = |i: i64| {
        jiff::civil::date(2026, 10, 9)
            .checked_add(jiff::Span::new().days(i * 7 / 5))
            .unwrap()
            .to_string()
    };
    bench.app.push_chart(&json!({ "kind": "candlestick", "symbol": "FPT", "bars": bars, "times": (0..56).map(day).collect::<Vec<_>>(), "unit": "nghìn đồng" }));
    bench.rest().await;
    save(&mut bench, "readme-answer");
    // The question, its steps, the chart and the whole answer, on one screen.
    bench.sees(&["Vẽ biểu đồ giá FPT", "ctrl+o xem 2 bước", "cao nhất", "Nguồn"]);
}
