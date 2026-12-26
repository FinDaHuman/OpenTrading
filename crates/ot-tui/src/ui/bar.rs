//! Bars of block characters.

use super::theme::{self, fg};
use ratatui::style::Color;
use ratatui::text::Span;

/// Cells per part, summing to `cells`. Every part above zero gets one: 13k of system prompt still shows beside
/// 900k of history.
pub fn allocate(values: &[f64], cells: usize) -> Vec<usize> {
    let total: f64 = values.iter().map(|v| v.max(0.0)).sum();
    if cells == 0 || total <= 0.0 {
        return vec![0; values.len()];
    }
    let exact: Vec<f64> = values.iter().map(|v| v.max(0.0) / total * cells as f64).collect();
    let mut out: Vec<usize> = exact.iter().map(|e| *e as usize).collect();
    let parts = values.iter().filter(|v| **v > 0.0).count();
    if parts <= cells {
        for i in (0..values.len()).filter(|i| values[*i] > 0.0) {
            out[i] = out[i].max(1);
        }
    }
    while out.iter().sum::<usize>() < cells {
        let left = |i: usize| exact[i] - out[i] as f64;
        let best = (0..out.len())
            .rev()
            .max_by(|a, b| left(*a).total_cmp(&left(*b)))
            .unwrap_or(0);
        out[best] += 1;
    }
    while out.iter().sum::<usize>() > cells {
        let widest = (0..out.len()).rev().max_by_key(|i| out[*i]).unwrap_or(0);
        if out[widest] <= 1 {
            break;
        }
        out[widest] -= 1;
    }
    out
}

/// Parts of a whole, each its colour.
pub fn stacked(parts: &[(f64, Color)], cells: usize) -> Vec<Span<'static>> {
    let values: Vec<f64> = parts.iter().map(|p| p.0).collect();
    let bar = |(n, (_, color)): (usize, &(f64, Color))| Span::styled("█".repeat(n), fg(*color));
    allocate(&values, cells)
        .into_iter()
        .zip(parts)
        .filter(|(n, _)| *n > 0)
        .map(bar)
        .collect()
}

pub struct Gauge {
    pub total: f64,
    pub used: f64,
    /// Drawn as a line in its cell.
    pub marker: Option<f64>,
    /// Kept free at the end.
    pub reserve: f64,
    /// Counted, not estimated.
    pub sure: bool,
}

/// The context window: from green to red as it fills.
pub fn gauge(g: &Gauge, cells: usize) -> Vec<Span<'static>> {
    if cells == 0 || g.total <= 0.0 {
        return Vec::new();
    }
    let cell = |n: f64| ((n / g.total * cells as f64).round().max(0.0) as usize).min(cells);
    let used = if g.used > 0.0 { cell(g.used).max(1) } else { 0 };
    let reserve = if g.reserve > 0.0 {
        cells - cell(g.reserve).max(1)
    } else {
        cells
    };
    let marker = g.marker.map(|m| cell(m).min(cells - 1));
    let one = |i: usize| {
        if marker == Some(i) && i >= used {
            Span::styled("│", fg(theme::THAM))
        } else if i < used {
            let color = if g.sure {
                theme::along(&[theme::TANG, theme::THAM, theme::GIAM], i as f64 / cells as f64)
            } else {
                theme::TX2
            };
            Span::styled("█", fg(color))
        } else if i >= reserve {
            Span::styled("▒", fg(theme::TX3))
        } else {
            Span::styled("░", fg(theme::RULE))
        }
    };
    (0..cells).map(one).collect()
}

/// One value against the largest, to an eighth of a cell. Above zero it always shows.
pub fn mini(value: f64, max: f64, cells: usize) -> String {
    if value <= 0.0 || max <= 0.0 || cells == 0 {
        return String::new();
    }
    let eighths = ((value.min(max) / max * cells as f64 * 8.0).round() as usize).max(1);
    let part = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"][eighths % 8];
    "█".repeat(eighths / 8) + part
}

/// Work done, as a line: "━━━━╸────".
pub fn progress(done: f64, total: f64, cells: usize, stops: &[Color]) -> Vec<Span<'static>> {
    let ratio = if total > 0.0 {
        (done / total).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let halves = (ratio * cells as f64 * 2.0).round() as usize;
    let one = |i: usize| {
        let color = theme::along(stops, i as f64 / cells.max(2) as f64);
        match halves.saturating_sub(i * 2) {
            0 => Span::styled("─", fg(theme::RULE)),
            1 => Span::styled("╸", fg(color)),
            _ => Span::styled("━", fg(color)),
        }
    };
    (0..cells).map(one).collect()
}

/// "<1%" for a small part that is not zero.
pub fn percent(value: f64, total: f64) -> String {
    if total <= 0.0 || value <= 0.0 {
        return "0%".into();
    }
    let p = value / total * 100.0;
    if p < 1.0 {
        "<1%".into()
    } else {
        format!("{}%", p.round())
    }
}

/// 41_036 is "41k", 1_000_000 "1M", 950 "950".
pub fn short(n: f64) -> String {
    let one = |v: f64| format!("{v:.1}").trim_end_matches(".0").to_owned();
    if n >= 1e6 {
        one(n / 1e6) + "M"
    } else if n >= 1e4 {
        format!("{}k", (n / 1e3).round())
    } else if n >= 1e3 {
        one(n / 1e3) + "k"
    } else {
        n.round().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn bars() {
        assert_eq!(allocate(&[900.0, 13.0, 0.0, 87.0], 10), [8, 1, 0, 1]);
        assert_eq!(allocate(&[1.0, 1.0, 1.0], 10), [4, 3, 3]);
        assert_eq!(allocate(&[5.0; 6], 3).iter().sum::<usize>(), 3);
        assert_eq!(
            text(&stacked(&[(1.0, theme::TANG), (1.0, theme::GIAM)], 4)),
            "████"
        );
        let g = Gauge {
            total: 100.0,
            used: 1.0,
            marker: Some(70.0),
            reserve: 10.0,
            sure: true,
        };
        assert_eq!(text(&gauge(&g, 10)), "█░░░░░░│░▒");
        assert_eq!(
            (mini(1.0, 1000.0, 4), mini(500.0, 1000.0, 4), mini(1.0, 3.0, 1)),
            ("▏".into(), "██".into(), "▍".into())
        );
        assert_eq!(text(&progress(1.0, 4.0, 6, &theme::BRAND)), "━╸────");
        assert_eq!(
            [0.0, 950.0, 1234.0, 41_036.0, 1e6, 1.27e6].map(short),
            ["0", "950", "1.2k", "41k", "1M", "1.3M"]
        );
        assert_eq!(
            (percent(1.0, 500.0), percent(1.0, 3.0)),
            ("<1%".into(), "33%".into())
        );
    }
}
