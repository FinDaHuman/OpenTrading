//! Charts of `chart_render`, drawn in the price board's colours: green up, red down, as every Vietnamese
//! board shows them. Series of different tickers take other colours, or two of them would read as "one up,
//! one down".

use super::bar::allocate;
use super::markdown::direction;
use super::text::{pad, pad_left, truncate, width};
use super::theme::{self, bold, fg, mix};
use ot_core::tools::chart::{Bar, ChartData, period_change};
use ratatui::style::Color;
use ratatui::text::{Line, Span};

/// Rows of a legend or a list; the rest is summed into one.
const MAX_ROWS: usize = 12;
/// Cells of the price scale at the left.
const SCALE: usize = 9;

/// "1.234,5": as Vietnamese writes it, no more than `digits` after the comma.
fn number(v: f64, digits: i32) -> String {
    let scale = 10f64.powi(digits);
    let plain = ot_base::js::number((v * scale).round() / scale);
    let (whole, rest) = plain
        .split_once('.')
        .map_or((plain.as_str(), ""), |(w, r)| (w, r));
    let (sign, figures) = whole.strip_prefix('-').map_or(("", whole), |f| ("-", f));
    let grouped = if figures.len() > 3 && figures.bytes().all(|b| b.is_ascii_digit()) {
        let first = (figures.len() - 1) % 3 + 1;
        let mut out = figures[..first].to_owned();
        for at in (first..figures.len()).step_by(3) {
            out += &format!(".{}", &figures[at..at + 3]);
        }
        out
    } else {
        figures.to_owned()
    };
    let rest = if rest.is_empty() {
        String::new()
    } else {
        format!(",{rest}")
    };
    format!("{sign}{grouped}{rest}")
}

/// Always with so many figures after the comma: prices under each other.
pub fn fixed(v: f64, digits: usize) -> String {
    let text = format!("{v:.digits$}");
    let (whole, rest) = text.split_once('.').unwrap_or((&text, ""));
    let whole = number(whole.parse().unwrap_or(0.0), 0);
    let whole = if v < 0.0 && !whole.starts_with('-') {
        format!("-{whole}")
    } else {
        whole
    };
    if rest.is_empty() {
        whole
    } else {
        format!("{whole},{rest}")
    }
}

pub fn signed(v: f64, digits: usize) -> String {
    format!("{}{}", if v >= 0.0 { "+" } else { "" }, fixed(v, digits))
}

fn compact(v: f64) -> String {
    let size = v.abs();
    if size >= 1e9 {
        format!("{} tỷ", number(v / 1e9, 2))
    } else if size >= 1e6 {
        format!("{} tr", number(v / 1e6, 1))
    } else {
        number(v, if size >= 1e4 { 0 } else { 2 })
    }
}

/// Values a terminal cannot place are left out before anything is measured.
fn range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    let (lo, hi) = values
        .filter(|v| v.is_finite())
        .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if lo > hi { (0.0, 1.0) } else { (lo, hi) }
}

/// Room above and below, more above, as trading charts leave it.
fn padded((lo, hi): (f64, f64)) -> (f64, f64) {
    let span = if hi > lo {
        hi - lo
    } else {
        hi.abs().max(1.0) * 0.02
    };
    (lo - 0.08 * span, hi + 0.12 * span)
}

#[derive(Clone)]
struct Cell {
    ch: char,
    fg: Color,
    bg: Option<Color>,
}

struct Plot {
    width: usize,
    rows: Vec<Vec<Cell>>,
    lo: f64,
    hi: f64,
}

impl Plot {
    fn new(width: usize, height: usize, (lo, hi): (f64, f64)) -> Self {
        let empty = Cell {
            ch: ' ',
            fg: theme::RULE,
            bg: None,
        };
        let mut plot = Self {
            width,
            rows: vec![vec![empty; width]; height],
            lo,
            hi,
        };
        for row in plot.ticks() {
            for cell in &mut plot.rows[row] {
                (cell.ch, cell.fg) = ('─', mix(theme::PANEL, theme::RULE, 0.7));
            }
        }
        plot
    }

    fn height(&self) -> usize {
        self.rows.len()
    }

    /// Rows with a value on the scale.
    fn ticks(&self) -> Vec<usize> {
        let (last, count) = (self.height() - 1, (self.height() / 4).clamp(1, 4));
        (0..=count).map(|i| i * last / count).collect()
    }

    /// 0 at the top to 1 at the bottom.
    fn at(&self, value: f64) -> f64 {
        ((self.hi - value) / (self.hi - self.lo)).clamp(0.0, 1.0)
    }

    fn put(&mut self, x: usize, y: usize, ch: char, color: Color) {
        if let Some(cell) = self.rows.get_mut(y).and_then(|r| r.get_mut(x)) {
            (cell.ch, cell.fg) = (ch, color);
        }
    }

    /// Words on what is empty but for the grid; none when they would cover something.
    fn note(&mut self, x: usize, y: usize, text: &str, color: Color) -> bool {
        let letters: Vec<char> = text.chars().collect();
        let Some(cells) = self.rows.get_mut(y).and_then(|r| r.get_mut(x..x + letters.len())) else {
            return false;
        };
        if cells.iter().any(|c| !matches!(c.ch, ' ' | '─' | '╌')) {
            return false;
        }
        for (cell, ch) in cells.iter_mut().zip(letters) {
            (cell.ch, cell.fg) = (ch, color);
        }
        true
    }

    /// A line in braille dots, joined between its points. A shorter series keeps to the right, so that the
    /// newest points stand under each other. Returns the row of the line in every column.
    fn line(&mut self, values: &[f64], longest: usize, color: Color) -> Vec<Option<usize>> {
        let (dots_x, dots_y) = (self.width * 2, self.height() * 4);
        let place = |i: usize| {
            let from_end = (values.len() - 1 - i) as f64;
            let x = (dots_x - 1) as f64 * (1.0 - from_end / (longest.max(2) - 1) as f64);
            (x, self.at(values[i]) * (dots_y - 1) as f64)
        };
        let mut dots = vec![0u8; self.width * self.height()];
        let mut mark = |x: f64, y: f64| {
            let (x, y) = (x.round() as usize, y.round() as usize);
            let bit = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]][y % 4][x % 2];
            if let Some(cell) = dots.get_mut(y / 4 * self.width + x / 2) {
                *cell |= bit;
            }
        };
        let places: Vec<(f64, f64)> = (0..values.len())
            .filter(|i| values[*i].is_finite())
            .map(place)
            .collect();
        for (n, (x, y)) in places.iter().enumerate() {
            mark(*x, *y);
            let Some((to_x, to_y)) = places.get(n + 1) else {
                continue;
            };
            let steps = (to_x - x).abs().max((to_y - y).abs()).ceil() as usize;
            for s in 1..steps {
                let t = s as f64 / steps as f64;
                mark(x + (to_x - x) * t, y + (to_y - y) * t);
            }
        }
        let mut tops = vec![None; self.width];
        for (i, bits) in dots.into_iter().enumerate().filter(|(_, b)| *b > 0) {
            let (x, y) = (i % self.width, i / self.width);
            self.put(
                x,
                y,
                char::from_u32(0x2800 + u32::from(bits)).unwrap_or('•'),
                color,
            );
            tops[x].get_or_insert(y);
        }
        tops
    }

    /// Light under a line, fading downwards.
    fn fill(&mut self, tops: &[Option<usize>], color: Color) {
        let height = self.height();
        let mut last = None;
        for (x, top) in tops.iter().enumerate() {
            last = top.or(last);
            let Some(top) = last else {
                continue;
            };
            for (y, row) in self.rows.iter_mut().enumerate().skip(top) {
                let depth = (y - top) as f64 / (height - top).max(1) as f64;
                row[x].bg = Some(mix(theme::PANEL, color, 0.26 * (1.0 - depth).powi(2)));
            }
        }
    }

    /// The rows with their scale, and the axis under them. `tag`: a value marked at the right.
    fn finish(self, times: &Times, tag: Option<(f64, String, Color)>) -> Vec<Line<'static>> {
        let ticks = self.ticks();
        let last = self.height() - 1;
        let tagged = tag.map(|(v, text, c)| ((self.at(v) * last as f64).round() as usize, text, c));
        let mut out = Vec::new();
        for (y, row) in self.rows.iter().enumerate() {
            let value = self.hi - (self.hi - self.lo) * y as f64 / last as f64;
            let label = if ticks.contains(&y) {
                compact(value)
            } else {
                String::new()
            };
            let mut spans = vec![Span::styled(
                format!("{}  ", pad_left(&label, SCALE - 2)),
                fg(theme::TX3),
            )];
            for cell in row {
                let mut style = fg(cell.fg);
                if let Some(bg) = cell.bg {
                    style = style.bg(bg);
                }
                match spans.last_mut().filter(|s| s.style == style) {
                    Some(last) => last.content.to_mut().push(cell.ch),
                    None => spans.push(Span::styled(cell.ch.to_string(), style)),
                }
            }
            if let Some((_, text, color)) = tagged.as_ref().filter(|t| t.0 == y) {
                spans.push(Span::raw(" "));
                spans.push(Span::styled(format!(" {text} "), bold(theme::BG).bg(*color)));
            }
            out.push(Line::from(spans));
        }
        out.push(times.axis(self.width));
        out
    }
}

