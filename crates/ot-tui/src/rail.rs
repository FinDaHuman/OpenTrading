//! The column at the right of a wide window: tickers of the session with the prices already fetched, what runs,
//! the sources of the last answer, files changed. It asks for nothing and says nothing that is not on record.

use crate::app::App;
use crate::chat::{Call, CallState, Item, playbook_name, progress_of, steps};
use crate::ui::markdown::direction;
use crate::ui::text::{pad_left, truncate, wrap};
use crate::ui::theme::{self, bold, fg};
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
    day: Option<String>,
}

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

/// The data server's tools for prices of Vietnamese stocks: "nghìn đồng" must be true of every row.
fn is_board(tool: &str) -> bool {
    let known = ["equity", "vn_quote", "market_price", "dnse_ohlc"];
    tool.strip_prefix("mcp__opentrading__")
        .is_some_and(|tool| known.iter().any(|k| tool.contains(k)))
}

/// Some sources write 47100 for what the board calls 47,1.
fn thousands(v: f64) -> f64 {
    if v >= 1000.0 { v / 1000.0 } else { v }
}

fn day_of(v: &Value) -> Option<String> {
    // Milliseconds, from the price board.
    if let Some(at) = v.as_i64().filter(|ms| *ms > 1_000_000_000_000) {
        return Some(crate::ui::clock::vietnam(at).strftime("%d/%m").to_string());
    }
    let text = v.as_str()?;
    let m = ot_base::re!(r"^[0-9]{4}-([0-9]{2})-([0-9]{2})").captures(text)?;
    Some(format!("{}/{}", &m[2], &m[1]))
}

/// The price an object holds beside its "symbol", or of its last candle.
fn quote_of(object: &serde_json::Map<String, Value>) -> Option<Quote> {
    let symbol = object
        .get("symbol")
        .or_else(|| object.get("ticker"))?
        .as_str()
        .filter(|s| is_ticker(s))?;
    let number = |o: &serde_json::Map<String, Value>, keys: &[&str]| {
        keys.iter().find_map(|k| o.get(*k)?.as_f64()).filter(|v| *v > 0.0)
    };
    const CLOSE: [&str; 7] = [
        "c",
        "close",
        "close_price",
        "last",
        "last_price",
        "match_price",
        "price",
    ];
    let days = ["candles", "bars", "data", "rows"]
        .iter()
        .find_map(|k| object.get(*k)?.as_array());
    if let Some(days) = days.filter(|d| !d.is_empty()) {
        let mut days: Vec<(String, f64)> = days
            .iter()
            .filter_map(Value::as_object)
            .filter_map(|d| {
                let at = ["t", "time", "date"].iter().find_map(|k| d.get(*k)?.as_str())?;
                Some((at.to_owned(), number(d, &CLOSE)?))
            })
            .collect();
        // Newest first or last, by source.
        days.sort_by(|a, b| a.0.cmp(&b.0));
        let (at, price) = days.last()?.clone();
        let before = days.len().checked_sub(2).map(|i| days[i].1);
        return Some(Quote {
            symbol: symbol.to_owned(),
            price: thousands(price),
            change: before.map(|b| (price - b) / b * 100.0),
            day: day_of(&at.into()),
        });
    }
    Some(Quote {
        symbol: symbol.to_owned(),
        price: thousands(number(object, &CLOSE)?),
        change: ["change_pct", "pct_change", "percent_change"]
            .iter()
            .find_map(|k| object.get(*k)?.as_f64()),
        day: ["date", "time", "as_of", "trading_date"]
            .iter()
            .find_map(|k| day_of(object.get(*k)?)),
    })
}

fn quotes_in(value: &Value, out: &mut Vec<Quote>, depth: usize) {
    if depth > 6 || out.len() >= 8 {
        return;
    }
    match value {
        Value::Object(object) => {
            if let Some(quote) = quote_of(object) {
                out.push(quote);
            } else {
                object.values().for_each(|v| quotes_in(v, out, depth + 1));
            }
        }
        Value::Array(list) => list.iter().for_each(|v| quotes_in(v, out, depth + 1)),
        _ => {}
    }
}

impl Rail {
    fn put(&mut self, quote: Quote) {
        self.quotes.retain(|q| q.symbol != quote.symbol);
        self.quotes.insert(0, quote);
        self.quotes.truncate(8);
    }

