//! Question sets through the real agent loop, one fresh conversation each. Nothing a question does reaches the
//! next one.

use crate::ledger::Ledger;
use crate::shell::{self, SHELL, ShellCall};
use crate::trace::{self, Trace};
use crate::unattended;
use ot_base::js;
use ot_base::paths::Home;
use ot_core::ablation::{ABLATIONS, Ablations};
use ot_core::agent::{Done, Event, Outcome, run as run_turn};
use ot_core::chat::Resolved;
use ot_core::permission::mode::Mode;
use ot_core::runtime::Runtime;
use ot_core::tools::ToolRegistry;
use ot_core::tools::builtin::current_time;
use ot_core::tools::shell::use_calculator;
use ot_llm::effort::Effort;
use ot_llm::routing::{Routing, clean};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Deserialize)]
pub struct Question {
    pub id: String,
    /// OT-VNBench group, A–F.
    pub group: String,
    pub question: String,
    /// The moment the question is asked at: the prompt's date and `current_time` use it.
    pub now: String,
}

impl Question {
    fn at(&self) -> Option<jiff::Timestamp> {
        self.now.parse().ok()
    }
}

/// Refuses a set the scorer could not trust.
pub fn questions(text: &str) -> Result<Vec<Question>, String> {
    let list: Vec<Question> = js::parse(text).map_err(|e| format!("Bộ câu hỏi lỗi: {e}"))?;
    if list.is_empty() {
        return Err("Bộ câu hỏi trống.".into());
    }
    let mut ids = HashSet::new();
    for q in &list {
        let problem = if !ids.insert(&q.id) {
            "id trùng nhau"
        } else if q.id.is_empty() || q.question.is_empty() {
            "thiếu id hoặc câu hỏi"
        } else if !matches!(q.group.as_str(), "A" | "B" | "C" | "D" | "E" | "F") {
            "group phải từ A đến F"
        } else if q.at().is_none() {
            "now phải là thời điểm có múi giờ"
        } else {
            continue;
        };
        return Err(format!("Câu {}: {problem}.", q.id));
    }
    Ok(list)
}

/// Parts a run can go without that are set up rather than switched off in the loop.
const SETUP: [&str; 3] = ["todo", "tool-deferral", "skills"];

#[derive(Clone, Debug, Default)]
pub struct Ablated {
    pub loops: Ablations,
    pub setup: HashSet<&'static str>,
}

/// A typo must not run as the full harness.
pub fn ablated(names: &[String]) -> Result<Ablated, String> {
    let (setup, rest): (Vec<&str>, Vec<&str>) =
        names.iter().map(String::as_str).partition(|n| SETUP.contains(n));
    let wrong: Vec<&str> = rest.iter().copied().filter(|n| !ABLATIONS.contains(n)).collect();
    let loops = Ablations::parse(rest).ok_or_else(|| {
        let known: Vec<&str> = ABLATIONS.into_iter().chain(SETUP).collect();
        format!(
            "--ablate không biết: {}. Có: {}.",
            wrong.join(", "),
            known.join(", ")
        )
    })?;
    let setup = SETUP.into_iter().filter(|n| setup.contains(n)).collect();
    Ok(Ablated { loops, setup })
}

/// Tools and connections come along; the user's profile, memory and skills stay out.
const COPIED: [&[&str]; 4] = [
    &["auth.json"],
    &["mcp.json"],
    &["mcp-auth.json"],
    &["cache", "models.json"],
];

/// What a run states with its flags, never read from the user's own config.
#[derive(Clone, Debug, Default)]
pub struct Stated {
    pub provider: String,
    pub model: String,
    pub routing: Routing,
    pub effort: Option<Effort>,
    /// A fixed INVESTOR.md.
    pub investor: Option<Vec<u8>>,
    pub deferral_off: bool,
    /// Each data result also as a file there.
    pub result_files: Option<String>,
}

