//! Reads `tests/golden`: what the TypeScript build (0.7.0) answered. Test support only.

pub mod mcp;
pub mod mock;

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
    // Made-up keys are kept in two parts, or GitHub's scanner takes them for real ones.
    let text = text.replace("‹›", "");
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

/// A recorded value as plain JSON: `undefined` members go, a set becomes a list, an error an object
/// of its fields, a whole float an integer. A bare `undefined` becomes null.
pub fn plain(value: &Value) -> Value {
    match value {
        Value::Object(o) => match o.get("$").and_then(Value::as_str) {
            Some("undefined") => Value::Null,
            Some("set") => plain(&o["v"]),
            Some("error") => {
                let mut out = o.get("own").map(plain).unwrap_or_default();
                if let Some(out) = out.as_object_mut() {
                    for key in ["name", "message"] {
                        if let Some(v) = o.get(key) {
                            out.entry(key).or_insert_with(|| v.clone());
                        }
                    }
                }
                out
            }
            _ => o
                .iter()
                .filter(|(_, v)| !is_undefined(v))
                .map(|(k, v)| (k.clone(), plain(v)))
                .collect(),
        },
        Value::Array(a) => a.iter().map(plain).collect(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 9e15 => Value::from(f as i64),
            _ => value.clone(),
        },
        _ => value.clone(),
    }
}

/// Like [`check`], over [`plain`] values on both sides.
pub fn check_plain(module: &str, function: &str, f: impl Fn(&[Value]) -> Value) {
    let cases = calls(module, function);
    let total = cases.len();
    let mut wrong = Vec::new();
    for case in cases {
        let args: Vec<Value> = case.args.iter().map(plain).collect();
        // A thrown error is compared as `{"throws": message}`.
        let want = match case.outcome {
            Ok(value) => plain(&value),
            Err(message) => serde_json::json!({ "throws": message }),
        };
        let got = plain(&f(&args));
        if got != want {
            wrong.push(difference(&Value::Array(args), &want, &got));
        }
    }
    assert!(
        wrong.is_empty(),
        "{module}.{function}: {} of {total} recorded calls differ\n{}",
        wrong.len(),
        wrong.iter().take(5).cloned().collect::<Vec<_>>().join("\n")
    );
}

/// The values around the first place they differ: whole prompts are too long to read twice.
fn difference(args: &Value, want: &Value, got: &Value) -> String {
    let (want, got) = (want.to_string(), got.to_string());
    let same = want.chars().zip(got.chars()).take_while(|(a, b)| a == b).count();
    let around = |text: &str| {
        text.chars()
            .skip(same.saturating_sub(60))
            .take(300)
            .collect::<String>()
    };
    let args: String = args.to_string().chars().take(400).collect();
    format!("args {args}\n  want …{}\n  got  …{}", around(&want), around(&got))
}
