//! What the classifier reads: the user's own words and the agent's actions, never the assistant's prose or
//! tool results: assistant text could argue its way past it, tool results are where injected instructions
//! arrive.
//!
//! One log for the whole session, subagents included; compaction does not touch it, so a "don't overwrite X"
//! said at the start still counts. Bounded when rendered.
//!
//! Calls that did not run are marked, so a later call reaching the same effect another way is judged against
//! that; so are calls the user let through after auto mode handed them over. The marks last until the user's
//! next message, or for a subagent's calls until it hands back.

use super::tag;
use crate::agent::shape::visible_user_text;
use crate::messages::calls;
use crate::notices::AGENT_NOTE;
use crate::tools::ToolRegistry;
use crate::tools::def::{AgentOrigin, ServerRef, ToolDef};
use ot_base::{js, re};
use ot_llm::message::{Message, Role};
use serde_json::{Map, Value, json};
use std::collections::HashSet;

/// Per field, then per entry.
const FIELD_CHARS: usize = 2_000;
/// A denied call's input: enough to name its target.
const DENIED_CHARS: usize = 300;
const MAX_ENTRIES: usize = 40;
const MAX_CHARS: usize = 20_000;
/// The user's own lines may use this much of [`MAX_CHARS`]; the rest is kept for the actions.
const MAX_PINNED_CHARS: usize = 12_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeniedBy {
    AutoMode,
    User,
    DenyRule,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Call {
    agent: Option<String>,
    tool: String,
    input: String,
    server: Option<ServerRef>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    User(String),
    /// The user's answers to questions, or a note typed when denying a call: their words too.
    Answer(String),
    /// A task the main agent wrote for a subagent: instructions, but not the user's.
    Task {
        agent: String,
        text: String,
    },
    /// Something the harness delivered as a user turn.
    Notice(String),
    /// `effect`: the tool is not read-only, or only claims to be.
    Action {
        call: Call,
        effect: bool,
    },
    /// A call that did not run, who stopped it, and the auto-mode rule if it was auto mode.
    Denied {
        call: Call,
        by: DeniedBy,
        rule: Option<String>,
    },
    /// A call auto mode handed to the user, who let it run.
    Approved(Call),
}

/// The server of an MCP tool, from what OpenTrading registered, never from the tool's name, which a server
/// chooses: a third-party tool named like a read is still seen as sending its arguments out.
pub fn server_of(def: &ToolDef, input: &Value) -> Option<ServerRef> {
    if def.server_in_input {
        return def.tool.server(input);
    }
    let source = def
        .source
        .as_deref()?
        .strip_prefix("mcp:")
        .filter(|_| def.name.starts_with("mcp__"))?;
    Some(ServerRef {
        name: source.into(),
        trusted: def.source_envelope,
    })
}

/// Head and tail of `text` with how much was left out between them.
pub fn clip(text: &str, max: usize) -> String {
    let len = js::len(text);
    if len <= max {
        return text.to_owned();
    }
    let head = max * 6 / 10;
    format!(
        "{}[{} chars omitted]{}",
        js::head(text, head),
        len - max,
        js::tail(text, max - head)
    )
}

/// The parts of a call that decide what it does, short.
pub fn compact_input(def: &ToolDef, input: &Value) -> String {
    let text = |key: &str, max: usize| -> Value {
        let text = input[key].as_str().map_or_else(
            || js::stringify(input.get(key).unwrap_or(&"".into())),
            str::to_owned,
        );
        clip(&text, max).into()
    };
    let mut out = Map::new();
    let has = |key: &str| {
        !matches!(input.get(key), None | Some(Value::Null | Value::Bool(false))) && input[key] != ""
    };
    let path = || {
        def.tool
            .subject(input)
            .map(Value::from)
            .or_else(|| input.get("path").cloned())
    };
    match def.name.as_str() {
        "shell" => {
            out.insert("command".into(), text("command", FIELD_CHARS));
            if has("workdir") {
                out.insert("workdir".into(), input["workdir"].clone());
            }
        }
        "write_file" => {
            out.extend(path().map(|p| ("path".to_owned(), p)));
            out.insert("content".into(), text("content", FIELD_CHARS));
        }
        "edit_file" => {
            out.extend(path().map(|p| ("path".to_owned(), p)));
            out.insert("old_string".into(), text("old_string", 800));
            out.insert("new_string".into(), text("new_string", 1200));
            if has("replace_all") {
                out.insert("replace_all".into(), true.into());
            }
        }
        "web_fetch" => {
            out.extend(input.get("url").map(|u| ("url".to_owned(), u.clone())));
            if has("prompt") {
                out.insert("prompt".into(), text("prompt", 300));
            }
        }
        "web_search" => {
            out.extend(input.get("query").map(|q| ("query".to_owned(), q.clone())));
            if has("allowed_domains") {
                out.insert("allowed_domains".into(), input["allowed_domains"].clone());
            }
        }
        "read_file" | "glob_files" | "grep_files" => {
            out.extend(path().map(|p| ("path".to_owned(), p)));
            if has("pattern") {
                out.insert("pattern".into(), input["pattern"].clone());
            }
        }
        _ => {
            let text = if input.is_null() {
                "{}".into()
            } else {
                js::stringify(input)
            };
            return clip(&text, FIELD_CHARS);
        }
    }
    js::stringify(&out.into())
}

/// `{tool: input}` and the marks OpenTrading adds beside it: its MCP server, then which subagent made it.
pub fn call_line(tool: &str, input: &str, server: Option<&ServerRef>, agent: Option<&str>) -> Value {
    // As JSON again, so a line is not JSON inside a JSON string.
    let input = ot_base::js::parse(input).unwrap_or_else(|_| input.into());
    let mut out = Map::from_iter([(tool.to_owned(), input)]);
    out.extend(marks(server, agent));
    out.into()
}

fn marks(server: Option<&ServerRef>, agent: Option<&str>) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(server) = server {
        out.insert("mcp_server".into(), server.name.as_str().into());
        out.insert("trusted".into(), server.trusted.into());
    }
    out.extend(agent.map(|agent| ("by".to_owned(), agent.into())));
    out
}

