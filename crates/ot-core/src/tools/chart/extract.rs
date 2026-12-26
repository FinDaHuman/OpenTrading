//! Chart data out of a stored tool result. Field names differ between upstreams (vnstock, Vietstock, DNSE,
//! yfinance), so each role is looked up under several names. Nothing is guessed: when no array fits, the error
//! says what was found.

use super::data::Bar;
use crate::tools::envelope::{Units, parse_result, units_of};
use crate::tools::results::{Evidence, Results};
use jiff::Timestamp;
use ot_base::{js, re};
use serde_json::{Map, Value};

type Row = Map<String, Value>;

const OPEN: &[&str] = &["o", "open", "open_price", "openprice", "opening_price"];
const HIGH: &[&str] = &["h", "high", "high_price", "highprice", "highest_price"];
const LOW: &[&str] = &["l", "low", "low_price", "lowprice", "lowest_price"];
const CLOSE: &[&str] = &[
    "c",
    "close",
    "close_price",
    "closeprice",
    "closing_price",
    "adj_close",
    "price",
    "match_price",
    "last",
    "value",
];
const VOLUME: &[&str] = &[
    "v",
    "volume",
    "vol",
    "volume_accumulated",
    "total_volume",
    "nmvolume",
    "match_volume",
];
const TIME: &[&str] = &[
    "t",
    "time",
    "date",
    "trading_date",
    "tradingdate",
    "d",
    "datetime",
    "timestamp",
    "period",
    "month",
    "year",
];
const LABEL: &[&str] = &[
    "symbol",
    "ticker",
    "code",
    "name",
    "label",
    "organ_name",
    "industry",
    "sector",
    "group",
    "basket",
    "asset",
];
/// Fields that can name the arrays under an object, in this order.
const OWNER: &[&str] = &["symbol", "ticker", "code"];

/// Nodes visited per result: deep, wide results stop here.
const VISIT_BUDGET: usize = 5000;
/// Elements of one array walked into: a batch of up to so many symbols is fully seen.
const WALK_ELEMENTS: usize = 50;

fn num(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

/// The row's own spelling of the first of `names` it has.
fn key_of<'a>(row: &'a Row, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .find_map(|name| row.keys().find(|k| k.to_lowercase() == *name))
        .map(String::as_str)
}

fn wanted_key<'a>(row: &'a Row, names: &[&str], wanted: Option<&str>) -> Option<&'a str> {
    match wanted.map(str::to_lowercase) {
        Some(wanted) => key_of(row, &[&wanted]),
        None => key_of(row, names),
    }
}

enum Rows<'a> {
    Numbers(Vec<f64>),
    Objects(Vec<&'a Row>),
}

struct Candidate<'a> {
    path: String,
    rows: Rows<'a>,
    /// Symbol of the object holding the array, or of one above it.
    symbol: Option<String>,
}

impl Candidate<'_> {
    fn len(&self) -> usize {
        match &self.rows {
            Rows::Numbers(rows) => rows.len(),
            Rows::Objects(rows) => rows.len(),
        }
    }

    fn is_ohlc(&self) -> bool {
        matches!(&self.rows, Rows::Objects(rows) if [OPEN, HIGH, LOW, CLOSE].iter().all(|names| key_of(rows[0], names).is_some()))
    }
}

/// A ticker (FPT, VN30, BTC-USD), so a numeric industry code or a status never names data.
fn ticker(v: &Value) -> Option<String> {
    let v = v.as_str()?.trim();
    (re!("^[A-Za-z0-9._-]{2,15}$").is_match(v) && v.contains(|c: char| c.is_ascii_alphabetic()))
        .then(|| v.to_uppercase())
}