/// The labels under a chart in time: its first, its last and two between.
struct Times {
    labels: Vec<String>,
}

impl Times {
    fn of(data: &ChartData, count: usize) -> Self {
        let given = data.times.clone().filter(|t| !t.is_empty());
        let labels = given.unwrap_or_else(|| (1..=count.max(1)).map(|i| i.to_string()).collect());
        Self {
            labels: dates(labels),
        }
    }

    /// "13/11–25/12", when it is about days.
    fn span(&self) -> Option<String> {
        let (first, last) = (self.labels.first()?, self.labels.last()?);
        (first.contains('/') && first != last).then(|| format!("{first}–{last}"))
    }

    fn axis(&self, cells: usize) -> Line<'static> {
        let last = self.labels.len() - 1;
        let mut text = vec![' '; cells];
        for i in [0, last, last / 3, 2 * last / 3] {
            let label: Vec<char> = self.labels[i].chars().collect();
            let at = (i * (cells - 1)).checked_div(last).unwrap_or(0);
            let start = at
                .saturating_sub(if i == 0 { 0 } else { label.len() / 2 })
                .min(cells.saturating_sub(label.len()));
            let room = start.saturating_sub(2)..(start + label.len() + 2).min(cells);
            if label.len() > cells || text[room].iter().any(|c| *c != ' ') {
                continue;
            }
            text[start..start + label.len()].copy_from_slice(&label);
        }
        Line::styled(
            format!("{}{}", " ".repeat(SCALE), text.into_iter().collect::<String>()),
            fg(theme::TX3),
        )
    }
}

/// Days as "25/12", over more than a year as "12/2026", within one day as its hours.
fn dates(labels: Vec<String>) -> Vec<String> {
    let part = |l: &str| -> Option<[String; 4]> {
        let m =
            ot_base::re!(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})(?:[T ]([0-9]{2}:[0-9]{2}).*)?$").captures(l)?;
        Some([1, 2, 3, 4].map(|i| m.get(i).map_or(String::new(), |p| p.as_str().to_owned())))
    };
    let Some(parts) = labels.iter().map(|l| part(l)).collect::<Option<Vec<_>>>() else {
        return labels;
    };
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return labels;
    };
    let one_day = first[..3] == last[..3] && !first[3].is_empty();
    let long = last[0] > first[0]
        && (last[0].parse().unwrap_or(0) - first[0].parse().unwrap_or(0) > 1 || last[1] >= first[1]);
    let show = |[year, month, day, time]: &[String; 4]| {
        if one_day {
            time.clone()
        } else if long {
            format!("{month}/{year}")
        } else {
            format!("{day}/{month}")
        }
    };
    parts.iter().map(show).collect()
}

/// Bars as a longer timeframe would show them, so that no high or low is lost.
fn resample(bars: &[Bar], slots: usize) -> Vec<Bar> {
    if bars.len() <= slots {
        return bars.to_vec();
    }
    let group = |k: usize| {
        let from = k * bars.len() / slots;
        let part = &bars[from..((k + 1) * bars.len() / slots).max(from + 1)];
        let volumes: Vec<f64> = part.iter().filter_map(|b| b.v).collect();
        Bar {
            o: part[0].o,
            c: part[part.len() - 1].c,
            h: part.iter().map(|b| b.h).fold(f64::MIN, f64::max),
            l: part.iter().map(|b| b.l).fold(f64::MAX, f64::min),
            // Per day: groups differ in size by one, and a sum would show that as trading.
            v: (!volumes.is_empty()).then(|| volumes.iter().sum::<f64>() / volumes.len() as f64),
        }
    };
    (0..slots).map(group).collect()
}

struct Built {
    title: Vec<Span<'static>>,
    /// Said at the right end, after the unit: what a bar is, the days.
    about: Vec<String>,
    rows: Vec<Line<'static>>,
}

fn title(text: impl Into<String>) -> Vec<Span<'static>> {
    vec![Span::styled(text.into(), fg(theme::TX2))]
}

/// Without more to say than its title.
fn built(title: Vec<Span<'static>>, rows: Vec<Line<'static>>) -> Built {
    Built {
        title,
        about: Vec::new(),
        rows,
    }
}

fn change(from: f64, to: f64) -> Option<Span<'static>> {
    let pct = period_change(from, to)?;
    Some(Span::styled(
        format!("{} {}%", if pct >= 0.0 { "▲" } else { "▼" }, signed(pct, 1)),
        bold(direction(pct >= 0.0)),
    ))
}

fn candles(data: &ChartData, cells: usize) -> Option<Built> {
    let bars = data.bars.as_deref().filter(|b| !b.is_empty())?;
    let shown = resample(bars, cells / 2);
    let count = shown.len();
    // Over the whole width, whatever their number; a body is never so wide that it reads as a block.
    let from = |i: usize| i * cells / count;
    // Odd, so that a wick stands in the middle and can end half way through a cell.
    let size = if cells / count > 3 { 3 } else { 1 };
    let mut plot = Plot::new(
        cells,
        10,
        padded(range(bars.iter().flat_map(|b| [b.o, b.h, b.l, b.c]))),
    );
    let halves = plot.height() * 2;
    let half = |plot: &Plot, v: f64| (plot.at(v) * (halves - 1) as f64).round() as usize;
    let last = bars[bars.len() - 1];
    // The last price, over to its mark on the scale.
    let level = (plot.at(last.c) * (plot.height() - 1) as f64).round() as usize;
    (0..cells).for_each(|x| plot.put(x, level, '╌', mix(theme::PANEL, theme::THAM, 0.55)));
    for (i, b) in shown.iter().enumerate() {
        let color = direction(b.c >= b.o);
        let [top, bottom, high, low] = [b.o.max(b.c), b.o.min(b.c), b.h, b.l].map(|v| half(&plot, v));
        let body = |y: usize| (top..=bottom).contains(&y);
        let wick = |y: usize| (high..=low).contains(&y);
        let middle = size / 2;
        for y in 0..plot.height() {
            let (a, c) = (y * 2, y * 2 + 1);
            let block = match (body(a), body(c)) {
                (true, true) => Some('█'),
                (true, false) => Some('▀'),
                (false, true) => Some('▄'),
                _ => None,
            };
            let line = match (wick(a), wick(c)) {
                (true, true) => Some('│'),
                (true, false) => Some('╵'),
                (false, true) => Some('╷'),
                _ => None,
            };
            for x in 0..size {
                if let Some(ch) = block {
                    plot.put(from(i) + x, y, ch, color);
                } else if let Some(ch) = line.filter(|_| x == middle) {
                    plot.put(from(i) + x, y, ch, mix(theme::PANEL, color, 0.8));
                }
            }
        }
    }
    // The lowest and the highest, said once each where there is room.
    let lowest = (0..count)
        .min_by(|a, b| shown[*a].l.total_cmp(&shown[*b].l))
        .unwrap_or(0);
    let highest = (0..count)
        .max_by(|a, b| shown[*a].h.total_cmp(&shown[*b].h))
        .unwrap_or(0);
    for (i, value, word) in [
        (lowest, shown[lowest].l, "đáy"),
        (highest, shown[highest].h, "đỉnh"),
    ] {
        let text = format!("{word} {}", number(value, 2));
        let y = half(&plot, value) / 2;
        let right = from(i) + size + 1;
        let left = from(i).checked_sub(text.chars().count() + 1);
        let below = if word == "đáy" {
            y + 1
        } else {
            y.saturating_sub(1)
        };
        for (x, y) in [(Some(right), y), (left, y), (Some(right), below), (left, below)] {
            if x.is_some_and(|x| plot.note(x, y, &text, theme::TX2)) {
                break;
            }
        }
    }
    let before = bars.len().checked_sub(2).map(|i| bars[i].c);
    let up = direction(before.is_none_or(|b| last.c >= b));
    let times = Times::of(data, bars.len());
    let mut rows = plot.finish(&times, Some((last.c, fixed(last.c, 2), up)));
    let volumes: Vec<f64> = shown.iter().map(|b| b.v.unwrap_or(0.0)).collect();
    let (_, most) = range(volumes.iter().copied());
    if volumes.iter().sum::<f64>() > 0.0 {
        let axis = rows.split_off(rows.len() - 1);
        for r in (0..2).rev() {
            let mut line = vec![(' ', theme::RULE); cells];
            for (i, (b, v)) in shown.iter().zip(&volumes).enumerate() {
                let level = ((v / most * 16.0).round() as usize).max(usize::from(*v > 0.0));
                let part = level.saturating_sub(r * 8).min(8);
                let ch = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'][part];
                let color = mix(theme::PANEL, direction(b.c >= b.o), 0.5);
                line[from(i)..from(i) + size].fill((ch, color));
            }
            let mut spans = vec![Span::styled(
                format!("{}  ", pad_left(if r == 0 { "KL" } else { "" }, SCALE - 2)),
                fg(theme::TX3),
            )];
            spans.extend(
                line.into_iter()
                    .map(|(ch, color)| Span::styled(ch.to_string(), fg(color))),
            );
            rows.push(Line::from(spans));
        }
        rows.extend(axis);
    }
    let mut head = vec![Span::styled(fixed(last.c, 2), bold(up))];
    if let Some(before) = before {
        let by = last.c - before;
        let sign = if by >= 0.0 { "▲" } else { "▼" };
        head.push(Span::styled(format!("  {sign} {}", signed(by, 2)), fg(up)));
        if let Some(pct) = period_change(before, last.c) {
            head.push(Span::styled(format!("  {}%", signed(pct, 2)), fg(up)));
        }
    }
    let longer = data.times.as_ref().is_some_and(|t| is_longer_than_a_day(t));
    let merged = if count < bars.len() {
        format!("{} phiên, gộp {count} cột", bars.len())
    } else {
        format!("{} phiên", bars.len())
    };
    Some(Built {
        title: head,
        about: [
            longer.then(|| "đổi so với nến trước".to_owned()),
            Some(merged),
            times.span(),
        ]
        .into_iter()
        .flatten()
        .collect(),
        rows,
    })
}

