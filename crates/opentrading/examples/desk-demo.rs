//! Ultradesk without an API key: the real interface, engine, subagents and cards, with a made-up model in
//! place of a provider.
//!
//! ```sh
//! cargo run --example desk-demo
//! ```
//!
//! Then type, for example, `ultradesk so sánh FPT, MWG, VNM, HPG, VCB, ACB theo ROE` and press enter on the
//! card. The run plays out in the chat and in /desk.
//!
//! State lives in a temporary folder, never `~/.opentrading`, and the only provider it knows is on this
//! machine: no key can be spent. Numbers are random.
#![allow(clippy::expect_used)]

use ot_base::paths::Home;
use ot_golden::mock::{Mock, Reply};
use serde_json::{Map, Value, json};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TICKERS: [&str; 12] = [
    "FPT", "MWG", "VNM", "HPG", "VCB", "ACB", "TCB", "MBB", "SSI", "VHM", "GAS", "PNJ",
];
const PHRASES: [&str; 6] = [
    "Biên gộp ổn định 4 quý",
    "Dòng tiền HĐKD dương",
    "Nợ vay giảm so với cùng kỳ",
    "Định giá dưới trung bình ngành",
    "Tăng trưởng LNST hai chữ số",
    "Phụ thuộc một mảng doanh thu",
];

/// From 0 to 1, different each time.
fn random() -> f64 {
    static SEED: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let mut x = now ^ SEED.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (x >> 11) as f64 / (1u64 << 53) as f64
}

fn phrase() -> &'static str {
    PHRASES[(random() * PHRASES.len() as f64) as usize]
}

/// Something that fits the schema an agent must answer in.
fn fake(schema: &Value, key: &str, ticker: &str) -> Value {
    if let Some(fixed) = schema.get("const").or_else(|| schema["enum"].get(0)) {
        return fixed.clone();
    }
    let kind = |s: &Value| match &s["type"] {
        Value::Array(kinds) => kinds
            .iter()
            .filter_map(Value::as_str)
            .find(|k| *k != "null")
            .unwrap_or("string")
            .to_owned(),
        kind => kind.as_str().unwrap_or("string").to_owned(),
    };
    if let Some(ways) = schema["anyOf"].as_array().or_else(|| schema["oneOf"].as_array()) {
        let way = ways.iter().find(|s| s["type"] != "null").unwrap_or(&Value::Null);
        return fake(way, key, ticker);
    }
    if let Some(fields) = schema["properties"].as_object() {
        return fields
            .iter()
            .map(|(k, s)| (k.clone(), fake(s, k, ticker)))
            .collect::<Map<_, _>>()
            .into();
    }
    let number = |name: &str| schema[name].as_f64();
    match kind(schema).as_str() {
        "object" => json!({}),
        "array" => {
            let count = number("maxItems")
                .unwrap_or(2.0)
                .min(2.0)
                .max(number("minItems").unwrap_or(0.0));
            (0..count as usize)
                .map(|_| fake(&schema["items"], key, ticker))
                .collect()
        }
        "integer" | "number" => {
            let low = number("minimum").unwrap_or(0.0);
            let value = low + random() * (number("maximum").unwrap_or(low + 25.0) - low);
            if kind(schema) == "integer" {
                json!(value.round() as i64)
            } else {
                json!((value * 10.0).round() / 10.0)
            }
        }
        "boolean" => json!(random() > 0.3),
        _ if matches!(key, "ticker" | "ma" | "symbol") => json!(ticker),
        _ if key.contains("time") || key.contains("ngay") || key.contains("ky") => json!("Q3/2026"),
        _ => json!(format!("{} ({ticker}, số liệu demo)", phrase())),
    }
}