/// Every array of objects (with a number) or of numbers, with its path and owning symbol.
fn walk<'a>(
    value: &'a Value,
    path: String,
    depth: u32,
    symbol: Option<String>,
    budget: &mut usize,
    out: &mut Vec<Candidate<'a>>,
) {
    if depth > 6 || *budget == 0 {
        return;
    }
    match value {
        Value::Array(items) => {
            *budget -= 1;
            if items.len() >= 2 && items.iter().all(Value::is_number) {
                let rows = items.iter().filter_map(Value::as_f64).collect();
                return out.push(Candidate {
                    path,
                    rows: Rows::Numbers(rows),
                    symbol,
                });
            }
            let rows: Vec<&Row> = items.iter().filter_map(Value::as_object).collect();
            if rows.len() >= 2 && rows.iter().any(|r| r.values().any(|v| num(Some(v)).is_some())) {
                out.push(Candidate {
                    path: path.clone(),
                    rows: Rows::Objects(rows),
                    symbol: symbol.clone(),
                });
            }
            for (i, item) in items.iter().take(WALK_ELEMENTS).enumerate() {
                walk(
                    item,
                    format!("{path}[{i}]"),
                    depth + 1,
                    symbol.clone(),
                    budget,
                    out,
                );
            }
        }
        Value::Object(row) => {
            *budget -= 1;
            let own = key_of(row, OWNER).and_then(|k| ticker(&row[k])).or(symbol);
            for (key, item) in row {
                let path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                walk(item, path, depth + 1, own.clone(), budget, out);
            }
        }
        _ => {}
    }
}

fn candidates(value: &Value) -> Vec<Candidate<'_>> {
    let mut out = Vec::new();
    walk(value, String::new(), 0, None, &mut VISIT_BUDGET.clone(), &mut out);
    out
}

/// A value as JavaScript's `String()` writes it.
fn text_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => js::stringify(v),
    }
}

