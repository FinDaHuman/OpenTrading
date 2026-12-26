//! Quotes for the /watchlist panel, from the connected data server.

use crate::tools::ToolRegistry;
use crate::tools::def::ToolContext;
use ot_base::js;
use serde_json::Value;

/// One row of the panel. Fields the server did not send stay empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuoteRow {
    pub symbol: String,
    pub price: Option<f64>,
    pub change_pct: Option<f64>,
    pub volume: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quotes {
    pub rows: Vec<QuoteRow>,
    pub missing: Vec<String>,
    pub source: Option<String>,
    pub as_of: Option<String>,
    pub error: Option<String>,
}

fn pick(row: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|key| match &row[*key] {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok().filter(|v: &f64| v.is_finite()),
        _ => None,
    })
}

/// The envelope of `vn_equity_quote_batch`. Field names differ between upstreams, so each value is looked up
/// under several names.
fn parse_quotes(text: &str, asked: &[String]) -> Quotes {
    let Ok(reply) = serde_json::from_str::<Value>(text) else {
        return Quotes {
            missing: asked.to_vec(),
            error: Some(js::head(text, 200).to_owned()),
            ..Quotes::default()
        };
    };
    let data = &reply["data"];
    let list = [data, &data["quotes"], &data["rows"]]
        .into_iter()
        .find_map(Value::as_array);
    let names = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let mut missing = names(&data["missing"]);
    let mut rows = Vec::new();
    for row in list.into_iter().flatten() {
        missing.extend(names(&row["_missing"]));
        let symbol = ["symbol", "ticker", "code"]
            .iter()
            .find_map(|k| row[*k].as_str().filter(|s| !s.is_empty()));
        if let Some(symbol) = symbol {
            rows.push(QuoteRow {
                symbol: symbol.to_uppercase(),
                price: pick(
                    row,
                    &["close_price", "match_price", "last_price", "close", "price", "c"],
                ),
                change_pct: pick(
                    row,
                    &["percent_change", "pct_change", "change_percent", "changePercent"],
                ),
                volume: pick(
                    row,
                    &[
                        "volume_accumulated",
                        "total_volume",
                        "accumulated_volume",
                        "volume",
                        "v",
                    ],
                ),
            });
        }
    }
    missing.extend(asked.iter().cloned());
    let mut left: Vec<String> = Vec::new();
    for symbol in missing {
        if !left.contains(&symbol) && !rows.iter().any(|r| r.symbol == symbol) {
            left.push(symbol);
        }
    }
    let of = |key: &str| reply["provenance"][key].as_str().map(str::to_owned);
    let error = (reply["availability"] == "unavailable").then(|| {
        let warnings = names(&reply["warnings"]);
        if warnings.is_empty() {
            "nguồn không khả dụng".into()
        } else {
            warnings.join("; ")
        }
    });
    Quotes {
        rows,
        missing: left,
        source: of("source"),
        as_of: of("as_of"),
        error,
    }
}

/// The user's own read, not the model's, so it calls the server's tool directly, whatever the server is named.
pub async fn fetch_quotes(registry: &ToolRegistry, symbols: &[String]) -> Quotes {
    if symbols.is_empty() {
        return Quotes::default();
    }
    let failed = |error: String| Quotes {
        missing: symbols.to_vec(),
        error: Some(error),
        ..Quotes::default()
    };
    let tool = registry
        .list()
        .into_iter()
        .find(|t| t.is_mcp() && t.name.ends_with("__vn_equity_quote_batch"));
    let Some(def) = tool else {
        return failed("Chưa kết nối MCP server có vn_equity_quote_batch (xem /mcp).".into());
    };
    match def
        .tool
        .execute(
            serde_json::json!({ "symbols": symbols }),
            ToolContext::new("watchlist-panel"),
        )
        .await
    {
        Ok(reply) => parse_quotes(&reply.output, symbols),
        // What follows the `;` in a tool error tells the model what to do next.
        Err(error) => failed(error.split(';').next().unwrap_or_default().to_owned()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/tools/watchlist/quotes", "parseQuotes", |a| {
            let asked: Vec<String> = serde_json::from_value(a[1].clone()).unwrap();
            let got = parse_quotes(a[0].as_str().unwrap(), &asked);
            let row = |r: &QuoteRow| json!({ "symbol": r.symbol, "price": r.price, "changePct": r.change_pct, "volume": r.volume });
            let mut out = json!({ "rows": got.rows.iter().map(row).collect::<Vec<_>>(), "missing": got.missing, "source": got.source, "asOf": got.as_of, "error": got.error });
            out.as_object_mut().unwrap().retain(|_, v| !v.is_null());
            out
        });
        let down = parse_quotes(
            r#"{"availability":"unavailable","data":[{"ticker":"vcb","price":"57.1"}]}"#,
            &["VCB".into(), "FPT".into()],
        );
        assert_eq!(
            (down.rows[0].price, down.missing, down.error.as_deref()),
            (Some(57.1), vec!["FPT".to_owned()], Some("nguồn không khả dụng"))
        );
        assert_eq!(parse_quotes("lỗi", &["A".into()]).error.as_deref(), Some("lỗi"));
    }
}
