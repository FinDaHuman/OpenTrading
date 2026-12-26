//! What a tool is, native or from MCP. Everything the model can call goes through this shape, so the agent
//! loop never needs to know where a tool came from.

use super::loop_guard::LoopGuard;
use crate::ablation::Ablations;
use crate::desk::keyword::OptIn;
use crate::memory::binding::Sources;
use crate::permission::mode::Mode;
use async_trait::async_trait;
use jiff::Timestamp;
use ot_llm::Message;
use serde_json::Value;
use std::any::Any;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
pub const DEFAULT_MAX_OUTPUT: usize = 30_000;

/// The turn a tool call belongs to, for what the call starts to go on under the same terms.
#[derive(Clone, Debug, Default)]
pub struct Caller {
    /// Sources the user chose to run this turn without.
    pub waive: Sources,
    /// The caller is a program that sets its own output format.
    pub machine: bool,
    pub conversation: Option<String>,
    pub now: Option<Timestamp>,
    pub off: Ablations,
    /// The request may run ultradesk playbooks.
    pub desk: Option<OptIn>,
}

/// The subagent behind a tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentOrigin {
    pub id: String,
    pub kind: String,
    pub description: String,
}

#[derive(Clone)]
pub struct ToolContext {
    pub cancel: CancellationToken,
    pub call_id: String,
    /// What [`Tool::prepare`] returned.
    pub prepared: Option<Arc<dyn Any + Send + Sync>>,
    /// Set when a subagent makes the call: approval prompts name it.
    pub agent: Option<AgentOrigin>,
    /// Repeats of the same call in this turn (asks the user past the threshold).
    pub repeats: Option<Arc<Mutex<LoopGuard>>>,
    /// The messages the model was sent at this step.
    pub messages: Arc<Vec<Message>>,
    pub caller: Arc<Caller>,
}

impl ToolContext {
    /// A call outside any turn.
    pub fn new(call_id: &str) -> Self {
        Self {
            cancel: CancellationToken::new(),
            call_id: call_id.into(),
            prepared: None,
            agent: None,
            repeats: None,
            messages: Arc::default(),
            caller: Arc::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// Base64, no `data:` prefix.
    pub data: String,
    pub media_type: String,
}

/// What a tool returns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub output: String,
    /// Images for models that can see them; others get a placeholder.
    pub images: Vec<Image>,
    /// Structured chart payload the UI draws; never sent to the model.
    pub chart: Option<Value>,
    /// Where the content came from (web host, MCP server), told to the model in one line after the output.
    pub provenance: Option<String>,
}

impl From<String> for Reply {
    fn from(output: String) -> Self {
        Self {
            output,
            ..Self::default()
        }
    }
}

impl From<&str> for Reply {
    fn from(output: &str) -> Self {
        output.to_owned().into()
    }
}

/// A local side effect the permission mode governs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// write_file, edit_file
    File,
    Shell,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Annotations {
    pub title: Option<String>,
    pub destructive: Option<bool>,
    pub open_world: Option<bool>,
}

/// What the user approves: a title line and, for writes, the diff.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ApprovalPreview {
    /// e.g. `D:\Dau-tu\ke-hoach-FPT.md (mới, 42 dòng)`.
    pub title: String,
    pub diff: Vec<crate::diff::DiffLine>,
    pub added: usize,
    pub removed: usize,
}

/// The MCP server a call goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerRef {
    pub name: String,
    pub trusted: bool,
}

/// What a tool does. Every method but `execute` has a default.
#[async_trait]
pub trait Tool: Send + Sync {
    async fn execute(&self, input: Value, ctx: ToolContext) -> Result<Reply, String>;

    /// The description for a registry that holds exactly these tools, when it names other tools (a hint to
    /// use a tool the turn does not have sends the model after it) or says what runs without asking.
    fn description(&self, _present: &HashSet<String>, _mode: Mode) -> Option<String> {
        None
    }

    /// Short label for the UI, e.g. `current_time()`.
    fn summarize(&self, _input: &Value) -> Option<String> {
        None
    }

    /// Runs before approval, the timeout and the lock — for waiting on the user, which must neither count as
    /// runtime nor hold a lock. Its result reaches `execute` as `ctx.prepared`.
    async fn prepare(
        &self,
        _input: &Value,
        _ctx: &ToolContext,
    ) -> Result<Option<Arc<dyn Any + Send + Sync>>, String> {
        Ok(None)
    }

    /// Checks that need no approval (old_string not found, file not read yet): the error goes to the model
    /// before anyone is asked.
    async fn validate(&self, _input: &Value) -> Result<(), String> {
        Ok(())
    }

    /// Per-call approval for a tool that is otherwise free to run (web_fetch: per domain): the scope to ask
    /// about. "Always allow" rules are stored per tool and scope.
    fn ask_for(&self, _input: &Value) -> Option<String> {
        None
    }

    /// Whether [`Tool::ask_for`] alone decides if a call asks. A tool that overrides it says so here.
    fn asks_per_call(&self) -> bool {
        false
    }

