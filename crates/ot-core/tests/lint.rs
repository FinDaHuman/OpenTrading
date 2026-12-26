//! What the tools say about themselves, as a session offers them: a description says what a tool does, when to
//! use it, and when not to, with the right alternative. The data server's own come from its captured catalog.
#![allow(clippy::unwrap_used)]

use ot_base::js;
use ot_base::paths::Home;
use ot_base::re;
use ot_core::runtime::{Options, Runtime};
use ot_core::tools::registry::{Defer, ToolSetOptions};
use ot_core::tools::search::score_tools;
use serde_json::Value;
use std::collections::BTreeSet;

fn runtime() -> (tempfile::TempDir, Runtime) {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("a").join("w");
    std::fs::create_dir_all(&work).unwrap();
    let runtime = Runtime::open(Home::new(dir.path().join("data")), work, Options::default()).unwrap();
    runtime.reload();
    (dir, runtime)
}

fn plain(text: &str) -> String {
    re!(r"\s+").replace_all(text, " ").trim().to_owned()
}

fn says_when(text: &str) -> bool {
    re!(r"(?i)Dùng khi|Use (for|when|to|this|it)|Dùng để|Dùng lúc").is_match(text)
}

fn says_when_not(text: &str) -> bool {
    re!(r"(?i)Không dùng khi|Do NOT call|Do not use|Not for|Don'?t (use|call)|prefer .* over|use .* instead|dùng .* thay").is_match(text)
}

fn catalog() -> Vec<(String, String)> {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let file = ["..", "..", "tests", "fixtures", "mcp-catalog", "opentrading.json"]
        .iter()
        .fold(file.to_owned(), |p, part| p.join(part));
    let all: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let text = |t: &Value, key: &str| t[key].as_str().unwrap_or_default().to_owned();
    all["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| (text(t, "name"), plain(&text(t, "description"))))
        .collect()
}

/// Tools a model mixes up with each other.
const MIXED_UP: &str = "market_snapshot market_overview brief_build source_status dnse_market_status
    market_candles_batch vn_quote_history vn_equity_ohlcv vn_equity_quote_batch
    news_market news_symbol fireant_thread sentiment_score
    economic_calendar corporate_calendar event_calendar_vn dnse_working_dates exchange_calendar
    valuation_run vs_overview_trading vn_fundamentals financial_ratios peer_compare
    financial_statements financial_detail vs_financeinfo
    money_flow vs_nn_flow dnse_foreign_flow block_trades
    stock_overview vn_company vs_company_info symbol_lookup symbol_resolve
    quant_backtest quant_risk backtest_strategies scenario_simulate stock_screener signals_technical
    dividends_splits insider_trading analyst_consensus web_fetch distribution_count";

#[test]
fn the_data_servers_tools() {
    let catalog = catalog();
    for name in MIXED_UP.split_whitespace() {
        let (_, about) = catalog
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("{name} is gone"));
        assert!(says_when(about) && says_when_not(about), "{name}: {about}");
    }
    let (_dir, runtime) = runtime();
    let known: BTreeSet<String> = catalog
        .iter()
        .map(|(n, _)| n.clone())
        .chain(runtime.registry.names())
        .collect();
    for (name, about) in &catalog {
        // Every description rides on what loads it.
        let cap = match name.as_str() {
            "analyst_consensus" => 1800,
            "backtest_strategies" => 1100,
            _ => 900,
        };
        assert!(js::len(about) <= cap, "{name}: {} characters", js::len(about));
        // "dùng X" names a tool that exists.
        let named = re!(
            r"dùng\s+((?:vn|vs|dnse|market|symbol|signals|stock|financial|valuation|quant|news|brief|economic|corporate|event|block|money|dividends|insider|analyst|web|cycle|backtest)_[a-z0-9_]+)"
        );
        for found in named.captures_iter(about) {
            let tool = found[1].trim_end_matches('_');
            assert!(
                known
                    .iter()
                    .any(|k| k == tool || k.ends_with(&format!("__{tool}"))),
                "{name} names {tool}"
            );
        }
    }
}

#[test]
fn our_own_tools() {
    let (_dir, runtime) = runtime();
    let registry = &runtime.registry;
    for name in [
        "todo_write",
        "ask_user",
        "load_skill",
        "tool_search",
        "current_time",
        "read_result",
        "chart_render",
        "spawn_subagent",
        "read_file",
        "glob_files",
        "grep_files",
        "write_file",
        "edit_file",
        "shell",
        "desk_run",
    ] {
        let def = registry.get(name).unwrap_or_else(|| panic!("no {name}"));
        let variant = def.read_only_variant.clone().into_iter();
        for def in std::iter::once(def).chain(variant) {
            let about = plain(&registry.description_of(&def));
            assert!(says_when(&about), "{name} does not say when: {about}");
            let obvious = matches!(
                name,
                "current_time" | "tool_search" | "load_skill" | "chart_render"
            );
            assert!(
                obvious || says_when_not(&about),
                "{name} does not say when not: {about}"
            );
            let cap = match name {
                // They list the kinds of agents and the playbooks.
                "spawn_subagent" => 2500,
                "desk_run" => 2000,
                _ => 1600,
            };
            assert!(js::len(&about) <= cap, "{name}: {} characters", js::len(&about));
        }
    }
    let todos = plain(&registry.get("todo_write").unwrap().description);
    assert!(
        todos.contains("in_progress") && todos.to_lowercase().contains("mark completed only"),
        "{todos}"
    );
}

#[test]
fn what_is_kept_back_and_what_a_search_finds() {
    let (_dir, runtime) = runtime();
    let registry = &runtime.registry;
    for query in ["tin tức", "tin tức FPT", "thời sự", "news"] {
        assert_eq!(
            score_tools(&registry.list(), query)[0].0.name,
            "web_search",
            "{query}"
        );
    }
    let set = |defer| {
        registry.tool_set(&ToolSetOptions {
            defer,
            ..ToolSetOptions::default()
        })
    };
    let usual = set(Defer::Default);
    for name in ["glob_files", "doctor_local", "web_search"] {
        assert!(usual.names.iter().any(|n| n == name), "{name}");
        assert!(set(Defer::All).deferred.iter().any(|n| n == name), "{name}");
    }
    for name in ["grep_files", "session_list", "send_message", "stop_agent"] {
        assert!(usual.deferred.iter().any(|n| n == name), "{name}");
    }
    // Runs only in a turn that asked for it, so no search may offer it.
    assert!(!usual.names.iter().chain(&usual.deferred).any(|n| n == "desk_run"));
}
