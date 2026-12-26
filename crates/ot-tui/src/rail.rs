//! The column at the right of a wide window: tickers of the session with the prices already fetched, what runs,
//! the sources of the last answer, files changed. It asks for nothing and says nothing that is not on record.

use crate::app::App;
use crate::chat::{Call, CallState, Item, playbook_name, progress_of, steps};
use crate::ui::markdown::direction;
use crate::ui::text::{pad_left, truncate, wrap};
use crate::ui::theme::{self, bold, fg};
use jiff::civil::Date;
use ot_core::tools::chart::ChartData;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::text::{Line, Span};
use serde_json::Value;

/// From this width on there is room for it.
pub const FROM: u16 = 150;
pub const WIDE: u16 = 44;
pub const GAP: u16 = 4;

#[derive(Clone, Debug, PartialEq)]
struct Quote {
    symbol: String,
    /// In thousands of dong, as the board writes it.
    price: f64,
    /// Against the session before.
    change: Option<f64>,
    day: Date,
}

/// An older price says nothing about now. Tết closes the market for more than a week.
const RECENT_DAYS: i32 = 14;

/// Kept as results come: reading them again for every frame would cost too much.
#[derive(Default)]
pub struct Rail {
    quotes: Vec<Quote>,
    files: Vec<String>,
}

/// Three letters of a stock; indexes and what is not counted in dong have codes that look the same.
fn is_ticker(text: &str) -> bool {
    text.len() == 3
        && text.starts_with(|c: char| c.is_ascii_uppercase())
        && text.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && ![
            "VNI", "HNX", "UPC", "XAU", "XAG", "BTC", "ETH", "USD", "EUR", "JPY", "CNY", "WTI", "DXY", "SPX",
            "DJI",
        ]
        .contains(&text)
}

/// Thousands of dong in one unit of a tool's prices: from what the result says of itself, else from what is known
/// of the tool. None: not a price of Vietnamese stocks, or nobody says in what. Never from the size of the
/// figure: 900 is a price in dong as well as in thousands.
fn unit_of(tool: &str, result: &Value) -> Option<f64> {
    let known = match tool.strip_prefix("mcp__opentrading__")? {
        "vn_equity_ohlcv" | "vn_quote_history" => 1.0,
        "vn_equity_quote_batch" => 0.001,
        _ => return None,
    };
    let Some(units) = result["units"].as_object().filter(|u| !u.is_empty()) else {
        return Some(known);
    };
    let said = units
        .iter()
        .find(|(k, _)| k.split(", ").any(|k| matches!(k, "c" | "close" | "close_price")))?;
    let said = said.1.as_str()?.to_lowercase();
    if said.starts_with("nghìn đồng") {
        Some(1.0)
    } else {
        said.starts_with("đồng").then_some(0.001)
    }
}

fn day_of(v: &Value) -> Option<Date> {
    // Milliseconds, from the price board.
    if let Some(at) = v.as_i64().filter(|ms| *ms > 1_000_000_000_000) {
        return Some(crate::ui::clock::vietnam(at).date());
    }
    v.as_str()?.get(..10)?.parse().ok()
}

fn days_between(from: Date, to: Date) -> i32 {
    from.until(to).map_or(i32::MAX, |span| span.get_days())
}

/// Bars of a week or a month: the change between two of them is not that of a day.
pub fn is_longer_than_a_day(times: &[String]) -> bool {
    let days: Vec<Date> = times.iter().filter_map(|t| day_of(&t.as_str().into())).collect();
    let nearest = days.windows(2).map(|w| days_between(w[0], w[1]).abs()).min();
    days.len() == times.len() && nearest.is_some_and(|n| n > 4)
}

/// The last close and its day, with the change when the bars are daily: neighbours a day apart are in every daily
/// series and in no weekly one.
fn last_of(mut days: Vec<(Date, f64)>) -> Option<(Date, f64, Option<f64>)> {
    // Newest first or last, by source.
    days.sort_by_key(|d| d.0);
    let nearest = days.windows(2).map(|w| days_between(w[0].0, w[1].0)).min();
    let (day, price) = *days.last()?;
    // A bar of a week is dated by its first day: its close belongs to another one.
    if nearest.is_some_and(|n| n > 4) {
        return None;
    }
    let before = days.len().checked_sub(2).map(|i| days[i].1);
    let change = before
        .filter(|b| *b > 0.0 && nearest == Some(1))
        .map(|b| (price - b) / b * 100.0);
    Some((day, price, change))
}

