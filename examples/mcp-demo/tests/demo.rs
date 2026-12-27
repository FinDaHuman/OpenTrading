//! The template answers the way OpenTrading asks.
#![allow(clippy::unwrap_used)]

use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn a_conversation() {
    let mut server = Command::new(env!("CARGO_BIN_EXE_mcp-demo"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = server.stdin.take().unwrap();
    let call = |name: &str, input: Value| ("tools/call", json!({ "name": name, "arguments": input }));
    let asked = [
        ("initialize", json!({ "protocolVersion": "2025-06-18" })),
        ("tools/list", json!({})),
        call("add", json!({ "a": 1.5, "b": 2 })),
        call("fail", json!({})),
        call("ghi_chu", json!({ "noi_dung": "x" })),
        (
            "prompts/get",
            json!({ "name": "phan_tich", "arguments": { "ma": "vcb" } }),
        ),
        ("nope", json!({})),
    ];
    writeln!(
        stdin,
        "{}",
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
    )
    .unwrap();
    for (id, (method, params)) in asked.iter().enumerate() {
        writeln!(
            stdin,
            "{}",
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
        )
        .unwrap();
    }
    drop(stdin);
    let out = String::from_utf8(server.wait_with_output().unwrap().stdout).unwrap();
    let said: Vec<Value> = out.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert!(
        said.iter().enumerate().all(|(i, m)| m["id"] == i) && said.len() == 7,
        "{out}"
    );
    let text = |n: usize| said[n]["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(
        (
            said[0]["result"]["protocolVersion"].as_str(),
            said[1]["result"]["tools"].as_array().unwrap().len()
        ),
        (Some("2025-06-18"), 4)
    );
    assert_eq!((text(2), text(4)), ("3.5", "Đã lưu ghi chú #1."));
    assert!(said[3]["result"]["isError"] == true && said[2]["result"]["isError"] == false);
    assert!(
        said[5]["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("mã VCB")
    );
    assert_eq!(said[6]["error"]["code"], -32601);
}
