//! What /context shows: the next request in the order it goes out, and what the history is made of. Display
//! only: the request itself is never built from this.
//!
//! Wire order: the system prompt, the tool definitions (Anthropic puts them ahead of the system prompt in its
//! cache prefix), then the messages: the context block on the first user message, the history, and the new
//! message with its reminder block first.

use crate::compact::{PRUNED_ERROR_TEXT, PRUNED_TEXT, split_turns, tokens_of};
use crate::compact_marker::is_compact_marker;
use crate::messages::{output_text, parts};
use crate::prompt::assemble::{Block, Channel, LayerReport, REMINDER_ORDER};
use crate::reminder::REMINDER_TAG;
use indexmap::IndexMap;
use ot_base::js;
use ot_llm::message::{Content, Message, Part, Role, ToolOutput};
use ot_llm::request::Usage;
use ot_llm::tokens::estimate;
use serde::Serialize;
use serde_json::Value;

/// Longest `instructions` kept of an MCP server, and the mark of a cut one.
pub const MAX_INSTRUCTIONS: usize = 2048;
pub const INSTRUCTIONS_CUT_MARK: &str = "… [cut]";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SectionKind {
    System,
    Tools,
    Messages,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Row {
    /// A layer of the prompt, a tool group (`tools:<source>`), or `history` / `input`.
    pub id: String,
    /// Estimated; none for what is only known once the message is typed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<Channel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated: Option<bool>,
    /// Left out: over its budget.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dropped: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The text sent, for the block viewer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Computed when the message is sent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
    /// Tool groups: how many definitions this row holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Section {
    pub kind: SectionKind,
    pub tokens: u64,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ToolText {
    pub name: String,
    pub tokens: u64,
    pub text: String,
}

/// One tool group's definitions: `builtin`, `memory`, `mcp:<server>` or `mcp:resources`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Group {
    pub source: String,
    pub tools: Vec<ToolText>,
}

/// One tool definition as text, with its rough cost.
pub fn tool_text(name: &str, description: &str, schema: &Value) -> ToolText {
    let json = js::stringify(schema);
    let chars = js::len(name) + js::len(description) + js::len(&json);
    ToolText {
        name: name.into(),
        tokens: chars.div_ceil(4) as u64,
        text: format!("{name}\n{description}\n{json}"),
    }
}

fn tool_source(source: Option<&str>) -> &str {
    match source {
        Some(source) if source.starts_with("mcp:") => source,
        Some(source) if source.starts_with("memory:") => "memory",
        _ => "builtin",
    }
}

/// Built-in, memory, MCP servers by name, MCP resources.
pub fn group_tools(tools: impl IntoIterator<Item = (Option<String>, ToolText)>) -> Vec<Group> {
    let mut groups: IndexMap<String, Vec<ToolText>> = IndexMap::new();
    for (source, tool) in tools {
        groups
            .entry(tool_source(source.as_deref()).to_owned())
            .or_default()
            .push(tool);
    }
    let rank = |source: &str| match source {
        "builtin" => 0,
        "memory" => 1,
        "mcp:resources" => 3,
        _ => 2,
    };
    let mut groups: Vec<Group> = groups
        .into_iter()
        .map(|(source, tools)| Group { source, tools })
        .collect();
    groups.sort_by(|a, b| {
        rank(&a.source)
            .cmp(&rank(&b.source))
            .then_with(|| js::locale_compare(&a.source, &b.source))
    });
    groups
}

pub struct WireInput<'a> {
    pub report: &'a [LayerReport],
    pub blocks: &'a [Block],
    /// Anthropic: the tool definitions come first in the cache prefix.
    pub tools_first: bool,
    pub groups: &'a [Group],
    pub history: &'a [Message],
    /// Rows the next turn adds once the message is known.
    pub pending: &'a [&'a str],
}

/// Report rows matched to their block text: both lists are in the same order, dropped rows have no block.
fn rows_of(input: &WireInput, channel: Channel) -> Vec<Row> {
    let mut blocks: Vec<&Block> = input.blocks.iter().filter(|b| b.channel == channel).collect();
    let own = input
        .report
        .iter()
        .filter(|r| r.channel == channel && r.id != "tool_schemas");
    own.map(|r| {
        let at = blocks.iter().position(|b| b.id == r.id).filter(|_| !r.dropped);
        Row {
            id: r.id.clone(),
            tokens: Some(r.tokens),
            channel: Some(channel),
            truncated: Some(r.truncated),
            dropped: Some(r.dropped),
            note: r.note.clone(),
            text: at.map(|at| blocks.remove(at).text.clone()),
            ..Row::default()
        }
    })
    .collect()
}

