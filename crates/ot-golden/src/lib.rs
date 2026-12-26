//! Reads `tests/golden`: what the TypeScript build (0.7.0) answered. Test support only.

use serde_json::Value;
use std::path::PathBuf;

/// A path inside `tests/golden`.
pub fn path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden")
        .join(rel)
}

/// A JSON file of `tests/golden`. Panics with the path when it is missing or broken.
pub fn json(rel: &str) -> Value {
    let file = path(rel);
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

/// One recorded call: its arguments, and the result or the message it threw.
pub struct Case {
    pub args: Vec<Value>,
    pub outcome: Result<Value, String>,
}

/// The recorded calls of `function` in `module` (`core/loop/figures`). Panics when there are none.
pub fn calls(module: &str, function: &str) -> Vec<Case> {
    let all = json(&format!("calls/{}.json", module.replace('/', "__")));
    let list = all[function]
        .as_array()
        .unwrap_or_else(|| panic!("no recorded calls of {module}.{function}"));
    list.iter()
        .map(|c| Case {
            args: c["args"].as_array().cloned().unwrap_or_default(),
            outcome: match c.get("throws") {
                Some(message) => Err(message.as_str().unwrap_or_default().to_string()),
                None => Ok(c["result"].clone()),
            },
        })
        .collect()
}

/// Whether a recorded value is JavaScript's `undefined`.
pub fn is_undefined(value: &Value) -> bool {
    value.get("$").and_then(Value::as_str) == Some("undefined")
}

/// Run `f` over every recorded call and compare. Reports how many differ and shows the first few.
pub fn check(module: &str, function: &str, f: impl Fn(&[Value]) -> Result<Value, String>) {
    let cases = calls(module, function);
    let total = cases.len();
    let wrong: Vec<String> = cases
        .into_iter()
        .filter_map(|case| {
            let got = f(&case.args);
            (got != case.outcome).then(|| {
                let args = Value::Array(case.args);
                format!("args {args}\n  want {:?}\n  got  {got:?}", case.outcome)
            })
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{module}.{function}: {} of {total} recorded calls differ\n{}",
        wrong.len(),
        wrong.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
    );
}
