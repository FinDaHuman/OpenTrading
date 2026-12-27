//! Asks the user before a tool with side effects runs.
//!
//! - Read-only tools never ask. The user can allow once, for the session, or always; "always" is stored per
//!   server identity, so another server reusing a trusted name must ask again.
//! - No UI attached → deny, never silently allow. A denial is a tool error the model reads; the turn goes on.
//! - Requests queue: the UI shows one at a time; calls the user just allowed for the session go through without
//!   a second prompt.
//!
//! Order of the checks, first match wins:
//! 0. Never (odd Windows path, deleting a drive root).
//! 1. A user deny rule, also on reads; then calls that never ask run.
//! 2. A user-only scope (key file, network path, protected folder, outside the workspace, a loop): asked every
//!    time; no rule or "always" covers it.
//! 3. A user ask rule forces the prompt; a command that only computes numbers (`math:`) or lists the workspace
//!    (`read:`) runs in every mode; a write in the session's temp folder runs outside ‖; an allow rule lets it
//!    run.
//! 4. The permission mode: ▸▸▸ runs it; ‖ asks local file and shell effects with "switch to ▸"; ▸▸ asks the
//!    classifier; ▸ prompts.

use super::auto::{AutoReviewer, DeniedBy, Review, compact_input, server_of};
use super::denial::{AutoBlock, DenyInfo, DenyReason};
use super::mode::Mode;
use crate::fs::paths::Platform;
use crate::fs::safety::is_sensitive_scope;
use crate::tools::def::{AgentOrigin, Annotations, ApprovalPreview, Effect, ToolContext, ToolDef};
use crate::tools::renamed::renamed_call_matches;
use crate::tools::run::Gate;
use async_trait::async_trait;
use ot_base::config::Config;
use ot_base::paths::Home;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::oneshot;

/// An "always allow" rule, config `permissions.allow`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct AllowRule {
    /// Model-visible tool name; `*` wildcards allowed.
    tool: String,
    /// The tool's identity at the time of approval; must match exactly.
    scope: String,
    /// Matches the call's subject (a path, a command). Absent = any call.
    #[serde(default)]
    pattern: Option<String>,
}

/// A deny or ask rule, config `permissions.deny` / `permissions.ask`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
struct ListRule {
    tool: String,
    #[serde(default)]
    pattern: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Once,
    Session,
    Always,
    /// Allow once and switch ‖ to ▸.
    Mode,
    Deny,
}

/// A call waiting for the user.
#[derive(Clone, Debug, PartialEq)]
pub struct ApprovalRequest {
    pub id: u64,
    /// The tool call waiting on this answer.
    pub call_id: String,
    pub tool: String,
    /// Short label, e.g. `github · create_issue`.
    pub label: String,
    pub description: String,
    pub input: Value,
    pub annotations: Option<Annotations>,
    /// The subagent asking: its call is not a row of the main transcript.
    pub agent: Option<AgentOrigin>,
    /// What a per-call approval is about (`domain:example.com`).
    pub scope: Option<String>,
    /// The choices to offer, in order; the last one is always "deny".
    pub choices: Vec<Choice>,
    /// Mode the call was asked in.
    pub mode: Mode,
    pub effect: Option<Effect>,
    /// The diff of a write.
    pub preview: Option<ApprovalPreview>,
    /// Auto mode handed this one to the user: why.
    pub notice: Option<String>,
}

struct Pending {
    request: ApprovalRequest,
    key: String,
    def: ToolDef,
    answer: oneshot::Sender<Result<(), DenyInfo>>,
    /// Auto mode blocked this call before handing it over: a "no" keeps the reason.
    auto: Option<AutoBlock>,
}

#[derive(Clone, Default)]
struct Lists {
    deny: Vec<ListRule>,
    ask: Vec<ListRule>,
}

#[derive(Default)]
struct State {
    problems: Vec<String>,
    mode: Mode,
    /// Started with --yolo: only then may the mode become ▸▸▸.
    bypass_available: bool,
    /// A UI answers. Without one every request is denied.
    interactive: bool,
    session: HashSet<String>,
    /// Folders allowed "for this session" per approval group: a write below one of them is covered too.
    session_dirs: HashMap<String, Vec<String>>,
    lists: Lists,
    queue: VecDeque<Pending>,
    next: u64,
}

type OnPending = Arc<dyn Fn(Vec<ApprovalRequest>) + Send + Sync>;
type OnMode = Arc<dyn Fn(Mode) + Send + Sync>;

