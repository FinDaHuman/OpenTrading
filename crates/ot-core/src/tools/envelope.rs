//! What a data server's envelope says about its numbers, for code to act on. `as_of` is left out on
//! purpose: it is when the result was fetched, and a model citing it dates the data wrongly.

use indexmap::IndexMap;
use ot_base::{js, re};
use serde_json::Value;

/// Field name (lower case) → unit, in the server's words.
pub type Units = IndexMap<String, String>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnvelopeFacts {
    pub units: Units,
    pub source: Option<String>,
    /// The newest data point. Sent for some tools only, and may be a cache time instead.
    pub data_time: Option<String>,
}

/// Only short plain text: this goes into a line the harness writes.
fn fact(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    (!text.is_empty() && js::len(text) <= 40 && !text.contains(['\n', '[', ']'])).then(|| text.to_owned())
}

/// The envelope's `units`. Keys hold several fields: `"o, h, l, c": "nghìn đồng/cổ phiếu"`.
pub fn units_of(parsed: &Value) -> Units {
    let mut units = Units::new();
    for (names, unit) in parsed
        .get("units")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let Some(unit) = unit.as_str() else { continue };
        if unit.trim().is_empty() || js::len(unit) > 80 || re!(r#"[\p{Cc}\p{Cf}\[\]"`]"#).is_match(unit) {
            continue;
        }
        for name in names.split(',') {
            units.insert(name.trim().to_lowercase(), unit.to_owned());
        }
    }
    units
}

/// The JSON of a tool result, behind at most a short label (`[ref r3] {…}`).
pub fn parse_result(text: &str) -> Option<Value> {
    let start = text.find(['[', '{'])?;
    if js::len(&text[..start]) > 200 {
        return None;
    }
    serde_json::from_str(&text[start..]).ok()
}

pub fn read_envelope(text: &str) -> Option<EnvelopeFacts> {
    let parsed = parse_result(text).filter(Value::is_object)?;
    Some(EnvelopeFacts {
        units: units_of(&parsed),
        source: fact(&parsed["provenance"]["source"]),
        data_time: fact(&parsed["provenance"]["data_time"]),
    })
}

/// Whether a parsed result holds an array worth charting: ≥3 numbers, or ≥2 objects with a number.
pub fn has_data_array(value: &Value) -> bool {
    fn search(value: &Value, depth: u32) -> bool {
        if depth > 5 {
            return false;
        }
        match value {
            Value::Array(items) => {
                let row = |v: &Value| v.as_object().is_some_and(|o| o.values().any(Value::is_number));
                (items.len() >= 3 && items.iter().all(Value::is_number))
                    || (items.len() >= 2 && items.iter().any(row))
                    || items.iter().take(20).any(|v| search(v, depth + 1))
            }
            Value::Object(o) => o.values().any(|v| search(v, depth + 1)),
            _ => false,
        }
    }
    search(value, 0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain, plain};
    use serde_json::json;

    /// The recorder tags a Map as `{"$":"map","v":[[k,v],…]}`.
    fn map(value: &Value) -> Value {
        value["v"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| (e[0].as_str().unwrap().to_owned(), e[1].clone()))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    #[test]
    fn as_before() {
        for case in calls("core/tools/envelope", "unitsOf") {
            assert_eq!(
                json!(units_of(&plain(&case.args[0]))),
                map(&case.outcome.unwrap())
            );
        }
        for case in calls("core/tools/envelope", "readEnvelope") {
            let got = read_envelope(case.args[0].as_str().unwrap());
            let want = case.outcome.unwrap();
            if ot_golden::is_undefined(&want) {
                assert_eq!(got, None);
                continue;
            }
            let got = got.unwrap();
            assert_eq!(json!(got.units), map(&want["units"]));
            assert_eq!(
                (got.source.as_deref(), got.data_time.as_deref()),
                (want["source"].as_str(), want["dataTime"].as_str())
            );
        }
        check_plain("core/tools/refs", "parseResult", |a| {
            parse_result(a[0].as_str().unwrap()).unwrap_or_default()
        });
        check_plain("core/tools/refs", "hasDataArray", |a| {
            has_data_array(&a[0]).into()
        });
    }
}