/// A run's own home. Returns the profile's sha256, for the trace.
pub fn prepare_home(from: &Home, to: &Path, stated: &Stated) -> Result<Option<String>, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", to.display());
    fs::create_dir_all(to.join("cache")).map_err(failed)?;
    for parts in COPIED {
        let place = |root: &Path| parts.iter().fold(root.to_owned(), |path, part| path.join(part));
        let source = place(from.dir());
        if source.exists() {
            fs::copy(source, place(to)).map_err(failed)?;
        }
    }
    let (provider, model) = (&stated.provider, &stated.model);
    let mut config = json!({ "provider": provider, "model": model });
    if let Some(effort) = stated.effort {
        config["efforts"] = json!({ provider.as_str(): { model.as_str(): effort.as_str() } });
    }
    if stated.deferral_off {
        config["toolSearch"] = "off".into();
    }
    if !stated.routing.is_empty() {
        config["openrouter"] = json!({ "routing": { model.as_str(): stated.routing } });
    }
    if let Some(dir) = &stated.result_files {
        config["results"] = json!({ "exportDir": dir });
    }
    fs::write(to.join("config.json"), js::stringify(&config)).map_err(failed)?;
    let Some(profile) = &stated.investor else {
        return Ok(None);
    };
    fs::write(to.join("INVESTOR.md"), profile).map_err(failed)?;
    let hash = Sha256::digest(profile);
    Ok(Some(hash.iter().map(|b| format!("{b:02x}")).collect()))
}

/// The OpenRouter pin of a run, and why it can still mix providers.
pub fn pinned(
    provider: &str,
    order: Option<&str>,
    no_fallback: bool,
    quant: Option<&str>,
) -> Result<(Routing, Option<&'static str>), String> {
    if provider != "openrouter" {
        let any = order.is_some() || no_fallback || quant.is_some();
        return if any {
            Err(format!(
                "--or-provider/--or-no-fallback/--or-quant chỉ dùng với model openrouter/… (đang là {provider})."
            ))
        } else {
            Ok((Routing::default(), None))
        };
    }
    let mut raw = Map::new();
    for (key, text) in [("order", order), ("quantizations", quant)] {
        if let Some(text) = text {
            let list: Vec<&str> = text.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
            raw.insert(key.into(), json!(list));
        }
    }
    if no_fallback {
        raw.insert("allow_fallbacks".into(), false.into());
    }
    let routing = clean(Some(&raw.into()));
    let warning = if !routing.contains_key("order") {
        Some("Provider OpenRouter không cố định (thiếu --or-provider): kết quả có thể lẫn provider.")
    } else if !no_fallback {
        Some("Vẫn cho fallback (thiếu --or-no-fallback): kết quả vẫn có thể lẫn provider.")
    } else {
        None
    };
    Ok((routing, warning))
}

pub struct Run {
    pub runtime: Arc<Runtime>,
    pub target: Resolved,
    pub questions: Vec<Question>,
    pub repeat: u64,
    /// A question past it ends as aborted, and the run goes on.
    pub timeout: Duration,
    pub trace: Arc<Trace>,
    pub ledger: Arc<Ledger>,
    pub commit: Option<String>,
    /// What must stay fixed between runs to compare them, for the header.
    pub settings: Value,
    pub ablated: Ablated,
    /// Nothing is asked, instead of the narrow list of what may pass.
    pub yolo: bool,
    /// Every question gets an empty notebook of its own.
    pub memory: bool,
    pub machine: bool,
    /// Each question's cap on model requests, as a benchmark sets one.
    pub turn_requests: Option<u32>,
    pub failure_streak: (u32, u32),
}

/// Only long reports may search the web: recorded answers hold none of it.
const WEB_GROUP: &str = "F";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `event` with the question it belongs to right after its type.
fn tagged(asked: &(String, u64), kind: &str, rest: Value) -> Value {
    let mut event = Map::new();
    event.insert("type".into(), kind.into());
    event.insert("q".into(), asked.0.clone().into());
    event.insert("rep".into(), asked.1.into());
    if let Value::Object(rest) = rest {
        event.extend(rest.into_iter().filter(|(_, v)| !v.is_null()));
    }
    event.into()
}

