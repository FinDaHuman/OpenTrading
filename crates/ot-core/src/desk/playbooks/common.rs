//! What the playbooks share.

use crate::desk::engine::Accept;
use crate::desk::{Desk, Size};
use crate::tool_schema;
use crate::tools::input::problems;
use ot_base::js::{self, locale_compare};
use ot_base::re;
use serde_json::{Map, Value};

/// The arguments of `key`, checked against the schema the model was given.
pub fn checked(key: &str, args: &Value) -> Result<Map<String, Value>, String> {
    let schema = &tool_schema!("desk_run")["properties"][key];
    let problems = problems(schema, args);
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    let known = schema["properties"].as_object().into_iter().flat_map(Map::keys);
    let args = known.filter_map(|name| Some((name.clone(), args.get(name)?.clone())));
    Ok(args.collect())
}

/// A ticker as users type it ("fpt", " HPG ").
pub fn ticker(text: &str) -> Option<String> {
    let text = text.trim().to_uppercase();
    re!("^[A-Z0-9]{3,5}$").is_match(&text).then_some(text)
}

const TICKER: &str = "a 3–5 character ticker, e.g. FPT";

/// Makes one argument, or a list of them, tickers.
pub fn to_tickers(name: &str, value: &mut Value) -> Result<(), String> {
    let one = |path: String, value: &mut Value| {
        let text = value
            .as_str()
            .and_then(ticker)
            .ok_or_else(|| format!("{path}: {TICKER}"))?;
        *value = text.into();
        Ok(())
    };
    match value {
        Value::Array(list) => list
            .iter_mut()
            .enumerate()
            .try_for_each(|(i, v)| one(format!("{name}.{i}"), v)),
        value => one(name.to_owned(), value),
    }
}

pub fn text<'a>(args: &'a Value, name: &str) -> &'a str {
    args[name].as_str().unwrap_or_default()
}

/// Strings of a list, each once, in order.
pub fn unique(list: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in list.as_array().into_iter().flatten().filter_map(Value::as_str) {
        if !out.iter().any(|o| o == item) {
            out.push(item.to_owned());
        }
    }
    out
}

/// A scorecard must be about the ticker that was asked for; another's is refused, never relabelled.
pub fn card_for(wanted: &str) -> Accept {
    let wanted = wanted.to_owned();
    Box::new(move |card| {
        let got = card["ticker"].as_str();
        let about = got.and_then(ticker);
        (about.as_deref() != Some(&wanted))
            .then(|| format!("a scorecard for {}, not {wanted}", got.unwrap_or("(empty)")))
    })
}

/// Playbooks treat "unrestricted" as their largest size. Small, medium, large: 0, 1, 2.
pub fn tier(size: Size) -> usize {
    match size {
        Size::Small => 0,
        Size::Medium => 1,
        Size::Large | Size::Unrestricted => 2,
    }
}

/// Keeps the first `max` items and says what was left out.
pub fn cap_list<T: Clone>(
    desk: &Desk,
    items: &[T],
    max: usize,
    what: &str,
    name: impl Fn(&T) -> String,
) -> Vec<T> {
    if items.len() > max {
        let dropped: Vec<String> = items[max..].iter().map(name).collect();
        desk.log(&format!(
            "Quy mô {what}: chỉ xét {max}, bỏ {}: {}",
            dropped.len(),
            dropped.join(", ")
        ));
    }
    items.iter().take(max).cloned().collect()
}

/// "8 mã: FPT, MWG, HPG, … (+5)".
pub fn list_summary(items: &[String], unit: &str) -> String {
    let more = if items.len() > 3 {
        format!(", … (+{})", items.len() - 3)
    } else {
        String::new()
    };
    format!(
        "{} {unit}: {}{more}",
        items.len(),
        items[..items.len().min(3)].join(", ")
    )
}

/// A markdown table; cells are one line each, an empty one is a dash.
pub fn table(header: &[&str], rows: &[Vec<Option<String>>]) -> String {
    let cell = |cell: &Option<String>| match cell.as_deref() {
        None | Some("") => "—".into(),
        Some(text) => re!(r"\s+").replace_all(text, " ").replace('|', "\\|"),
    };
    let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let mut out = vec![
        line(header.iter().map(|h| (*h).to_owned()).collect()),
        line(header.iter().map(|_| "---".into()).collect()),
    ];
    out.extend(rows.iter().map(|row| line(row.iter().map(cell).collect())));
    out.join("\n")
}

/// Rounded to `digits`, halves away from zero.
pub fn rounded(value: f64, digits: usize) -> f64 {
    let exact = format!("{:.40}", value.abs());
    let half = exact.split_once('.').is_some_and(|(_, rest)| {
        rest[digits..].starts_with('5') && rest[digits + 1..].bytes().all(|b| b == b'0')
    });
    let up = if half {
        10f64.powi(-(digits as i32) - 1)
    } else {
        0.0
    };
    format!("{:.digits$}", value + up.copysign(value))
        .parse()
        .unwrap_or(value)
}

/// A number for a table, with a comma.
pub fn num(value: Option<f64>, digits: usize) -> Option<String> {
    let value = value.filter(|v| v.is_finite())?;
    Some(js::number(rounded(value, digits)).replace('.', ","))
}

pub fn by_text(a: &str, b: &str) -> std::cmp::Ordering {
    locale_compare(a, b)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{check_plain, plain};

    #[test]
    fn as_before() {
        let module = "core/desk/playbooks/common";
        check_plain(module, "num", |a| {
            num(
                a[0].as_f64(),
                a.get(1).and_then(Value::as_u64).unwrap_or(2) as usize,
            )
            .into()
        });
        check_plain(module, "listSummary", |a| {
            list_summary(&unique(&a[0]), a[1].as_str().unwrap()).into()
        });
        check_plain(module, "table", |a| {
            let header = unique(&a[0]);
            let cell = |c: &Value| match plain(c) {
                Value::Null => None,
                Value::String(s) => Some(s),
                n => Some(js::stringify(&n)),
            };
            let rows: Vec<Vec<Option<String>>> = a[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_array().unwrap().iter().map(cell).collect())
                .collect();
            table(&header.iter().map(String::as_str).collect::<Vec<_>>(), &rows).into()
        });
        assert_eq!(
            [
                rounded(6.25, 1),
                rounded(-6.25, 1),
                rounded(1.005, 2),
                rounded(6.35, 1)
            ],
            [6.3, -6.3, 1.0, 6.3]
        );
    }
}