/// The price an object holds beside its "symbol", or of its last candle.
fn quote_of(object: &serde_json::Map<String, Value>, unit: f64) -> Option<Quote> {
    let symbol = object
        .get("symbol")
        .or_else(|| object.get("ticker"))?
        .as_str()
        .filter(|s| is_ticker(s))?;
    let number = |o: &serde_json::Map<String, Value>| {
        let keys = ["c", "close", "close_price"];
        keys.iter().find_map(|k| o.get(*k)?.as_f64()).filter(|v| *v > 0.0)
    };
    let day = |o: &serde_json::Map<String, Value>| {
        let keys = ["t", "time", "date", "trading_date"];
        keys.iter().find_map(|k| day_of(o.get(*k)?))
    };
    let bars = ["candles", "bars", "data", "rows"]
        .iter()
        .find_map(|k| object.get(*k)?.as_array());
    let (day, price, change) = if let Some(bars) = bars.filter(|d| !d.is_empty()) {
        let bars = bars.iter().filter_map(Value::as_object);
        last_of(bars.filter_map(|b| Some((day(b)?, number(b)?))).collect())?
    } else {
        let change = ["change_pct", "pct_change", "percent_change"]
            .iter()
            .find_map(|k| object.get(*k)?.as_f64());
        (day(object)?, number(object)?, change)
    };
    Some(Quote {
        symbol: symbol.to_owned(),
        price: price * unit,
        change,
        day,
    })
}

fn quotes_in(value: &Value, unit: f64, out: &mut Vec<Quote>, depth: usize) {
    if depth > 6 || out.len() >= 8 {
        return;
    }
    match value {
        Value::Object(object) => {
            if let Some(quote) = quote_of(object, unit) {
                out.push(quote);
            } else {
                object.values().for_each(|v| quotes_in(v, unit, out, depth + 1));
            }
        }
        Value::Array(list) => list.iter().for_each(|v| quotes_in(v, unit, out, depth + 1)),
        _ => {}
    }
}

impl Rail {
    /// The newest day stays, whatever was asked for last.
    fn put(&mut self, quote: Quote) {
        let newer = |q: &Quote| q.symbol == quote.symbol && q.day > quote.day;
        if self.quotes.iter().any(newer) {
            return;
        }
        self.quotes.retain(|q| q.symbol != quote.symbol);
        self.quotes.insert(0, quote);
        self.quotes.truncate(8);
    }