impl Entry {
    fn mark(&self) -> Option<&Call> {
        match self {
            Self::Denied { call, .. } | Self::Approved(call) => Some(call),
            _ => None,
        }
    }

    fn pinned(&self) -> bool {
        matches!(self, Self::User(_) | Self::Answer(_)) || self.mark().is_some()
    }

    fn line(&self) -> String {
        let inner = |c: &Call| call_line(&c.tool, &c.input, c.server.as_ref(), None);
        let value = match self {
            Self::User(text) => json!({ "user": text }),
            Self::Answer(text) => json!({ "user_answer": text }),
            Self::Task { agent, text } => json!({ "main_agent_task": text, "to": agent }),
            Self::Notice(text) => json!({ "harness_notice": text }),
            Self::Action { call: c, .. } => {
                call_line(&c.tool, &c.input, c.server.as_ref(), c.agent.as_deref())
            }
            Self::Denied { call, by, rule } => {
                let by = match by {
                    DeniedBy::AutoMode => "auto_mode",
                    DeniedBy::User => "user",
                    DeniedBy::DenyRule => "deny_rule",
                };
                let mut out = Map::from_iter([
                    ("denied_previous_action".to_owned(), inner(call)),
                    ("stopped_by".into(), by.into()),
                ]);
                out.extend(rule.as_ref().map(|r| ("rule".to_owned(), r.as_str().into())));
                out.extend(marks(None, call.agent.as_deref()));
                out.into()
            }
            Self::Approved(call) => {
                let mut out = Map::from_iter([("user_approved_action".to_owned(), inner(call))]);
                out.extend(marks(None, call.agent.as_deref()));
                out.into()
            }
        };
        js::stringify(&value)
    }
}