/// Turns, a compaction summary not being one.
fn turns_of(history: &[Message]) -> usize {
    let pair = summary_len(history);
    split_turns(&history[pair..])
        .iter()
        .filter(|t| t.first().is_some_and(|m| m.role == Role::User))
        .count()
}

/// How many messages the compaction marker and its summary take.
fn summary_len(history: &[Message]) -> usize {
    match history {
        [marker, next, ..] if is_compact_marker(marker) && next.role == Role::Assistant => 2,
        [marker, ..] if is_compact_marker(marker) => 1,
        _ => 0,
    }
}

fn section(kind: SectionKind, rows: Vec<Row>) -> Section {
    let tokens = rows
        .iter()
        .filter(|r| r.dropped != Some(true))
        .filter_map(|r| r.tokens)
        .sum();
    Section { kind, tokens, rows }
}

pub fn wire_sections(input: &WireInput) -> Vec<Section> {
    let mut tools: Vec<Row> = input
        .groups
        .iter()
        .map(|g| Row {
            id: format!("tools:{}", g.source),
            tokens: Some(g.tools.iter().map(|t| t.tokens).sum()),
            count: Some(g.tools.len()),
            text: Some(
                g.tools
                    .iter()
                    .map(|t| t.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            ),
            ..Row::default()
        })
        .collect();
    if let Some(first) = tools.first_mut() {
        first.note = input
            .report
            .iter()
            .find(|r| r.id == "tool_schemas")
            .and_then(|r| r.note.clone());
    }
    let pending = |id: &str| Row {
        id: id.into(),
        pending: true,
        ..Row::default()
    };
    let rank = |row: &Row| {
        REMINDER_ORDER
            .iter()
            .position(|id| *id == row.id)
            .unwrap_or(REMINDER_ORDER.len())
    };
    // Reminders known now and those computed at send time, in the order they are sent.
    let mut reminders = rows_of(input, Channel::Reminder);
    reminders.extend(input.pending.iter().map(|id| pending(id)));
    reminders.sort_by_key(rank);
    // With an empty history the context rides the new message itself, still ahead of its reminders.
    let mut messages = rows_of(input, Channel::Context);
    let first = if input.history.is_empty() {
        "đầu tin nhắn mới"
    } else {
        "đầu tin nhắn đầu tiên"
    };
    for row in &mut messages {
        row.note.get_or_insert_with(|| first.into());
    }
    if !input.history.is_empty() {
        let summary = if summary_len(input.history) > 0 {
            " + tóm tắt"
        } else {
            ""
        };
        let note = format!(
            "{} lượt{summary} · {} tin nhắn",
            turns_of(input.history),
            input.history.len()
        );
        let tokens = Some(tokens_of(input.history));
        messages.push(Row {
            id: "history".into(),
            tokens,
            note: Some(note),
            ..Row::default()
        });
    }
    messages.extend(reminders);
    messages.push(pending("input"));

    let mut out = vec![section(SectionKind::System, rows_of(input, Channel::System))];
    if !tools.is_empty() {
        out.insert(
            if input.tools_first { 0 } else { 1 },
            section(SectionKind::Tools, tools),
        );
    }
    out.push(section(SectionKind::Messages, messages));
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Counted {
    pub count: usize,
    pub tokens: u64,
}

impl Counted {
    fn add(&mut self, tokens: u64) {
        self.count += 1;
        self.tokens += tokens;
    }
}

/// What a history is made of, in estimated tokens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Breakdown {
    pub turns: usize,
    pub messages: usize,
    pub total: u64,
    /// The compaction marker and its summary, when the history starts with one.
    pub summary: Option<u64>,
    /// What the user typed and @-attached.
    pub user: u64,
    pub reminders: u64,
    /// Assistant text and reasoning.
    pub assistant: u64,
    pub calls: Counted,
    pub results: Counted,
    /// Results whose content was pruned.
    pub pruned: usize,
    /// Results per tool, heaviest first.
    pub by_tool: Vec<(String, Counted)>,
    pub images: usize,
}

fn count_images(value: &Value) -> usize {
    match value {
        Value::Array(items) => items.iter().map(count_images).sum(),
        Value::Object(o) => {
            let is = |key: &str, text: &str| {
                o.get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.starts_with(text))
            };
            let image = o
                .get("type")
                .is_some_and(|t| t == "image" || (t == "file" && is("mediaType", "image/")));
            if image {
                1
            } else {
                o.values().map(count_images).sum()
            }
        }
        _ => 0,
    }
}

