//! A turn has no step cap by default, so a model stuck on the same call would spin until the user
//! notices. The same tool with the same input this many times in a row asks the user to go on.

use ot_base::js;
use serde_json::Value;

pub const LOOP_THRESHOLD: u32 = 3;

/// Consecutive identical calls of one tool set (one turn, or one subagent run).
#[derive(Debug, Default)]
pub struct LoopGuard {
    last: Option<String>,
    count: u32,
}

impl LoopGuard {
    /// Count this call; the run length when it is a repeat at or past the threshold.
    pub fn note(&mut self, name: &str, input: &Value) -> Option<u32> {
        let key = call_key(name, Some(input));
        if self.last.as_ref() == Some(&key) {
            self.count += 1;
        } else {
            self.last = Some(key);
            self.count = 1;
        }
        (self.count >= LOOP_THRESHOLD).then_some(self.count)
    }
}

/// One key per tool and input, whatever the order of the input's fields.
pub fn call_key(name: &str, input: Option<&Value>) -> String {
    format!(
        "{name}\0{}",
        input.map_or_else(|| "undefined".into(), stable_json)
    )
}

pub fn stable_json(value: &Value) -> String {
    match value {
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(stable_json).collect::<Vec<_>>().join(",")
        ),
        Value::Object(o) => {
            let mut entries: Vec<_> = o.iter().collect();
            entries.sort_by(|a, b| js::locale_compare(a.0, b.0));
            let fields: Vec<String> = entries
                .into_iter()
                .map(|(k, v)| format!("{}:{}", js::stringify(&Value::from(k.as_str())), stable_json(v)))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        _ => js::stringify(value),
    }
}

/// How the approval prompt describes a call that repeats.
pub fn loop_description(tool: &str, count: u32) -> String {
    format!("Model đã gọi {tool} với cùng tham số {count} lần liên tiếp, có thể đang lặp. Cho chạy tiếp?")
}

/// What the model reads when the user stops the loop.
pub fn loop_denied(tool: &str, count: u32, message: Option<&str>) -> String {
    let base = format!(
        "The user stopped a loop: you called {tool} with the same arguments {count} times in a row. Do not make this call again; try another way or answer with the data you have."
    );
    match message {
        Some(message) => format!("{base} The user's message: {message}"),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn as_before() {
        for case in ot_golden::calls("core/tools/loop-guard", "stableJson") {
            let arg = &case.args[0];
            let got = if ot_golden::is_undefined(arg) {
                "undefined".into()
            } else {
                stable_json(&ot_golden::plain(arg))
            };
            // A member set to undefined was written out; JSON has none.
            if !arg.to_string().contains("\"undefined\"") || ot_golden::is_undefined(arg) {
                assert_eq!(Ok(Value::from(got)), case.outcome);
            }
        }
    }

    #[test]
    fn counts_repeats_in_a_row() {
        let mut guard = LoopGuard::default();
        let (a, same) = (json!({"x":1,"y":2}), json!({"y":2,"x":1}));
        assert_eq!(
            [guard.note("t", &a), guard.note("t", &same), guard.note("t", &a)],
            [None, None, Some(3)]
        );
        assert_eq!([guard.note("t", &json!({})), guard.note("t", &a)], [None, None]);
    }
}
