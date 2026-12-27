//! Units as the data server publishes them: "nghìn đồng/cổ phiếu (64,27 = 64.270 đ)", "đồng", "điểm", "%". A
//! bracketed note is dropped, "A/B" divides, "A*B" or "A·B" multiplies, a leading magnitude word scales. A
//! unit is a number of base units plus the dimensions it carries (`{đồng: 1, cổ phiếu: -1}` for a price).

use ot_base::{js, re};
use std::collections::BTreeMap;
use unicode_normalization::UnicodeNormalization;

type Dims = BTreeMap<String, i32>;

const SHARE: &str = "cổ phiếu";

#[derive(Clone, Debug, PartialEq)]
struct Unit {
    /// Base units per one of this unit: 1 tỷ đồng = 1e9 đồng.
    factor: f64,
    dims: Dims,
}

/// Longest first, so "nghìn tỷ" is not read as "nghìn".
const MAGNITUDES: [(&str, f64); 12] = [
    ("nghìn tỷ", 1e12),
    ("ngàn tỷ", 1e12),
    ("triệu tỷ", 1e15),
    ("nghìn", 1e3),
    ("ngàn", 1e3),
    ("triệu", 1e6),
    ("tỷ", 1e9),
    ("tỉ", 1e9),
    ("trăm", 1e2),
    ("k", 1e3),
    ("m", 1e6),
    ("bn", 1e9),
];

/// Names of one base unit, all read as the first.
const BASES: [&[&str]; 8] = [
    &["đồng", "đ", "₫", "vnd", "vnđ", "dong"],
    &[SHARE, "cp", "cổ", "share", "shares"],
    &["điểm", "point", "points", "pt", "pts"],
    &["usd", "$", "đô", "đô la"],
    &["ngày", "day", "days"],
    &["năm", "year", "years"],
    &["quý", "quarter", "quarters"],
    &["tháng", "month", "months"],
];

fn normal(text: &str) -> String {
    let text = text.nfc().collect::<String>().to_lowercase();
    re!(r"\s+").replace_all(&text, " ").trim().to_owned()
}

/// Plain numbers: "lần" is a multiple (P/E 12 lần), "%" is a hundredth.
fn plain_number(text: &str) -> Option<f64> {
    Some(match text {
        "" | "lần" | "tỷ lệ" | "tỉ lệ" | "dimensionless" | "unitless" | "ratio" | "fraction" | "x" => {
            1.0
        }
        "%" | "điểm %" | "điểm phần trăm" | "phần trăm" => 0.01,
        "bps" => 0.0001,
        _ => return None,
    })
}

/// One factor of a unit: "tỷ đồng", "cổ phiếu", "%".
fn term(raw: &str) -> Unit {
    let text = normal(raw);
    let text = match text.as_str() {
        "vndbn" | "billion vnd" => "tỷ đồng",
        "vndmn" | "million vnd" => "triệu đồng",
        "vndk" | "kvnd" | "kđ" => "nghìn đồng",
        other => other,
    };
    let number = |factor| Unit {
        factor,
        dims: Dims::new(),
    };
    if let Some(factor) = plain_number(text) {
        return number(factor);
    }
    for (word, scale) in MAGNITUDES {
        match text.strip_prefix(word) {
            Some("") => return number(scale),
            Some(rest) if rest.starts_with(' ') => {
                let rest = term(rest);
                return Unit {
                    factor: rest.factor * scale,
                    dims: rest.dims,
                };
            }
            _ => {}
        }
    }
    // A unit not known here still has to match itself: "lượt", "hợp đồng".
    let base = BASES
        .iter()
        .find(|names| names.contains(&text))
        .map_or(text, |names| names[0]);
    Unit {
        factor: 1.0,
        dims: Dims::from([(base.to_owned(), 1)]),
    }
}