pub fn breakdown(history: &[Message]) -> Breakdown {
    let (head, rest) = history.split_at(summary_len(history));
    let mut out = Breakdown {
        turns: turns_of(history),
        messages: history.len(),
        total: tokens_of(history),
        summary: (!head.is_empty()).then(|| tokens_of(head)),
        ..Breakdown::default()
    };
    let reminder = format!("<{REMINDER_TAG}>");
    let mut by_tool: IndexMap<&str, Counted> = IndexMap::new();
    for m in rest {
        out.images += count_images(&serde_json::to_value(&m.content).unwrap_or_default());
        if let Content::Text(text) = &m.content {
            match m.role {
                Role::User if text.starts_with(&reminder) => out.reminders += estimate(text),
                Role::User => out.user += estimate(text),
                Role::Assistant => out.assistant += estimate(text),
                _ => {}
            }
        }
        for part in parts(m) {
            // A part on its own costs what a message holding only it would.
            let value = serde_json::to_value(part).unwrap_or_default();
            let tokens = ot_llm::tokens::tokens_of(&Value::Array(vec![value]));
            match (m.role, part) {
                (Role::User, Part::Text(t)) if t.text.starts_with(&reminder) => out.reminders += tokens,
                (Role::User, _) => out.user += tokens,
                (Role::Assistant, Part::ToolCall(_)) => out.calls.add(tokens),
                (Role::Assistant, _) => out.assistant += tokens,
                (Role::Tool, Part::ToolResult(r)) => {
                    out.results.add(tokens);
                    by_tool.entry(&r.tool_name).or_default().add(tokens);
                    let text = output_text(r.output.as_ref());
                    let plain = !matches!(r.output, Some(ToolOutput::Content { .. }));
                    let pruned = text.ends_with(PRUNED_TEXT)
                        || text.ends_with(PRUNED_ERROR_TEXT)
                        || text.starts_with(PRUNED_TEXT);
                    out.pruned += usize::from(plain && pruned);
                }
                _ => {}
            }
        }
    }
    out.by_tool = by_tool
        .into_iter()
        .map(|(name, n)| (name.to_owned(), n))
        .collect();
    out.by_tool.sort_by(|a, b| {
        b.1.tokens
            .cmp(&a.1.tokens)
            .then_with(|| js::locale_compare(&a.0, &b.0))
    });
    out
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct McpDetail {
    pub server: String,
    pub chars: usize,
    pub tokens: u64,
    /// The server sent more than the cap.
    pub cut: bool,
}

pub fn mcp_detail(instructions: &[(String, String)]) -> Vec<McpDetail> {
    let one = |(server, text): &(String, String)| {
        // Count what the server sent up to the cap, not the cut mark.
        let own = text.strip_suffix(INSTRUCTIONS_CUT_MARK);
        let chars = own.map_or_else(|| js::len(text), |own| js::len(own).min(MAX_INSTRUCTIONS));
        McpDetail {
            server: server.clone(),
            chars,
            tokens: estimate(text),
            cut: own.is_some(),
        }
    };
    instructions.iter().map(one).collect()
}

/// The cache split of one request's input, each part only when the provider reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheSplit {
    #[serde(rename = "cachedInputTokens", skip_serializing_if = "Option::is_none")]
    pub read: Option<u64>,
    #[serde(rename = "cacheWriteTokens", skip_serializing_if = "Option::is_none")]
    pub written: Option<u64>,
    #[serde(rename = "noCacheTokens", skip_serializing_if = "Option::is_none")]
    pub uncached: Option<u64>,
}

