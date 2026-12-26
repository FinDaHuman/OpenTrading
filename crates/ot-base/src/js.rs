//! JavaScript's rules where files, hashes or limits depend on them.

use serde_json::{Map, Number, Value};

/// A string's length as JavaScript counts it (UTF-16 units). Every character limit in the app uses it.
pub fn len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// `text.slice(0, max)`. Where JavaScript would keep half of a surrogate pair, the whole character goes.
pub fn head(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &text[..at];
        }
    }
    text
}

/// `text.slice(-max)`, with the same rule for a split pair.
pub fn tail(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices().rev() {
        units += c.len_utf16();
        if units > max {
            return &text[at + c.len_utf8()..];
        }
    }
    text
}

/// `a.localeCompare(b)`: the Unicode collation order, not the byte order (`a < B < ă < c`).
pub fn locale_compare(a: &str, b: &str) -> std::cmp::Ordering {
    use icu_collator::{Collator, CollatorBorrowed, options::CollatorOptions};
    static ROOT: std::sync::LazyLock<Option<CollatorBorrowed<'static>>> =
        std::sync::LazyLock::new(|| Collator::try_new(Default::default(), CollatorOptions::default()).ok());
    ROOT.as_ref().map_or_else(|| a.cmp(b), |c| c.compare(a, b))
}

/// `String(n)`.
pub fn number(n: f64) -> String {
    ryu_js::Buffer::new().format(n).to_string()
}

fn json_number(n: &Number) -> String {
    const SAFE: u64 = 1 << 53;
    match (n.as_i64(), n.as_f64()) {
        (Some(i), _) if i.unsigned_abs() <= SAFE => i.to_string(),
        // JSON.stringify(-0) is "0", and JSON has no infinities.
        (_, Some(0.0)) => "0".into(),
        (_, Some(f)) if f.is_finite() => number(f),
        _ => "null".into(),
    }
}

/// `JSON.stringify(value)`, byte for byte: hashes stored on disk are taken over it.
pub fn stringify(value: &Value) -> String {
    let mut out = String::new();
    write(&mut out, value, None, 0);
    out
}

/// `JSON.stringify(value, null, 2)`, the form of every JSON file in the data folder.
pub fn stringify_pretty(value: &Value) -> String {
    let mut out = String::new();
    write(&mut out, value, Some(2), 0);
    out
}

/// An object's keys as JavaScript lists them: array indexes in ascending order, then the rest as inserted.
fn ordered(map: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let index = |k: &str| {
        k.parse::<u32>()
            .ok()
            .filter(|n| *n != u32::MAX && n.to_string() == k)
    };
    let (mut indexes, rest): (Vec<_>, Vec<_>) = map.iter().partition(|(k, _)| index(k).is_some());
    indexes.sort_by_key(|(k, _)| index(k));
    indexes.extend(rest);
    indexes
}

fn write(out: &mut String, value: &Value, indent: Option<usize>, depth: usize) {
    let newline = |out: &mut String, depth: usize| {
        if let Some(width) = indent {
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', width * depth));
        }
    };
    match value {
        Value::Number(n) => out.push_str(&json_number(n)),
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                write(out, item, indent, depth + 1);
            }
            newline(out, depth);
            out.push(']');
        }
        Value::Object(map) if !map.is_empty() => {
            out.push('{');
            for (i, (key, item)) in ordered(map).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, depth + 1);
                out.push_str(&Value::String(key.clone()).to_string());
                out.push_str(if indent.is_some() { ": " } else { ":" });
                write(out, item, indent, depth + 1);
            }
            newline(out, depth);
            out.push('}');
        }
        // Strings, booleans, null and empty containers: serde_json writes them as JavaScript does.
        other => out.push_str(&other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_as_javascript_prints_them() {
        for (text, want) in [
            ("1.0", "1"),
            ("1e21", "1e+21"),
            ("1e20", "100000000000000000000"),
            ("0.1", "0.1"),
            ("1e-7", "1e-7"),
            ("-0.0", "0"),
            ("9007199254740993", "9007199254740992"),
            ("123456789012", "123456789012"),
        ] {
            let value: Value = serde_json::from_str(text).unwrap();
            assert_eq!(stringify(&value), want, "{text}");
        }
    }

    #[test]
    fn strings_keys_and_empty_containers() {
        let value = json!({ "b": "\u{2028}\u{1}\n\"é", "10": 1, "9": 2, "01": 3, "e": {}, "a": [] });
        assert_eq!(
            stringify(&value),
            "{\"9\":2,\"10\":1,\"b\":\"\u{2028}\\u0001\\n\\\"é\",\"01\":3,\"e\":{},\"a\":[]}"
        );
        assert_eq!(
            stringify_pretty(&json!({ "a": [1, {}], "b": {} })),
            "{\n  \"a\": [\n    1,\n    {}\n  ],\n  \"b\": {}\n}"
        );
    }

    #[test]
    fn lengths_and_cuts_count_utf16_units() {
        assert_eq!(len("Giá📈"), 5);
        assert_eq!(head("a📈b", 2), "a");
        assert_eq!(head("a📈b", 3), "a📈");
        assert_eq!(tail("a📈b", 2), "b");
        assert_eq!(tail("a📈b", 9), "a📈b");
    }

    #[test]
    fn files_of_0_7_0_come_out_byte_for_byte() {
        for file in ["config.json", "auth.json", "mcp-auth.json"] {
            let text = std::fs::read_to_string(ot_golden::path(&format!("home-0.7.0/{file}"))).unwrap();
            let value: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(stringify_pretty(&value) + "\n", text, "{file}");
        }
        for file in [
            "sessions/index.jsonl",
            "sessions/2026/12/20261226-114027-1ro8.jsonl",
        ] {
            let text = std::fs::read_to_string(ot_golden::path(&format!("home-0.7.0/{file}"))).unwrap();
            for line in text.lines().filter(|l| !l.is_empty()) {
                assert_eq!(stringify(&serde_json::from_str(line).unwrap()), line, "{file}");
            }
        }
    }
}