/// A time as a day, when it is one.
fn day(v: Option<&Value>) -> String {
    if let Some(n) = v.and_then(Value::as_f64) {
        let ms = if n > 1e12 { n } else { n * 1000.0 };
        let at = (n > 1e9)
            .then(|| Timestamp::from_millisecond(ms as i64).ok())
            .flatten();
        return at.map_or_else(|| js::number(n), |at| at.strftime("%Y-%m-%d").to_string());
    }
    let text = text_of(v);
    let text = text.trim();
    if re!("^[0-9]{4}-[0-9]{2}-[0-9]{2}").is_match(text) {
        text[..10].to_owned()
    } else {
        text.to_owned()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extracted {
    pub r#ref: String,
    /// Symbol named in the result.
    pub symbol: Option<String>,
    pub bars: Vec<Bar>,
    pub series: Vec<f64>,
    pub times: Option<Vec<String>>,
    pub labels: Option<Vec<String>>,
    /// Close went up against the row before.
    pub dirs: Option<Vec<bool>>,
    /// Which field the series came from.
    pub field: Option<String>,
    /// Unit of the drawn field in the server's words.
    pub unit: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Wanted<'a> {
    /// Dotted path of the array inside the result.
    pub path: Option<&'a str>,
    /// Numeric field for single-series charts.
    pub field: Option<&'a str>,
    /// Text field naming each row.
    pub label: Option<&'a str>,
    /// Candles are needed.
    pub ohlc: bool,
    /// Symbol to read from a result holding several.
    pub symbol: Option<&'a str>,
    /// The chart's title ("SHB — 90 ngày"). A leading ticker picks that symbol from a batch, and must not name
    /// another symbol than the data's.
    pub hint: Option<&'a str>,
}

/// A ticker-shaped first word of a title.
fn leading_ticker(hint: Option<&str>) -> Option<&str> {
    let word = re!(r"^\s*([A-Z0-9]{3,10})(?:[^\p{L}\p{N}]|$)")
        .captures(hint?)?
        .get(1)?
        .as_str();
    word.contains(|c: char| c.is_ascii_uppercase()).then_some(word)
}

/// The unit the result gives a field; a key "bid_price_N" stands for bid_price_1, bid_price_2…
fn unit_for(units: &Units, field: &str) -> Option<String> {
    let field = field.to_lowercase();
    let numbered = |name: &str| {
        let n = name
            .strip_suffix('n')
            .filter(|stem| stem.ends_with('_'))
            .and_then(|stem| field.strip_prefix(stem));
        n.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    units
        .get(&field)
        .or_else(|| {
            units
                .iter()
                .find(|(name, _)| numbered(name))
                .map(|(_, unit)| unit)
        })
        .cloned()
}

fn unique(symbols: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    symbols.for_each(|s| {
        if !out.contains(&s) {
            out.push(s);
        }
    });
    out
}

/// A result being read.
struct Source {
    name: String,
    stored: Evidence,
    value: Value,
}

impl Source {
    fn open(results: &Results, name: &str) -> Result<Self, String> {
        let stored = results.recall(name).ok_or_else(|| format!("Result \"{name}\" is no longer in the open session. Call the data tool again and use the new ref."))?;
        let value = parse_result(&stored.text).ok_or_else(|| {
            format!(
                "Result {name} ({}) is not JSON; no numbers can be extracted.",
                stored.tool
            )
        })?;
        Ok(Self {
            name: name.into(),
            stored,
            value,
        })
    }

    /// The arrays fit for the chart, in the result's order.
    fn pool<'a>(all: &'a [Candidate<'a>], ohlc: bool) -> Vec<&'a Candidate<'a>> {
        let candles: Vec<_> = all.iter().filter(|c| c.is_ohlc()).collect();
        if ohlc || !candles.is_empty() {
            candles
        } else {
            all.iter().collect()
        }
    }

    fn extract(&self, results: &Results, want: &Wanted) -> Result<Extracted, String> {
        let (name, all) = (&self.name, candidates(&self.value));
        let mut pool = Self::pool(&all, want.ohlc);
        let known = unique(pool.iter().filter_map(|c| c.symbol.clone()));
        pool.sort_by_key(|c| std::cmp::Reverse(c.len()));
        let named = want
            .symbol
            .map(|s| s.trim().to_uppercase())
            .filter(|s| !s.is_empty());
        let chosen = if let Some(path) = want.path.filter(|p| !p.is_empty()) {
            let found = all.iter().find(|c| c.path == path);
            Some(found.ok_or_else(|| {
                let present: Vec<String> = all
                    .iter()
                    .map(|c| {
                        format!(
                            "{} ({})",
                            if c.path.is_empty() { "(root)" } else { &c.path },
                            c.len()
                        )
                    })
                    .collect();
                format!(
                    "No data array at \"{path}\" in {name}. Present: {}.",
                    if present.is_empty() {
                        "none".into()
                    } else {
                        present.join(", ")
                    }
                )
            })?)
        } else {
            let lead = leading_ticker(want.hint).filter(|l| known.len() > 1 && known.iter().any(|k| k == l));
            match named.clone().or_else(|| lead.map(str::to_owned)) {
                Some(wanted) if !known.is_empty() => {
                    let found = pool.iter().find(|c| c.symbol.as_ref() == Some(&wanted)).copied();
                    Some(found.ok_or_else(|| format!("Result {name} has no data for {wanted}. Tickers in the result: {} — choose with from_symbol.", known.join(", ")))?)
                }
                // Taking the longest array would silently draw the first symbol.
                _ if known.len() > 1 => {
                    return Err(format!(
                        "Result {name} holds several tickers: {}. Choose one with from_symbol (e.g. from_symbol: \"{}\").",
                        known.join(", "),
                        known[0]
                    ));
                }
                _ => pool.first().copied(),
            }
        };
        let tool = &self.stored.tool;
        let chosen = chosen.ok_or_else(|| {
            if want.ohlc {
                format!("Result {name} ({tool}) has no open/high/low/close candle array. Use another kind (line) or call a candle tool.")
            } else {
                format!("Result {name} ({tool}) has no numeric array to draw.")
            }
        })?;
        let units = units_of(&self.value);
        let base = Extracted {
            r#ref: name.clone(),
            ..Extracted::default()
        };
        let mut rows = match &chosen.rows {
            Rows::Numbers(series) => {
                // A column of numbers is named by its key: "data.close" → close.
                let key = re!(r"([^.\[\]]+)$").captures(&chosen.path);
                let unit = key.and_then(|k| unit_for(&units, &k[1]));
                return Ok(Extracted {
                    series: series.clone(),
                    unit,
                    ..base
                });
            }
            Rows::Objects(rows) => rows.clone(),
        };
        let first = rows[0];
        let time = key_of(first, TIME);
        // Some sources list newest first: charts read from old to new.
        if time.is_some_and(|t| text_of(rows[0].get(t)) > text_of(rows[rows.len() - 1].get(t))) {
            rows.reverse();
        }
        let sample = rows[0];
        let symbol = chosen.symbol.clone().or_else(|| self.symbol(&rows));
        self.check_symbol(results, symbol.as_deref(), named.as_deref(), want.hint)?;
        if want.ohlc {
            let key = |names| key_of(sample, names).unwrap_or_default();
            let (o, h, l, c, v) = (key(OPEN), key(HIGH), key(LOW), key(CLOSE), key_of(sample, VOLUME));
            let bar = |r: &Row| {
                Some(Bar {
                    o: num(r.get(o))?,
                    h: num(r.get(h))?,
                    l: num(r.get(l))?,
                    c: num(r.get(c))?,
                    v: v.and_then(|v| num(r.get(v))),
                })
            };
            let (kept, bars): (Vec<&Row>, Vec<Bar>) = rows.iter().filter_map(|r| Some((*r, bar(r)?))).unzip();
            let times = time.map(|t| kept.iter().map(|r| day(r.get(t))).collect());
            return Ok(Extracted {
                symbol,
                bars,
                times,
                unit: unit_for(&units, c),
                ..base
            });
        }
        let own = want.field.filter(|f| !f.is_empty());
        let any = || {
            sample
                .iter()
                .find(|(k, v)| Some(k.as_str()) != time && num(Some(v)).is_some())
                .map(|(k, _)| k.as_str())
        };
        let field = wanted_key(sample, CLOSE, own)
            .or_else(|| any().filter(|_| own.is_none()))
            .ok_or_else(|| {
                let numeric: Vec<&str> = sample
                    .iter()
                    .filter(|(_, v)| num(Some(v)).is_some())
                    .map(|(k, _)| k.as_str())
                    .collect();
                format!(
                    "No field \"{}\" in {name}. Numeric fields: {}.",
                    own.unwrap_or_default(),
                    if numeric.is_empty() {
                        "none".into()
                    } else {
                        numeric.join(", ")
                    }
                )
            })?;
        let (kept, series): (Vec<&Row>, Vec<f64>) =
            rows.iter().filter_map(|r| Some((*r, num(r.get(field))?))).unzip();
        let label = wanted_key(sample, LABEL, want.label.filter(|l| !l.is_empty()));
        let closes: Option<Vec<f64>> =
            key_of(sample, CLOSE).and_then(|c| kept.iter().map(|r| num(r.get(c))).collect());
        Ok(Extracted {
            symbol,
            series,
            times: time.map(|t| kept.iter().map(|r| day(r.get(t))).collect()),
            labels: label.map(|l| kept.iter().map(|r| text_of(r.get(l))).collect()),
            dirs: closes.map(|c| (0..c.len()).map(|i| i == 0 || c[i] >= c[i - 1]).collect()),
            field: Some(field.to_owned()),
            unit: unit_for(&units, field),
            ..base
        })
    }

    /// The symbol a result of one symbol names.
    fn symbol(&self, rows: &[&Row]) -> Option<String> {
        let top = &self.value;
        let direct = top["data"]
            .get("symbol")
            .filter(|v| !v.is_null())
            .or_else(|| top.get("symbol"));
        if let Some(symbol) = direct.and_then(Value::as_str) {
            return Some(symbol.to_uppercase());
        }
        let key = key_of(rows[0], &["symbol", "ticker"])?;
        let first = rows[0][key].as_str()?;
        rows.iter()
            .all(|r| r.get(key).and_then(Value::as_str) == Some(first))
            .then(|| first.to_uppercase())
    }

    /// The data's symbol must be the one the model named: a mismatch would show one symbol's numbers under
    /// another's name.
    fn check_symbol(
        &self,
        results: &Results,
        symbol: Option<&str>,
        named: Option<&str>,
        hint: Option<&str>,
    ) -> Result<(), String> {
        let (name, Some(symbol)) = (&self.name, symbol) else {
            return Ok(());
        };
        if let Some(named) = named {
            return if named == symbol {
                Ok(())
            } else {
                Err(format!(
                    "Result {name} holds {symbol} data, not {named}. Use the ref of the call that fetched {named}."
                ))
            };
        }
        // Only a word that is another stored result's symbol counts: titles often start with KLGD, LNST, ROE,
        // EPS…, which are not tickers.
        let other = |lead: &&str| {
            *lead != symbol
                && results.recent().iter().any(|r| {
                    r.r#ref.as_ref() != Some(name)
                        && parse_result(&r.text).is_some_and(|v| {
                            candidates(&v).iter().any(|c| c.symbol.as_deref() == Some(*lead))
                        })
                })
        };
        match leading_ticker(hint).filter(other) {
            Some(lead) => Err(format!(
                "The chart title starts with \"{lead}\" but {name} holds {symbol} data. Use the ref for {lead}, or if \"{lead}\" is not a ticker, pass from_symbol: \"{symbol}\"."
            )),
            None => Ok(()),
        }
    }
}

pub fn extract(results: &Results, name: &str, want: &Wanted) -> Result<Extracted, String> {
    Source::open(results, name)?.extract(results, want)
}

/// Every series a result holds, one per symbol, for comparisons.
pub fn extract_all(results: &Results, name: &str, field: Option<&str>) -> Result<Vec<Extracted>, String> {
    let source = Source::open(results, name)?;
    let all = candidates(&source.value);
    let known = unique(Source::pool(&all, false).iter().filter_map(|c| c.symbol.clone()));
    if known.len() <= 1 {
        return Ok(vec![source.extract(
            results,
            &Wanted {
                field,
                ..Wanted::default()
            },
        )?]);
    }
    known
        .iter()
        .map(|symbol| {
            source.extract(
                results,
                &Wanted {
                    field,
                    symbol: Some(symbol),
                    ..Wanted::default()
                },
            )
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    pub fn stored(results: &Results, data: &Value) -> String {
        results.remember(Evidence {
            tool: "mcp__ot__history".into(),
            text: data.to_string(),
            ..Evidence::default()
        })
    }

    fn candles(symbol: &str) -> Value {
        json!({ "symbol": symbol, "candles": [
            { "t": "2026-09-03T00:00:00Z", "o": "3", "h": 5, "l": 2, "c": 4, "v": 30 },
            { "t": "2026-09-02", "o": 2, "h": 4, "l": 1, "c": 3, "v": 20 },
            { "t": "2026-09-01", "o": 2, "h": null, "l": 1, "c": 5, "v": 10 },
        ] })
    }

    #[test]
    fn as_before() {
        check_plain("core/tools/chart/extract", "leadingTicker", |a| {
            leading_ticker(a[0].as_str()).into()
        });
    }

    #[test]
    fn candles_oldest_first_and_broken_rows_left_out() {
        let results = Results::default();
        let one = stored(
            &results,
            &json!({ "units": { "o, h, l, c": "đồng" }, "data": candles("fpt") }),
        );
        let got = extract(
            &results,
            &one,
            &Wanted {
                ohlc: true,
                ..Wanted::default()
            },
        )
        .unwrap();
        assert_eq!(
            (got.symbol.as_deref(), got.unit.as_deref()),
            (Some("FPT"), Some("đồng"))
        );
        assert_eq!(got.times.unwrap(), ["2026-09-02", "2026-09-03"]);
        assert_eq!(
            got.bars[1],
            Bar {
                o: 3.0,
                h: 5.0,
                l: 2.0,
                c: 4.0,
                v: Some(30.0)
            }
        );
        let line = extract(
            &results,
            &one,
            &Wanted {
                field: Some("V"),
                ..Wanted::default()
            },
        )
        .unwrap();
        assert_eq!(
            (line.series, line.dirs.unwrap()),
            (vec![10.0, 20.0, 30.0], vec![true, false, true])
        );
        let seconds = stored(
            &results,
            &json!([{ "time": 1_790_000_000, "ty_le": 1.5 }, { "time": 1_790_086_400, "ty_le": 2 }]),
        );
        let got = extract(&results, &seconds, &Wanted::default()).unwrap();
        assert_eq!(
            (got.field.as_deref(), got.times.unwrap()),
            (Some("ty_le"), vec!["2026-09-21".to_owned(), "2026-09-22".into()])
        );
        let plain = stored(
            &results,
            &json!({ "units": { "bid_price_N": "đồng" }, "data": { "bid_price_2": [1, 2, 3] } }),
        );
        assert_eq!(
            extract(&results, &plain, &Wanted::default())
                .unwrap()
                .unit
                .as_deref(),
            Some("đồng")
        );
    }

    #[test]
    fn one_symbols_numbers_never_go_under_anothers_name() {
        let results = Results::default();
        let batch = stored(&results, &json!({ "data": [candles("FPT"), candles("SHB")] }));
        let vcb = stored(&results, &json!({ "data": candles("VCB") }));
        let get = |name: &str, symbol, hint| {
            extract(
                &results,
                name,
                &Wanted {
                    symbol,
                    hint,
                    ..Wanted::default()
                },
            )
        };
        assert!(
            get(&batch, None, None)
                .unwrap_err()
                .contains("holds several tickers: FPT, SHB. Choose one with from_symbol")
        );
        assert!(
            get(&batch, Some("hpg"), None)
                .unwrap_err()
                .contains("has no data for HPG")
        );
        assert_eq!(
            get(&batch, None, Some("SHB — 90 ngày"))
                .unwrap()
                .symbol
                .as_deref(),
            Some("SHB")
        );
        assert_eq!(
            get(&batch, Some("fpt"), Some("SHB")).unwrap().symbol.as_deref(),
            Some("FPT")
        );
        assert!(
            get(&vcb, None, Some("FPT 3 tháng"))
                .unwrap_err()
                .contains("title starts with \"FPT\" but r2 holds VCB data")
        );
        assert!(get(&vcb, None, Some("ROE theo quý")).is_ok());
        assert!(
            get(&vcb, Some("FPT"), None)
                .unwrap_err()
                .contains("Tickers in the result: VCB")
        );
        let both = extract_all(&results, &batch, None).unwrap();
        assert_eq!(
            both.iter()
                .map(|e| e.symbol.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["FPT", "SHB"]
        );
        let path = |path| {
            extract(
                &results,
                &batch,
                &Wanted {
                    path: Some(path),
                    ..Wanted::default()
                },
            )
        };
        assert_eq!(path("data[1].candles").unwrap().symbol.as_deref(), Some("SHB"));
        assert!(
            path("data.x")
                .unwrap_err()
                .contains("Present: data[0].candles (3), data[1].candles (3).")
        );
        for (text, why) in [
            ("không phải JSON", "is not JSON"),
            ("{\"a\": 1}", "no numeric array to draw"),
        ] {
            let name = results.remember(Evidence {
                text: text.into(),
                ..Evidence::default()
            });
            assert!(get(&name, None, None).unwrap_err().contains(why));
        }
        assert!(
            get("r99", None, None)
                .unwrap_err()
                .contains("is no longer in the open session")
        );
    }
}
