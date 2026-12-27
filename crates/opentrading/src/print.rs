//! `opentrading -p`: one turn through the same agent loop as the TUI, without the TUI.
//!
//! - stdout holds only the answer (text) or one JSON object (json); progress goes to stderr.
//! - Nobody can answer a prompt: every call that would ask is refused, unless `--yolo`.
//! - The turn is saved as a session like any other.
//! - Exit code: 0 answered, 1 otherwise.

use crate::args::Print;
use ot_base::config::Config;
use ot_base::js;
use ot_base::paths::Home;
use ot_core::agent::{Done, Event, Outcome, run as run_turn};
use ot_core::chat::{Override, Resolved, resolve_target};
use ot_core::folder_trust::project_extras;
use ot_core::permission::mode::Mode;
use ot_core::runtime::{Options, Runtime};
use ot_core::session::{Session, SessionInfo, TurnInfo};
use ot_core::tools::label::short_label;
use ot_core::tools::shell::sandbox::{Sandbox, recommendation};
use ot_core::tools::shell::use_calculator;
use ot_llm::requests::on_request;
use ot_llm::retry::retry_text;
use serde_json::json;
use std::io::{IsTerminal, Read, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

#[derive(Default)]
struct Counts {
    steps: u64,
    errors: Vec<String>,
}

pub async fn run(options: Print) -> ExitCode {
    let prompt = match &options.prompt {
        Some(prompt) => prompt.clone(),
        None => {
            let mut text = String::new();
            if !std::io::stdin().is_terminal()
                && let Err(error) = std::io::stdin().read_to_string(&mut text)
            {
                return crate::fail(&error.to_string());
            }
            text
        }
    };
    if prompt.trim().is_empty() {
        return crate::fail("Thiếu câu hỏi: ot -p \"câu hỏi\", hoặc đưa câu hỏi qua stdin.");
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let setup = Options {
        scratch: false,
        sandbox: options.sandbox,
        ..Options::default()
    };
    match Runtime::open(Home::from_env(), cwd, setup) {
        Ok(runtime) => {
            runtime
                .permissions
                .rule_problems()
                .iter()
                .for_each(|why| eprintln!("! {why}"));
            answer(&runtime, &options, prompt.trim()).await
        }
        Err(error) => crate::fail(&error),
    }
}

/// A failed or stopped turn closes with a marker for the transcript, not an answer.
fn final_text(done: &Done) -> String {
    let text = done
        .messages
        .last()
        .map(|m| m.text().trim().to_owned())
        .unwrap_or_default();
    let marker = done.outcome != Outcome::Completed && matches!(text.as_str(), "(lỗi)" | "(đã dừng)");
    if marker { String::new() } else { text }
}

fn show(event: Event, counts: &Mutex<Counts>) {
    let mut counts = counts.lock().unwrap_or_else(PoisonError::into_inner);
    match event {
        Event::ToolStart { label, .. } => eprintln!("⚙ {}", short_label(&label)),
        Event::ToolEnd {
            ok: false, output, ..
        } => {
            eprintln!("✕ {}", js::head(output.lines().next().unwrap_or_default(), 200));
        }
        Event::Notice(text) => eprintln!("{text}"),
        Event::Retry(notice) => eprintln!("{}", retry_text(&notice)),
        Event::Error { message, .. } => {
            eprintln!("{message}");
            counts.errors.push(message);
        }
        Event::Step { .. } => counts.steps += 1,
        _ => {}
    }
}

async fn target(runtime: &Runtime, options: &Print) -> Result<Resolved, ot_llm::ModelError> {
    let wanted = options.model.as_deref().and_then(|m| m.split_once('/'));
    let wanted = Override {
        provider: wanted.map(|w| w.0.into()),
        model: wanted.map(|w| w.1.into()),
    };
    resolve_target(&runtime.harness.home, &runtime.harness.catalog, &wanted).await
}

async fn answer(runtime: &Runtime, options: &Print, prompt: &str) -> ExitCode {
    let started = Instant::now();
    // A folder's own skills and agents only once the user trusted it in the TUI: --yolo is about approvals,
    // not about letting a downloaded repository steer the prompt.
    let home = &runtime.harness.home;
    if let Some(extras) = project_extras(home, &runtime.cwd).filter(|_| !runtime.folder_trusted()) {
        eprintln!(
            "Bỏ qua skill/agent riêng của {}: thư mục chưa được tin (mở bằng TUI một lần để chọn).",
            extras.dir.display()
        );
    }
    let gate = &runtime.permissions;
    gate.set_mode(Mode::at_start(&Config::load(home)));
    if options.yolo {
        gate.allow_bypass();
        gate.set_mode(Mode::Bypass);
        eprintln!(
            "{} (--yolo): ghi file, chạy lệnh và tool ghi chạy luôn, không ai duyệt. Vẫn chặn: luật deny/ask, file khoá, .git/.opentrading/.ssh, ngoài workspace.",
            Mode::Bypass.label()
        );
    } else if options.machine {
        // Nobody can approve a command: the calculator is all of the shell that runs.
        use_calculator(&runtime.registry);
    }
    if runtime.sandbox {
        eprintln!("{}", Sandbox::here().notice().1);
    } else if let Some(line) = recommendation().filter(|_| options.yolo) {
        eprintln!("{line}");
    }
    runtime.reload();
    let session = Session::create(home);
    runtime
        .registry
        .results
        .use_session(&session.id, "", Some(&session.dir()));
    let requests = Arc::new(AtomicU64::new(0));
    let _meter = {
        let requests = requests.clone();
        on_request(move |_| {
            requests.fetch_add(1, Ordering::Relaxed);
        })
    };
    let counts = Arc::new(Mutex::new(Counts::default()));
    let resolved = target(runtime, options).await;
    let (provider, model) = match &resolved {
        Ok(r) => (r.target.provider.id.clone(), r.target.model.clone()),
        Err(_) => Default::default(),
    };
    let done = match resolved {
        Err(error) => Err(ot_core::chat::describe_error(&error)),
        Ok(resolved) => {
            runtime.mcp.start(None).await;
            let mut turn = runtime.turn(prompt);
            turn.target = Some(resolved);
            turn.machine = options.machine;
            turn.max_requests = options.max_requests;
            turn.session_id = session.id.clone();
            turn.conversation = Some(session.id.clone());
            let cancel = turn.cancel.clone();
            let stop = tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    cancel.cancel();
                }
            });
            let seen = counts.clone();
            let done = run_turn(turn, Arc::new(move |event| show(event, &seen))).await;
            stop.abort();
            runtime.mcp.stop().await;
            runtime.set_memory(false);
            done.map_err(|e| e.to_string())
        }
    };
    let mut counts = std::mem::take(&mut *counts.lock().unwrap_or_else(PoisonError::into_inner));
    let done = done.unwrap_or_else(|message| {
        eprintln!("{message}");
        counts.errors.push(message);
        Done {
            outcome: Outcome::Failed,
            ..Done::default()
        }
    });
    if !done.messages.is_empty() {
        save(runtime, &session, &done, &provider, &model);
    }
    let text = final_text(&done);
    let answered = !text.is_empty() && !done.unanswered && counts.errors.is_empty();
    let out = if options.json {
        let (input, output) = done.billed.unwrap_or_default();
        let mut result = json!({
            "type": "result",
            "answer": text,
            "outcome": match done.outcome {
                Outcome::Completed => "completed",
                Outcome::Failed => "failed",
                Outcome::Aborted => "aborted",
            },
            "unanswered": done.unanswered,
            "provider": provider,
            "model": model,
            "permission_mode": runtime.registry.mode().as_str(),
            "session_id": session.id,
        });
        if let (Some(result), Some(path)) = (result.as_object_mut(), session.path()) {
            result.insert(
                "session_file".into(),
                path.components()
                    .collect::<std::path::PathBuf>()
                    .to_string_lossy()
                    .into(),
            );
        }
        let rest = json!({
            "requests": requests.load(Ordering::Relaxed),
            "steps": counts.steps,
            "input_tokens": input,
            "output_tokens": output,
            "duration_ms": started.elapsed().as_millis() as u64,
            "data_gaps": done.data_gaps,
            "errors": counts.errors,
        });
        if let (Some(result), serde_json::Value::Object(rest)) = (result.as_object_mut(), rest) {
            result.extend(rest);
        }
        format!("{result}\n")
    } else if text.is_empty() {
        String::new()
    } else {
        format!("{text}\n")
    };
    // A closed pipe (`| head`) is the reader's choice, not an error.
    let _ = std::io::stdout().write_all(out.as_bytes());
    if answered {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn save(runtime: &Runtime, session: &Session, done: &Done, provider: &str, model: &str) {
    let info = SessionInfo {
        cwd: runtime.cwd.to_string_lossy().into_owned(),
        prompt_version: Some(runtime.harness.prompts.version()),
        skills: runtime
            .skills()
            .iter()
            .map(|s| (s.name.clone(), s.version.clone()))
            .collect(),
    };
    let turn = TurnInfo {
        provider: Some(provider.into()),
        model: Some(model.into()),
        context_tokens: Some(done.context_tokens),
        recoveries: done.recoveries.clone(),
        unanswered: done.unanswered,
        retired_todos: done.retired_todos,
        data_gaps: done.data_gaps.clone(),
        ungrounded: done.ungrounded.clone(),
    };
    if let Some(error) = session.append_turn(&done.messages, info, turn).error {
        eprintln!("Không lưu được phiên: {error}");
    }
}