fn lines_chart(data: &ChartData, cells: usize) -> Option<Built> {
    let values = data.numbers();
    if values.is_empty() {
        return None;
    }
    let small = data.kind == "sparkline";
    let (first, last) = (values[0], values[values.len() - 1]);
    let color = direction(last >= first);
    let mut plot = Plot::new(
        cells,
        if small { 4 } else { 10 },
        padded(range(values.iter().copied())),
    );
    let tops = plot.line(values, values.len(), color);
    if !small {
        plot.fill(&tops, color);
    }
    let mut head = title(format!("{} điểm  ", values.len()));
    head.push(Span::styled(format!("{} ", number(last, 2)), bold(theme::TX)));
    head.extend(change(first, last));
    Some(built(
        head,
        plot.finish(&Times::of(data, values.len()), Some((last, compact(last), color))),
    ))
}

/// "● FPT 120.5   ● HPG 27", as many to a row as fit.
fn legend(items: Vec<(String, Color, Span<'static>)>, cells: usize) -> Vec<Line<'static>> {
    let (mut rows, mut row, mut used): (Vec<Line>, Vec<Span>, usize) = Default::default();
    for (label, color, value) in items {
        let label = truncate(&label, cells.saturating_sub(value.width() + 4));
        let size = width(&label) + value.width() + 6;
        if used + size > cells && used > 0 {
            rows.push(Line::from(std::mem::take(&mut row)));
            used = 0;
        }
        used += size;
        row.extend([
            Span::styled("● ", fg(color)),
            Span::styled(format!("{label} "), fg(theme::TX)),
            value,
            Span::raw("   "),
        ]);
    }
    rows.push(Line::from(row));
    rows
}

fn series_color(i: usize) -> Color {
    theme::SERIES[i % theme::SERIES.len()]
}

fn label_of(labels: Option<&Vec<String>>, i: usize) -> String {
    labels
        .and_then(|l| l.get(i))
        .filter(|l| !l.is_empty())
        .cloned()
        .unwrap_or_else(|| format!("#{}", i + 1))
}

fn multiline(data: &ChartData, cells: usize) -> Option<Built> {
    let series = data
        .matrix
        .as_deref()
        .filter(|m| m.iter().any(|s| !s.is_empty()))?;
    let longest = series.iter().map(Vec::len).max().unwrap_or(0);
    let bounds = range(series.iter().flatten().copied());
    let mut plot = Plot::new(cells, 11, padded(bounds));
    let mut items = Vec::new();
    for (i, values) in series.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
        plot.line(values, longest, series_color(i));
        let last = number(values[values.len() - 1], 2);
        items.push((
            label_of(data.labels.as_ref(), i),
            series_color(i),
            Span::styled(last, bold(theme::TX)),
        ));
    }
    let mut rows = plot.finish(&Times::of(data, longest), None);
    rows.extend(legend(items, cells + SCALE));
    Some(built(
        title(format!(
            "{} đường · {} … {}",
            series.len(),
            number(bounds.0, 2),
            number(bounds.1, 2)
        )),
        rows,
    ))
}

fn compare(data: &ChartData, cells: usize) -> Option<Built> {
    let series: Vec<(String, Vec<f64>)> = data
        .named()
        .iter()
        .filter(|s| s.values.first().is_some_and(|v| *v != 0.0))
        .map(|s| {
            let base = s.values[0];
            (
                s.label.clone(),
                s.values.iter().map(|v| (v - base) / base.abs() * 100.0).collect(),
            )
        })
        .collect();
    if series.is_empty() {
        return None;
    }
    let longest = series.iter().map(|s| s.1.len()).max().unwrap_or(0);
    let bounds = data
        .domain
        .unwrap_or_else(|| range(series.iter().flat_map(|s| s.1.iter().copied())));
    let mut plot = Plot::new(
        cells,
        11,
        if data.domain.is_some() {
            bounds
        } else {
            padded(bounds)
        },
    );
    if plot.lo < 0.0 && plot.hi > 0.0 {
        // Where every line starts.
        let zero = (plot.at(0.0) * (plot.height() - 1) as f64).round() as usize;
        (0..cells).for_each(|x| plot.put(x, zero, '╌', theme::TX3));
    }
    let mut items = Vec::new();
    for (i, (label, values)) in series.iter().enumerate() {
        plot.line(values, longest, series_color(i));
        let last = values[values.len() - 1];
        let text = format!("{}%", signed(last, 1));
        items.push((
            label.clone(),
            series_color(i),
            Span::styled(text, bold(direction(last >= 0.0))),
        ));
    }
    let mut rows = plot.finish(&Times::of(data, longest), None);
    rows.extend(legend(items, cells + SCALE));
    let own = if data.domain.is_some() {
        " (tùy biến)"
    } else {
        ""
    };
    Some(built(
        title(format!(
            "% thay đổi từ điểm đầu, thang {} … {}%{own}",
            fixed(bounds.0, 1),
            fixed(bounds.1, 1)
        )),
        rows,
    ))
}

fn scatter(data: &ChartData, cells: usize) -> Option<Built> {
    let points = data.points.as_deref().filter(|p| !p.is_empty())?;
    let group = |i: usize| {
        data.groups
            .as_ref()
            .and_then(|g| g.get(i))
            .map_or(0, |g| *g as usize)
    };
    let count = (0..points.len()).map(group).max().unwrap_or(0) + 1;
    let (left, right) = range(points.iter().map(|p| p.x));
    let mut plot = Plot::new(cells, 11, padded(range(points.iter().map(|p| p.y))));
    for (i, p) in points.iter().enumerate() {
        let x = ((p.x - left) / (right - left).max(f64::MIN_POSITIVE) * (cells - 1) as f64).round() as usize;
        let y = (plot.at(p.y) * (plot.height() - 1) as f64).round() as usize;
        plot.put(x.min(cells - 1), y, '●', series_color(group(i)));
    }
    let mut rows = plot.finish(
        &Times {
            labels: vec![compact(left), compact((left + right) / 2.0), compact(right)],
        },
        None,
    );
    let item = |g: usize| {
        let n = (0..points.len()).filter(|i| group(*i) == g).count();
        (
            label_of(data.labels.as_ref(), g),
            series_color(g),
            Span::styled(format!("({n} điểm)"), fg(theme::TX3)),
        )
    };
    rows.extend(legend((0..count).map(item).collect(), cells + SCALE));
    Some(built(title(format!("{} điểm, {count} nhóm", points.len())), rows))
}

/// A bar in eighths of a cell.
fn solid(share: f64, cells: usize, color: Color) -> Vec<Span<'static>> {
    vec![Span::styled(
        super::bar::mini(share, 1.0, cells),
        fg(mix(theme::PANEL, color, 0.85)),
    )]
}

