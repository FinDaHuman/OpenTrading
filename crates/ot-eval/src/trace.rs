//! One line per event, in the order things happened. The scorer reads this and nothing else: traces of other
//! harnesses are converted to it, so a field added here must be optional for them, and any other change raises
//! the version. Reading is where the format is enforced: a missing field stops the scorer instead of giving a
//! wrong number.

use ot_base::js;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

pub const VERSION: u64 = 1;

/// Written at once: a run that is killed keeps every line so far.
pub struct Trace(Mutex<Out>);

struct Out {
    file: Option<fs::File>,
    lines: Vec<Value>,
}

impl Trace {
    /// `None`: kept in memory only.
    pub fn new(file: Option<&Path>) -> std::io::Result<Self> {
        let file = match file {
            Some(file) => {
                if let Some(dir) = file.parent() {
                    fs::create_dir_all(dir)?;
                }
                Some(fs::OpenOptions::new().create(true).append(true).open(file)?)
            }
            None => None,
        };
        Ok(Self(Mutex::new(Out {
            file,
            lines: Vec::new(),
        })))
    }

    pub fn write(&self, event: Value) {
        let mut out = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(file) = &mut out.file
            && let Err(error) = writeln!(file, "{event}")
        {
            eprintln!("trace: {error}");
        }
        out.lines.push(event);
    }

    /// This run's events: the file may hold earlier runs too.
    pub fn lines(&self) -> Vec<Value> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .lines
            .clone()
    }
}

#[derive(Clone, Debug, Deserialize)]
pub struct Head {
    trace_version: u64,
    pub harness: String,
    pub provider: String,
    pub model: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Question {
    pub group: String,
    pub question: String,
    #[serde(rename = "now")]
    _now: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Call {
    pub call_id: String,
    pub tool: String,
    #[serde(default)]
    pub input: Value,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ShellOutcome {
    pub route: String,
    pub exec_ms: Option<f64>,
}

/// What the model was shown.
#[derive(Clone, Debug, Deserialize)]
pub struct Shown {
    pub call_id: String,
    pub ok: bool,
    pub visible: String,
    pub shell: Option<ShellOutcome>,
}

/// What the tool returned, before any cut.
#[derive(Clone, Debug, Deserialize)]
pub struct Raw {
    pub call_id: String,
    #[serde(rename = "tool")]
    _tool: String,
    #[serde(rename = "ok")]
    _ok: bool,
    pub raw: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Answer {
    pub text: String,
    pub outcome: String,
    /// "cap" says nothing about the harness, "timeout" does.
    pub abort: Option<String>,
    pub model_steps: f64,
    pub requests: Option<f64>,
    pub input_tokens: f64,
    pub output_tokens: f64,
    pub duration_ms: f64,
}

#[derive(Clone, Debug)]
pub enum Step {
    Call(Call),
    Shown(Shown),
}

/// One run of one question. No answer: the run was cut off before it.
#[derive(Clone, Debug)]
pub struct Attempt {
    pub q: String,
    pub rep: u64,
    pub question: Question,
    /// Calls and results in the order they happened.
    pub steps: Vec<Step>,
    pub raws: Vec<Raw>,
    pub answer: Option<Answer>,
}

impl Attempt {
    pub fn shown(&self) -> impl Iterator<Item = &Shown> {
        self.steps.iter().filter_map(|s| {
            if let Step::Shown(shown) = s {
                Some(shown)
            } else {
                None
            }
        })
    }
}

#[derive(Clone, Debug)]
pub struct Read {
    pub head: Head,
    pub attempts: Vec<Attempt>,
    /// It ended at its request cap: later questions were not asked.
    pub stopped: bool,
}

pub fn read(text: &str) -> Result<Read, String> {
    let mut lines = text.lines().filter(|l| !l.is_empty()).enumerate();
    let (_, first) = lines.next().ok_or("Trace rỗng.")?;
    let head: Map<String, Value> = js::parse(first).map_err(|e| format!("Dòng 1 của trace lỗi: {e}"))?;
    if head.get("type").is_none_or(|t| t != "run") {
        return Err("Dòng 1 của trace không phải dòng \"run\".".into());
    }
    let head: Head = serde_json::from_value(head.into()).map_err(|e| format!("Dòng 1 của trace lỗi: {e}"))?;
    if head.trace_version != VERSION {
        return Err(format!(
            "Trace bản {}, scorer đọc bản {VERSION}.",
            head.trace_version
        ));
    }
    let mut out = Read {
        head,
        attempts: Vec::new(),
        stopped: false,
    };
    for (i, line) in lines {
        event(&mut out, line).map_err(|e| format!("Dòng {} của trace lỗi: {e}", i + 1))?;
    }
    Ok(out)
}

fn event(out: &mut Read, line: &str) -> Result<(), String> {
    fn of<T: serde::de::DeserializeOwned>(event: Value) -> Result<T, String> {
        serde_json::from_value(event).map_err(|e| e.to_string())
    }
    let event: Value = js::parse(line).map_err(|e| e.to_string())?;
    let kind = event["type"].as_str().unwrap_or_default().to_owned();
    match kind.as_str() {
        "stopped" => {
            out.stopped = true;
            return Ok(());
        }
        "run" => return Ok(()),
        _ => {}
    }
    let q = event["q"].as_str().ok_or("thiếu q")?.to_owned();
    let rep = event["rep"].as_u64().ok_or("thiếu rep")?;
    let at = out.attempts.iter().position(|a| a.q == q && a.rep == rep);
    if kind == "question" {
        let attempt = Attempt {
            q,
            rep,
            question: of(event)?,
            steps: Vec::new(),
            raws: Vec::new(),
            answer: None,
        };
        match at {
            Some(at) => out.attempts[at] = attempt,
            None => out.attempts.push(attempt),
        }
        return Ok(());
    }
    let attempt = at
        .map(|at| &mut out.attempts[at])
        .ok_or_else(|| format!("chưa có câu {q}#{rep}"))?;
    match kind.as_str() {
        "tool_call" => attempt.steps.push(Step::Call(of(event)?)),
        "tool_result" => attempt.steps.push(Step::Shown(of(event)?)),
        "tool_raw" => attempt.raws.push(of(event)?),
        "answer" => attempt.answer = Some(of(event)?),
        "retry" | "notice" | "error" => {}
        other => return Err(format!("loại dòng lạ \"{other}\"")),
    }
    Ok(())
}