impl Unit {
    fn parse(raw: &str) -> Self {
        let text = re!(r"\([^)]*\)").replace_all(raw, " ");
        let mut unit = Self {
            factor: 1.0,
            dims: Dims::new(),
        };
        for (i, part) in text.trim().split('/').enumerate() {
            let sign = if i == 0 { 1 } else { -1 };
            let factors: Vec<&str> = if i == 0 {
                part.split(['*', '·', '×']).collect()
            } else {
                vec![part]
            };
            for term in factors.into_iter().map(term) {
                unit.factor *= term.factor.powi(sign);
                for (name, power) in term.dims {
                    *unit.dims.entry(name).or_default() += sign * power;
                }
            }
        }
        unit.dims.retain(|_, power| *power != 0);
        unit
    }

    fn without_shares(&self) -> Dims {
        self.dims
            .iter()
            .filter(|(name, _)| *name != SHARE)
            .map(|(n, p)| (n.clone(), *p))
            .collect()
    }
}

/// A magnitude word alone ("k", "nghìn", "tỷ"): a scale with no unit.
fn is_magnitude(raw: &str) -> bool {
    let text = normal(raw);
    MAGNITUDES.iter().any(|(word, _)| *word == text)
}

/// The same quantity in other words: "nghìn đ" for "nghìn đồng/cổ phiếu" (a price), "cp" for "cổ phiếu".
pub fn same_unit(a: &str, b: &str) -> bool {
    let (x, y) = (Unit::parse(a), Unit::parse(b));
    if (x.factor / y.factor - 1.0).abs() > 1e-9 {
        return false;
    }
    // A bare magnitude names the scale only. Dropping "/cổ phiếu" must leave a real unit: "lần" is not a share
    // count.
    let bare = x.without_shares();
    is_magnitude(a) || x.dims == y.dims || (!bare.is_empty() && bare == y.without_shares())
}

/// Longest unit a chart shows.
const MAX_CHART_UNIT: usize = 10;

/// A server's unit short enough for a chart's title: "nghìn đồng/cổ phiếu (…)" → "nghìn đ", "cổ phiếu" → "cp".
/// None when it holds several units or stays too long: no unit is better than a cut one.
pub fn short_unit(raw: &str) -> Option<String> {
    if raw.contains(';') {
        return None;
    }
    let text = re!(r"\([^)]*\)").replace_all(raw, " ").nfc().collect::<String>();
    let text = re!(r"\s+").replace_all(&text, " ");
    // Matched without case, shown with the server's capitals.
    let text = re!(r"(?i)\s*/\s*cổ phiếu$").replace(text.trim(), "");
    let text = re!("(?i)cổ phiếu").replace_all(&text, "cp");
    let text = ot_base::look!(r"(?i)(^|[\s/])đồng(?=[\s/]|$)").replace_all(&text, "${1}đ");
    let text = text.trim();
    (!text.is_empty() && js::len(text) <= MAX_CHART_UNIT).then(|| text.to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::{calls, check_plain};
    use serde_json::json;

    #[test]
    fn as_before() {
        let module = "core/tools/units";
        check_plain(module, "isMagnitude", |a| {
            is_magnitude(a[0].as_str().unwrap()).into()
        });
        check_plain(module, "shortUnit", |a| short_unit(a[0].as_str().unwrap()).into());
        for case in calls(module, "parseUnit") {
            let unit = Unit::parse(case.args[0].as_str().unwrap_or_default());
            let want = case.outcome.unwrap();
            assert!(
                (unit.factor / want["factor"].as_f64().unwrap() - 1.0).abs() < 1e-12,
                "{want}"
            );
            assert_eq!(
                ot_golden::plain(&json!(unit.dims)),
                ot_golden::plain(&want["dims"])
            );
        }
        assert!(
            same_unit("nghìn ₫", "nghìn đồng/cổ phiếu")
                && same_unit("k", "nghìn đồng/cổ phiếu")
                && same_unit("pts", "điểm")
        );
        assert!(
            !same_unit("đ", "nghìn đồng/cổ phiếu")
                && !same_unit("%", "nghìn đồng")
                && !same_unit("lần", SHARE)
        );
    }
}
