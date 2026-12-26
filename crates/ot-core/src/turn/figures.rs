//! Figures of an answer and the numbers of what the harness fetched: the eval scorer, the stop gate and the
//! per-turn measure all read them the same way.

use indexmap::IndexSet;
use ot_base::{look, re};
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

/// A set of numbers, in the order they were read.
#[derive(Clone, Debug, Default)]
pub struct Numbers(IndexSet<u64>);

impl Numbers {
    pub fn insert(&mut self, n: f64) {
        // `+ 0.0` makes -0 the same number as 0.
        self.0.insert((n + 0.0).to_bits());
    }

    pub fn contains(&self, n: f64) -> bool {
        self.0.contains(&(n + 0.0).to_bits())
    }

    pub fn iter(&self) -> impl Iterator<Item = f64> {
        self.0.iter().map(|bits| f64::from_bits(*bits))
    }
}

impl FromIterator<f64> for Numbers {
    fn from_iter<T: IntoIterator<Item = f64>>(iter: T) -> Self {
        let mut out = Self::default();
        out.extend(iter);
        out
    }
}

impl Extend<f64> for Numbers {
    fn extend<T: IntoIterator<Item = f64>>(&mut self, iter: T) {
        iter.into_iter().for_each(|n| self.insert(n));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Percent,
    Dong,
    /// Tỷ: billion. "nghìn tỷ" is read in tỷ.
    Billion,
    Million,
    Thousand,
    Times,
}

impl Unit {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Percent => "%",
            Self::Dong => "đ",
            Self::Billion => "tỷ",
            Self::Million => "triệu",
            Self::Thousand => "nghìn",
            Self::Times => "lần",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    /// As written.
    pub text: String,
    /// Every value it can mean: "16.800" is 16800 in Vietnamese and 16.8 in JSON.
    pub values: Vec<f64>,
    /// Decimals of each reading, in `values` order: "57.000" read as 57 was written to 3 places.
    pub decimals: Vec<i32>,
    /// What the written number was multiplied by to get `values` ("nghìn tỷ" is read in tỷ: 1000).
    pub scale: f64,
    pub unit: Option<Unit>,
    /// Marked as the model's own arithmetic.
    pub derived: bool,
    /// The line it stands on: a label can ask for the figure of one row.
    pub line: String,
}

/// Marked as computed. "tính từ đầu năm" means "since": a period, not arithmetic.
pub fn is_derived(line: &str) -> bool {
    look!(concat!(
        r"(?i)(?<![\p{L}\p{N}])(tự tính|tính từ(?!\s+(đầu|đáy|đỉnh|cuối|ngày|năm|tháng|quý|phiên|lúc|khi|thời",
        r"|[0-9]{1,2}/)))(?![\p{L}\p{N}])"
    ))
    .is_match(line)
}

fn parse(text: &str) -> f64 {
    text.parse().unwrap_or(f64::NAN)
}

/// Every value `token` can mean, each with the decimals it was written to.
fn readings(token: &str) -> (Vec<f64>, Vec<i32>) {
    let groups: Vec<&str> = token.split(['.', ',']).collect();
    let Some((tail, head)) = groups.split_last().filter(|(_, head)| !head.is_empty()) else {
        return (vec![parse(token)], vec![0]);
    };
    let decimal = parse(&format!("{}.{tail}", head.concat()));
    let places = tail.len() as i32;
    if groups[1..].iter().all(|g| g.len() == 3) {
        (vec![parse(&groups.concat()), decimal], vec![0, places])
    } else {
        (vec![decimal], vec![places])
    }
}

pub fn answer_figures(text: &str) -> Vec<Figure> {
    let dates = look!(concat!(
        r"(?<![0-9.,/-])[0-9]{1,2}[/.-][0-9]{1,2}[/.-][0-9]{2,4}(?![0-9/-])",
        r"|(?<![0-9.,/])[0-9]{1,2}/[0-9]{4}(?![0-9])|(?<![0-9.,:])[0-9]{1,2}:[0-9]{2}(?![0-9:])"
    ));
    let periods = re!(concat!(
        r"(?i)(?-u:\b)[QH][0-9](?:/[0-9]{2,4})?(?-u:\b)",
        r"|(?-u:\b)(?:quý|năm|tháng|phiên|ngày)\s+[0-9]+"
    ));
    // A number and its unit. "2,49T" is a trillion dong as finance writers shorten it: only right after a
    // decimal number and before no letter, digit or "+" ("T+2", "T3" are not).
    let figure = look!(concat!(
        r"(?<![\p{L}0-9.,])(?:([0-9]{1,3}(?:[.,][0-9]{3})+(?![0-9])(?:[.,][0-9]+)?|[0-9]+[.,][0-9]+)(T)(?![\p{L}\p{N}+])",
        r"|([0-9]{1,3}(?:[.,][0-9]{3})+(?![0-9])(?:[.,][0-9]+)?|[0-9]+[.,][0-9]+|[0-9]+)",
        r"(?:\s*(%|đồng|đ(?!\p{L})|nghìn tỷ|tỷ|triệu|nghìn|lần))?)"
    ));
    let mut figures = Vec::new();
    let text: String = text.nfc().collect();
    for line in text.split('\n') {
        let derived = is_derived(line);
        let plain = dates.replace_all(line, " ");
        let plain = periods.replace_all(&plain, " ");
        for m in figure.captures_iter(&plain) {
            let Some(token) = m.get(1).or(m.get(3)).map(|m| m.as_str()) else {
                continue;
            };
            let written = if m.get(2).is_some() {
                Some("nghìn tỷ")
            } else {
                m.get(4).map(|m| m.as_str())
            };
            // A whole number with no unit is usually a count or a heading, not market data.
            if written.is_none() && !token.contains(['.', ',']) {
                continue;
            }
            let (mut values, decimals) = readings(token);
            let scale = if written == Some("nghìn tỷ") {
                1000.0
            } else {
                1.0
            };
            values.iter_mut().for_each(|v| *v *= scale);
            let unit = written.map(|w| match w {
                "%" => Unit::Percent,
                "đồng" | "đ" => Unit::Dong,
                "triệu" => Unit::Million,
                "nghìn" => Unit::Thousand,
                "lần" => Unit::Times,
                _ => Unit::Billion,
            });
            let text = m.get(0).map_or("", |m| m.as_str()).trim().to_owned();
            figures.push(Figure {
                text,
                values,
                decimals,
                scale,
                unit,
                derived,
                line: line.to_owned(),
            });
        }
    }
    figures
}

fn json_numbers(text: &str, out: &mut Numbers) {
    // JavaScript's `\d` and `\b` are ASCII.
    let number = re!(r"-?[0-9]+(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?");
    out.extend(number.find_iter(text).map(|m| parse(m.as_str())));
}

/// Numbers of plain text, also as a Vietnamese page writes them: 1.234,5 and 24,1. A subagent's report
/// also groups with commas ("90,300đ"): both readings are kept, as for an answer.
fn scan(text: &str, out: &mut Numbers) {
    json_numbers(text, out);
    let vietnamese = look!(concat!(
        r"[0-9]{1,3}(?:\.[0-9]{3})+(?![0-9])(?:,[0-9]+)?|[0-9]{1,3}(?:,[0-9]{3})+(?![0-9])(?:\.[0-9]+)?",
        r"|[0-9]+,[0-9]{1,2}(?![0-9])|(?<![0-9.,])[0-9]{1,3},[0-9]{4,}(?![0-9.,])"
    ));
    for token in vietnamese.find_iter(text) {
        out.extend(readings(token).0);
    }
}

fn walk(value: &Value, out: &mut Numbers) {
    match value {
        Value::Number(n) => out.extend(n.as_f64()),
        // A number in words counts too: a message's text, a note in a result.
        Value::String(text) => scan(text, out),
        Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
        Value::Object(o) => o.values().for_each(|v| walk(v, out)),
        _ => {}
    }
}

/// The numbers of a tool result. JSON is read as JSON, so `[64.27,64.5]` stays two numbers.
pub fn source_numbers(text: &str) -> Numbers {
    let mut out = Numbers::default();
    // The source line goes first: before it, a one-line "[ref r2] {…}" reads as a notice line too.
    let body = re!(r"\n\[(?:Source|Nguồn): [^\n]*\]\s*$").replace(text, "");
    // Notice lines the harness puts before a result: `[Partial data] …`.
    let notices = look!(r"^(?:\[[^\]\n]*\p{L}[^\n]*\n)+(?=\[ref |[\[{])");
    let body = notices
        .captures(&body)
        .and_then(|m| m.get(0))
        .map_or(&*body, |m| &body[m.end()..]);
    let body = re!(r"^\[ref r[0-9]+\]\s*").replace(body, "");
    if let Ok(parsed) = serde_json::from_str::<Value>(&body) {
        walk(&parsed, &mut out);
        return out;
    }
    if !body.trim_start().starts_with(['[', '{']) {
        scan(&body, &mut out);
        return out;
    }
    // A capped result does not parse. It is still JSON text, where "64.27,64.5" is two numbers; its string
    // values are still text, though. The last string may be cut before its closing quote.
    json_numbers(&body, &mut out);
    for m in re!(r#"(?s)"((?:[^"\\]|\\.)*)(?:"|$)"#).captures_iter(&body) {
        scan(&m[1], &mut out);
    }
    out
}

/// Stated figures found in none of `numbers`: what a turn could not have read anywhere.
pub fn ungrounded_figures(text: &str, numbers: &Numbers) -> Vec<String> {
    answer_figures(text)
        .into_iter()
        .filter(|f| !f.derived && !traces_to(f, numbers))
        .map(|f| f.text)
        .collect()
}

/// A tool may give a ratio or thousands where the answer writes a percent or dong.
const SCALES: [f64; 9] = [1.0, 100.0, 0.01, 1e3, 1e-3, 1e6, 1e-6, 1e9, 1e-9];

/// Whether `value` is one of `numbers` at one of `scales`, within `near`.
pub fn value_traces_to(value: f64, near: f64, numbers: &Numbers, scales: &[f64]) -> bool {
    // "giảm 3,2%" writes the sign in words.
    numbers
        .iter()
        .any(|n| scales.iter().any(|scale| (n.abs() * scale - value).abs() <= near))
}

/// Whether `figure` is one of `numbers` at a common scale, rounded as the answer writes it.
pub fn traces_to(figure: &Figure, numbers: &Numbers) -> bool {
    figure.values.iter().enumerate().any(|(i, value)| {
        let decimals = figure.decimals.get(i).copied().unwrap_or(0);
        value_traces_to(
            *value,
            0.5 * 10f64.powi(-decimals) * figure.scale + 1e-9,
            numbers,
            &SCALES,
        )
    })
}

/// Every plain value a figure can mean, with its unit applied: "2,5 tỷ" is 2.5e9.
pub fn plain_values(figure: &Figure) -> Vec<f64> {
    let unit = match figure.unit {
        Some(Unit::Billion) => 1e9,
        Some(Unit::Million) => 1e6,
        Some(Unit::Thousand) => 1e3,
        _ => 1.0,
    };
    figure.values.iter().map(|v| v * unit).collect()
}

/// The prices of a result whose `units` say they are in thousand dong.
pub fn thousand_dong_prices(text: &str) -> Numbers {
    let mut out = Numbers::default();
    let body = re!(r"^\[ref r[0-9]+\]\s*").replace(text, "");
    let Ok(parsed) = serde_json::from_str::<Value>(&body) else {
        return out;
    };
    let fields: Vec<&str> = parsed["units"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, unit)| unit.as_str().is_some_and(|u| u.starts_with("nghìn đồng")))
        .flat_map(|(names, _)| names.split(',').map(str::trim))
        .collect();
    fn visit(value: &Value, fields: &[&str], out: &mut Numbers) {
        match value {
            Value::Array(items) => items.iter().for_each(|v| visit(v, fields, out)),
            Value::Object(o) => {
                for (key, item) in o {
                    match item.as_f64() {
                        Some(n) if fields.contains(&key.as_str()) => out.insert(n),
                        _ => visit(item, fields, out),
                    }
                }
            }
            _ => {}
        }
    }
    visit(&parsed["data"], &fields, &mut out);
    out
}