pub struct PermissionGate {
    home: Home,
    state: Mutex<State>,
    on_pending: Mutex<Option<OnPending>>,
    on_mode: Mutex<Option<OnMode>>,
    pub auto: Option<Arc<AutoReviewer>>,
}

/// The loop guard's scope: the user, not a rule, says "go on".
pub const LOOP_SCOPE: &str = "lap-lai";

fn wildcard(pattern: &str, value: &str) -> bool {
    // Greedy matching with one step back: the pattern is short, the value may be a long command.
    let fold = |text: &str| -> Vec<char> {
        if cfg!(windows) {
            text.to_lowercase().chars().collect()
        } else {
            text.chars().collect()
        }
    };
    let (pattern, value) = (fold(pattern), fold(value));
    let (mut p, mut v, mut star) = (0, 0, None);
    while v < value.len() {
        if pattern.get(p) == Some(&'*') {
            star = Some((p, v));
            p += 1;
        } else if pattern.get(p) == Some(&value[v]) {
            (p, v) = (p + 1, v + 1);
        } else if let Some((at, from)) = star {
            (p, v) = (at + 1, from + 1);
            star = Some((at, from + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

impl ListRule {
    fn matches(&self, def: &ToolDef, subject: Option<&str>, input: &Value) -> bool {
        if !wildcard(&self.tool, &def.name) {
            // A rule written for a tool folded into another matches the calls that tool made.
            return self.pattern.is_none()
                && renamed_call_matches(|old| wildcard(&self.tool, old), &def.name, input);
        }
        self.pattern
            .as_ref()
            .is_none_or(|p| subject.is_some_and(|s| wildcard(p, s)))
    }
}

/// Only the user answers, each time.
fn user_only(scope: Option<&str>) -> bool {
    scope.is_some_and(|s| s == LOOP_SCOPE || is_sensitive_scope(s))
}

/// Of those, the ones a session approval may cover: the same loop, reading the exact same key file again.
fn session_ok(scope: Option<&str>) -> bool {
    scope.is_some_and(|s| {
        s == LOOP_SCOPE || ["secret:", "unc:", "odd:"].iter().any(|kind| s.starts_with(kind))
    })
}

fn needs_approval(def: &ToolDef, scope: Option<&str>) -> bool {
    if def.tool.asks_per_call() {
        scope.is_some()
    } else {
        !def.read_only && !def.never_asks
    }
}

fn starts(scope: Option<&str>, kind: &str) -> bool {
    scope.is_some_and(|s| s.starts_with(kind))
}

/// The choices for a prompt, the last one "deny".
fn choices_for(def: &ToolDef, scope: Option<&str>, mode: Mode) -> Vec<Choice> {
    use Choice::{Always, Deny, Once, Session};
    if user_only(scope) {
        return if session_ok(scope) {
            vec![Once, Session, Deny]
        } else {
            vec![Once, Deny]
        };
    }
    if mode == Mode::ReadOnly && def.effect.is_some() {
        return vec![Once, Choice::Mode, Deny];
    }
    // A folder for the session, never "always" for every file write.
    if def.effect == Some(Effect::File) {
        return vec![Once, Session, Deny];
    }
    // The server is an argument: a longer approval would cover every server.
    if def.server_in_input {
        return vec![Once, Deny];
    }
    // A chained command or an interpreter: this exact command for the session at most.
    if starts(scope, "cmd!") {
        return vec![Once, Session, Deny];
    }
    vec![Once, Session, Always, Deny]
}

/// The tool's identity, plus the per-call part (`#domain:x`) when it asks per call.
fn identity(def: &ToolDef, scope: Option<&str>) -> String {
    let base = def.permission_scope.as_deref().unwrap_or("native");
    scope.map_or_else(|| base.to_owned(), |part| format!("{base}#{part}"))
}

fn group(def: &ToolDef) -> &str {
    def.approval_group.as_deref().unwrap_or(&def.name)
}

fn deny(reason: DenyReason, message: Option<String>) -> DenyInfo {
    DenyInfo {
        reason,
        message,
        auto: None,
    }
}

impl PermissionGate {
    pub fn new(home: Home, auto: Option<Arc<AutoReviewer>>) -> Self {
        let gate = Self {
            home,
            state: Mutex::default(),
            on_pending: Mutex::default(),
            on_mode: Mutex::default(),
            auto,
        };
        gate.refresh_rules();
        gate
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Loads the deny and ask rules again. Held in memory: a config file that cannot be read for a moment must
    /// not switch a deny rule off.
    pub fn refresh_rules(&self) {
        let config = Config::load(&self.home);
        let mut problems = Vec::new();
        let mut list = |name: &str| -> Vec<ListRule> {
            let rules = config.get(name).cloned().unwrap_or_default();
            let rules = match rules {
                Value::Null => Vec::new(),
                Value::Array(rules) => rules,
                other => vec![other],
            };
            let read = |rule: &Value| {
                let any = |rule: ListRule| ListRule {
                    pattern: rule.pattern.filter(|p| !p.is_empty()),
                    ..rule
                };
                ListRule::deserialize(rule).map(any).unwrap_or_else(|_| {
                    // Taken as wide as it can be read: a typing error must not switch a rule off.
                    let tool = rule.as_str().or(rule["tool"].as_str()).filter(|t| !t.is_empty()).unwrap_or("*").to_owned();
                    problems.push(format!("Quy tắc {name} viết sai: {rule}. Tạm áp dụng cho mọi lệnh của \"{tool}\"; sửa trong config.json."));
                    ListRule { tool, pattern: None }
                })
            };
            rules.iter().map(read).collect()
        };
        let lists = Lists {
            deny: list("permissions.deny"),
            ask: list("permissions.ask"),
        };
        let mut state = self.state();
        (state.lists, state.problems) = (lists, problems);
    }

    /// Deny and ask rules that could not be read as written, for the user.
    pub fn rule_problems(&self) -> Vec<String> {
        self.state().problems.clone()
    }

    /// A UI answers from now on; it hears every change of the queue, oldest request first.
    pub fn attach(&self, on_pending: impl Fn(Vec<ApprovalRequest>) + Send + Sync + 'static) {
        *self.on_pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(on_pending));
        self.state().interactive = true;
    }

    pub fn on_mode_change(&self, listener: impl Fn(Mode) + Send + Sync + 'static) {
        *self.on_mode.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(listener));
    }

    pub fn allow_bypass(&self) {
        self.state().bypass_available = true;
    }

    pub fn bypass_available(&self) -> bool {
        self.state().bypass_available
    }

    pub fn set_mode(&self, mode: Mode) {
        let mut state = self.state();
        if state.mode == mode || (mode == Mode::Bypass && !state.bypass_available) {
            return;
        }
        state.mode = mode;
        drop(state);
        let listener = self
            .on_mode
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(listener) = listener {
            listener(mode);
        }
    }

    pub fn pending(&self) -> Vec<ApprovalRequest> {
        self.state().queue.iter().map(|p| p.request.clone()).collect()
    }

    fn changed(&self) {
        let listener = self
            .on_pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(listener) = listener {
            listener(self.pending());
        }
    }

    fn allowed_always(&self, def: &ToolDef, scope: Option<&str>, subject: Option<&str>, mode: Mode) -> bool {
        let identity = identity(def, scope);
        let config = Config::load(&self.home);
        let rules = config.get("permissions.allow").and_then(Value::as_array);
        rules
            .into_iter()
            .flatten()
            .filter_map(|r| AllowRule::deserialize(r).ok())
            .any(|r| {
                r.scope == identity
                && wildcard(&r.tool, &def.name)
                && r.pattern.as_ref().is_none_or(|p| subject.is_some_and(|s| wildcard(p, s)))
                // ▸▸: a hand-written wildcard rule would let whole tool families skip the classifier.
                && !(mode == Mode::Auto && r.tool.contains('*'))
            })
    }

    fn remember(&self, rule: &AllowRule) -> Result<(), String> {
        let saved = Config::update(&self.home, |config| {
            let permissions = config.entry("permissions").or_insert_with(|| json!({}));
            if !permissions.is_object() {
                *permissions = json!({});
            }
            let allow = &mut permissions["allow"];
            if !allow.is_array() {
                *allow = json!([]);
            }
            let known = |r: &Value| AllowRule::deserialize(r).is_ok_and(|r| r == *rule);
            if let Some(list) = allow.as_array_mut().filter(|list| !list.iter().any(known)) {
                list.push(json!({ "tool": rule.tool, "scope": rule.scope }));
            }
        });
        saved.map(|_| ()).map_err(|e| e.to_string())
    }

    /// An allowed call: in ▸▸ it breaks a run of blocks.
    fn ran(&self, mode: Mode) -> Result<(), DenyInfo> {
        if let Some(auto) = self.auto.as_ref().filter(|_| mode == Mode::Auto) {
            auto.ran_without_block();
        }
        Ok(())
    }

    /// The user's answer for request `id`. `message`: their note with a "no".
    pub fn respond(&self, id: u64, choice: Choice, message: Option<&str>) {
        let pending = {
            let mut state = self.state();
            let at = state.queue.iter().position(|p| p.request.id == id);
            at.and_then(|at| state.queue.remove(at))
        };
        let Some(pending) = pending else { return };
        let Pending {
            request,
            key,
            def,
            answer,
            auto,
        } = pending;
        // Only what the prompt offered counts: "always" on a key file becomes the session.
        let choice = match choice {
            c if request.choices.contains(&c) => c,
            Choice::Always if request.choices.contains(&Choice::Session) => Choice::Session,
            _ => Choice::Once,
        };
        let reviewer = self.auto.as_ref();
        if let Some(reviewer) = reviewer.filter(|_| request.mode == Mode::Auto) {
            reviewer.user_answered();
        }
        let agent = request.agent.as_ref();
        if choice == Choice::Deny {
            let message = message
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_owned);
            if let Some(reviewer) = reviewer {
                let mut log = reviewer.log();
                // The user's note is their own words: the classifier reads it too.
                if let Some(message) = &message {
                    log.answer(&format!("(từ chối {}) {message}", def.name));
                }
                log.denied(&def, &request.input, DeniedBy::User, None, agent);
            }
            let _ = answer.send(Err(DenyInfo {
                reason: DenyReason::User,
                message,
                auto,
            }));
            return self.changed();
        }
        let scope = request.scope.as_deref();
        // Saved before anything is granted: a failed save grants nothing, not even the session.
        if choice == Choice::Always {
            let rule = AllowRule {
                tool: def.name.clone(),
                scope: identity(&def, scope),
                pattern: None,
            };
            if let Err(why) = self.remember(&rule) {
                let why = format!(
                    "the \"always allow\" permission could not be saved ({why}); nothing was granted, the user can approve again with \"chỉ lần này\" or \"cả phiên\""
                );
                let _ = answer.send(Err(deny(DenyReason::Unsaved, Some(why))));
                return self.changed();
            }
        }
        // Auto mode handed this one over and the user let it run: their decision, in their log.
        if let Some(reviewer) = reviewer.filter(|_| request.mode == Mode::Auto && request.notice.is_some()) {
            let compact = compact_input(&def, &request.input);
            reviewer
                .log()
                .approved(&def.name, &compact, agent, server_of(&def, &request.input));
        }
        if choice == Choice::Mode {
            self.set_mode(Mode::Ask);
        }
        let mut state = self.state();
        if matches!(choice, Choice::Session | Choice::Always) {
            state.session.insert(key);
            if let Some(dir) = scope.and_then(|s| s.strip_prefix("edit:")) {
                state
                    .session_dirs
                    .entry(group(&def).to_owned())
                    .or_default()
                    .push(dir.to_owned());
            }
        }
        let _ = answer.send(Ok(()));
        // Calls queued behind this one may have just become allowed.
        let queue = std::mem::take(&mut state.queue);
        for p in queue {
            let scope = p.request.scope.as_deref();
            if !user_only(scope) && state.approvals_apply(&p.def) && state.covers(&p.def, scope, &p.key) {
                let _ = p.answer.send(Ok(()));
            } else {
                state.queue.push_back(p);
            }
        }
        drop(state);
        self.changed();
    }
}

impl State {
    /// ‖ asks every local file and shell effect, whatever was approved before.
    fn approvals_apply(&self, def: &ToolDef) -> bool {
        def.effect.is_none() || self.mode != Mode::ReadOnly
    }

    /// The same key, or (file writes) a folder approved for the session above it.
    fn covers(&self, def: &ToolDef, scope: Option<&str>, key: &str) -> bool {
        self.session.contains(key)
            || scope.and_then(|s| s.strip_prefix("edit:")).is_some_and(|dir| {
                let approved = self.session_dirs.get(group(def)).into_iter().flatten();
                approved.into_iter().any(|a| Platform::HERE.is_inside(dir, a))
            })
    }
}

/// Leaves the queue however the wait ends, also when the turn's task is dropped.
struct Waiting<'a> {
    gate: &'a PermissionGate,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let left = {
            let mut state = self.gate.state();
            let before = state.queue.len();
            state.queue.retain(|p| p.request.id != self.id);
            state.queue.len() != before
        };
        if left {
            self.gate.changed();
        }
    }
}

