//! How a model's arithmetic went through `shell`: what became of each command, and whether the numbers typed
//! into it came from what the model had read. Offline, from a trace or a list of commands.

use crate::trace::{Attempt, Read, Step};
use ot_core::tools::shell::{NEAR_MISS, ShellKind, compute_intent, is_math};
use ot_core::turn::failures::{ToolOutcome, classify_outcome};
use ot_core::turn::figures::source_numbers;
use ot_core::turn::operands::{is_constant, operand_traces, operands_of, without_shell_status};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SHELL: &str = "shell";
/// Arithmetic that ran unasked, a command that only reads, any other that ran (a rule, or bypass, let it),
/// arithmetic refused with the form to use, an approval nobody could give, and what never started.
pub const ROUTES: [&str; 6] = ["math", "read-only", "approved", "near-miss", "denied", "error"];

fn ran(route: &str) -> bool {
    ROUTES[..3].contains(&route)
}

pub struct ShellCall<'a> {
    /// What the tool asks the gate for: "math:…", "read:…", "cmd:…".
    pub scope: Option<String>,
    pub read_only: bool,
    pub executed: bool,
    pub ok: bool,
    /// What the model was shown.
    pub visible: &'a str,
}

pub fn route(call: &ShellCall) -> &'static str {
    // The calculator answers from inside, so its hint comes as a call that ran and failed.
    if !call.ok && call.visible.starts_with(NEAR_MISS) {
        return "near-miss";
    }
    let status = ot_base::re!(r"^\[(?:exit code|stopped after|cancelled|mã thoát|dừng vì|đã huỷ)");
    if call.executed && !call.ok && !status.is_match(call.visible) {
        return "denied";
    }
    let scope = |kind: &str| call.scope.as_ref().is_some_and(|s| s.starts_with(kind));
    if call.executed {
        return if scope("math:") {
            "math"
        } else if call.read_only || scope("read:") {
            "read-only"
        } else {
            "approved"
        };
    }
    if classify_outcome(call.ok, call.visible) == ToolOutcome::Denied {
        "denied"
    } else {
        "error"
    }
}

/// From the tool's own first line: `[exit code 0 · 0.3s · /cwd]`.
pub fn exec_ms(visible: &str) -> Option<f64> {
    let found = ot_base::re!(r"^\[[^\]\n]*? · ([0-9]+(?:\.[0-9]+)?)s · ").captures(visible)?;
    Some((found[1].parse::<f64>().ok()? * 1000.0).round())
}

#[derive(Debug, Default, Serialize)]
pub struct Times {
    pub n: usize,
    pub mean: f64,
    pub p50: f64,
    pub max: f64,
}