pub fn cache_split(usage: &Usage) -> CacheSplit {
    let (read, written) = (usage.cache_read, usage.cache_write);
    // OpenRouter counts tokens written to the cache as uncached, so that part is derived from the total
    // whenever a cache part is known.
    let known = usage.input.filter(|_| read.is_some() || written.is_some());
    let derived = known.map(|total| total.saturating_sub(read.unwrap_or(0) + written.unwrap_or(0)));
    CacheSplit {
        read,
        written,
        uncached: derived.or(usage.no_cache),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ot_golden::check_plain;
    use serde_json::json;

    const MODULE: &str = "core/context-report";

    fn text(v: &Value) -> String {
        v.as_str().unwrap_or_default().to_owned()
    }

    #[test]
    fn as_before() {
        check_plain(MODULE, "toolSource", |a| {
            tool_source(a.first().and_then(Value::as_str)).into()
        });
        check_plain(MODULE, "toolText", |a| {
            let mut out = json!(tool_text(&text(&a[0]), &text(&a[1]), &a[2]));
            out.as_object_mut().unwrap().shift_remove("name");
            out
        });
        let tool = |t: &Value| ToolText {
            name: text(&t["name"]),
            tokens: t["tokens"].as_u64().unwrap(),
            text: text(&t["text"]),
        };
        check_plain(MODULE, "groupTools", |a| {
            let tools = a[0].as_array().unwrap().iter();
            json!(group_tools(
                tools.map(|t| (t["source"].as_str().map(str::to_owned), tool(t)))
            ))
        });
        check_plain(MODULE, "mcpDetail", |a| {
            let list: Vec<_> = a[0]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| (text(&i["server"]), text(&i["text"])))
                .collect();
            json!(mcp_detail(&list))
        });
        check_plain(MODULE, "cacheDetails", |a| {
            let usage = a.first().unwrap_or(&Value::Null);
            let d = &usage["inputTokenDetails"];
            if !d.is_object() {
                return json!({});
            }
            let n = |v: &Value| v.as_i64().map(|n| n.max(0) as u64);
            json!(cache_split(&Usage {
                input: n(&usage["inputTokens"]),
                cache_read: n(&d["cacheReadTokens"]),
                cache_write: n(&d["cacheWriteTokens"]),
                no_cache: n(&d["noCacheTokens"]),
                ..Usage::default()
            }))
        });
        check_plain(MODULE, "historyBreakdown", |a| {
            let b = breakdown(&serde_json::from_value::<Vec<Message>>(a[0].clone()).unwrap());
            let mut out = json!({
                "turns": b.turns, "messages": b.messages, "total": b.total, "user": b.user, "reminders": b.reminders,
                "assistant": b.assistant, "toolCalls": b.calls,
                "toolResults": { "count": b.results.count, "tokens": b.results.tokens, "pruned": b.pruned },
                "byTool": b.by_tool.iter().map(|(n, c)| json!({ "name": n, "count": c.count, "tokens": c.tokens })).collect::<Vec<_>>(),
                "images": b.images,
            });
            if let Some(summary) = b.summary {
                out["summary"] = summary.into();
            }
            out
        });
        check_plain(MODULE, "wireSections", |a| {
            let i = &a[0];
            let channel = |v: &Value| match v.as_str() {
                Some("system") => Channel::System,
                Some("context") => Channel::Context,
                _ => Channel::Reminder,
            };
            let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
            let mut report: Vec<LayerReport> = list(&i["report"])
                .iter()
                .map(|r| LayerReport {
                    id: text(&r["id"]),
                    layer: 0,
                    channel: channel(&r["channel"]),
                    tokens: r["tokens"].as_u64().unwrap(),
                    truncated: r["truncated"] == true,
                    dropped: r["dropped"] == true,
                    note: r["note"].as_str().map(str::to_owned),
                })
                .collect();
            // The note was an argument of its own; it is the same report row's.
            report.retain(|r| r.id != "tool_schemas");
            report.extend(i["toolNote"].as_str().map(|note| LayerReport {
                id: "tool_schemas".into(),
                layer: 7,
                channel: Channel::System,
                tokens: 0,
                truncated: false,
                dropped: false,
                note: Some(note.into()),
            }));
            let blocks: Vec<Block> = list(&i["blocks"])
                .iter()
                .map(|b| Block {
                    id: text(&b["id"]),
                    channel: channel(&b["channel"]),
                    text: text(&b["text"]),
                })
                .collect();
            let groups: Vec<Group> = list(&i["toolGroups"])
                .iter()
                .map(|g| Group {
                    source: text(&g["source"]),
                    tools: list(&g["tools"]).iter().map(tool).collect(),
                })
                .collect();
            let history: Vec<Message> = serde_json::from_value(i["history"].clone()).unwrap();
            let pending: Vec<String> = list(&i["pending"]).iter().map(text).collect();
            let pending: Vec<&str> = pending.iter().map(String::as_str).collect();
            json!(wire_sections(&WireInput {
                report: &report,
                blocks: &blocks,
                tools_first: i["toolsFirst"] == true,
                groups: &groups,
                history: &history,
                pending: &pending
            }))
        });
    }
}