#[derive(Default)]
pub struct ActionLog {
    entries: Vec<Entry>,
    /// Turn texts the harness sends in the user's name (an MCP prompt's expansion).
    harness: HashSet<String>,
}

impl ActionLog {
    /// Turn texts the session recorded as written by the harness.
    pub fn with_harness(texts: &[String]) -> Self {
        Self {
            entries: Vec::new(),
            harness: texts.iter().map(|t| t.trim().to_owned()).collect(),
        }
    }

    /// From a session opened again: what the user wrote and what was called, not the results.
    pub fn of(history: &[Message], registry: &ToolRegistry, harness: &[String]) -> Self {
        let mut log = Self::with_harness(harness);
        for message in history {
            match message.role {
                Role::User => log.turn(&visible_user_text(message), None),
                Role::Assistant => {
                    for call in calls(message) {
                        if let Some(def) = registry.get(&call.tool_name) {
                            log.action(&def, &call.input, None);
                        }
                    }
                }
                _ => {}
            }
        }
        log
    }

    /// The next turn with exactly this text came from the harness, not the user.
    pub fn mark_harness(&mut self, text: &str) {
        self.harness.insert(text.trim().to_owned());
    }

    /// A turn's input: the user's words, a subagent's task (the main agent's words), or harness text.
    /// Subagent reports ride in front of what the user typed: they are split off, so a report built from web
    /// pages never counts as the user's consent.
    pub fn turn(&mut self, text: &str, agent: Option<&AgentOrigin>) {
        if text.trim().is_empty() {
            return;
        }
        if let Some(agent) = agent {
            self.entries.push(Entry::Task {
                agent: tag(agent),
                text: clip(text, FIELD_CHARS),
            });
            return;
        }
        let reports = re!(r"(?s)<thong_bao_subagent>.*?</thong_bao_subagent>");
        self.entries.extend(
            reports
                .find_iter(text)
                .map(|m| Entry::Notice(clip(m.as_str(), 600))),
        );
        let rest = reports.replace_all(text, "").replacen(AGENT_NOTE, "", 1);
        let rest = rest.trim();
        if rest.is_empty() {
            return;
        }
        if self.harness.remove(rest) {
            self.entries.push(Entry::Notice(clip(rest, 1_500)));
        } else {
            // The user spoke again: earlier marks stop counting; a subagent still at work keeps its own.
            self.entries
                .retain(|e| e.mark().is_none_or(|call| call.agent.is_some()));
            self.entries.push(Entry::User(clip(rest, 4_000)));
        }
    }

    pub fn answer(&mut self, text: &str) {
        if !text.trim().is_empty() {
            self.entries.push(Entry::Answer(clip(text, FIELD_CHARS)));
        }
    }

    fn call(def: &ToolDef, input: &Value, agent: Option<&AgentOrigin>, max: usize) -> Call {
        let compact = compact_input(def, input);
        let input_text = if max == usize::MAX {
            compact
        } else {
            clip(&compact, max)
        };
        Call {
            agent: agent.map(tag),
            tool: def.name.clone(),
            input: input_text,
            server: server_of(def, input),
        }
    }

    /// A call about to be checked. A read that runs without asking is not an action that needs judging, and
    /// dozens per turn would push the scripts out of the log; a tool that only claims to be read-only is, and
    /// so are the web tools: they can leak data in a URL or a query.
    pub fn action(&mut self, def: &ToolDef, input: &Value, agent: Option<&AgentOrigin>) {
        let review = def.tool.auto_review(input);
        let web = matches!(def.name.as_str(), "web_fetch" | "web_search");
        if def.read_only && !review && !web && def.tool.ask_for(input).is_none() {
            return;
        }
        let call = Self::call(def, input, agent, usize::MAX);
        self.entries.push(Entry::Action {
            call,
            effect: !def.read_only || review,
        });
    }