    pub fn heard(&mut self, call: &Call) {
        if call.state != CallState::Ok {
            return;
        }
        if matches!(call.name.as_str(), "write_file" | "edit_file") {
            let file = steps::named(call).1;
            self.files.retain(|f| *f != file);
            self.files.insert(0, file);
            self.files.truncate(6);
        } else if is_board(&call.name) && call.output.len() < 400_000 {
            let Some(start) = call.output.find('{') else {
                return;
            };
            let mut read = serde_json::Deserializer::from_str(&call.output[start..]).into_iter::<Value>();
            if let Some(Ok(value)) = read.next() {
                let mut found = Vec::new();
                quotes_in(&value, &mut found, 0);
                found.into_iter().rev().for_each(|q| self.put(q));
            }
        }
    }

    pub fn drew(&mut self, chart: &ChartData) {
        let unit = chart.unit.as_deref().unwrap_or_default().to_lowercase();
        let in_dong = unit.contains("đồng") || unit.contains("vnd") || unit.contains("vnđ");
        let symbol = chart.symbol.clone().filter(|s| in_dong && is_ticker(s));
        let bars = chart.bars.as_deref().unwrap_or_default();
        let (Some(symbol), Some(last)) = (symbol, bars.last()) else {
            return;
        };
        let before = bars.len().checked_sub(2).map(|i| bars[i].c);
        self.put(Quote {
            symbol,
            price: thousands(last.c),
            change: before.filter(|b| *b > 0.0).map(|b| (last.c - b) / b * 100.0),
            day: chart
                .times
                .as_ref()
                .and_then(|t| day_of(&t.last()?.as_str().into())),
        });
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

fn quotes(rail: &Rail, cells: usize) -> Option<Section> {
    let one = |q: &Quote| {
        let price = pad_left(&crate::ui::chart::fixed(q.price, 2), 8);
        let left = vec![
            Span::styled(format!("{:<5}", q.symbol), fg(theme::TX2)),
            Span::styled(price, bold(theme::TX)),
            Span::styled(
                q.day.as_ref().map(|d| format!("  {d}")).unwrap_or_default(),
                fg(theme::TX3),
            ),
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
    let mut lines: Vec<Line> = rail.quotes.iter().map(one).collect();
    lines.push(Line::styled("Giá đã lấy trong phiên, nghìn đồng", fg(theme::TX3)));
    (!rail.quotes.is_empty()).then_some(("Mã trong phiên này", lines))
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
            quotes(&self.rail, cells),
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

    fn heard(output: &str) -> Vec<Quote> {
        let mut rail = Rail::default();
        rail.heard(&Call {
            name: "mcp__opentrading__vn_quote_history".into(),
            state: CallState::Ok,
            output: output.into(),
            ..Call::default()
        });
        rail.quotes
    }

    #[test]
    fn prices_from_what_was_fetched() {
        let candles = r#"[ref r1] {"units":{},"data":{"symbol":"FPT","candles":[{"t":"2026-12-25","c":47.1},{"t":"2026-12-24","c":45.5}]}}
[Nguồn: MCP opentrading]"#;
        let found = heard(candles);
        assert_eq!(
            (found[0].symbol.as_str(), found[0].price, found[0].day.as_deref()),
            ("FPT", 47.1, Some("25/12"))
        );
        assert!((found[0].change.unwrap_or(0.0) - 3.516).abs() < 0.01);
        let many = heard(
            r#"{"data":[{"symbol":"VCB","close":43950},{"symbol":"VNINDEX","close":1700},{"symbol":"BID","price":23.0,"change_pct":-1.2}]}"#,
        );
        assert_eq!(
            many.iter()
                .map(|q| (q.symbol.as_str(), q.price))
                .collect::<Vec<_>>(),
            [("VCB", 43.95), ("BID", 23.0)]
        );
        for (tool, yes) in [
            ("mcp__opentrading__vn_equity_ohlcv", true),
            ("mcp__opentrading__vn_forex_ohlcv", false),
            ("mcp__opentrading__vn_index_ohlcv", false),
            ("mcp__other__quote", false),
        ] {
            assert_eq!(is_board(tool), yes, "{tool}");
        }
        assert!(heard(r#"{"symbol":"VNI","close":1700}"#).is_empty());
        // What the real server answers.
        for (file, symbol) in [
            ("vn_equity_ohlcv", "FPT"),
            ("vn_quote_history", "FPT"),
            ("vn_equity_quote_batch", ""),
        ] {
            let path = ot_golden::path(&format!("../fixtures/mcp-results/{file}.json"));
            let found = heard(&std::fs::read_to_string(path).unwrap_or_default());
            assert!(!found.is_empty(), "{file}");
            assert!(symbol.is_empty() || found[0].symbol == symbol, "{found:?}");
            assert!(
                found.iter().all(|q| q.price > 1.0 && q.price < 1000.0),
                "{file}: {found:?}"
            );
        }
        assert!(heard("không có gì").is_empty() && heard(r#"{"symbol":"FPT","pe":12}"#).is_empty());
    }
}