#[derive(Debug, PartialEq, Serialize)]
pub struct Untraced {
    pub q: String,
    pub rep: u64,
    pub value: String,
    pub command: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Operands {
    pub total: usize,
    pub traced: usize,
    pub untraced: Vec<Untraced>,
}

#[derive(Debug, Default, Serialize)]
pub struct Metrics {
    /// Questions answered; those cut off are left out.
    pub attempts: usize,
    pub commands: usize,
    pub routes: BTreeMap<&'static str, usize>,
    pub attempts_with_shell: usize,
    pub attempts_with_run: usize,
    pub attempts_all_refused: usize,
    /// Answers that say "tự tính": the model did it in its head.
    pub self_computed: usize,
    pub requests_per_attempt: f64,
    pub exec_ms: Times,
    pub operands: Operands,
}

fn operands(attempt: &Attempt, out: &mut Operands) {
    // What the model had read when it wrote each command: the question, then every result so far, the shell's
    // own too.
    let mut known = source_numbers(&attempt.question.question);
    let mut commands: BTreeMap<&str, &str> = BTreeMap::new();
    for step in &attempt.steps {
        let shown = match step {
            Step::Call(call) => {
                if call.tool == SHELL {
                    commands.insert(&call.call_id, call.input["command"].as_str().unwrap_or_default());
                }
                continue;
            }
            Step::Shown(shown) => shown,
        };
        let route = shown.shell.as_ref().map(|s| s.route.as_str());
        // Only what was arithmetic for sure.
        if let (Some(command), Some("math" | "near-miss")) = (commands.get(shown.call_id.as_str()), route) {
            for operand in operands_of(command).into_iter().filter(|o| !is_constant(o.value)) {
                out.total += 1;
                if operand_traces(operand.value, operand.decimals, &known) {
                    out.traced += 1;
                } else {
                    out.untraced.push(Untraced {
                        q: attempt.q.clone(),
                        rep: attempt.rep,
                        value: operand.text,
                        command: (*command).to_owned(),
                    });
                }
            }
        }
        // Data, not a denial or an error, and not the shell's status line.
        if !shown.ok || route.is_some_and(|r| !ran(r)) {
            continue;
        }
        let text = if route.is_some() {
            without_shell_status(&shown.visible)
        } else {
            &shown.visible
        };
        source_numbers(text).iter().for_each(|n| known.insert(n));
    }
}

pub fn metrics(trace: &Read) -> Metrics {
    let mut out = Metrics {
        routes: ROUTES.into_iter().map(|r| (r, 0)).collect(),
        ..Metrics::default()
    };
    let (mut times, mut requests) = (Vec::new(), 0.0);
    for attempt in &trace.attempts {
        let Some(answer) = attempt
            .answer
            .as_ref()
            .filter(|a| a.abort.as_deref() != Some("cap"))
        else {
            continue;
        };
        out.attempts += 1;
        let calls: Vec<_> = attempt.shown().filter_map(|s| s.shell.as_ref()).collect();
        for call in &calls {
            if let Some(count) = ROUTES
                .iter()
                .find(|r| **r == call.route)
                .and_then(|r| out.routes.get_mut(r))
            {
                *count += 1;
            }
            times.extend(call.exec_ms);
        }
        out.attempts_with_shell += usize::from(!calls.is_empty());
        out.attempts_with_run += usize::from(calls.iter().any(|c| ran(&c.route)));
        out.self_computed += usize::from(answer.text.to_lowercase().contains("tự tính"));
        requests += answer.requests.unwrap_or(answer.model_steps);
        operands(attempt, &mut out.operands);
    }
    times.sort_by(f64::total_cmp);
    out.commands = out.routes.values().sum();
    out.attempts_all_refused = out.attempts_with_shell - out.attempts_with_run;
    out.requests_per_attempt = if out.attempts > 0 {
        requests / out.attempts as f64
    } else {
        0.0
    };
    out.exec_ms = Times {
        n: times.len(),
        mean: if times.is_empty() {
            0.0
        } else {
            times.iter().sum::<f64>() / times.len() as f64
        },
        p50: times
            .get(times.len().saturating_sub(1) / 2)
            .copied()
            .unwrap_or(0.0),
        max: times.last().copied().unwrap_or(0.0),
    };
    out
}

/// A command a model wrote, kept to try the grammar on.
#[derive(Clone, Debug, Deserialize)]
pub struct Recorded {
    pub shell: String,
    pub command: String,
    /// To group by: "awk-vars", "python"…
    pub form: Option<String>,
}

pub fn recorded(text: &str) -> Result<Vec<Recorded>, String> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(|e| e.to_string()))
        .collect()
}

/// With nobody to approve: it runs, it is refused with the form to use, or it goes to the gate and is denied.
pub fn replay(command: &Recorded) -> &'static str {
    let kind = match command.shell.as_str() {
        "pwsh" => ShellKind::Pwsh,
        "powershell" => ShellKind::Powershell,
        "sh" => ShellKind::Sh,
        _ => ShellKind::Bash,
    };
    if is_math(&command.command, kind) {
        "run"
    } else if compute_intent(&command.command, kind).is_some() {
        "near"
    } else {
        "ask"
    }
}

/// For each form: how many run, are refused with a hint, go to the gate.
pub fn replay_all(commands: &[Recorded]) -> BTreeMap<String, [usize; 3]> {
    let mut out: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    for command in commands {
        let at = ["run", "near", "ask"]
            .iter()
            .position(|r| *r == replay(command))
            .unwrap_or(2);
        out.entry(command.form.clone().unwrap_or_else(|| "khác".into()))
            .or_default()[at] += 1;
    }
    out
}