/// What one question's events add up to.
#[derive(Default)]
struct Tally {
    streamed: String,
    steps: u64,
    input: u64,
    output: u64,
    cached: Option<u64>,
    served: BTreeMap<String, u64>,
    shells: BTreeMap<String, Value>,
}

/// What became of a shell command. Reading the model's own input must never end the question it measures.
async fn shell_outcome(
    registry: &ToolRegistry,
    input: &Value,
    executed: bool,
    ok: bool,
    visible: &str,
) -> Value {
    let Some(def) = registry.get(SHELL) else {
        return json!({ "route": "error" });
    };
    let route = shell::route(&ShellCall {
        scope: def.tool.ask_for(input),
        read_only: def.tool.auto_safe(input).await,
        executed,
        ok,
        visible,
    });
    match shell::exec_ms(visible).filter(|_| executed) {
        Some(ms) => json!({ "route": route, "exec_ms": ms }),
        None => json!({ "route": route }),
    }
}

impl Run {
    /// Returns when every question was asked, or a cap was reached.
    pub async fn go(self) -> Result<(), String> {
        let (runtime, trace) = (&self.runtime, &self.trace);
        let registry = &runtime.registry;
        let web: Vec<_> = ["web_fetch", "web_search"]
            .iter()
            .filter_map(|n| registry.get(n))
            .collect();
        if self.yolo {
            runtime.permissions.allow_bypass();
            runtime.permissions.set_mode(Mode::Bypass);
        } else {
            unattended::answer(&runtime.permissions, "eval");
            if self.machine {
                use_calculator(registry);
            }
        }
        if self.ablated.setup.contains("todo") {
            registry.forget("todo_write");
        }
        if self.ablated.setup.contains("skills") {
            runtime.drop_skills();
        }
        let target = &self.target.target;
        trace.write(json!({
            "type": "run",
            "trace_version": trace::VERSION,
            "harness": "opentrading",
            "harness_version": ot_base::build::VERSION,
            "commit": self.commit,
            "prompt_version": runtime.harness.prompts.version(),
            "provider": target.provider.id,
            "model": target.model,
            "started_at": jiff::Timestamp::now().to_string(),
            "memory": if self.memory { "notebook" } else { "none" },
            "tools": registry.list().len(),
            // Bypass declares the write tools in full: the prompt differs, not only the approvals.
            "permission_mode": registry.mode().as_str(),
            "settings": self.settings,
        }));
        let asked = Arc::new(Mutex::new((String::new(), 0u64)));
        // Calls whose tool really ran: told before their result is.
        let executed: Arc<Mutex<HashSet<String>>> = Arc::default();
        let (tag, ran, out) = (asked.clone(), executed.clone(), trace.clone());
        let _ = registry.observer.set(Box::new(move |call| {
            lock(&ran).insert(call.call_id.to_owned());
            let raw = call.result.unwrap_or_else(|e| e);
            let rest = json!({ "call_id": call.call_id, "tool": call.tool, "input": call.input, "agent": call.agent, "ok": call.result.is_ok(), "raw": raw });
            out.write(tagged(&lock(&tag), "tool_raw", rest));
        }));
        let _meter = self.ledger.watch();
        let stamp = jiff::Timestamp::now().as_millisecond();
        for rep in 1..=self.repeat {
            for question in &self.questions {
                if let Some((spent, cap)) = self.ledger.reached() {
                    trace.write(
                        json!({ "type": "stopped", "reason": "request-cap", "spent": spent, "cap": cap }),
                    );
                    return Ok(());
                }
                registry.register(current_time(question.at()));
                for def in &web {
                    if question.group == WEB_GROUP {
                        registry.register_shared(def.clone());
                    } else {
                        registry.forget(&def.name);
                    }
                }
                *lock(&asked) = (question.id.clone(), rep);
                lock(&executed).clear();
                self.fresh_notebook()?;
                let id = format!("{}#{rep}", question.id);
                registry.results.clear();
                registry.results.use_session(&id, "", None);
                self.ask(
                    question,
                    &(question.id.clone(), rep),
                    format!("eval-{stamp}-{id}"),
                    &executed,
                )
                .await;
                self.ledger.save();
            }
        }
        runtime.set_memory(false);
        Ok(())
    }