fn labels_width<'a>(labels: impl Iterator<Item = &'a String>, cells: usize) -> usize {
    labels
        .map(|l| width(l))
        .max()
        .unwrap_or(4)
        .clamp(4, (cells / 3).max(8))
}

fn bars(data: &ChartData, cells: usize) -> Option<Built> {
    let values = data.numbers();
    if values.is_empty() {
        return None;
    }
    let shown = values.len().min(30);
    let labels: Vec<String> = (0..shown).map(|i| label_of(data.labels.as_ref(), i)).collect();
    let name = labels_width(labels.iter(), cells);
    let most = values.iter().map(|v| v.abs()).fold(f64::MIN_POSITIVE, f64::max);
    let digits = values.iter().map(|v| width(&number(*v, 2))).max().unwrap_or(1);
    let room = cells.saturating_sub(name + digits + 4).clamp(8, 60);
    let below = values.iter().any(|v| *v < 0.0);
    let above = values.iter().any(|v| *v > 0.0);
    let half = if below && above { room / 2 } else { room };
    let mut rows = Vec::new();
    for (label, v) in labels.iter().zip(values) {
        // Losses beside gains are red and green; amounts alone are neither.
        let color = if below {
            direction(*v >= 0.0)
        } else {
            theme::ACCENT
        };
        let mut spans = vec![Span::styled(format!("{} ", pad(label, name)), fg(theme::TX2))];
        let number = Span::styled(number(*v, 2), bold(color));
        if below {
            // Losses run left from the same zero.
            let size = if *v < 0.0 {
                ((v.abs() / most * half as f64).round() as usize).max(1)
            } else {
                0
            };
            spans.push(Span::raw(" ".repeat(half - size)));
            spans.push(Span::styled("█".repeat(size), fg(mix(theme::PANEL, color, 0.85))));
            spans.push(Span::styled("│", fg(theme::TX3)));
        }
        if *v >= 0.0 {
            spans.extend(solid(v / most, half, color));
        }
        spans.extend([Span::raw(" "), number]);
        rows.push(Line::from(spans));
    }
    if values.len() > shown {
        rows.push(Line::styled(
            format!("… +{} dòng (thu gọn)", values.len() - shown),
            fg(theme::TX3),
        ));
    }
    Some(built(
        title(if values.len() > shown {
            format!("{} dòng, hiện {shown}", values.len())
        } else {
            String::new()
        }),
        rows,
    ))
}

/// Parts of a whole as one bar: angles of a circle cannot be read in a terminal.
fn shares(mut parts: Vec<(String, f64, Color)>, cells: usize) -> Vec<Line<'static>> {
    parts.retain(|p| p.1 > 0.0);
    if parts.len() > MAX_ROWS {
        let rest = parts.split_off(MAX_ROWS - 1);
        parts.push((
            format!("{} mục khác", rest.len()),
            rest.iter().map(|r| r.1).sum(),
            theme::TX3,
        ));
    }
    let total: f64 = parts.iter().map(|p| p.1).sum();
    let room = cells.min(64);
    let values: Vec<f64> = parts.iter().map(|p| p.1).collect();
    let bar: Vec<Span> = allocate(&values, room)
        .into_iter()
        .zip(&parts)
        .map(|(n, p)| Span::styled("█".repeat(n), fg(p.2)))
        .collect();
    let mut rows = vec![Line::from(bar.clone()), Line::from(bar), Line::default()];
    let name = parts
        .iter()
        .map(|p| width(&p.0))
        .max()
        .unwrap_or(4)
        .min(cells.saturating_sub(30).max(8));
    for (label, value, color) in &parts {
        let share = value / total;
        let mut spans = vec![
            Span::styled("■ ", fg(*color)),
            Span::styled(pad(label, name), fg(theme::TX)),
            Span::styled(
                pad_left(&format!("{}%", fixed(share * 100.0, 1)), 8),
                bold(theme::TX),
            ),
            Span::raw("  "),
        ];
        spans.push(Span::styled(
            super::bar::mini(share, 1.0, 16),
            fg(mix(theme::PANEL, *color, 0.7)),
        ));
        rows.push(Line::from(spans));
    }
    rows
}

fn pie(data: &ChartData, cells: usize) -> Option<Built> {
    let mut parts: Vec<(String, f64)> = data
        .numbers()
        .iter()
        .enumerate()
        .map(|(i, v)| (label_of(data.labels.as_ref(), i), *v))
        .filter(|p| p.1 > 0.0)
        .collect();
    parts.sort_by(|a, b| b.1.total_cmp(&a.1));
    let count = parts.len();
    let parts = parts
        .into_iter()
        .enumerate()
        .map(|(i, (l, v))| (l, v, series_color(i)))
        .collect();
    (count > 0).then(|| {
        built(
            title(format!("tỷ trọng {count} phần, tổng 100%")),
            shares(parts, cells),
        )
    })
}

fn donut(data: &ChartData, cells: usize) -> Option<Built> {
    let (value, max) = (data.value?, data.max?);
    let name = data.symbol.clone().unwrap_or_else(|| "đạt".into());
    Some(built(
        title(format!("{}/{}", number(value, 2), number(max, 2))),
        shares(
            vec![
                (name, value, theme::ACCENT),
                ("còn lại".into(), (max - value).max(0.0), theme::RULE),
            ],
            cells,
        ),
    ))
}

fn gauge(data: &ChartData, cells: usize) -> Option<Built> {
    let (value, max) = (data.value?, data.max?);
    let ratio = (value / max).clamp(0.0, 1.0);
    let room = cells.saturating_sub(16).clamp(10, 48);
    let filled = (ratio * room as f64).round() as usize;
    let stops = [theme::GIAM, theme::THAM, theme::TANG];
    let cell = |i: usize| {
        if i < filled {
            Span::styled("█", fg(theme::along(&stops, i as f64 / room as f64)))
        } else {
            Span::styled("░", fg(theme::RULE))
        }
    };
    let mut spans: Vec<Span> = (0..room).map(cell).collect();
    let unit = data.unit.clone().unwrap_or_default();
    spans.push(Span::styled(
        format!("  {}{unit}", number(value, 2)),
        bold(theme::along(&stops, ratio)),
    ));
    Some(built(
        title(format!("trên {}{unit}", number(max, 2))),
        vec![Line::from(spans)],
    ))
}

fn waterfall(data: &ChartData, cells: usize) -> Option<Built> {
    let (start, steps) = (data.start?, data.numbers());
    let mut sums = vec![start];
    for step in steps {
        sums.push(sums[sums.len() - 1] + step);
    }
    let end = sums[sums.len() - 1];
    let (lo, hi) = range(
        sums.iter().copied().chain(
            [0.0]
                .into_iter()
                .filter(|_| start.min(end) >= 0.0 && start.min(end) < start.max(end) / 2.0),
        ),
    );
    let labels: Vec<String> = (0..steps.len())
        .map(|i| {
            data.labels
                .as_ref()
                .and_then(|l| l.get(i))
                .cloned()
                .unwrap_or_else(|| format!("Bước {}", i + 1))
        })
        .collect();
    let name = labels_width(labels.iter(), cells).max(8);
    let room = cells.saturating_sub(name + 24).clamp(10, 48);
    let at = |v: f64| ((v - lo) / (hi - lo).max(f64::MIN_POSITIVE) * room as f64).round() as usize;
    let row = |label: &str, from: f64, to: f64, color: Color, value: String| {
        let (a, b) = (at(from.min(to)), at(from.max(to)));
        let size = (b - a).max(1);
        Line::from(vec![
            Span::styled(format!("{} ", pad(label, name)), fg(theme::TX2)),
            Span::raw(" ".repeat(a.min(room - 1))),
            Span::styled("█".repeat(size), fg(color)),
            Span::styled(
                format!("{} {value}", " ".repeat((room + 1).saturating_sub(a + size))),
                fg(theme::TX),
            ),
        ])
    };
    let mut rows = vec![row("Bắt đầu", lo, start, theme::ACCENT, number(start, 2))];
    for (i, step) in steps.iter().enumerate() {
        let sign = if *step >= 0.0 { "+" } else { "" };
        rows.push(row(
            &labels[i],
            sums[i],
            sums[i + 1],
            direction(*step >= 0.0),
            format!("{sign}{} → {}", number(*step, 2), number(sums[i + 1], 2)),
        ));
    }
    rows.push(row("Kết thúc", lo, end, theme::ACCENT, number(end, 2)));
    Some(built(
        title(format!(
            "{} bước, {} → {}",
            steps.len(),
            number(start, 2),
            number(end, 2)
        )),
        rows,
    ))
}