    pub fn heard(&mut self, call: &Call) {
        // One bar alone does not show how long it is; the call says it.
        let long = ot_base::re!(r#"(?i)\b(1?w|1wk|weekly|week|monthly|month|1mo)\b|\b1?M\b"#);
        if long.is_match(call.label.split_once('(').map_or("", |(_, args)| args)) {
            return;
        }
        if call.state != CallState::Ok {
            return;
        }
        if matches!(call.name.as_str(), "write_file" | "edit_file") {
            let file = steps::named(call).1;
            self.files.retain(|f| *f != file);
            self.files.insert(0, file);
            self.files.truncate(6);
        } else if call.name.starts_with("mcp__opentrading__") && call.output.len() < 400_000 {
            let Some(start) = call.output.find('{') else {
                return;
            };
            let mut read = serde_json::Deserializer::from_str(&call.output[start..]).into_iter::<Value>();
            if let Some(Ok(value)) = read.next() {
                let Some(unit) = unit_of(&call.name, &value) else {
                    return;
                };
                let mut found = Vec::new();
                quotes_in(&value, unit, &mut found, 0);
                found.into_iter().rev().for_each(|q| self.put(q));
            }
        }
    }

    pub fn drew(&mut self, chart: &ChartData) {
        let unit = match chart.unit.as_deref().unwrap_or_default().to_lowercase().trim() {
            "nghìn đồng" | "nghìn vnd" | "nghìn đ" => 1.0,
            "đồng" | "vnd" | "vnđ" | "đ" => 0.001,
            _ => return,
        };
        let symbol = chart.symbol.clone().filter(|s| is_ticker(s));
        let (Some(symbol), Some(bars), Some(times)) = (symbol, &chart.bars, &chart.times) else {
            return;
        };
        if bars.len() != times.len() {
            return;
        }
        let days = times.iter().zip(bars);
        let days = days.filter_map(|(t, b)| Some((day_of(&t.as_str().into())?, b.c)));
        if let Some((day, price, change)) = last_of(days.collect()) {
            self.put(Quote {
                symbol,
                price: price * unit,
                change,
                day,
            });
        }
    }
}

type Section = (&'static str, Vec<Line<'static>>);

fn row(left: Vec<Span<'static>>, right: String, color: Color, cells: usize) -> Line<'static> {
    let mut line = steps::ends(left, right, cells).line;
    if let Some(last) = line.spans.last_mut() {
        last.style = fg(color);
    }
    line
}

fn quotes(rail: &Rail, today: Date, cells: usize) -> Option<Section> {
    let recent = |q: &&Quote| (-1..=RECENT_DAYS).contains(&days_between(q.day, today));
    let shown: Vec<&Quote> = rail.quotes.iter().filter(recent).collect();
    let one = |q: &Quote| {
        let price = pad_left(&crate::ui::chart::fixed(q.price, 2), 8);
        let left = vec![
            Span::styled(format!("{:<5}", q.symbol), fg(theme::TX2)),
            Span::styled(price, bold(theme::TX)),
            Span::styled(q.day.strftime("  %d/%m").to_string(), fg(theme::TX3)),
        ];
        match q.change {
            Some(c) => row(
                left,
                format!("{}%", crate::ui::chart::signed(c, 2)),
                direction(c >= 0.0),
                cells,
            ),
            None => Line::from(left),
        }
    };
    let mut lines: Vec<Line> = shown.iter().map(|q| one(q)).collect();
    lines.push(Line::styled("Giá đã lấy trong phiên, nghìn đồng", fg(theme::TX3)));
    (!shown.is_empty()).then_some(("Mã trong phiên này", lines))
}

impl App {
    fn running(&self, cells: usize) -> Option<Section> {
        let mut lines = Vec::new();
        for run in self.runs.values().filter(|r| r.status.is_live()) {
            let (done, all) = progress_of(run, self.rt.desk.playbooks());
            let left = vec![
                Span::styled("• ", fg(theme::XANH)),
                Span::styled(playbook_name(&run.playbook).to_owned(), fg(theme::TX)),
            ];
            lines.push(row(left, format!("{done}/{all} agent"), theme::TX3, cells));
        }
        let own = self
            .agents
            .values()
            .filter(|a| a.desk_run.is_none() && a.status.is_active());
        for agent in own.take(4) {
            let text = truncate(&agent.description, cells.saturating_sub(2));
            lines.push(Line::from(vec![
                Span::styled("• ", fg(theme::XANH)),
                Span::styled(text, fg(theme::TX)),
            ]));
        }
        (!lines.is_empty()).then_some(("Đang chạy", lines))
    }

    /// The "Nguồn" lines of the last answer, when it gives them.
    fn sources(&self, cells: usize) -> Option<Section> {
        let answer = self.chat.entries().iter().rev().find_map(|e| match &e.item {
            Item::Answer { text, done: true } => Some(text),
            _ => None,
        })?;
        let said = ot_base::re!(r"(?im)^\s*[*_>-]*\s*\**Nguồn\**\s*:?\**\s*:?\s*(.+)$").captures_iter(answer);
        let plain = |t: &str| t.replace(['*', '`'], "").trim().to_owned();
        let lines: Vec<Line> = said
            .take(4)
            .flat_map(|m| {
                wrap(&[Span::styled(plain(&m[1]), fg(theme::TX2))], cells)
                    .into_iter()
                    .take(3)
            })
            .map(|w| Line::from(w.spans))
            .collect();
        (!lines.is_empty()).then_some(("Nguồn của câu trả lời", lines))
    }

    pub fn draw_rail(&self, area: Rect, buffer: &mut Buffer) {
        let cells = usize::from(area.width) - 4;
        let files = |f: &String| {
            Line::from(vec![
                Span::styled("+ ", fg(theme::TANG)),
                Span::styled(crate::ui::text::keep_end(f, cells - 2), fg(theme::TX2)),
            ])
        };
        let files: Vec<Line> = self.rail.files.iter().map(files).collect();
        let sections = [
            quotes(&self.rail, crate::ui::clock::vietnam(self.now()).date(), cells),
            self.running(cells),
            self.sources(cells),
            (!files.is_empty()).then_some(("File đã đổi", files)),
        ];
        let mut y = area.y;
        for (title, lines) in sections.into_iter().flatten() {
            let tall = lines.len() as u16 + 3;
            if y + tall > area.bottom() {
                break;
            }
            for y in y..y + tall {
                for x in area.x..area.right() {
                    buffer[(x, y)].set_bg(theme::PANEL);
                }
            }
            buffer.set_string(area.x + 2, y + 1, title, bold(theme::TX).bg(theme::PANEL));
            for (i, line) in lines.iter().enumerate() {
                buffer.set_line(area.x + 2, y + 2 + i as u16, line, cells as u16);
            }
            y += tall + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(tool: &str, output: &str) -> Call {
        Call {
            name: format!("mcp__opentrading__{tool}"),
            state: CallState::Ok,
            output: output.into(),
            ..Call::default()
        }
    }

    fn heard(tool: &str, output: &str) -> Vec<Quote> {
        let mut rail = Rail::default();
        rail.heard(&result(tool, output));
        rail.quotes
    }

    fn on(text: &str) -> Date {
        text.parse().unwrap_or_default()
    }

    #[test]
    fn the_real_servers_answers() {
        for (file, count) in [
            ("vn_equity_ohlcv", 1),
            ("vn_equity_ohlcv_units", 1),
            ("vn_quote_history", 1),
            ("vn_equity_quote_batch", 2),
            ("vn_equity_quote_batch_units", 2),
        ] {
            let path = ot_golden::path(&format!("../fixtures/mcp-results/{file}.json"));
            let tool = file.trim_end_matches("_units");
            let found = heard(tool, &std::fs::read_to_string(path).unwrap_or_default());
            assert!(found.len() >= count, "{file}: {found:?}");
            let fine = |q: &Quote| {
                q.price > 5.0 && q.price < 300.0 && q.change.is_some() && q.day > on("2026-10-01")
            };
            assert!(found.iter().all(fine), "{file}: {found:?}");
        }
    }

    #[test]
    fn no_price_rather_than_a_wrong_one() {
        let batch = r#"{"data":{"quotes":[{"symbol":"HNG","time":"2026-12-25","close_price":900,"percent_change":1.1}]}}"#;
        assert_eq!(heard("vn_equity_quote_batch", batch)[0].price, 0.9);
        let bars = |list: &str| format!(r#"{{"data":{{"symbol":"FPT","candles":[{list}]}}}}"#);
        let daily = bars(r#"{"t":"2026-12-25","c":47.1},{"t":"2026-12-24","c":45.5}"#);
        let found = heard("vn_quote_history", &daily);
        assert_eq!((found[0].price, found[0].day), (47.1, on("2026-12-25")));
        assert!((found[0].change.unwrap_or(0.0) - 3.516).abs() < 0.01);
        // The change of a week is not one of a day.
        let weekly = bars(r#"{"t":"2026-12-18","c":40},{"t":"2026-12-25","c":44}"#);
        assert!(heard("vn_quote_history", &weekly).is_empty());
        // Also when there is only one, which the call tells.
        let one = bars(r#"{"t":"2026-12-21","c":44}"#);
        for (label, count) in [
            ("x(HPG, interval=1W)", 0),
            ("x(HPG, 1M)", 0),
            ("x(HPG, 1D)", 1),
            ("x(VCB)", 1),
        ] {
            let mut rail = Rail::default();
            let call = result("vn_quote_history", &one);
            rail.heard(&Call {
                label: label.into(),
                ..call
            });
            assert_eq!(rail.quotes.len(), count, "{label}");
        }
        // Other tools, units nobody names, no day, an index.
        assert!(heard("vn_forex_ohlcv", &daily).is_empty() && heard("vn_index_ohlcv", &daily).is_empty());
        assert!(
            heard(
                "vn_quote_history",
                &daily.replacen('{', r#"{"units":{"close":"điểm"},"#, 1)
            )
            .is_empty()
        );
        assert!(heard("vn_quote_history", r#"{"symbol":"FPT","close":47.1}"#).is_empty());
        assert!(heard("vn_quote_history", &daily.replace("FPT", "VNI")).is_empty());
        // An older day asked for later does not replace a newer one, and an old one alone is not shown.
        let mut rail = Rail::default();
        rail.heard(&result("vn_quote_history", &daily));
        let old = bars(r#"{"t":"2020-12-30","c":58},{"t":"2020-12-31","c":59.2}"#);
        rail.heard(&result("vn_quote_history", &old));
        assert_eq!(rail.quotes[0].price, 47.1);
        assert!(
            quotes(&rail, on("2026-12-26"), 40).is_some() && quotes(&rail, on("2027-02-01"), 40).is_none()
        );
    }
}
