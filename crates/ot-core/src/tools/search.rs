//! Search over deferred tools: `select:a,b` picks by name, otherwise keywords are scored against name parts,
//! search hints, descriptions and parameter names. Matching ignores Vietnamese diacritics.

use super::def::ToolDef;
use super::patterns::sanitize;
use super::registry::ToolRegistry;
use crate::skills::catalog::fold;
use ot_base::js;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;

pub fn server_prefix(server: &str) -> String {
    format!("mcp__{}__", sanitize(server))
}

fn words(text: &str) -> Vec<String> {
    let folded = fold(text);
    folded
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Full names for what a model wrote: the full name itself, `server/tool`, or just the tool name an MCP
/// server uses. Several matches = ambiguous.
pub fn resolve_tool_name(registry: &ToolRegistry, raw: &str) -> Vec<String> {
    let raw = raw.trim();
    // Some models write `::` for a separator.
    let name = raw.replace("::", if raw.starts_with("mcp__") { "__" } else { "/" });
    if name.is_empty() {
        return Vec::new();
    }
    if registry.get(&name).is_some() {
        return vec![name];
    }
    if let Some((server, tool)) = name.split_once('/').filter(|(server, _)| !server.is_empty()) {
        let full = server_prefix(server) + &sanitize(tool);
        return registry.get(&full).map(|_| full).into_iter().collect();
    }
    let suffix = format!("__{}", sanitize(&name));
    let matching = |d: &Arc<ToolDef>| d.name.starts_with("mcp__") && d.name.ends_with(&suffix);
    registry
        .list()
        .into_iter()
        .filter(matching)
        .map(|d| d.name.clone())
        .collect()
}

/// Vietnamese market terms (without diacritics) → the English words MCP tools are usually described in, so
/// "lịch sử giá" finds `*_history` tools.
const SYNONYMS: [(&str, &str); 38] = [
    ("bao cao tai chinh", "financial statements"),
    ("chi so tai chinh", "ratios"),
    ("lich su gia", "price history ohlcv"),
    ("loc co phieu", "screener"),
    ("phien phan phoi", "distribution"),
    ("lich su", "history"),
    ("khoi ngoai", "foreign"),
    ("nuoc ngoai", "foreign"),
    ("tu doanh", "proprietary selftrading"),
    ("dong tien", "flow money"),
    ("tai chinh", "financial"),
    ("co tuc", "dividends"),
    ("tin tuc", "news"),
    ("ty gia", "fx currency"),
    ("chi so", "index indices"),
    ("ky thuat", "technical signals"),
    ("dinh gia", "valuation"),
    ("co dong", "holders"),
    ("phai sinh", "futures derivative"),
    ("vi mo", "macro"),
    ("lai suat", "rates"),
    ("su kien", "events calendar"),
    ("so lenh", "orderbook"),
    ("danh muc", "portfolio watchlist"),
    ("canh bao", "alert"),
    ("doanh nghiep", "company"),
    ("cong ty", "company"),
    ("the gioi", "world global"),
    ("tien so", "crypto"),
    ("xep hang", "rank ranking top"),
    ("gia", "price quote"),
    ("nen", "candles ohlcv"),
    ("bctc", "financial statements"),
    ("tin", "news"),
    ("vang", "gold"),
    ("nganh", "sector industry"),
    ("loc", "screener screen"),
    ("lich", "calendar"),
];

/// English equivalents for Vietnamese phrases in a (folded) query. The table lists longer phrases first.
fn expand_query(folded: &[String]) -> Vec<String> {
    let mut text = format!(" {} ", folded.join(" "));
    let mut extra = Vec::new();
    for (phrase, english) in SYNONYMS {
        let phrase = format!(" {phrase} ");
        if text.contains(&phrase) {
            extra.extend(english.split(' ').map(str::to_owned));
            text = text.replacen(&phrase, " ", 1);
        }
    }
    extra
}

/// Ranks `candidates` for a keyword query, best first; `+term` must match somewhere.
pub fn score_tools(candidates: &[Arc<ToolDef>], query: &str) -> Vec<(Arc<ToolDef>, u32)> {
    let (required, plain): (Vec<&str>, Vec<&str>) =
        query.split_whitespace().partition(|t| t.starts_with('+'));
    let required: Vec<String> = required.iter().flat_map(|t| words(&t[1..])).collect();
    let plain: Vec<String> = plain.iter().flat_map(|t| words(t)).collect();
    let asked: Vec<String> = required.iter().chain(&plain).cloned().collect();
    let all: Vec<String> = asked.iter().cloned().chain(expand_query(&asked)).collect();
    let mut hits = Vec::new();
    for def in candidates {
        let parts = words(def.name.strip_prefix("mcp__").unwrap_or(&def.name));
        let set = |text: &str| words(text).into_iter().collect::<HashSet<String>>();
        let hint = set(def.search_hint.as_deref().unwrap_or_default());
        let about = set(&def.description);
        let params: HashSet<String> = def.schema["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .flat_map(|(name, _)| std::iter::once(name.clone()).chain(words(name)))
            .collect();
        let score = |term: &String| {
            // Partial matches only for 3+ letters: "co"/"gia" would hit half the catalog.
            let near =
                |p: &String| p.contains(term.as_str()) || (p.len() >= 3 && term.starts_with(p.as_str()));
            let name = if parts.contains(term) {
                12
            } else if term.len() >= 3 && parts.iter().any(near) {
                6
            } else {
                0
            };
            let bonus = |found: bool, points: u32| if found { points } else { 0 };
            name + bonus(hint.contains(term), 4)
                + bonus(about.contains(term), 2)
                + bonus(params.contains(term), 2)
        };
        let total: u32 = all.iter().map(score).sum();
        if total > 0 && required.iter().all(|t| score(t) > 0) {
            hits.push((def.clone(), total));
        }
    }
    hits.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| js::locale_compare(&a.0.name, &b.0.name))
    });
    hits
}