fn stacked(data: &ChartData, cells: usize) -> Option<Built> {
    let matrix = data.matrix.as_deref().filter(|m| !m.is_empty())?;
    let parts = matrix[0].len();
    let labels: Vec<String> = (0..matrix.len())
        .map(|i| label_of(data.labels.as_ref(), i))
        .collect();
    let name = labels_width(labels.iter(), cells);
    let room = cells.saturating_sub(name + 12).clamp(10, 56);
    let mut rows = Vec::new();
    for (label, row) in labels.iter().zip(matrix) {
        let values: Vec<f64> = row.iter().map(|v| v.max(0.0)).collect();
        let mut spans = vec![Span::styled(format!("{} ", pad(label, name)), fg(theme::TX2))];
        spans.extend(
            allocate(&values, room)
                .into_iter()
                .enumerate()
                .map(|(i, n)| Span::styled("█".repeat(n), fg(series_color(i)))),
        );
        spans.push(Span::styled(
            format!(" {}", number(values.iter().sum(), 2)),
            bold(theme::TX),
        ));
        rows.push(Line::from(spans));
    }
    if let Some(names) = data
        .labels
        .as_ref()
        .and_then(|l| l.get(matrix.len()..matrix.len() + parts))
    {
        rows.push(Line::default());
        rows.extend(legend(
            names
                .iter()
                .enumerate()
                .map(|(i, n)| (n.clone(), series_color(i), Span::raw("")))
                .collect(),
            cells,
        ));
    }
    Some(built(
        title(format!("{} nhóm × {parts} thành phần", matrix.len())),
        rows,
    ))
}

fn boxplot(data: &ChartData, cells: usize) -> Option<Built> {
    let matrix = data
        .matrix
        .as_deref()
        .filter(|m| m.iter().all(|g| !g.is_empty()) && !m.is_empty())?;
    let (lo, hi) = range(matrix.iter().flatten().copied());
    let labels: Vec<String> = (0..matrix.len())
        .map(|i| label_of(data.labels.as_ref(), i))
        .collect();
    let name = labels_width(labels.iter(), cells);
    let room = cells.saturating_sub(name + 1).clamp(16, 60);
    let at = |v: f64| ((v - lo) / (hi - lo).max(f64::MIN_POSITIVE) * (room - 1) as f64).round() as usize;
    let mut rows = Vec::new();
    for (i, group) in matrix.iter().enumerate() {
        let mut sorted = group.clone();
        sorted.sort_by(f64::total_cmp);
        let part = |p: f64| {
            let place = (sorted.len() - 1) as f64 * p;
            let base = place as usize;
            sorted.get(base + 1).map_or(sorted[base], |next| {
                sorted[base] + (place - base as f64) * (next - sorted[base])
            })
        };
        let five = [0.0, 0.25, 0.5, 0.75, 1.0].map(part);
        let [low, first, middle, third, high] = five.map(at);
        let color = series_color(i);
        let cell = |x: usize| {
            if x == middle {
                Span::styled("┃", bold(theme::TX))
            } else if (first..=third).contains(&x) {
                Span::styled("█", fg(mix(theme::PANEL, color, 0.75)))
            } else if x == low || x == high {
                Span::styled(if x == low { "├" } else { "┤" }, fg(color))
            } else if (low..high).contains(&x) {
                Span::styled("─", fg(color))
            } else {
                Span::raw(" ")
            }
        };
        let mut spans = vec![Span::styled(
            format!("{} ", pad(&labels[i], name)),
            fg(theme::TX2),
        )];
        spans.extend((0..room).map(cell));
        rows.push(Line::from(spans));
        let five = five.map(|v| number(v, 2)).join(" ─ ");
        rows.push(Line::styled(
            format!("{}{five}", " ".repeat(name + 1)),
            fg(theme::TX3),
        ));
    }
    rows.push(Line::styled(
        "nhỏ nhất ─ Q1 ─ trung vị ┃ ─ Q3 ─ lớn nhất",
        fg(theme::TX3),
    ));
    Some(built(title(format!("phân bố {} nhóm", matrix.len())), rows))
}

fn heatmap(data: &ChartData, cells: usize) -> Option<Built> {
    let matrix = data.matrix.as_deref().filter(|m| !m.is_empty())?;
    let columns = matrix[0].len();
    let (lo, hi) = range(matrix.iter().flatten().copied());
    let both = lo < 0.0 && hi > 0.0;
    let most = lo.abs().max(hi.abs()).max(f64::MIN_POSITIVE);
    let names: Vec<String> = (0..matrix.len())
        .map(|i| label_of(data.labels.as_ref(), i))
        .collect();
    let name = labels_width(names.iter(), cells);
    let digits = matrix
        .iter()
        .flatten()
        .map(|v| width(&number(*v, 2)))
        .max()
        .unwrap_or(4);
    let cell = (digits + 2)
        .max(6)
        .min((cells.saturating_sub(name + 1) / columns.max(1)).max(4));
    let mut rows = Vec::new();
    if let Some(heads) = data
        .labels
        .as_ref()
        .and_then(|l| l.get(matrix.len()..matrix.len() + columns))
    {
        let head: String = heads
            .iter()
            .map(|h| pad_left(&truncate(h, cell - 1), cell))
            .collect();
        rows.push(Line::styled(
            format!("{}{head}", " ".repeat(name + 1)),
            fg(theme::TX3),
        ));
    }
    for (label, row) in names.iter().zip(matrix) {
        let mut spans = vec![Span::styled(format!("{} ", pad(label, name)), fg(theme::TX2))];
        for v in row {
            // Values on both sides of zero: neutral there, red below, green above.
            let t = if both {
                v.abs() / most
            } else {
                (v - lo) / (hi - lo).max(f64::MIN_POSITIVE)
            };
            let back = if both {
                mix(theme::PANEL, direction(*v >= 0.0), t)
            } else {
                mix(theme::ACCENT, theme::GIAM, t)
            };
            let ink = if !both || t > 0.55 { theme::BG } else { theme::TX };
            spans.push(Span::styled(
                pad_left(&truncate(&number(*v, 2), cell - 1), cell),
                fg(ink).bg(back),
            ));
        }
        rows.push(Line::from(spans));
    }
    Some(built(title(format!("{} × {columns}", matrix.len())), rows))
}

fn winloss(data: &ChartData, cells: usize) -> Option<Built> {
    let values = data.numbers();
    let wins = values.iter().filter(|v| **v >= 0.0).count();
    let mark = |v: &f64| Span::styled(if *v >= 0.0 { "▲ " } else { "▼ " }, fg(direction(*v >= 0.0)));
    let mut rows: Vec<Line> = values
        .chunks(cells / 2)
        .map(|row| Line::from(row.iter().map(mark).collect::<Vec<_>>()))
        .collect();
    if values.len() <= MAX_ROWS {
        rows = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let color = direction(*v >= 0.0);
                Line::from(vec![
                    Span::styled(format!("Phiên {:<3}", i + 1), fg(theme::TX2)),
                    Span::styled(if *v >= 0.0 { "▲ thắng " } else { "▼ thua  " }, fg(color)),
                    Span::styled(
                        format!("{}{}", if *v >= 0.0 { "+" } else { "" }, number(*v, 2)),
                        bold(color),
                    ),
                ])
            })
            .collect();
    }
    (!values.is_empty()).then(|| built(title(format!("{wins} thắng, {} thua", values.len() - wins)), rows))
}

