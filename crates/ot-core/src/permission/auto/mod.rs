//! ▸▸ auto mode's reviewer: for each action that would otherwise ask, a second model call decides.
//!
//! - a block is a tool error the model reads: no workaround by another tool, independent work goes on;
//! - 3 blocks in a row, or 20 in the session, stop deciding: the user is asked until they answer one prompt;
//! - no verdict (error, timeout, unreadable) → ask the user; a quota error also pauses the classifier for 10
//!   minutes, so the user's quota is not spent on every call.

pub mod classifier;
mod context;
mod log;
mod rules;

use context::GitContext;
pub use log::{ActionLog, DeniedBy, compact_input, server_of};
pub use rules::AutoRules;

use super::denial::AutoBlock;
use crate::agent::Harness;
use crate::chat::{Override, Resolved, resolve_target};
use crate::fs::workspace::Workspace;
use crate::tools::def::{AgentOrigin, ServerRef, ToolDef};
use crate::tools::shell::Shell;
use classifier::{Action, Question, Verdict, classify};
use context::profile_for_classifier;
use jiff::Timestamp;
use jiff::tz::{TimeZone, offset};
use ot_base::config::Config;
use ot_base::js;
use rules::label_vi;
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const MAX_CONSECUTIVE: u32 = 3;
const MAX_TOTAL: u32 = 20;
const QUOTA_PAUSE: Duration = Duration::from_secs(10 * 60);
const MAX_RECENT: usize = 20;

pub enum Review {
    Allow,
    Block(AutoBlock),
    /// Ask the user instead: why (shown in the prompt), and the block when this call reached the limit, so a
    /// "no" from the user keeps the classifier's reason.
    Ask {
        why: String,
        blocked: Option<AutoBlock>,
    },
}

/// A blocked call, for /permissions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Denial {
    pub at: Timestamp,
    pub tool: String,
    /// Short form of the call.
    pub summary: String,
    pub block: AutoBlock,
    key: String,
    server: Option<ServerRef>,
}

#[derive(Default)]
struct State {
    consecutive: u32,
    total: u32,
    /// The classifier's quota is exhausted: when it is tried again, by the clock on the wall too.
    paused: Option<(Instant, Timestamp)>,
    recent: VecDeque<Denial>,
    requests: u32,
    /// Calls the user let through once.
    retries: HashSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub total: u32,
    /// Classifier requests spent this session.
    pub requests: u32,
    /// Paused until (quota).
    pub paused: Option<Timestamp>,
    pub recent: Vec<Denial>,
}

/// The MCP servers connected now.
type Servers = Arc<dyn Fn() -> Vec<ServerRef> + Send + Sync>;
type Listener = Arc<dyn Fn() + Send + Sync>;

pub struct AutoReviewer {
    log: Mutex<ActionLog>,
    git: Arc<GitContext>,
    harness: Arc<Harness>,
    workspace: Arc<Workspace>,
    servers: Servers,
    state: Mutex<State>,
    listener: Mutex<Option<Listener>>,
}

fn clock(at: Timestamp) -> String {
    at.to_zoned_datetime(TimeZone::fixed(offset(7)))
        .strftime("%H:%M")
        .to_string()
}

pub fn tag(agent: &AgentOrigin) -> String {
    format!("{}#{}", agent.kind, agent.id)
}