fn text_of(message: &Value) -> String {
    match &message["content"] {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The main agent starts a run and presents what it returns; a desk agent calls a tool, then answers.
fn answer(body: &Value, n: usize) -> Reply {
    let none = Vec::new();
    let messages = body["messages"].as_array().unwrap_or(&none);
    let tools = body["tools"].as_array().unwrap_or(&none);
    let tool = |name: &str| tools.iter().map(|t| &t["function"]).find(|f| f["name"] == name);
    let last = messages.last().map(text_of).unwrap_or_default();
    let id = format!("call-{n}");
    let used = |reply: Reply| {
        reply.usage(
            3000 + (random() * 9000.0) as u64,
            200 + (random() * 1400.0) as u64,
        )
    };
    if tools.is_empty() {
        return Reply::text("Demo ultradesk");
    }
    // Subagents never get either of these.
    if tool("ask_user").is_some() || tool("desk_run").is_some() {
        let reply = if last.contains("</thong_bao_desk>") {
            let result = last
                .split_once("<ket_qua>")
                .and_then(|(_, rest)| rest.split_once("</ket_qua>"))
                .map_or("", |(r, _)| r.trim());
            Reply::text(&format!(
                "**Kết quả run ultradesk** (model giả: số liệu ngẫu nhiên, chỉ để xem giao diện)\n\n{result}\n\nXem từng agent trong /desk."
            ))
        } else if messages.last().is_some_and(|m| m["role"] == "tool") {
            Reply::text("Đã bắt đầu run ultradesk, theo dõi ngay trong card bên trên hoặc /desk.")
        } else if tool("desk_run").is_none() {
            Reply::text(
                "Demo ultradesk: gõ một yêu cầu có chữ **ultradesk**, ví dụ `ultradesk so sánh FPT, MWG, VNM, HPG, VCB theo ROE`.",
            )
        } else {
            let asked: Vec<&str> = TICKERS
                .into_iter()
                .filter(|t| {
                    last.split(|c: char| !c.is_alphanumeric())
                        .any(|word| word.eq_ignore_ascii_case(t))
                })
                .collect();
            let tickers = if asked.len() >= 2 {
                asked
            } else {
                TICKERS[..6].to_vec()
            };
            Reply::call(
                &id,
                "desk_run",
                json!({ "sang_loc": { "tickers": tickers, "tieu_chi": "ROE cao, nợ thấp (demo)" } }),
            )
        };
        return used(reply).after(Duration::from_millis(600));
    }
    let task = messages
        .iter()
        .find(|m| m["role"] == "user")
        .map(text_of)
        .unwrap_or_default();
    let ticker = TICKERS.into_iter().find(|t| task.contains(t)).unwrap_or("FPT");
    let worked = messages.iter().any(|m| m["role"] == "tool");
    let reply = if !worked && tool("current_time").is_some() {
        Reply::call(&id, "current_time", json!({}))
    } else if let Some(result) = tool("tra_ket_qua") {
        Reply::call(&id, "tra_ket_qua", fake(&result["parameters"], "", ticker))
    } else {
        Reply::text(&format!(
            "## {ticker}\n{}. {}. (Báo cáo demo, số liệu ngẫu nhiên.)",
            phrase(),
            phrase()
        ))
    };
    // A few seconds of "work", so that the card has something to show.
    used(reply).after(Duration::from_millis(2500 + (random() * 5000.0) as u64))
}

async fn demo() -> ExitCode {
    let model = Mock::start(answer).await;
    let dir = tempfile::tempdir().expect("a temporary folder");
    let (home, work) = (
        Home::new(dir.path().join("data")),
        dir.path().join("viec").join("demo"),
    );
    std::fs::create_dir_all(&work).expect("a folder to work in");
    let text = json!({ "input": ["text"], "output": ["text"] });
    let known = json!({ "id": "demo", "name": "Ultradesk demo", "tool_call": true, "modalities": text, "limit": { "context": 128_000, "output": 8_000 } });
    let catalog = json!({ "demo": { "id": "demo", "name": "Demo (model giả)", "env": [], "npm": "@ai-sdk/openai-compatible", "api": model.url, "models": { "demo": known } } });
    let files = [
        (home.catalog_cache_file(), catalog),
        (
            home.auth_file(),
            json!({ "demo": { "type": "api", "key": "khong-can" } }),
        ),
        (
            home.config_file(),
            json!({ "provider": "demo", "model": "demo", "desk": { "staggerMs": 300 } }),
        ),
    ];
    for (file, value) in files {
        let folder = file.parent().expect("inside the data folder");
        std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(&file, value.to_string()))
            .expect("a writable folder");
    }
    println!("Gõ: ultradesk so sánh FPT, MWG, VNM, HPG, VCB, ACB theo ROE  → enter trên thẻ duyệt.");
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let options = ot_tui::Options {
        resume: None,
        yolo: false,
        install: None,
    };
    opentrading::interface(home, work, false, options).await
}

fn main() -> ExitCode {
    if ot_core::fs::documents::is_helper() {
        return ot_core::fs::documents::serve();
    }
    opentrading::block_on(demo)
}