    /// Closed before its file goes: Windows locks an open one.
    fn fresh_notebook(&self) -> Result<(), String> {
        self.runtime.set_memory(false);
        if self.memory {
            for name in ["memory.db", "memory.db-wal", "memory.db-shm"] {
                let file = self.runtime.harness.home.dir().join(name);
                match fs::remove_file(&file) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                        return Err(format!("{}: {e}", file.display()));
                    }
                    _ => {}
                }
            }
            self.runtime.set_memory(true);
        }
        Ok(())
    }

    async fn ask(
        &self,
        question: &Question,
        asked: &(String, u64),
        conversation: String,
        executed: &Mutex<HashSet<String>>,
    ) {
        let runtime = &self.runtime;
        let write = |kind: &str, rest: Value| self.trace.write(tagged(asked, kind, rest));
        write(
            "question",
            json!({ "group": question.group, "question": question.question, "now": question.now }),
        );
        let before: HashSet<String> = runtime.subagents.list().into_iter().map(|v| v.id).collect();
        let started = Instant::now();
        let mut turn = runtime.turn(question.question.clone());
        turn.target = Some(self.target.clone());
        turn.now = question.at();
        turn.machine = self.machine;
        turn.max_requests = self.turn_requests;
        turn.off = self.ablated.loops.clone();
        turn.failure_streak = self.failure_streak;
        turn.conversation = Some(conversation);
        let (cancel, capped) = (turn.cancel.clone(), self.ledger.begin());
        let (send, mut events) = tokio::sync::mpsc::unbounded_channel();
        let running = run_turn(turn, Arc::new(move |event| drop(send.send(event))));
        tokio::pin!(running);
        let deadline = tokio::time::sleep(self.timeout);
        tokio::pin!(deadline);
        let (mut tally, mut timed_out, mut stopped) = (Tally::default(), false, false);
        let done = loop {
            tokio::select! {
                biased;
                Some(event) = events.recv() => self.note(event, &mut tally, asked, executed).await,
                done = &mut running => break done,
                () = &mut deadline, if !timed_out => {
                    timed_out = true;
                    cancel.cancel();
                }
                () = capped.cancelled(), if !stopped => {
                    stopped = true;
                    cancel.cancel();
                }
            }
        };
        while let Ok(event) = events.try_recv() {
            self.note(event, &mut tally, asked, executed).await;
        }
        let done = done.unwrap_or_else(|error| {
            write("error", json!({ "message": error.to_string() }));
            Done {
                outcome: Outcome::Failed,
                ..Done::default()
            }
        });
        // A background subagent must not write into the next question's trace.
        runtime.subagents.stop_all();
        for _ in 0..200 {
            if !runtime.subagents.list().iter().any(|v| v.status.is_active()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        for view in runtime
            .subagents
            .list()
            .into_iter()
            .filter(|v| !before.contains(&v.id))
        {
            tally.steps += u64::from(view.requests);
            tally.input += view.tokens.input;
            tally.output += view.tokens.output;
            for (by, n) in view.served_by {
                *tally.served.entry(by).or_default() += u64::from(n);
            }
        }
        let (requests, cut) = self.ledger.question();
        let abort = if cut {
            Some("cap")
        } else {
            timed_out.then_some("timeout")
        };
        let kept = done
            .messages
            .last()
            .map(|m| m.text().trim().to_owned())
            .unwrap_or_default();
        let outcome = match done.outcome {
            Outcome::Completed => "completed",
            Outcome::Failed => "failed",
            Outcome::Aborted => "aborted",
        };
        let recoveries: Vec<Value> = done
            .recoveries
            .iter()
            .enumerate()
            .map(|(i, kind)| json!({ "kind": kind.as_str(), "attempt": i + 1 }))
            .collect();
        write(
            "answer",
            json!({
                "text": kept,
                "streamed": tally.streamed.trim(),
                "outcome": outcome,
                "abort": abort,
                "unanswered": done.unanswered,
                "recoveries": recoveries,
                "data_gaps": done.data_gaps,
                "ungrounded": done.ungrounded,
                "markup_stripped": (!done.markup.is_empty()).then_some(done.markup),
                "fallback": done.fallback.then_some(true),
                "model_steps": tally.steps,
                "served_by": (!tally.served.is_empty()).then_some(tally.served),
                "requests": requests,
                "input_tokens": tally.input,
                "cached_input_tokens": tally.cached,
                "output_tokens": tally.output,
                "duration_ms": started.elapsed().as_millis() as u64,
            }),
        );
    }

    async fn note(
        &self,
        event: Event,
        tally: &mut Tally,
        asked: &(String, u64),
        executed: &Mutex<HashSet<String>>,
    ) {
        let write = |kind: &str, rest: Value| self.trace.write(tagged(asked, kind, rest));
        match event {
            Event::Text(text) => tally.streamed += &text,
            Event::ToolStart {
                call_id,
                name,
                input,
                step,
                ..
            } => {
                write(
                    "tool_call",
                    json!({ "call_id": call_id, "tool": name, "input": input, "step": step }),
                );
                if name == SHELL {
                    tally.shells.insert(call_id, input);
                }
            }
            Event::ToolEnd {
                call_id,
                ok,
                output,
                millis,
                ..
            } => {
                let shell = match tally.shells.get(&call_id) {
                    Some(input) => {
                        let ran = lock(executed).contains(&call_id);
                        Some(shell_outcome(&self.runtime.registry, input, ran, ok, &output).await)
                    }
                    None => None,
                };
                write(
                    "tool_result",
                    json!({ "call_id": call_id, "ok": ok, "visible": output, "duration_ms": millis, "shell": shell }),
                );
            }
            Event::Retry(notice) => write(
                "retry",
                json!({ "attempt": notice.attempt, "delay_ms": notice.delay_ms, "label": notice.label }),
            ),
            Event::Notice(text) => write("notice", json!({ "text": text })),
            Event::FailurePolicy {
                stopped,
                streak,
                step,
            } => {
                let action = if stopped { "stop" } else { "nudge" };
                let policy = json!({ "action": action, "streak": streak, "step": step });
                write(
                    "notice",
                    json!({ "text": format!("Failure policy: {action} at streak {streak}, step {step}."), "failure_policy": policy }),
                );
            }
            Event::Error { message, .. } => write("error", json!({ "message": message })),
            Event::Step { served_by, usage, .. } => {
                tally.steps += 1;
                tally.input += usage.input.unwrap_or(0);
                tally.output += usage.output.unwrap_or(0);
                if let Some(cached) = usage.cache_read {
                    *tally.cached.get_or_insert(0) += cached;
                }
                if let Some(by) = served_by {
                    *tally.served.entry(by).or_default() += 1;
                }
            }
            _ => {}
        }
    }
}

/// Finished model steps per upstream provider over a run's answers.
pub fn served(events: &[Value]) -> BTreeMap<String, u64> {
    let mut total = BTreeMap::new();
    for by in events
        .iter()
        .filter(|e| e["type"] == "answer")
        .filter_map(|e| e["served_by"].as_object())
    {
        for (name, n) in by {
            *total.entry(name.clone()).or_default() += n.as_u64().unwrap_or(0);
        }
    }
    total
}
