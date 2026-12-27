//! Personal watchlists in `<home>/watchlists.json`: this user's own tracking, available offline, as opposed to
//! the MCP server's team-shared `watchlist_*` tools. The /watchlist panel uses the same functions; the user's
//! own edits there need no approval, since they never go through the model.

mod quotes;
mod store;

pub use quotes::{QuoteRow, Quotes, fetch_quotes};
pub use store::{Watchlist, Watchlists, parse_symbols};

use crate::prompt::assemble::LOCAL_SOURCE;
use crate::tool_schema;
use crate::tools::def::{Annotations, Reply, Tool, ToolContext, ToolDef};
use async_trait::async_trait;
use ot_base::paths::Home;
use serde_json::{Value, json};
use std::sync::Arc;

struct WatchlistLocal(Watchlists);

/// One tool with the operation in `action`: seven tools would cost about 3 KB of schema per request for
/// something most turns never touch. list and get run without approval; the others ask, `delete` on its own
/// scope.
pub fn watchlist_local(home: &Home) -> ToolDef {
    let tool = || WatchlistLocal(Watchlists::new(home));
    let full = tool_schema!("watchlist_local");
    let only_reads = json!({
        "type": "object",
        "properties": { "action": { "type": "string", "enum": ["list", "get"] }, "name": full["properties"]["name"] },
        "required": ["action"],
        "additionalProperties": false
    });
    let reads = ToolDef {
        deferrable: true,
        source: Some(LOCAL_SOURCE.into()),
        ..ToolDef::new(
            "watchlist_local",
            "Views the PERSONAL watchlists on this machine: list (every list) or get (the tickers of one list).",
            only_reads,
            tool(),
        )
    };
    let about = "PERSONAL watchlists on this machine (not shared with a team; team lists use the MCP server's watchlist_* tools). action: list, get, create, add, remove (tickers are upper-cased and de-duplicated), rename, delete.";
    ToolDef {
        read_only: false,
        deferrable: true,
        source: Some(LOCAL_SOURCE.into()),
        read_only_variant: Some(Arc::new(reads)),
        ..ToolDef::new("watchlist_local", about, full, tool())
    }
}

#[async_trait]
impl Tool for WatchlistLocal {
    fn summarize(&self, input: &Value) -> Option<String> {
        let mut out = format!("watchlist_local {}", input["action"].as_str()?);
        let symbols = input["symbols"].as_array().map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(",")
        });
        let to = input["to"].as_str().map(|to| format!("→ {to}"));
        for part in [input["name"].as_str().map(str::to_owned), symbols, to]
            .into_iter()
            .flatten()
            .filter(|p| !p.is_empty())
        {
            out += &format!(" {part}");
        }
        Some(out)
    }

    fn annotations(&self, input: &Value) -> Option<Annotations> {
        (input["action"] == "delete").then(|| Annotations {
            destructive: Some(true),
            ..Annotations::default()
        })
    }

    fn ask_for(&self, input: &Value) -> Option<String> {
        match input["action"].as_str() {
            Some("list" | "get") => None,
            Some("delete") => Some("xoa".into()),
            _ => Some("ghi".into()),
        }
    }

    fn asks_per_call(&self) -> bool {
        true
    }

    async fn execute(&self, input: Value, _: ToolContext) -> Result<Reply, String> {
        let lists = self.0.clone();
        // Another process may hold the file for a while.
        let done = tokio::task::spawn_blocking(move || run(&lists, &input)).await;
        done.map_err(|e| e.to_string())?.map(Reply::from)
    }
}

fn run(lists: &Watchlists, input: &Value) -> Result<String, String> {
    let action = input["action"].as_str().unwrap_or_default();
    let needs = |field: &str| format!("action \"{action}\" needs the {field} field.");
    let text = |field: &str| {
        input[field]
            .as_str()
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| needs(field))
    };
    let symbols: Vec<String> = input["symbols"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let some = || {
        if symbols.is_empty() {
            Err(needs("symbols"))
        } else {
            Ok(&symbols[..])
        }
    };
    let shown = |list: &[String]| {
        if list.is_empty() {
            "(empty)".into()
        } else {
            list.join(", ")
        }
    };
    match action {
        "list" => {
            let all = lists.read()?;
            let lines: Vec<String> = all
                .iter()
                .map(|(name, list)| format!("- {name}: {}", shown(&list.symbols)))
                .collect();
            Ok(if lines.is_empty() {
                "No personal watchlists yet.".into()
            } else {
                lines.join("\n")
            })
        }
        "get" => {
            let list = lists.get(text("name")?)?;
            Ok(format!(
                "\"{}\" ({} tickers, updated {}): {}",
                list.name,
                list.symbols.len(),
                list.updated_at,
                shown(&list.symbols)
            ))
        }
        "create" => lists.create(text("name")?, &symbols),
        "add" => lists.add(text("name")?, some()?),
        "remove" => lists.remove(text("name")?, some()?),
        "rename" => lists.rename(text("name")?, text("to")?),
        "delete" => lists.delete(text("name")?),
        other => Err(format!("Unknown action \"{other}\".")),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::registry::golden::check_defs;

    #[tokio::test]
    async fn one_tool_for_every_action() {
        let dir = tempfile::tempdir().unwrap();
        let def = watchlist_local(&Home::new(dir.path()));
        let reads = def.read_only_variant.clone().unwrap();
        assert!(reads.read_only && !reads.schema.to_string().contains("delete"));
        for (action, scope) in [
            ("list", None),
            ("get", None),
            ("add", Some("ghi")),
            ("delete", Some("xoa")),
        ] {
            assert_eq!(def.tool.ask_for(&json!({ "action": action })).as_deref(), scope);
        }
        let run = async |input: Value| {
            def.tool
                .execute(input, ToolContext::new("c"))
                .await
                .map(|r| r.output)
        };
        assert_eq!(
            run(json!({ "action": "list" })).await.unwrap(),
            "No personal watchlists yet."
        );
        assert_eq!(
            run(json!({ "action": "create", "name": "core", "symbols": ["VCB, x!"] }))
                .await
                .unwrap(),
            "Created watchlist \"CORE\": VCB. Skipped invalid tickers: x!."
        );
        assert_eq!(
            run(json!({ "action": "add", "name": "core" })).await.unwrap_err(),
            "action \"add\" needs the symbols field."
        );
        assert_eq!(run(json!({ "action": "list" })).await.unwrap(), "- CORE: VCB");
        assert_eq!(
            def.tool
                .summarize(&json!({ "action": "add", "name": "core", "symbols": ["A", "B"] }))
                .unwrap(),
            "watchlist_local add core A,B"
        );
        check_defs(vec![def]);
    }
}
