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

/// A character no text uses, standing for half of a surrogate pair (0xD800…0xDFFF) until its other half comes.
const HALVES: u32 = 0xF_0000;

/// The text with every `\\ud83d` that lacks its other half changed to `instead`. JavaScript cuts text by UTF-16
/// units, so what it wrote may hold one, and no Rust parser takes it.
fn repair(text: &str, instead: impl Fn(u32) -> char) -> String {
    let bytes = text.as_bytes();
    let unit = |at: usize| {
        let hex = text
            .get(at + 2..at + 6)
            .filter(|_| bytes[at] == b'\\' && bytes.get(at + 1) == Some(&b'u'))?;
        u32::from_str_radix(hex, 16).ok()
    };
    let (mut out, mut from, mut at) = (String::with_capacity(text.len()), 0, 0);
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        let half = unit(at).filter(|u| (0xD800..0xE000).contains(u));
        let Some(half) = half else {
            // The escaped character too, so that `\\\\ud83d` is not read as an escape.
            at += 2;
            continue;
        };
        let paired = half < 0xDC00
            && at + 6 < bytes.len()
            && unit(at + 6).is_some_and(|u| (0xDC00..0xE000).contains(&u));
        if paired {
            at += 12;
            continue;
        }
        out.push_str(&text[from..at]);
        out.push(instead(half));
        at += 6;
        from = at;
    }
    out.push_str(&text[from..]);
    out
}

/// `serde_json` gives up at 128 levels, `JSON.parse` never does. Each level takes some stack: this many are
/// safe on every thread of ours.
const MAX_DEPTH: usize = 1000;

fn read<T: serde::de::DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    serde_json::from_str(text).or_else(|error| {
        if !error.to_string().starts_with("recursion limit exceeded") || depth(text) > MAX_DEPTH {
            return Err(error);
        }
        let mut deep = serde_json::Deserializer::from_str(text);
        deep.disable_recursion_limit();
        let value = T::deserialize(&mut deep)?;
        deep.end()?;
        Ok(value)
    })
}

/// How deep the brackets outside strings go.
fn depth(text: &str) -> usize {
    let (mut now, mut most, mut quoted, mut escaped) = (0usize, 0, false, false);
    for byte in text.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            b'[' | b'{' if !quoted => {
                now += 1;
                most = most.max(now);
            }
            b']' | b'}' if !quoted => now = now.saturating_sub(1),
            _ => {}
        }
    }
    most
}

/// JSON from outside: a file 0.7.0 wrote, a provider, a server. Half an emoji becomes U+FFFD instead of losing
/// everything around it.
pub fn parse<T: serde::de::DeserializeOwned>(text: &str) -> serde_json::Result<T> {
    read(text).or_else(|error| {
        if !text.contains("\\u") {
            return Err(error);
        }
        read(&repair(text, |_| '\u{fffd}'))
    })
}

pub fn parse_bytes<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    parse(&String::from_utf8_lossy(bytes))
}

/// For a stream, whose pieces may split an emoji: a half stays marked, for [`Joiner`]. True when there is one.
pub fn parse_piece(text: &str) -> serde_json::Result<(Value, bool)> {
    read(text).map(|v| (v, false)).or_else(|error| {
        if !text.contains("\\u") {
            return Err(error);
        }
        let mark = |half: u32| char::from_u32(HALVES + half - 0xD800).unwrap_or('\u{fffd}');
        read(&repair(text, mark)).map(|v| (v, true))
    })
}

/// Puts the halves of [`parse_piece`] together over the pieces of one text.
#[derive(Debug, Default)]
pub struct Joiner(Option<u32>);

impl Joiner {
    pub fn push(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            let half = (c as u32).checked_sub(HALVES).filter(|h| *h < 0x800);
            let first = self.0.take();
            match (first, half) {
                (Some(high), Some(low @ 0x400..)) => {
                    out.extend(char::from_u32(0x1_0000 + (high << 10) + (low - 0x400)))
                }
                (first, half) => {
                    out.extend(first.map(|_| '\u{fffd}'));
                    match half {
                        None => out.push(c),
                        Some(0x400..) => out.push('\u{fffd}'),
                        high => self.0 = high,
                    }
                }
            }
        }
        out
    }

    /// The end of the text: a half still alone.
    pub fn end(&mut self) -> &'static str {
        self.0.take().map_or("", |_| "\u{fffd}")
    }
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
    fn values_far_inside_each_other() {
        let nested = |n: usize| format!("{}\"a]\\\"[\"{}", "[".repeat(n), "]".repeat(n));
        assert!(parse::<Value>(&nested(900)).is_ok());
        assert!(parse::<Value>(&nested(100_000)).is_err());
        assert!(parse::<Value>(&format!("{}x", nested(200))).is_err());
    }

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

    #[test]
    fn half_an_emoji_loses_nothing_else() {
        let read = |text: &str| parse::<Value>(text).unwrap();
        assert_eq!(
            read(r#"{"a":"tăng \ud83d","b":1}"#),
            serde_json::json!({ "a": "tăng \u{fffd}", "b": 1 })
        );
        assert_eq!(
            read(r#"["\udcc8 x","\ud83d\udcc8","\\ud83d","\ud83d\ud83d\udcc8","\ud83dA"]"#),
            serde_json::json!(["\u{fffd} x", "📈", "\\ud83d", "\u{fffd}📈", "\u{fffd}A"])
        );
        assert!(parse::<Value>("{").is_err() && parse::<Value>(r#"{"\ud83d""#).is_err());
        let mut joiner = Joiner::default();
        let mut said = String::new();
        for piece in [
            r#""tang \ud83d""#,
            r#""\udcc8 roi \ud83d""#,
            r#""giảm""#,
            r#""\udcc8""#,
            r#""\ud83d""#,
        ] {
            said += &joiner.push(parse_piece(piece).unwrap().0.as_str().unwrap());
        }
        assert_eq!(said + joiner.end(), "tang 📈 roi \u{fffd}giảm\u{fffd}\u{fffd}");
    }
}