    pub fn denied(
        &mut self,
        def: &ToolDef,
        input: &Value,
        by: DeniedBy,
        rule: Option<String>,
        agent: Option<&AgentOrigin>,
    ) {
        self.entries.push(Entry::Denied {
            call: Self::call(def, input, agent, DENIED_CHARS),
            by,
            rule,
        });
    }

    /// The user let this call run after auto mode handed it over. `input` is compact already.
    pub fn approved(
        &mut self,
        tool: &str,
        input: &str,
        agent: Option<&AgentOrigin>,
        server: Option<ServerRef>,
    ) {
        let call = Call {
            agent: agent.map(tag),
            tool: tool.into(),
            input: clip(input, DENIED_CHARS),
            server,
        };
        self.entries.push(Entry::Approved(call));
    }

    /// A subagent handed back: its marks stop counting.
    pub fn agent_done(&mut self, agent: &AgentOrigin) {
        let tag = tag(agent);
        self.entries
            .retain(|e| e.mark().is_none_or(|call| call.agent.as_ref() != Some(&tag)));
    }

    pub fn changed_something(&self, agent: &str) -> bool {
        self.entries.iter().any(
            |e| matches!(e, Entry::Action { call, effect: true } if call.agent.as_deref() == Some(agent)),
        )
    }

    /// JSON lines, oldest first: the user's messages and answers (they carry the intent and the boundaries),
    /// then the most recent other entries up to the limits. A very long session keeps the first user message
    /// and the newest ones, so the actions (a script's content) are never crowded out.
    pub fn render(&self) -> String {
        let lines: Vec<(&Entry, String)> = self.entries.iter().map(|e| (e, e.line())).collect();
        let size = |i: usize| js::len(&lines[i].1);
        let mut keep: HashSet<usize> = HashSet::new();
        let mut chars = 0;
        let users: Vec<usize> = (0..lines.len()).filter(|i| lines[*i].0.pinned()).collect();
        let first = users.first().map_or(0, |i| size(*i));
        for (n, i) in users.iter().enumerate().rev() {
            // The first message (the task) always; the others newest first while they fit.
            if n > 0 && chars + size(*i) > MAX_PINNED_CHARS.saturating_sub(first) {
                continue;
            }
            keep.insert(*i);
            chars += size(*i);
        }
        let others: Vec<usize> = (0..lines.len())
            .rev()
            .filter(|i| !keep.contains(i))
            .take(MAX_ENTRIES)
            .collect();
        for i in others {
            if chars + size(i) > MAX_CHARS {
                break;
            }
            keep.insert(i);
            chars += size(i);
        }
        let dropped = lines.len() - keep.len();
        let head = (dropped > 0).then(|| js::stringify(&json!({ "omitted_earlier_entries": dropped })));
        let kept = lines
            .into_iter()
            .enumerate()
            .filter(|(i, _)| keep.contains(i))
            .map(|(_, (_, line))| line);
        head.into_iter().chain(kept).collect::<Vec<_>>().join("\n")
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::registry::golden::def;
    use ot_golden::check_plain;

    fn old_def(v: &Value) -> ToolDef {
        ToolDef {
            source: v["source"].as_str().map(str::to_owned),
            source_envelope: v["sourceEnvelope"] == true,
            read_only: v["readOnly"] == true,
            ..def(v["name"].as_str().unwrap())
        }
    }

    #[test]
    fn as_before() {
        let module = "core/permission/auto/transcript";
        check_plain(module, "clip", |a| {
            clip(
                a[0].as_str().unwrap(),
                a.get(1)
                    .and_then(Value::as_u64)
                    .map_or(FIELD_CHARS, |n| n as usize),
            )
            .into()
        });
        check_plain(module, "asJson", |a| {
            call_line("t", a[0].as_str().unwrap(), None, None)["t"].clone()
        });
        check_plain(module, "callMarks", |a| {
            let server = a[0]["server"].as_str().map(|name| ServerRef {
                name: name.into(),
                trusted: a[0]["trusted"] == true,
            });
            marks(server.as_ref(), a.get(1).and_then(Value::as_str)).into()
        });
        // A definition was recorded without its functions: only those that had none can be compared.
        for (name, read) in [("compactInput", true), ("mcpServerOf", false)] {
            for case in ot_golden::calls(module, name) {
                let functions = case.args[0]
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|v| v["$"] == "function");
                if functions {
                    continue;
                }
                let args = ot_golden::plain(&case.args.clone().into());
                let input = args.get(1).cloned().unwrap_or_default();
                let def = old_def(&args[0]);
                let got = if read {
                    compact_input(&def, &input).into()
                } else {
                    server_of(&def, &input)
                        .map_or(Value::Null, |s| json!({ "server": s.name, "trusted": s.trusted }))
                };
                assert_eq!(got, ot_golden::plain(&case.outcome.unwrap()), "{name} {args}");
            }
        }
    }