    /// The call would have to ask, but written another way the tool runs it unasked: what to tell the model,
    /// before the user or the classifier is asked.
    fn rewrite(&self, _input: &Value) -> Option<String> {
        None
    }

    /// Never run this call, whatever the mode or rules: why.
    fn block_for(&self, _input: &Value) -> Option<String> {
        None
    }

    async fn preview(&self, _input: &Value) -> Option<ApprovalPreview> {
        None
    }

    /// What deny/ask rules with a `pattern` match: the target path (file tools) or the command (shell).
    fn subject(&self, _input: &Value) -> Option<String> {
        None
    }

    /// Annotations of one call, for a tool whose calls differ.
    fn annotations(&self, _input: &Value) -> Option<Annotations> {
        None
    }

    /// Auto mode sends this call to the classifier although it is read-only: the read-only claim is the
    /// tool's own, not something OpenTrading checked.
    fn auto_review(&self, _input: &Value) -> bool {
        false
    }

    /// Auto mode may run this call without the classifier (a new file or one this run created; a read-only
    /// shell command).
    async fn auto_safe(&self, _input: &Value) -> bool {
        false
    }

    /// The MCP server this call goes to, for a tool that takes it as an argument.
    fn server(&self, _input: &Value) -> Option<ServerRef> {
        None
    }
}

/// A tool and what the harness must know about it.
#[derive(Clone)]
pub struct ToolDef {
    /// Name the model sees: [A-Za-z0-9_-], at most 64 characters.
    pub name: String,
    pub description: String,
    pub schema: Value,
    pub tool: Arc<dyn Tool>,
    /// Checked here before the tool runs. False for MCP tools: their server checks.
    pub checked: bool,
    /// Read-only tools may run in parallel; anything else runs alone.
    pub read_only: bool,
    /// A read-only version of this tool, same name, for agents limited to read-only tools: shell that only
    /// runs arithmetic. Never registered for the main agent.
    pub read_only_variant: Option<Arc<ToolDef>>,
    /// Zero: no time limit (the tool watches its own progress).
    pub timeout: Duration,
    /// Runs without the read/write lock. Only for tools that wait on other tool calls: holding a read lock
    /// while a child waits for the write lock deadlocks.
    pub unlocked: bool,
    /// Output longer than this is cut before the model sees it.
    pub max_output: usize,
    /// Where the tool came from: none for core built-ins, `local`, `memory:<id>` or `mcp:<server>`.
    pub source: Option<String>,
    /// Results follow the data server's envelope, and its word on them is trusted.
    pub source_envelope: bool,
    /// Order when the provider's tool limit forces some out: lower comes first. Native tools have none
    /// (always first); MCP tools get their server's position in the config.
    pub priority: Option<i64>,
    /// May be left out of the request until the model loads it with tool_search.
    pub deferrable: bool,
    /// With tool search "auto", sent by name only even while the deferrable tools are few: an optional local
    /// tool that turns rarely use.
    pub defer_by_default: bool,
    /// Never declared, listed as deferred or found by tool_search; it exists for a request only when the
    /// turn preloads it (or history already called it).
    pub on_demand: bool,
    /// Extra words tool_search matches on.
    pub search_hint: Option<String>,
    /// Human label, e.g. `github · create_issue`; defaults to `name`.
    pub display_name: Option<String>,
    pub annotations: Option<Annotations>,
    /// Exempts a non-read-only tool whose effect is already reviewed elsewhere.
    pub never_asks: bool,
    /// Identity used for "always allow" rules: the MCP server's fingerprint, so a project server that reuses
    /// a trusted name does not inherit its permissions.
    pub permission_scope: Option<String>,
    pub effect: Option<Effect>,
    /// Session approvals are shared by tools of one group.
    pub approval_group: Option<String>,
    /// The server is an argument of the call: a longer approval would cover every server.
    pub server_in_input: bool,
    /// Never given to a subagent, whatever its type's tool list says.
    pub main_agent_only: bool,
}

impl ToolDef {
    /// A read-only native tool with the usual limits.
    pub fn new(name: &str, description: impl Into<String>, schema: Value, tool: impl Tool + 'static) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            schema,
            tool: Arc::new(tool),
            checked: true,
            read_only: true,
            read_only_variant: None,
            timeout: DEFAULT_TIMEOUT,
            unlocked: false,
            max_output: DEFAULT_MAX_OUTPUT,
            source: None,
            source_envelope: false,
            priority: None,
            deferrable: false,
            defer_by_default: false,
            on_demand: false,
            search_hint: None,
            display_name: None,
            annotations: None,
            never_asks: false,
            permission_scope: None,
            effect: None,
            approval_group: None,
            server_in_input: false,
            main_agent_only: false,
        }
    }

    pub fn label(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.name)
    }

    pub fn is_mcp(&self) -> bool {
        self.source.as_deref().is_some_and(|s| s.starts_with("mcp:"))
    }
}

/// The input schema of a native tool, from `schemas/<name>.json`.
#[macro_export]
macro_rules! tool_schema {
    ($name:literal) => {
        serde_json::from_str::<serde_json::Value>(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/tools/schemas/",
            $name,
            ".json"
        )))
        .expect("a valid schema")
    };
}