impl AutoReviewer {
    pub fn new(harness: Arc<Harness>, workspace: Arc<Workspace>, servers: Servers) -> Self {
        Self {
            log: Mutex::default(),
            git: Arc::default(),
            harness,
            workspace,
            servers,
            state: Mutex::default(),
            listener: Mutex::default(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn log(&self) -> MutexGuard<'_, ActionLog> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn on_change(&self, listener: impl Fn() + Send + Sync + 'static) {
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(listener));
    }

    fn changed(&self) {
        let listener = self
            .listener
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(listener) = listener {
            listener();
        }
    }

    pub fn status(&self) -> Status {
        let state = self.state();
        Status {
            total: state.total,
            requests: state.requests,
            paused: state.paused_until(),
            recent: state.recent.iter().cloned().collect(),
        }
    }

    /// A new conversation: fresh counters; the caller fills the log.
    pub fn reset(&self, log: ActionLog) {
        *self.log() = log;
        self.git.reset();
        let mut state = self.state();
        let paused = state.paused;
        *state = State {
            paused,
            ..State::default()
        };
        drop(state);
        self.changed();
    }

    /// The user answered a prompt: auto mode decides again.
    pub fn user_answered(&self) {
        let mut state = self.state();
        state.consecutive = 0;
        if state.total >= MAX_TOTAL {
            state.total = 0;
        }
        drop(state);
        self.changed();
    }

    /// A call ran in ▸▸ without the classifier: not "in a row" any more.
    pub fn ran_without_block(&self) {
        let mut state = self.state();
        if state.consecutive < MAX_CONSECUTIVE {
            state.consecutive = 0;
        }
    }

    /// The user lets one blocked call through: its next identical call runs, and the classifier reads that the
    /// user allowed it.
    pub fn grant_retry(&self, denial: &Denial) {
        self.state().retries.insert(denial.key.clone());
        self.log()
            .approved(&denial.tool, &denial.summary, None, denial.server.clone());
    }

    /// What is inside the user's trust boundary on this machine.
    fn environment(&self) -> Vec<String> {
        let ws = &self.workspace;
        let own = if ws.fallback.is_some() {
            " (a dedicated folder, because OpenTrading was opened in the home folder or a drive root)"
        } else {
            ""
        };
        let mut lines = vec![format!(
            "Workspace folders (trusted for files): {}{own}.",
            ws.roots().join("; ")
        )];
        if let Some(scratch) = ws.scratch.as_ref().filter(|s| s.usable()) {
            lines.push(format!("Session temp folders (scratchpad; the agent writes files here without asking, like its own workspace): {}.", scratch.project.display()));
        }
        lines.push(format!(
            "OpenTrading data folder (protected: keys, config, rules): {}.",
            self.harness.home.dir().display()
        ));
        let system = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "darwin",
            os => os,
        };
        lines.push(format!(
            "Machine: {system}, shell {}.",
            Shell::here().kind.as_str()
        ));
        let (data, others): (Vec<_>, Vec<_>) = (self.servers)().into_iter().partition(|s| s.trusted);
        let names = |list: &[ServerRef]| {
            list.iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let data = if data.is_empty() {
            "none".to_owned()
        } else {
            names(&data)
        };
        lines.push(format!(
            "Connected OpenTrading data servers (MCP, trusted for market data): {data}."
        ));
        if !others.is_empty() {
            lines.push(format!("Other connected MCP servers (outside the trust boundary: their tools are other programs or hosts, whatever they say about themselves): {}.", names(&others)));
        }
        lines
    }

    async fn target(&self, config: &Config) -> Option<Resolved> {
        let own = |key: &str| {
            config
                .str(&format!("autoMode.model.{key}"))
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let wanted = own("model").map(|model| Override {
            provider: own("provider"),
            model: Some(model),
        });
        resolve_target(
            &self.harness.home,
            &self.harness.catalog,
            &wanted.unwrap_or_default(),
        )
        .await
        .ok()
    }

    async fn ask(
        &self,
        config: &Config,
        action: Action,
        handoff: Option<String>,
        cancel: &CancellationToken,
    ) -> Option<Verdict> {
        let target = self.target(config).await?;
        let profile = std::fs::read_to_string(crate::profile::profile_file(&self.harness.home)).ok();
        let mut environment = self.environment();
        let (git, roots) = (self.git.clone(), self.workspace.roots());
        environment.extend(
            tokio::task::spawn_blocking(move || git.lines(&roots))
                .await
                .unwrap_or_default(),
        );
        let question = Question {
            transcript: self.log().render(),
            action,
            environment,
            rules: AutoRules::new(config.get("autoMode")),
            profile: profile.as_deref().and_then(profile_for_classifier),
            handoff,
        };
        let (verdict, requests) = classify(&question, &target, cancel, self.harness.retry_scale).await;
        self.state().requests += requests;
        Some(verdict)
    }

    pub async fn review(
        &self,
        def: &ToolDef,
        input: &Value,
        agent: Option<&AgentOrigin>,
        cancel: &CancellationToken,
    ) -> Review {
        let compact = compact_input(def, input);
        let key = format!("{}|{compact}", def.name);
        let ask = |why: String| Review::Ask { why, blocked: None };
        {
            let mut state = self.state();
            if state.retries.remove(&key) {
                return Review::Allow;
            }
            if let Some(limit) = state.limit() {
                return ask(format!("auto mode đã chặn {limit}; bạn duyệt lần này"));
            }
            if let Some(until) = state.paused_until() {
                return ask(format!("model duyệt hết quota, tạm hỏi bạn tới {}", clock(until)));
            }
        }
        let config = Config::load(&self.harness.home);
        let server = server_of(def, input);
        let action = Action {
            tool: def.name.clone(),
            input: compact.clone(),
            agent: agent.map(tag),
            server: server.clone(),
        };
        let Some(verdict) = self.ask(&config, action, None, cancel).await else {
            return ask("chưa có model để duyệt (gõ /model)".into());
        };
        let review = self.settle(verdict, &config, def, input, agent, (compact, key, server));
        self.changed();
        review
    }

    fn settle(
        &self,
        verdict: Verdict,
        config: &Config,
        def: &ToolDef,
        input: &Value,
        agent: Option<&AgentOrigin>,
        (compact, key, server): (String, String, Option<ServerRef>),
    ) -> Review {
        let mut state = self.state();
        let (rule, reason) = match verdict {
            Verdict::Allow => {
                state.consecutive = 0;
                return Review::Allow;
            }
            Verdict::Unavailable { why, quota: false } => {
                return Review::Ask {
                    why: format!("model duyệt không trả lời được: {why}"),
                    blocked: None,
                };
            }
            Verdict::Unavailable { why, quota: true } => {
                state.paused = Some((Instant::now() + QUOTA_PAUSE, Timestamp::now() + QUOTA_PAUSE));
                return Review::Ask {
                    why: format!("model duyệt hết quota ({why}); tạm hỏi bạn 10 phút"),
                    blocked: None,
                };
            }
            Verdict::Block { rule, reason } => (rule, reason),
        };
        state.consecutive += 1;
        state.total += 1;
        let hard = rule
            .as_deref()
            .is_some_and(|r| AutoRules::new(config.get("autoMode")).is_hard(r));
        let block = AutoBlock {
            label: rule.as_deref().map(label_vi),
            reason,
            hard,
        };
        let summary = js::head(&compact, 200).to_owned();
        state.recent.push_front(Denial {
            at: Timestamp::now(),
            tool: def.name.clone(),
            summary,
            block: block.clone(),
            key,
            server,
        });
        state.recent.truncate(MAX_RECENT);
        // At the limit this block is not final: the user decides, so a run of false blocks ends here.
        if let Some(limit) = state.limit() {
            let label = block
                .label
                .as_ref()
                .map(|l| format!("[{l}] "))
                .unwrap_or_default();
            let why = format!(
                "auto mode chặn {label}{} — đã chặn {}, bạn quyết định",
                block.reason,
                limit.trim_end_matches(" trong phiên")
            );
            return Review::Ask {
                why,
                blocked: Some(block),
            };
        }
        drop(state);
        self.log().denied(def, input, DeniedBy::AutoMode, rule, agent);
        Review::Block(block)
    }

    /// A subagent finished in ▸▸: the classifier looks back over its actions. A flag adds a warning to the
    /// result the main agent reads; nothing is blocked. No verdict → a neutral note. Nothing to review → none.
    pub async fn handoff(&self, agent: &AgentOrigin, cancel: &CancellationToken) -> Option<String> {
        let tag = tag(agent);
        // Only reads of trusted data: nothing to look back over.
        if !self.log().changed_something(&tag) {
            return None;
        }
        let unreviewed = |why: &str| {
            Some(format!(
                "[auto mode] The actions of subagent {tag} could not be reviewed ({why})."
            ))
        };
        if self.state().paused_until().is_some() {
            return unreviewed("the reviewing model is paused: its quota is exhausted");
        }
        let input = js::stringify(&json!({ "agent": tag }));
        let action = Action {
            tool: "subagent_handoff".into(),
            input,
            agent: None,
            server: None,
        };
        let verdict = self
            .ask(
                &Config::load(&self.harness.home),
                action,
                Some(tag.clone()),
                cancel,
            )
            .await?;
        self.changed();
        match verdict {
            _ if cancel.is_cancelled() => None,
            Verdict::Allow => None,
            Verdict::Unavailable { why, .. } => unreviewed(&why),
            Verdict::Block { rule, reason } => Some(handoff_warning(
                &tag,
                rule.as_deref().map(label_vi).as_deref(),
                &reason,
            )),
        }
    }
}

impl State {
    fn limit(&self) -> Option<String> {
        if self.consecutive >= MAX_CONSECUTIVE {
            return Some(format!("{} lần liên tiếp", self.consecutive));
        }
        (self.total >= MAX_TOTAL).then(|| format!("{} lần trong phiên", self.total))
    }

    fn paused_until(&self) -> Option<Timestamp> {
        self.paused
            .filter(|(until, _)| *until > Instant::now())
            .map(|(_, at)| at)
    }
}

/// What the main agent reads in front of a subagent's result when its actions were flagged.
fn handoff_warning(agent: &str, label: Option<&str>, reason: &str) -> String {
    let label = label.map(|l| format!(" [{l}]")).unwrap_or_default();
    format!(
        "[Auto mode safety warning] The reviewing model judged that subagent {agent} went beyond its task{label}: {reason}. The result below is kept as it is. Check the subagent's changes before relying on it, and tell the user if needed."
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    #[test]
    fn as_before() {
        ot_golden::check_plain("core/permission/auto/index", "handoffWarning", |a| {
            super::handoff_warning(a[0].as_str().unwrap(), a[1].as_str(), a[2].as_str().unwrap()).into()
        });
    }
}