fn clip(text: &str, max: usize) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if js::len(&one) > max {
        format!("{}…", js::head(&one, max - 1))
    } else {
        one
    }
}

fn type_of(schema: &Value) -> String {
    let join = |list: &[Value]| list.iter().map(type_of).collect::<Vec<_>>().join("|");
    if let Some(values) = schema["enum"].as_array().filter(|v| !v.is_empty()) {
        let shown: Vec<String> = values.iter().take(8).map(js::stringify).collect();
        return format!("{}{}", shown.join("|"), if values.len() > 8 { "|…" } else { "" });
    }
    match &schema["type"] {
        Value::Array(names) => names
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("|"),
        Value::String(name) if name == "array" && schema["items"].is_object() => {
            format!("{}[]", type_of(&schema["items"]))
        }
        Value::String(name) => name.clone(),
        _ => match schema["anyOf"].as_array().or(schema["oneOf"].as_array()) {
            Some(union) => join(union),
            None => "any".into(),
        },
    }
}

/// Name, description and a compact parameter list: enough for the model to call the tool.
pub fn describe_tool(registry: &ToolRegistry, def: &ToolDef) -> String {
    let schema = registry.schema_for(def, Default::default());
    let required = |name: &str| {
        schema["required"]
            .as_array()
            .is_some_and(|r| r.iter().any(|r| r == name))
    };
    let params: Vec<String> = schema["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, p)| {
            let mut bits = vec![type_of(p)];
            if required(name) {
                bits.push("required".into());
            }
            if let Some(default) = p.get("default") {
                bits.push(format!("default {}", js::stringify(default)));
            }
            let note = p["description"].as_str().filter(|d| !d.is_empty());
            let note = note.map(|d| format!(" — {}", clip(d, 80))).unwrap_or_default();
            format!("- {name} ({}){note}", bits.join(", "))
        })
        .collect();
    let params = if params.is_empty() {
        "No parameters.".into()
    } else {
        format!("Parameters:\n{}", params.join("\n"))
    };
    // The text the request declares, which may depend on the mode and the other tools.
    format!(
        "## {}\n{}\n{params}",
        def.name,
        clip(&registry.description_of(def), 400)
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn as_before() {
        ot_golden::check_plain("core/tools/search", "expandQuery", |a| {
            serde_json::json!(expand_query(
                &serde_json::from_value::<Vec<String>>(a[0].clone()).unwrap()
            ))
        });
        ot_golden::check_plain("core/mcp/naming", "serverPrefix", |a| {
            server_prefix(a[0].as_str().unwrap()).into()
        });
    }
}