#[async_trait]
impl Gate for PermissionGate {
    fn mode(&self) -> Mode {
        self.state().mode
    }

    fn turn(&self, input: &str, agent: Option<&AgentOrigin>) {
        if let Some(auto) = &self.auto {
            auto.log().turn(input, agent);
        }
    }

    fn is_asking(&self, agent: &str) -> bool {
        self.pending()
            .iter()
            .any(|r| r.agent.as_ref().is_some_and(|a| a.id == agent))
    }

    async fn agent_done(
        &self,
        agent: &AgentOrigin,
        completed: bool,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Option<String> {
        let auto = self.auto.as_ref()?;
        let warning = if completed && self.mode() == Mode::Auto {
            auto.handoff(agent, cancel).await
        } else {
            None
        };
        auto.log().agent_done(agent);
        warning
    }

    async fn check(
        &self,
        def: &ToolDef,
        input: &Value,
        ctx: &ToolContext,
        repeats: Option<String>,
    ) -> Result<(), DenyInfo> {
        let agent = ctx.agent.as_ref();
        let own = def.tool.ask_for(input);
        let looped = repeats.is_some();
        let scope = if looped { Some(LOOP_SCOPE) } else { own.as_deref() };
        // The classifier's view of what the agent did, kept in every mode; the loop guard's second look at the
        // same call is not a new action.
        if let Some(auto) = self.auto.as_ref().filter(|_| !looped) {
            auto.log().action(def, input, agent);
        }
        if let Some(why) = def.tool.block_for(input) {
            return Err(deny(DenyReason::Blocked, Some(why)));
        }
        let subject = def.tool.subject(input);
        let subject = subject.as_deref();
        let (mode, lists) = {
            let state = self.state();
            (state.mode, state.lists.clone())
        };
        if lists.deny.iter().any(|r| r.matches(def, subject, input)) {
            if let Some(auto) = &self.auto {
                auto.log().denied(def, input, DeniedBy::DenyRule, None, agent);
            }
            return Err(deny(DenyReason::Rule, None));
        }
        let only_user = user_only(scope);
        let reviewed = mode == Mode::Auto && def.tool.auto_review(input);
        if !only_user && !needs_approval(def, scope) && !reviewed {
            return self.ran(mode);
        }
        let key = format!("{}|{}", identity(def, scope), group(def));
        // An ask rule means the user wants to see such calls.
        let asked = lists.ask.iter().any(|r| r.matches(def, subject, input));
        if only_user {
            if session_ok(scope) && self.state().session.contains(&key) {
                return Ok(());
            }
        } else if !asked {
            if starts(scope, "math:") || starts(scope, "read:") || mode == Mode::Bypass {
                return self.ran(mode);
            }
            let covered = {
                let state = self.state();
                state.approvals_apply(def) && (starts(scope, "scratch:") || state.covers(def, scope, &key))
            };
            let applies = def.effect.is_none() || mode != Mode::ReadOnly;
            if covered || (applies && self.allowed_always(def, scope, subject, mode)) {
                return self.ran(mode);
            }
            // Before anyone is asked: a call the tool runs unasked once it is written its way goes back to the
            // model with that form.
            if let Some(form) = def.tool.rewrite(input) {
                return Err(deny(DenyReason::Rewrite, Some(form)));
            }
        }
        let (mut notice, mut handed_over) = (None, None);
        if let Some(auto) = self
            .auto
            .as_ref()
            .filter(|_| mode == Mode::Auto && !only_user && !asked)
        {
            // A new file, or one this run created, or a command that only reads: no classifier request.
            if def.tool.auto_safe(input).await {
                return self.ran(mode);
            }
            let review = auto.review(def, input, agent, &ctx.cancel).await;
            if ctx.cancel.is_cancelled() {
                return Err(deny(DenyReason::Cancelled, None));
            }
            match review {
                Review::Allow => return Ok(()),
                Review::Block(block) => {
                    return Err(DenyInfo {
                        reason: DenyReason::Classifier,
                        message: None,
                        auto: Some(block),
                    });
                }
                Review::Ask { why, blocked } => (notice, handed_over) = (Some(why), blocked),
            }
        }
        if !self.state().interactive {
            return Err(DenyInfo {
                reason: DenyReason::Headless,
                message: None,
                auto: handed_over,
            });
        }
        let preview = def.tool.preview(input).await;
        let (send, answer) = oneshot::channel();
        let id = {
            let mut state = self.state();
            state.next += 1;
            let id = state.next;
            let request = ApprovalRequest {
                id,
                call_id: ctx.call_id.clone(),
                tool: def.name.clone(),
                label: def.label().to_owned(),
                description: repeats.unwrap_or_else(|| def.description.clone()),
                input: input.clone(),
                annotations: def.tool.annotations(input).or_else(|| def.annotations.clone()),
                agent: agent.cloned(),
                scope: scope.map(str::to_owned),
                choices: choices_for(def, scope, mode),
                mode,
                effect: def.effect,
                preview,
                notice,
            };
            state.queue.push_back(Pending {
                request,
                key,
                def: def.clone(),
                answer: send,
                auto: handed_over,
            });
            id
        };
        let _waiting = Waiting { gate: self, id };
        self.changed();
        tokio::select! {
            biased;
            () = ctx.cancel.cancelled() => Err(deny(DenyReason::Cancelled, None)),
            answer = answer => answer.unwrap_or_else(|_| Err(deny(DenyReason::Cancelled, None))),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tools::registry::golden::def;
    use crate::tools::{Reply, Tool};

    /// Asks for the scope its input names.
    struct Scoped;

    #[async_trait]
    impl Tool for Scoped {
        fn ask_for(&self, input: &Value) -> Option<String> {
            input["scope"].as_str().map(str::to_owned)
        }

        fn asks_per_call(&self) -> bool {
            true
        }

        fn subject(&self, input: &Value) -> Option<String> {
            input["subject"].as_str().map(str::to_owned)
        }

        fn rewrite(&self, input: &Value) -> Option<String> {
            input["rewrite"].as_str().map(str::to_owned)
        }

        fn block_for(&self, input: &Value) -> Option<String> {
            input["block"].as_str().map(str::to_owned)
        }

        async fn execute(&self, _: Value, _: ToolContext) -> Result<Reply, String> {
            Ok("".into())
        }
    }

    fn scoped(name: &str, effect: Option<Effect>) -> ToolDef {
        ToolDef {
            tool: Arc::new(Scoped),
            read_only: false,
            effect,
            ..def(name)
        }
    }

    struct Bench {
        _dir: tempfile::TempDir,
        home: Home,
        gate: Arc<PermissionGate>,
    }

    fn bench(config: Value) -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path());
        std::fs::write(home.config_file(), config.to_string()).unwrap();
        Bench {
            gate: Arc::new(PermissionGate::new(home.clone(), None)),
            home,
            _dir: dir,
        }
    }

    impl Bench {
        async fn check(&self, def: &ToolDef, input: Value) -> Result<(), DenyReason> {
            self.gate
                .check(def, &input, &ToolContext::new("c"), None)
                .await
                .map_err(|d| d.reason)
        }

        /// Answers every prompt the same way; returns what each offered.
        fn answer(&self, choice: Choice) -> Arc<Mutex<Vec<Vec<Choice>>>> {
            let offered = Arc::new(Mutex::new(Vec::new()));
            let (gate, seen) = (Arc::downgrade(&self.gate), offered.clone());
            self.gate.attach(move |pending| {
                if let (Some(first), Some(gate)) = (pending.into_iter().next(), gate.upgrade()) {
                    seen.lock().unwrap().push(first.choices);
                    std::thread::spawn(move || gate.respond(first.id, choice, None));
                }
            });
            offered
        }
    }

    #[tokio::test]
    async fn without_a_ui_only_harmless_calls_run() {
        let b = bench(json!({}));
        assert_eq!(b.check(&def("read"), json!({})).await, Ok(()));
        assert_eq!(
            b.check(
                &ToolDef {
                    read_only: false,
                    never_asks: true,
                    ..def("todo")
                },
                json!({})
            )
            .await,
            Ok(())
        );
        assert_eq!(
            b.check(
                &ToolDef {
                    read_only: false,
                    ..def("x")
                },
                json!({})
            )
            .await,
            Err(DenyReason::Headless)
        );
        let shell = scoped("shell", Some(Effect::Shell));
        for scope in ["math:awk", "read:ls"] {
            assert_eq!(
                b.check(&shell, json!({ "scope": scope })).await,
                Ok(()),
                "{scope}"
            );
        }
        assert_eq!(
            b.check(&shell, json!({ "scope": "cmd:git", "rewrite": "awk" }))
                .await,
            Err(DenyReason::Rewrite)
        );
        // A folder of our own needs no approval, but ‖ still asks.
        assert_eq!(
            b.check(&shell, json!({ "scope": "scratch:/t" })).await,
            Err(DenyReason::Headless)
        );
        b.gate.set_mode(Mode::Ask);
        assert_eq!(b.check(&shell, json!({ "scope": "scratch:/t" })).await, Ok(()));
    }

    #[tokio::test]
    async fn bypass_needs_yolo_and_keeps_what_is_the_users() {
        let b = bench(
            json!({ "permissions": { "deny": [{ "tool": "mcp__x__*" }], "ask": [{ "tool": "shell", "pattern": "git push*" }] } }),
        );
        b.gate.set_mode(Mode::Bypass);
        assert_eq!(b.gate.mode(), Mode::ReadOnly);
        b.gate.allow_bypass();
        b.gate.set_mode(Mode::Bypass);
        let shell = scoped("shell", Some(Effect::Shell));
        assert_eq!(b.check(&shell, json!({ "scope": "cmd:rm" })).await, Ok(()));
        for (input, reason) in [
            (
                json!({ "scope": "cmd:git push", "subject": "git push origin" }),
                DenyReason::Headless,
            ),
            (json!({ "scope": "protected:/a/.git" }), DenyReason::Headless),
            (
                json!({ "scope": "cmd:x", "block": "xoá ổ đĩa" }),
                DenyReason::Blocked,
            ),
        ] {
            assert_eq!(b.check(&shell, input).await, Err(reason));
        }
        // Deny rules stop reads too.
        assert_eq!(
            b.check(&def("mcp__x__get"), json!({})).await,
            Err(DenyReason::Rule)
        );
    }

    #[tokio::test]
    async fn approvals_last_as_long_as_the_user_said() {
        let b = bench(json!({ "model": "giữ" }));
        let mcp = ToolDef {
            read_only: false,
            permission_scope: Some("fp1".into()),
            ..def("mcp__x__do")
        };
        b.gate.set_mode(Mode::Ask);
        let offered = b.answer(Choice::Always);
        assert_eq!(b.check(&mcp, json!({})).await, Ok(()));
        assert_eq!(
            offered.lock().unwrap()[0],
            [Choice::Once, Choice::Session, Choice::Always, Choice::Deny]
        );
        let saved = Config::load(&b.home);
        assert_eq!(
            saved.get("permissions.allow"),
            Some(&json!([{ "tool": "mcp__x__do", "scope": "fp1" }]))
        );
        assert_eq!(saved.str("model"), Some("giữ"));
        // Another run: the rule holds for that server only.
        let next = PermissionGate::new(b.home.clone(), None);
        let run = async |def: &ToolDef| {
            next.check(def, &json!({}), &ToolContext::new("c"), None)
                .await
                .is_ok()
        };
        assert!(run(&mcp).await);
        assert!(
            !run(&ToolDef {
                permission_scope: Some("fp2".into()),
                ..mcp.clone()
            })
            .await
        );
        // A key file is never stored: "always" becomes the session.
        let read = ToolDef {
            read_only: true,
            ..scoped("read_file", None)
        };
        assert_eq!(b.check(&read, json!({ "scope": "secret:/a/.env" })).await, Ok(()));
        let prompts = offered.lock().unwrap().len();
        assert_eq!(b.check(&read, json!({ "scope": "secret:/a/.env" })).await, Ok(()));
        assert_eq!(offered.lock().unwrap().len(), prompts);
        assert_eq!(
            Config::load(&b.home)
                .get("permissions.allow")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn a_failed_save_grants_nothing() {
        let b = bench(json!({}));
        b.gate.set_mode(Mode::Ask);
        b.answer(Choice::Always);
        std::fs::write(b.home.config_file(), "{hỏng").unwrap();
        let mcp = ToolDef {
            read_only: false,
            ..def("mcp__x__do")
        };
        assert_eq!(b.check(&mcp, json!({})).await, Err(DenyReason::Unsaved));
        assert!(b.gate.pending().is_empty() && b.gate.state().session.is_empty());
    }

    #[tokio::test]
    async fn a_folder_for_the_session_lets_queued_writes_through() {
        let b = bench(json!({}));
        b.gate.set_mode(Mode::Ask);
        b.gate.attach(|_| {});
        let write = ToolDef {
            approval_group: Some("file-edit".into()),
            ..scoped("write_file", Some(Effect::File))
        };
        let edit = ToolDef {
            name: "edit_file".into(),
            ..write.clone()
        };
        let run = |def: ToolDef, scope: &'static str| {
            let gate = b.gate.clone();
            tokio::spawn(async move {
                gate.check(&def, &json!({ "scope": scope }), &ToolContext::new("c"), None)
                    .await
                    .is_ok()
            })
        };
        let first = run(write.clone(), "edit:/w/a");
        while b.gate.pending().is_empty() {
            tokio::task::yield_now().await;
        }
        let (below, beside) = (run(edit, "edit:/w/a/b"), run(write, "edit:/w/c"));
        while b.gate.pending().len() < 3 {
            tokio::task::yield_now().await;
        }
        b.gate.respond(1, Choice::Session, None);
        assert!(first.await.unwrap() && below.await.unwrap());
        assert_eq!(b.gate.pending().len(), 1);
        // The turn stops: what waits leaves the queue.
        beside.abort();
        let _ = beside.await;
        assert!(b.gate.pending().is_empty());
    }

    #[tokio::test]
    async fn what_only_the_user_decides_is_asked_each_time() {
        let b = bench(json!({}));
        b.gate.set_mode(Mode::Ask);
        b.gate.attach(|_| {});
        let ask = |scope: &'static str| {
            let gate = b.gate.clone();
            tokio::spawn(async move {
                let def = scoped("read_file", None);
                gate.check(&def, &json!({ "scope": scope }), &ToolContext::new("c"), None)
                    .await
                    .is_ok()
            })
        };
        let (first, second) = (ask("secret:/w/.env"), ask("secret:/w/.env"));
        while b.gate.pending().len() < 2 {
            tokio::task::yield_now().await;
        }
        // For the session: still not for the one already waiting.
        let id = b.gate.pending()[0].id;
        b.gate.respond(id, Choice::Session, None);
        assert_eq!(b.gate.pending().len(), 1);
        let id = b.gate.pending()[0].id;
        b.gate.respond(id, Choice::Deny, None);
        assert_ne!(first.await.unwrap(), second.await.unwrap());
    }

    #[tokio::test]
    async fn a_rule_written_wrong_still_holds() {
        let b = bench(
            json!({ "permissions": { "deny": [{ "tool": "mcp__x__*", "pattern": 7 }, { "tool": "shell", "pattern": "" }], "ask": "web_fetch" } }),
        );
        assert_eq!(
            b.check(&def("mcp__x__get"), json!({})).await,
            Err(DenyReason::Rule)
        );
        assert_eq!(
            b.check(
                &scoped("shell", Some(Effect::Shell)),
                json!({ "scope": "cmd:ls" })
            )
            .await,
            Err(DenyReason::Rule)
        );
        let problems = b.gate.rule_problems();
        assert!(
            problems.len() == 2
                && problems[0].contains("permissions.deny")
                && problems[1].contains("web_fetch"),
            "{problems:?}"
        );
        assert_eq!(b.check(&def("khac"), json!({})).await, Ok(()));
        let all = bench(json!({ "permissions": { "deny": [true] } }));
        assert_eq!(all.check(&def("khac"), json!({})).await, Err(DenyReason::Rule));
    }

    #[tokio::test]
    async fn read_only_mode_offers_the_switch() {
        let b = bench(json!({}));
        let offered = b.answer(Choice::Mode);
        let write = scoped("write_file", Some(Effect::File));
        assert_eq!(b.check(&write, json!({ "scope": "edit:/w" })).await, Ok(()));
        assert_eq!(
            (b.gate.mode(), offered.lock().unwrap()[0].clone()),
            (Mode::Ask, vec![Choice::Once, Choice::Mode, Choice::Deny])
        );
        let denied = b
            .gate
            .check(
                &write,
                &json!({ "scope": "edit:/w" }),
                &ToolContext::new("c"),
                Some("lặp".into()),
            )
            .await;
        // "Mode" is not offered for a loop: it counts as once.
        assert!(denied.is_ok());
        assert_eq!(
            offered.lock().unwrap()[1],
            [Choice::Once, Choice::Session, Choice::Deny]
        );
    }

    #[test]
    fn wildcards() {
        for (pattern, value, yes) in [
            ("a*c", "abbc", true),
            ("*", "", true),
            ("mcp__x__*", "mcp__y__a", false),
            ("git push*", "git push\n-f", true),
            ("a.c", "abc", false),
            ("*b*b", "abab", true),
        ] {
            assert_eq!(wildcard(pattern, value), yes, "{pattern} {value}");
        }
    }
}