/// Prices copied in thousand dong and written as dong: "62,2 đ" for 62,200 đ, the 1000× error a scale
/// check cannot see, because both readings match.
pub fn wrong_dong<'a>(figures: &'a [Figure], prices: &Numbers) -> Vec<&'a Figure> {
    // The first reading is how a Vietnamese answer means it: "62.200 đ" is not 62.2.
    figures
        .iter()
        .filter(|f| f.unit == Some(Unit::Dong) && f.values[0] < 1000.0 && prices.contains(f.values[0]))
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    fn numbers(v: &Value) -> Numbers {
        v.as_array().unwrap().iter().filter_map(Value::as_f64).collect()
    }

    fn to_json(f: &Figure) -> Value {
        let mut out = json!({ "text": f.text, "values": f.values, "decimals": f.decimals, "scale": f.scale,
            "derived": f.derived, "line": f.line });
        if let Some(unit) = f.unit {
            out["unit"] = unit.as_str().into();
        }
        out
    }

    fn figure(v: &Value) -> Figure {
        let units = [
            Unit::Percent,
            Unit::Dong,
            Unit::Billion,
            Unit::Million,
            Unit::Thousand,
            Unit::Times,
        ];
        Figure {
            text: v["text"].as_str().unwrap_or_default().into(),
            values: v["values"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_f64)
                .collect(),
            decimals: v["decimals"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n.as_i64().unwrap() as i32)
                .collect(),
            scale: v["scale"].as_f64().unwrap_or(1.0),
            unit: units.into_iter().find(|u| v["unit"] == u.as_str()),
            derived: v["derived"] == true,
            line: v["line"].as_str().unwrap_or_default().into(),
        }
    }

    #[test]
    fn as_before() {
        let module = "core/loop/figures";
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        check_plain(module, "answerFigures", |a| {
            answer_figures(&text(&a[0])).iter().map(to_json).collect()
        });
        check_plain(module, "plainValues", |a| json!(plain_values(&figure(&a[0]))));
        check_plain(module, "sourceNumbers", |a| {
            json!(source_numbers(&text(&a[0])).iter().collect::<Vec<_>>())
        });
        check_plain(module, "thousandDongPrices", |a| {
            json!(thousand_dong_prices(&text(&a[0])).iter().collect::<Vec<_>>())
        });
        check_plain(module, "tracesTo", |a| {
            traces_to(&figure(&a[0]), &numbers(&a[1])).into()
        });
        check_plain(module, "ungroundedFigures", |a| {
            json!(ungrounded_figures(&text(&a[0]), &numbers(&a[1])))
        });
        check_plain(module, "valueTracesTo", |a| {
            let scales: Vec<f64> = a
                .get(3)
                .and_then(Value::as_array)
                .map_or(SCALES.to_vec(), |s| s.iter().filter_map(Value::as_f64).collect());
            value_traces_to(
                a[0].as_f64().unwrap(),
                a[1].as_f64().unwrap(),
                &numbers(&a[2]),
                &scales,
            )
            .into()
        });
        check_plain(module, "wrongDong", |a| {
            let figures: Vec<Figure> = a[0].as_array().unwrap().iter().map(figure).collect();
            wrong_dong(&figures, &numbers(&a[1]))
                .into_iter()
                .map(to_json)
                .collect()
        });
    }
}