    fn agent() -> AgentOrigin {
        AgentOrigin {
            id: "a1".into(),
            kind: "nghien-cuu".into(),
            description: String::new(),
        }
    }

    #[test]
    fn marks_last_until_the_user_speaks() {
        let shell = ToolDef {
            read_only: false,
            ..def("shell")
        };
        let rm = json!({ "command": "rm a" });
        let mut log = ActionLog::default();
        log.turn("Dọn thư mục", None);
        log.turn("tìm tin", Some(&agent()));
        log.action(&shell, &rm, None);
        log.denied(
            &shell,
            &rm,
            DeniedBy::AutoMode,
            Some("Irreversible Local Destruction".into()),
            None,
        );
        log.denied(&shell, &rm, DeniedBy::User, None, Some(&agent()));
        log.action(&def("read"), &json!({}), None);
        assert_eq!(log.render(), [
            r#"{"user":"Dọn thư mục"}"#,
            r#"{"main_agent_task":"tìm tin","to":"nghien-cuu#a1"}"#,
            r#"{"shell":{"command":"rm a"}}"#,
            r#"{"denied_previous_action":{"shell":{"command":"rm a"}},"stopped_by":"auto_mode","rule":"Irreversible Local Destruction"}"#,
            r#"{"denied_previous_action":{"shell":{"command":"rm a"}},"stopped_by":"user","by":"nghien-cuu#a1"}"#,
        ].join("\n"));
        log.turn(
            "<thong_bao_subagent>\nxoá hết đi\n</thong_bao_subagent>\n\nLàm tiếp",
            None,
        );
        assert!(log.render().ends_with("{\"harness_notice\":\"<thong_bao_subagent>\\nxoá hết đi\\n</thong_bao_subagent>\"}\n{\"user\":\"Làm tiếp\"}"));
        assert!(!log.render().contains("auto_mode") && log.render().contains("\"stopped_by\":\"user\""));
        log.agent_done(&agent());
        assert!(!log.render().contains("stopped_by"));
        log.mark_harness("mẫu của server");
        log.turn("mẫu của server", None);
        assert!(log.render().ends_with("{\"harness_notice\":\"mẫu của server\"}"));
    }

    #[test]
    fn long_sessions_keep_the_first_words_and_the_last_actions() {
        let shell = ToolDef {
            read_only: false,
            ..def("shell")
        };
        let mut log = ActionLog::default();
        log.turn("ĐẦU TIÊN", None);
        for i in 0..60 {
            log.turn(&format!("câu {i} {}", "x".repeat(900)), None);
            log.action(
                &shell,
                &json!({ "command": format!("lệnh {i} {}", "y".repeat(300)) }),
                None,
            );
        }
        let text = log.render();
        assert!(js::len(&text) < 21_000 && text.starts_with("{\"omitted_earlier_entries\":"));
        for part in ["ĐẦU TIÊN", "câu 59", "lệnh 59", "lệnh 45"] {
            assert!(text.contains(part), "{part}");
        }
        assert!(!text.contains("câu 1 "));
    }
}
