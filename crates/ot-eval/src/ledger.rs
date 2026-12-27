//! Model requests spent per day, by "provider/model". Runs add up, so that a cap holds across them. Kept in the
//! user's own data folder: a run's own folder is deleted.

use ot_base::js;
use ot_base::paths::Home;
use ot_base::store::{self, Privacy};
use ot_llm::requests::{ModelRequest, Subscription, guard, on_request};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio_util::sync::CancellationToken;

pub fn file(home: &Home) -> PathBuf {
    home.dir().join("usage").join(format!(
        "{}.json",
        jiff::ZonedDateTime::now().strftime("%Y-%m-%d")
    ))
}

pub fn spent_today(home: &Home, model: &str) -> u64 {
    let day: Option<Value> = std::fs::read(file(home))
        .ok()
        .and_then(|b| js::parse_bytes(&b).ok());
    day.and_then(|d| d[model].as_u64()).unwrap_or(0)
}

struct Spent {
    before: u64,
    /// Not in the file yet.
    pending: HashMap<String, u64>,
    /// By this run, and by the question asked now.
    sent: u64,
    question: u64,
    stop: CancellationToken,
    refused: bool,
}

/// Counts every request where it leaves the process: retries, side calls, subagents and the judge too.
pub struct Ledger {
    file: PathBuf,
    model: String,
    /// For one model and one day. Other models a run calls are booked under their own name and do not spend it.
    pub cap: u64,
    /// For the run as a whole, whatever the model.
    pub hard: Option<u64>,
    spent: Mutex<Spent>,
}

/// However a run ends, what it sent is spent quota.
impl Drop for Ledger {
    fn drop(&mut self) {
        self.save();
    }
}

impl Ledger {
    pub fn open(home: &Home, model: &str, cap: u64, hard: Option<u64>) -> Arc<Self> {
        Arc::new(Self {
            file: file(home),
            model: model.to_owned(),
            cap,
            hard,
            spent: Mutex::new(Spent {
                before: spent_today(home, model),
                pending: HashMap::new(),
                sent: 0,
                question: 0,
                stop: CancellationToken::new(),
                refused: false,
            }),
        })
    }

    fn spent(&self) -> MutexGuard<'_, Spent> {
        self.spent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn today(&self, spent: &Spent) -> u64 {
        spent.before + spent.pending.get(&self.model).copied().unwrap_or(0)
    }

    pub fn total(&self) -> u64 {
        self.today(&self.spent())
    }

    pub fn sent(&self) -> u64 {
        self.spent().sent
    }

    /// Which cap was reached: what was spent, and the cap.
    pub fn reached(&self) -> Option<(u64, u64)> {
        let spent = self.spent();
        let hard = self
            .hard
            .filter(|cap| spent.sent >= *cap)
            .map(|cap| (spent.sent, cap));
        hard.or_else(|| Some((self.today(&spent), self.cap)).filter(|(spent, cap)| spent >= cap))
    }

    /// A question starts: the token stops it when the day's cap is reached.
    pub fn begin(&self) -> CancellationToken {
        let mut spent = self.spent();
        (spent.question, spent.refused, spent.stop) = (0, false, CancellationToken::new());
        spent.stop.clone()
    }

    /// Requests of the question asked now, and whether a cap cut it.
    pub fn question(&self) -> (u64, bool) {
        let spent = self.spent();
        (spent.question, spent.refused || spent.stop.is_cancelled())
    }

    fn note(&self, request: &ModelRequest) {
        let mut spent = self.spent();
        *spent
            .pending
            .entry(format!("{}/{}", request.provider, request.model))
            .or_default() += 1;
        spent.sent += 1;
        spent.question += 1;
        if self.today(&spent) >= self.cap {
            spent.stop.cancel();
        }
    }

    /// Listens until what it returns is dropped.
    pub fn watch(self: &Arc<Self>) -> [Subscription; 2] {
        let (ledger, own) = (self.clone(), self.clone());
        [
            on_request(move |request| ledger.note(request)),
            guard(move |_| {
                let mut spent = own.spent();
                let hard = own
                    .hard
                    .filter(|cap| spent.sent >= *cap)
                    .map(|cap| (spent.sent, cap));
                let today = own.today(&spent);
                let day = (today >= own.cap).then_some((today, own.cap));
                let (sent, cap) = hard.or(day)?;
                spent.refused = true;
                Some(format!(
                    "Eval request cap reached ({sent}/{cap}); the request was not sent."
                ))
            }),
        ]
    }

    /// Per question and not per request: a request must not wait for a file.
    pub fn save(&self) {
        let pending = std::mem::take(&mut self.spent().pending);
        if pending.is_empty() {
            return;
        }
        let saved = store::update_json(&self.file, Privacy::Normal, |day| {
            for (model, count) in &pending {
                let now = day.get(model).and_then(Value::as_u64).unwrap_or(0);
                day.insert(model.clone(), (now + count).into());
            }
        });
        let mut spent = self.spent();
        match saved {
            Ok(day) => spent.before = day.get(&self.model).and_then(Value::as_u64).unwrap_or(0),
            Err(error) => {
                eprintln!("{}: {error}", self.file.display());
                spent.before += pending.get(&self.model).copied().unwrap_or(0);
            }
        }
    }
}