fn histogram(data: &ChartData, cells: usize) -> Option<Built> {
    let values = data.numbers();
    if values.is_empty() {
        return None;
    }
    let count = ((values.len() as f64).log2().ceil() as usize + 1).clamp(4, 12);
    let (lo, hi) = range(values.iter().copied());
    let span = if hi > lo { hi - lo } else { 1.0 };
    let mut bins = vec![0usize; count];
    for v in values {
        bins[(((v - lo) / span * count as f64) as usize).min(count - 1)] += 1;
    }
    let most = bins.iter().copied().max().unwrap_or(1) as f64;
    let edge = |i: usize| number(lo + span * i as f64 / count as f64, 2);
    let labels: Vec<String> = (0..count)
        .map(|i| format!("{} – {}", edge(i), edge(i + 1)))
        .collect();
    let name = labels.iter().map(|l| width(l)).max().unwrap_or(8);
    let room = cells.saturating_sub(name + 8).clamp(8, 48);
    let row = |(label, n): (&String, &usize)| {
        let mut spans = vec![Span::styled(
            format!("{} ", pad_left(label, name)),
            fg(theme::TX2),
        )];
        spans.extend(solid(*n as f64 / most, room, theme::ACCENT));
        spans.push(Span::styled(format!(" {n}"), bold(theme::TX)));
        Line::from(spans)
    };
    Some(built(
        title(format!("phân phối {} điểm, {count} khoảng", values.len())),
        labels.iter().zip(&bins).map(row).collect(),
    ))
}

fn spark_columns(data: &ChartData, cells: usize) -> Option<Built> {
    let values = data.numbers();
    if values.is_empty() {
        return None;
    }
    let shown: Vec<(f64, bool)> = {
        let up = |i: usize| {
            data.dirs
                .as_ref()
                .and_then(|d| d.get(i).copied())
                .unwrap_or(values[i] >= 0.0)
        };
        let slots = values.len().min(cells);
        (0..slots)
            .map(|k| {
                let part = k * values.len() / slots
                    ..((k + 1) * values.len() / slots).max(k * values.len() / slots + 1);
                let last = part.end - 1;
                (
                    part.map(|i| values[i])
                        .fold(0.0, |a: f64, v| if v.abs() > a.abs() { v } else { a }),
                    up(last),
                )
            })
            .collect()
    };
    let most = shown.iter().map(|v| v.0.abs()).fold(f64::MIN_POSITIVE, f64::max);
    let height = 6;
    let row = |r: usize| {
        let cell = |(v, up): &(f64, bool)| {
            let level = (v.abs() / most * (height * 8) as f64).round() as usize;
            let ch = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"][level.saturating_sub(r * 8).min(8)];
            Span::styled(ch, fg(direction(*up)))
        };
        Line::from(shown.iter().map(cell).collect::<Vec<_>>())
    };
    Some(built(
        title(format!("{} cột, lớn nhất {}", values.len(), compact(most))),
        (0..height).rev().map(row).collect(),
    ))
}

fn depth(data: &ChartData, cells: usize) -> Option<Built> {
    let top = data.depth.unwrap_or(5).max(1);
    let mut bids = data.bids.clone().unwrap_or_default();
    let mut asks = data.asks.clone().unwrap_or_default();
    bids.sort_by(|a, b| b.price.total_cmp(&a.price));
    asks.sort_by(|a, b| a.price.total_cmp(&b.price));
    bids.truncate(top);
    asks.truncate(top);
    let most = bids.iter().chain(&asks).map(|l| l.volume).fold(1.0, f64::max);
    let room = cells.saturating_sub(34).clamp(8, 40);
    let row = |side: &str, price: f64, volume: f64, color: Color| {
        let mut spans = vec![
            Span::styled(format!("{side} "), fg(theme::TX3)),
            Span::styled(pad_left(&fixed(price, 2), 10), bold(color)),
            Span::raw("  "),
        ];
        let bar = solid(volume / most, room, color);
        let used: usize = bar.iter().map(Span::width).sum();
        spans.extend(bar);
        spans.push(Span::styled(
            format!("{} {}", " ".repeat(room.saturating_sub(used)), compact(volume)),
            fg(theme::TX2),
        ));
        Line::from(spans)
    };
    let mut rows: Vec<Line> = asks
        .iter()
        .rev()
        .map(|l| row("BÁN", l.price, l.volume, theme::GIAM))
        .collect();
    let gap = asks
        .first()
        .zip(bids.first())
        .map(|(a, b)| format!(" chênh {} ", number(a.price - b.price, 2)))
        .unwrap_or_default();
    rows.push(Line::styled(
        format!(
            "────{gap}{}",
            "─".repeat((room + 14usize).saturating_sub(width(&gap)))
        ),
        fg(theme::TX3),
    ));
    rows.extend(bids.iter().map(|l| row("MUA", l.price, l.volume, theme::TANG)));
    Some(built(title(format!("sổ lệnh, {top} mức")), rows))
}

/// The chart, `cells` wide, without a frame: the caller gives it its ground.
pub fn render(data: &ChartData, cells: usize) -> Vec<Line<'static>> {
    let inner = cells.max(30);
    let plot = inner.saturating_sub(SCALE + 10).max(12);
    let drawn = match data.kind.as_str() {
        "candlestick" => candles(data, plot),
        "line" | "area" | "linebox" | "sparkline" => lines_chart(data, plot),
        "multiline" => multiline(data, plot),
        "compare" => compare(data, plot),
        "scatter" => scatter(data, plot),
        "bar" => bars(data, inner),
        "pie" => pie(data, inner),
        "donut" => donut(data, inner),
        "gauge" => gauge(data, inner),
        "waterfall" => waterfall(data, inner),
        "stacked" => stacked(data, inner),
        "boxplot" => boxplot(data, inner),
        "heatmap" => heatmap(data, inner),
        "winloss" => winloss(data, inner),
        "histogram" => histogram(data, inner),
        "sparkcolumn" => spark_columns(data, inner),
        "depth" => depth(data, inner),
        _ => None,
    };
    let built = drawn.unwrap_or_else(|| {
        built(
            title(format!("Không vẽ được biểu đồ \"{}\".", data.kind)),
            Vec::new(),
        )
    });
    let mut head = Vec::new();
    let name = data
        .title
        .as_ref()
        .or(data.symbol.as_ref())
        .filter(|_| data.kind != "donut" || data.title.is_some());
    if let Some(name) = name {
        head.push(Span::styled(
            format!("{}  ", truncate(name, inner / 2)),
            bold(theme::TX),
        ));
    }
    head.extend(built.title);
    let unit = data.unit.clone().filter(|_| data.kind != "gauge");
    let about: Vec<String> = unit.into_iter().chain(built.about).collect();
    let head = clip(head, inner);
    let room = inner.saturating_sub(head.iter().map(Span::width).sum::<usize>() + 2);
    // What does not fit goes from the end.
    let mut about = about.as_slice();
    while !about.is_empty() && width(&about.join(" · ")) > room {
        about = &about[..about.len() - 1];
    }
    let head = crate::chat::steps::ends(head, about.join(" · "), inner);
    let mut out = vec![head.line];
    out.extend(
        built
            .rows
            .into_iter()
            .map(|row| Line::from(clip(super::text::spans(row), inner))),
    );
    out
}

/// Bars of a week or a month: the change between two of them is not that of a day.
fn is_longer_than_a_day(times: &[String]) -> bool {
    let day = |t: &String| t.get(..10)?.parse::<jiff::civil::Date>().ok();
    let days: Vec<_> = times.iter().filter_map(day).collect();
    let apart = |w: &[jiff::civil::Date]| w[0].until(w[1]).map_or(i32::MAX, |span| span.get_days()).abs();
    let nearest = days.windows(2).map(apart).min();
    days.len() == times.len() && nearest.is_some_and(|n| n > 4)
}

/// Rows of a chart inside an answer.
const SMALL: usize = 6;
/// Cells of the words beside it.
const BESIDE: usize = 21;

/// What a chart of prices or of one line says in short.
struct Gist {
    name: String,
    bars: Vec<Bar>,
    /// Candles, not a line.
    candles: bool,
    span: String,
}

