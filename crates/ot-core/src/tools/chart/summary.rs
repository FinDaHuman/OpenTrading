//! What the model reads after drawing: a few numbers it can quote.

use super::data::{ChartData, period_change};
use ot_llm::retry::group_digits;

const TAIL: &str = " The colour chart is already shown in the TUI: comment on it, do not copy the picture.";

/// A number the Vietnamese way with at most two decimals: 1.234,57.
fn n(v: f64) -> String {
    // Rounded on the digits a person sees, not on the binary value: 1,005 → 1,01.
    let text = format!("{}", v.abs());
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let mut whole: f64 = whole.parse().unwrap_or(0.0);
    let digit = |i: usize| part.as_bytes().get(i).map_or(0, |b| u32::from(b - b'0'));
    let mut cents = digit(0) * 10 + digit(1) + u32::from(digit(2) >= 5);
    if cents == 100 {
        (whole, cents) = (whole + 1.0, 0);
    }
    let sign = if v.is_sign_negative() { "-" } else { "" };
    let part = format!("{cents:02}");
    let part = part.trim_end_matches('0');
    format!(
        "{sign}{}{}{part}",
        group_digits(whole),
        if part.is_empty() { "" } else { "," }
    )
}

fn signed(p: f64) -> String {
    format!("{}{}%", if p >= 0.0 { "+" } else { "" }, n(p))
}

fn change(from: f64, to: f64) -> String {
    period_change(from, to)
        .map(|p| format!(" ({} over the period)", signed(p)))
        .unwrap_or_default()
}

fn span(times: Option<&Vec<String>>) -> String {
    match times.map(Vec::as_slice) {
        Some([first, .., last]) => format!(" {first}→{last}"),
        _ => String::new(),
    }
}

fn compact(v: f64) -> String {
    match v.abs() {
        1e9.. => format!("{}B", n(v / 1e9)),
        1e6.. => format!("{}M", n(v / 1e6)),
        1e3.. => format!("{}K", n(v / 1e3)),
        _ => n(v),
    }
}

fn range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
        (lo.min(v), hi.max(v))
    })
}

pub fn summarize(data: &ChartData, from: Option<&str>) -> String {
    let who = data
        .symbol
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| format!("{s} "))
        .unwrap_or_default();
    let unit = data
        .unit
        .as_deref()
        .filter(|u| !u.is_empty())
        .map(|u| format!(" {u}"))
        .unwrap_or_default();
    let src = from
        .map(|f| format!(" (numbers taken from {f})"))
        .unwrap_or_default();
    let (kind, series, times) = (data.kind.as_str(), data.numbers(), data.times.as_ref());
    let text = match kind {
        "candlestick" => {
            let bars = data.bars.as_deref().unwrap_or_default();
            let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
                return format!("No candles to draw.{src}");
            };
            let (hi, lo) = (
                range(bars.iter().map(|b| b.h)).1,
                range(bars.iter().map(|b| b.l)).0,
            );
            let volumes: Vec<f64> = bars.iter().filter_map(|b| b.v).collect();
            let average = volumes.iter().sum::<f64>() / volumes.len() as f64;
            let volume = if volumes.is_empty() {
                String::new()
            } else {
                format!(", KL TB {}", compact(average))
            };
            format!(
                "Drew candles {who}{} sessions{}{src}: last close {}{unit}{}, high {}, low {}{volume}.",
                bars.len(),
                span(times),
                n(last.c),
                change(first.c, last.c),
                n(hi),
                n(lo)
            )
        }
        "line" | "area" | "sparkline" | "linebox" | "sparkcolumn" | "histogram" | "winloss" => {
            let (Some(first), Some(last)) = (series.first(), series.last()) else {
                return format!("No numbers to draw.{src}");
            };
            let (lo, hi) = range(series.iter().copied());
            format!(
                "Drew {kind} {who}{} points{}{src}: first {}, last {}{unit}{}, low {}, high {}.",
                series.len(),
                span(times),
                n(*first),
                n(*last),
                change(*first, *last),
                n(lo),
                n(hi)
            )
        }
        "bar" | "pie" => {
            let labels = data.labels.as_deref().unwrap_or_default();
            let label = |i: usize| labels.get(i).cloned().unwrap_or_else(|| format!("#{}", i + 1));
            let mut rows: Vec<(usize, f64)> = series.iter().copied().enumerate().collect();
            rows.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            let top: Vec<String> = rows
                .iter()
                .take(5)
                .map(|(i, v)| format!("{} {}{unit}", label(*i), n(*v)))
                .collect();
            format!(
                "Drew {kind} {who}{} items{src}; largest: {}.",
                series.len(),
                top.join(", ")
            )
        }
        "compare" => {
            let change = |values: &[f64]| {
                let ends = values.first().zip(values.last());
                ends.and_then(|(a, b)| period_change(*a, *b))
                    .map_or_else(|| "?".into(), signed)
            };
            let parts: Vec<String> = data
                .named()
                .iter()
                .map(|s| format!("{} {}", s.label, change(&s.values)))
                .collect();
            format!(
                "Drew a % change comparison{}{src}: {}.",
                span(times),
                parts.join(", ")
            )
        }
        "depth" => {
            let count = |side: &Option<Vec<_>>| side.as_ref().map_or(0, Vec::len);
            format!(
                "Drew the order book {who}{} bid levels, {} ask levels{src}.",
                count(&data.bids),
                count(&data.asks)
            )
        }
        "gauge" | "donut" => format!(
            "Drew {kind} {who}{}/{}{unit}{src}.",
            n(data.value.unwrap_or(0.0)),
            n(data.max.unwrap_or(0.0))
        ),
        "waterfall" => {
            let start = data.start.unwrap_or(0.0);
            let end = series.iter().fold(start, |sum, v| sum + v);
            format!(
                "Drew waterfall {who}from {} to {}{unit} over {} steps{src}.",
                n(start),
                n(end),
                series.len()
            )
        }
        "scatter" => format!(
            "Drew scatter {who}{} points{src}.",
            data.points.as_ref().map_or(0, Vec::len)
        ),
        _ => {
            let matrix = data.matrix.as_deref().unwrap_or_default();
            format!(
                "Drew {kind} {who}{}×{}{src}.",
                matrix.len(),
                matrix.first().map_or(0, Vec::len)
            )
        }
    };
    text + TAIL
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;

    #[test]
    fn as_before() {
        check_plain("core/tools/chart/summary", "summarizeChart", |a| {
            summarize(
                &serde_json::from_value(a[0].clone()).unwrap(),
                a.get(1).and_then(|f| f.as_str()),
            )
            .into()
        });
        check_plain("core/tools/chart/data", "periodChange", |a| {
            period_change(a[0].as_f64().unwrap(), a[1].as_f64().unwrap()).into()
        });
        for (v, want) in [
            (1.005, "1,01"),
            (0.999, "1"),
            (-1234.5, "-1.234,5"),
            (12_345_678.0, "12.345.678"),
            (0.004, "0"),
            (1e15, "1.000.000.000.000.000"),
        ] {
            assert_eq!(n(v), want);
        }
    }
}
