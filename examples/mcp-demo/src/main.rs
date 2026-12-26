//! A minimal MCP server over stdio: a template for OpenTrading data servers.
//!
//! ```sh
//! cargo run -p mcp-demo
//! ```
//!
//! Worth copying:
//! - Describe each tool for the model, in Vietnamese if it should answer in Vietnamese.
//! - Mark data lookups `readOnlyHint: true`, so OpenTrading may run them in parallel.
//! - Report failures with `isError: true` and a readable message: the model sees it.
//! - Write nothing to stdout but the protocol's messages, one JSON object per line; logs go to stderr.
//! - `instructions` tell the model how to use the server as a whole. OpenTrading puts them in the system
//!   prompt, up to 2048 characters.
//! - `_meta["anthropic/searchHint"]` adds words that tool search matches on; `_meta["anthropic/alwaysLoad"]:
//!   true` keeps a core tool from being loaded on demand.
//!
//! The protocol is written out here to show how little there is of it. A bigger server is easier with an SDK
//! (`rmcp` in Rust, `mcp` in Python).

use serde_json::{Value, json};
use std::io::{BufRead, Write};

fn text_field(about: &str) -> Value {
    json!({ "type": "string", "description": about })
}

fn tools() -> Value {
    let input = |fields: Value, required: &[&str]| json!({ "type": "object", "properties": fields, "required": required });
    json!([
        {
            "name": "echo",
            "description": "Trả lại nguyên văn đoạn text được gửi vào. Dùng để kiểm tra kết nối.",
            "inputSchema": input(json!({ "text": text_field("Nội dung cần trả lại") }), &["text"]),
            "annotations": { "readOnlyHint": true },
            "_meta": { "anthropic/searchHint": "lap lai van ban | repeat ping" }
        },
        {
            "name": "add",
            "description": "Cộng hai số và trả về kết quả.",
            "inputSchema": input(json!({ "a": { "type": "number" }, "b": { "type": "number" } }), &["a", "b"]),
            "annotations": { "readOnlyHint": true },
            "_meta": { "anthropic/alwaysLoad": true }
        },
        {
            "name": "fail",
            "description": "Luôn báo lỗi. Dùng để kiểm tra cách harness xử lý lỗi từ tool.",
            "inputSchema": input(json!({}), &[]),
            "annotations": { "readOnlyHint": true }
        },
        // It changes something, so no readOnlyHint: OpenTrading asks the user before it runs.
        {
            "name": "ghi_chu",
            "description": "Lưu một ghi chú vào sổ tay demo. Ví dụ về tool ghi: OpenTrading hỏi người dùng trước khi chạy.",
            "inputSchema": input(json!({ "noi_dung": text_field("Nội dung ghi chú") }), &["noi_dung"])
        }
    ])
}

/// What a tool answers, or why it could not: both reach the model.
fn call(name: &str, input: &Value, notes: &mut Vec<String>) -> Result<String, String> {
    let text = |field: &str| input[field].as_str().ok_or(format!("Thiếu {field}."));
    let number = |field: &str| input[field].as_f64().ok_or(format!("Thiếu số {field}."));
    match name {
        "echo" => Ok(text("text")?.to_owned()),
        "add" => Ok((number("a")? + number("b")?).to_string()),
        "fail" => Err("Nguồn dữ liệu demo đang lỗi (cố ý).".into()),
        "ghi_chu" => {
            notes.push(text("noi_dung")?.to_owned());
            Ok(format!("Đã lưu ghi chú #{}.", notes.len()))
        }
        other => Err(format!("Không có tool {other}.")),
    }
}

/// Prompts are ready-made workflows: OpenTrading shows them as commands (`/demo:phan_tich VCB`) and sends the
/// text as the user's message.
fn prompts() -> Value {
    json!([{
        "name": "phan_tich",
        "description": "Phân tích nhanh một mã cổ phiếu",
        "arguments": [
            { "name": "ma", "description": "Mã cổ phiếu, ví dụ VCB", "required": true },
            { "name": "goc_nhin", "description": "Trọng tâm phân tích" }
        ]
    }])
}

fn prompt(input: &Value) -> Value {
    let ticker = input["ma"].as_str().unwrap_or_default().to_uppercase();
    let focus = input["goc_nhin"]
        .as_str()
        .map(|f| format!(", trọng tâm: {f}"))
        .unwrap_or_default();
    let text = format!("Phân tích nhanh mã {ticker}{focus}. Nêu nguồn và thời điểm dữ liệu.");
    json!({ "messages": [{ "role": "user", "content": { "type": "text", "text": text } }] })
}

/// The error is a code of JSON-RPC and a message.
fn answer(method: &str, params: &Value, notes: &mut Vec<String>) -> Result<Value, (i32, String)> {
    let name = params["name"].as_str().unwrap_or_default();
    Ok(match method {
        "initialize" => json!({
            "protocolVersion": params["protocolVersion"],
            "capabilities": { "tools": {}, "prompts": {} },
            "serverInfo": { "name": "opentrading-demo", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "Server demo: echo để thử kết nối, add để cộng số, ghi_chu để lưu ghi chú."
        }),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools() }),
        "tools/call" => {
            let result = call(name, &params["arguments"], notes);
            let failed = result.is_err();
            let text = result.unwrap_or_else(|why| why);
            json!({ "content": [{ "type": "text", "text": text }], "isError": failed })
        }
        "prompts/list" => json!({ "prompts": prompts() }),
        "prompts/get" if name == "phan_tich" => prompt(&params["arguments"]),
        "prompts/get" => return Err((-32602, format!("Không có prompt {name}."))),
        _ => return Err((-32601, format!("Method not found: {method}"))),
    })
}

fn main() -> std::io::Result<()> {
    eprintln!("opentrading-demo MCP server đang chạy (stdio)");
    let (mut notes, mut out) = (Vec::new(), std::io::stdout().lock());
    // The client closes stdin when it is done, and the loop ends.
    for line in std::io::stdin().lock().lines() {
        let Ok(request) = serde_json::from_str::<Value>(&line?) else {
            continue;
        };
        // A notification has no id and gets no answer.
        let Some(id) = request.get("id") else { continue };
        let method = request["method"].as_str().unwrap_or_default();
        let reply = match answer(method, &request["params"], &mut notes) {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}