fn gist(data: &ChartData) -> Option<Gist> {
    let name = data
        .symbol
        .clone()
        .or_else(|| data.title.clone())
        .unwrap_or_else(|| "Biểu đồ".into());
    let (bars, candles) = match data.kind.as_str() {
        "candlestick" => (data.bars.clone()?, true),
        "line" | "area" | "linebox" | "sparkline" => {
            let one = |v: &f64| Bar {
                o: *v,
                h: *v,
                l: *v,
                c: *v,
                v: None,
            };
            (
                data.numbers().iter().filter(|v| v.is_finite()).map(one).collect(),
                false,
            )
        }
        _ => return None,
    };
    let times = data.times.clone().filter(|t| t.len() == bars.len()).map(dates);
    let last = times
        .as_ref()
        .and_then(|t| t.last())
        .filter(|t| t.contains('/') || t.contains(':'));
    let unit = if data.times.as_ref().is_some_and(|t| is_longer_than_a_day(t)) || !candles {
        "mốc"
    } else {
        "phiên"
    };
    let span = match last {
        Some(last) => format!("{} {unit} đến {last}", bars.len()),
        None => format!("{} {unit}", bars.len()),
    };
    (bars.len() > 1).then_some(Gist {
        name,
        bars,
        candles,
        span,
    })
}

impl Gist {
    fn change(&self) -> Option<(String, Color)> {
        let (last, before) = (self.bars.last()?, self.bars.get(self.bars.len() - 2)?);
        // A line is read from end to end, candles against the one before.
        let from = if self.candles { before.c } else { self.bars[0].c };
        let pct = period_change(from, last.c)?;
        Some((format!("{}%", signed(pct, 2)), direction(pct >= 0.0)))
    }

    /// Dots of `rows` rows and `cells` cells, each cell with its colour.
    fn dots(&self, cells: usize, rows: usize) -> Vec<Vec<(u32, Color)>> {
        let mut out = vec![vec![(0u32, theme::BG); cells]; rows];
        let mut dot = |x: usize, y: usize, color: Color| {
            let bit = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]][y % 4][x % 2];
            if let Some(cell) = out.get_mut(y / 4).and_then(|r| r.get_mut(x / 2)) {
                *cell = (cell.0 | bit, color);
            }
        };
        let tall = (rows * 4 - 1) as f64;
        // Two cells each, so that no two candles share one.
        let bars = if self.candles {
            resample(&self.bars, cells / 2)
        } else {
            self.bars.clone()
        };
        let (lo, hi) = range(bars.iter().flat_map(|b| [b.o, b.h, b.l, b.c]));
        let y = |v: f64| {
            ((hi - v) / (hi - lo).max(f64::MIN_POSITIVE) * tall)
                .round()
                .clamp(0.0, tall) as usize
        };
        if self.candles {
            for (i, b) in bars.iter().enumerate() {
                let color = direction(b.c >= b.o);
                (y(b.h)..=y(b.l)).for_each(|y| dot(i * 4 + 1, y, color));
                for row in y(b.o.max(b.c))..=y(b.o.min(b.c)) {
                    (0..3).for_each(|x| dot(i * 4 + x, row, color));
                }
            }
            return out;
        }
        let color = self.change().map_or(theme::BLUE, |c| c.1);
        let (wide, last) = (cells * 2 - 1, bars.len() - 1);
        let mut before = y(bars[0].c);
        for x in 0..=wide {
            let at = x as f64 / wide as f64 * last as f64;
            let i = (at as usize).min(last - 1);
            let now = y(bars[i].c + (bars[i + 1].c - bars[i].c) * (at - i as f64));
            let near = if now > before {
                (before + 1).min(now)
            } else {
                before.max(now + 1) - 1
            };
            (near.min(now)..=near.max(now)).for_each(|y| dot(x, y, color));
            before = now;
        }
        out
    }
}

fn drawn(row: &[(u32, Color)]) -> Vec<Span<'static>> {
    let one = |(bits, color): &(u32, Color)| {
        let symbol = char::from_u32(0x2800 + bits).filter(|_| *bits > 0).unwrap_or(' ');
        Span::styled(symbol.to_string(), fg(*color))
    };
    row.iter().map(one).collect()
}

/// A chart as part of an answer: six rows, with what it says beside it. None for the kinds that need their room.
pub fn small(data: &ChartData, cells: usize) -> Option<Vec<Line<'static>>> {
    let gist = gist(data).filter(|_| super::glyph::has_dots())?;
    let last = gist.bars.last()?.c;
    let (lo, hi) = range(gist.bars.iter().flat_map(|b| [b.h, b.l]));
    let mut head = vec![
        Span::styled(truncate(&gist.name, 8), bold(theme::NAME)),
        Span::styled(format!("  {}", fixed(last, 2)), bold(theme::TX)),
    ];
    head.extend(
        gist.change()
            .map(|(text, color)| Span::styled(format!("  {text}"), fg(color))),
    );
    let total = |spans: &[Span]| spans.iter().map(Span::width).sum::<usize>();
    // The change whole or not at all: cut off, "+0,23%" reads "+0".
    while head.len() > 1 && total(&head) > cells {
        head.pop();
    }
    let high = format!("cao nhất {}", number(hi, 2));
    let low = format!("thấp nhất {}", number(lo, 2));
    let beside = [BESIDE, total(&head), width(&high), width(&low)];
    let beside = beside.into_iter().max().unwrap_or(BESIDE);
    let quiet = |text: String| vec![Span::styled(truncate(&text, beside), fg(theme::TX3))];
    let unit = data.unit.clone().unwrap_or_default();
    let wide = cells >= 56 && cells >= beside + 26;
    // Two cells for a candle; a line takes what there is.
    let most = if gist.candles {
        (gist.bars.len() * 2).max(40)
    } else {
        cells
    };
    let plot = if wide {
        (cells - beside - 2).min(most)
    } else {
        cells
    };
    let mut words = vec![
        head,
        quiet(high),
        quiet(low),
        quiet(unit),
        quiet(gist.span.clone()),
        quiet("ctrl+o xem to".into()),
    ]
    .into_iter();
    let mut out = Vec::new();
    if !wide {
        out.extend(words.next().map(|w| Line::from(clip(w, cells))));
    }
    for row in gist.dots(plot, SMALL) {
        let mut spans = drawn(&row);
        if wide {
            spans.push(Span::raw("  "));
            spans.extend(words.next().unwrap_or_default());
        }
        out.push(Line::from(spans));
    }
    Some(out)
}

/// A chart of an earlier question, in one line.
pub fn folded(data: &ChartData) -> Vec<Span<'static>> {
    let quiet = |text: String| Span::styled(text, fg(theme::TX3));
    let Some(gist) = gist(data) else {
        let name = data
            .title
            .clone()
            .or_else(|| data.symbol.clone())
            .unwrap_or_default();
        return vec![quiet(truncate(format!("Biểu đồ {name}").trim(), 60))];
    };
    let mut out = vec![quiet(format!("Biểu đồ {}  ", truncate(&gist.name, 30)))];
    if super::glyph::has_dots() {
        let line = Gist {
            candles: false,
            ..gist
        };
        out.extend(line.dots(15, 1).iter().flat_map(|row| drawn(row)));
        out.push(quiet(format!("  {}", line.span)));
    } else {
        out.push(quiet(gist.span));
    }
    out
}

pub(crate) fn clip(spans: Vec<Span<'static>>, max: usize) -> Vec<Span<'static>> {
    let mut left = max;
    let mut out = Vec::new();
    for span in spans {
        let size = span.width();
        if size > left {
            out.push(Span::styled(
                super::text::truncate_columns(&span.content, left),
                span.style,
            ));
            break;
        }
        left -= size;
        out.push(span);
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn rows(data: Value, cells: usize) -> Vec<Line<'static>> {
        let rows = render(&serde_json::from_value(data).unwrap(), cells);
        let wide: Vec<usize> = rows.iter().map(Line::width).collect();
        assert!(wide.iter().all(|w| *w <= cells), "{wide:?}\n{}", text(&rows));
        rows
    }

    fn text(rows: &[Line]) -> String {
        rows.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn colors(rows: &[Line], ch: char) -> Vec<Color> {
        let mut found: Vec<Color> = rows
            .iter()
            .flat_map(|l| &l.spans)
            .filter(|s| s.content.contains(ch))
            .filter_map(|s| s.style.fg)
            .collect();
        found.dedup();
        found
    }

    /// Review R14-1: beside the picture "+0,23%" was cut to "+0".
    #[test]
    fn a_small_chart_never_cuts_a_figure() {
        let bars = |close: f64| -> Vec<Value> {
            let before = close - 3.1;
            vec![
                json!({ "o": before, "h": close + 2.0, "l": before - 3.0, "c": before }),
                json!({ "o": before, "h": close + 2.0, "l": before - 3.0, "c": close }),
            ]
        };
        for (symbol, close) in [
            ("VNINDEX", 1354.7),
            ("VN30F1M", 1420.3),
            ("FPT", 140_200.0),
            ("BTCUSDT", 2_512_345_678.0),
        ] {
            for kind in ["candlestick", "line"] {
                let mut data = json!({ "kind": kind, "symbol": symbol, "bars": bars(close) });
                if kind == "line" {
                    data["series"] = json!([close - 3.1, close]);
                }
                let data: ChartData = serde_json::from_value(data).unwrap();
                let change = gist(&data).unwrap().change().unwrap().0;
                for cells in 20..=200 {
                    let rows = small(&data, cells).unwrap();
                    assert!(
                        rows.iter().all(|r| r.width() <= cells),
                        "{symbol} {cells}\n{}",
                        text(&rows)
                    );
                    let first = rows[0].to_string();
                    let price = fixed(close, 2);
                    // After the price stands the whole change or nothing.
                    if let Some((_, after)) = first.split_once(&price) {
                        assert!(
                            after.trim().is_empty() || after.trim() == change,
                            "{symbol} {cells}: {first}"
                        );
                    }
                    assert!(cells < 40 || first.contains(&change), "{symbol} {cells}: {first}");
                }
            }
        }
    }

    #[test]
    fn every_kind_fits_its_card() {
        let series: Vec<f64> = (0..90)
            .map(|i| 100.0 + f64::from(i % 17) - f64::from(i) / 9.0)
            .collect();
        let bars: Vec<Value> = series
            .iter()
            .map(|c| json!({ "o": c - 1.0, "h": c + 2.0, "l": c - 3.0, "c": c, "v": c * 1e4 }))
            .collect();
        let named = json!([{ "label": "FPT", "values": [10, 12, 11] }, { "label": "Tập đoàn Hòa Phát rất dài", "values": [5, 4] }]);
        let level = |p: f64, v: f64| json!({ "price": p, "volume": v });
        for (name, data) in [
            (
                "90 phiên",
                json!({ "kind": "candlestick", "symbol": "FPT", "bars": bars, "times": ["2026-01-02", "2026-06-30"], "unit": "nghìn đồng" }),
            ),
            ("90 điểm", json!({ "kind": "line", "series": series })),
            ("90 điểm", json!({ "kind": "area", "series": series })),
            ("1 điểm", json!({ "kind": "sparkline", "series": [5] })),
            (
                "2 đường",
                json!({ "kind": "multiline", "matrix": [[1, 2, 3], [2, 1]], "labels": ["A", "B"] }),
            ),
            ("+10,0%", json!({ "kind": "compare", "series": named })),
            (
                "(2 điểm)",
                json!({ "kind": "scatter", "points": [{ "x": 1, "y": 2 }, { "x": 3, "y": 5 }, { "x": 3, "y": 1 }], "groups": [0, 0, 1], "labels": ["Ngân hàng", "Thép"] }),
            ),
            (
                "-3,5",
                json!({ "kind": "bar", "series": [5, -3.5, 0], "labels": ["Khối ngoại", "Tự doanh", "x"] }),
            ),
            (
                "50,0%",
                json!({ "kind": "pie", "series": [5, 2, 3], "labels": ["A", "B", "C"] }),
            ),
            ("12/20", json!({ "kind": "donut", "value": 12, "max": 20 })),
            (
                "65%",
                json!({ "kind": "gauge", "value": 65, "max": 100, "unit": "%", "title": "RSI" }),
            ),
            (
                "-20 → 130",
                json!({ "kind": "waterfall", "start": 100, "series": [50, -20], "labels": ["Doanh thu", "Chi phí"] }),
            ),
            (
                "2 nhóm × 2",
                json!({ "kind": "stacked", "matrix": [[1, 2], [3, 4]], "labels": ["Q1", "Q2", "Nợ", "Vốn"] }),
            ),
            (
                "1 ─ 1,5 ─ 2 ─ 2,5 ─ 3",
                json!({ "kind": "boxplot", "matrix": [[3, 1, 2]], "labels": ["P/E"] }),
            ),
            (
                "-0,4",
                json!({ "kind": "heatmap", "matrix": [[1, -0.4], [-0.4, 1]], "labels": ["FPT", "HPG", "FPT", "HPG"] }),
            ),
            (
                "1 thắng, 1 thua",
                json!({ "kind": "winloss", "series": [1.5, -2] }),
            ),
            ("8 khoảng", json!({ "kind": "histogram", "series": series })),
            (
                "90 cột",
                json!({ "kind": "sparkcolumn", "series": series, "dirs": [true] }),
            ),
            (
                "chênh 0,1",
                json!({ "kind": "depth", "bids": [level(27.0, 500.0)], "asks": [level(27.1, 900.0), level(27.2, 100.0)] }),
            ),
            ("Không vẽ được", json!({ "kind": "radar" })),
            ("Không vẽ được", json!({ "kind": "candlestick" })),
        ] {
            for cells in [34, 60, 120] {
                let rows = rows(data.clone(), cells);
                assert!(
                    cells < 120 || text(&rows).contains(name),
                    "{name}\n{}",
                    text(&rows)
                );
            }
        }
    }

    #[test]
    fn up_is_green_and_down_is_red() {
        let bar = |o: f64, c: f64| json!({ "o": o, "h": o.max(c), "l": o.min(c), "c": c });
        let drawn = rows(
            json!({ "kind": "candlestick", "bars": [bar(10.0, 20.0), bar(26.0, 24.0)] }),
            60,
        );
        assert_eq!(
            colors(&drawn, '█')
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            2
        );
        assert!(
            colors(&drawn, '█')
                .iter()
                .all(|c| [theme::TANG, theme::GIAM].contains(c))
        );
        assert!(
            text(&drawn).contains("24,00  ▲ +4,00  +20,00%"),
            "{}",
            text(&drawn)
        );
        // Two tickers never take the board's colours.
        let both = rows(json!({ "kind": "multiline", "matrix": [[1, 2], [2, 1]] }), 60);
        assert_eq!(colors(&both, '●'), [theme::SERIES[0], theme::SERIES[1]]);
    }

    #[test]
    fn figures_and_days_as_vietnamese_writes_them() {
        assert_eq!(
            [number(1234567.891, 2), number(-1234.5, 2), number(0.5, 2)],
            ["1.234.567,89", "-1.234,5", "0,5"]
        );
        assert_eq!(
            [fixed(47.1, 2), fixed(-0.25, 2), signed(1.6, 2)],
            ["47,10", "-0,25", "+1,60"]
        );
        assert_eq!(
            [compact(2.612e9), compact(8.43e6), compact(41_036.0)],
            ["2,61 tỷ", "8,4 tr", "41.036"]
        );
        let of = |list: &[&str]| dates(list.iter().map(|l| (*l).to_owned()).collect());
        assert_eq!(of(&["2026-11-13", "2026-12-25"]), ["13/11", "25/12"]);
        assert_eq!(of(&["2025-03-01", "2026-12-25"]), ["03/2025", "12/2026"]);
        assert_eq!(of(&["2025-12-01", "2026-02-25"]), ["01/12", "25/02"]);
        assert_eq!(
            of(&["2026-12-25T09:15:00", "2026-12-25T14:45"]),
            ["09:15", "14:45"]
        );
        assert_eq!(of(&["Q1", "Q2"]), ["Q1", "Q2"]);
    }

    #[test]
    fn merged_candles_keep_highs_and_lows() {
        let bar = |c: f64, h: f64| Bar {
            o: 1.0,
            h,
            l: 0.5,
            c,
            v: Some(2.0),
        };
        let merged = resample(&[bar(2.0, 9.0), bar(3.0, 4.0), bar(4.0, 5.0), bar(5.0, 6.0)], 2);
        assert_eq!(
            merged.iter().map(|b| (b.h, b.c, b.v)).collect::<Vec<_>>(),
            [(9.0, 3.0, Some(2.0)), (6.0, 5.0, Some(2.0))]
        );
    }

    #[test]
    fn long_lists_are_summed_up() {
        let pie = rows(json!({ "kind": "pie", "series": vec![1.0; 20] }), 80);
        assert!(text(&pie).contains("9 mục khác") && text(&pie).contains("45,0%"));
        assert!(text(&rows(json!({ "kind": "bar", "series": vec![1.0; 40] }), 80)).contains("+10 dòng"));
    }
}
