//! The card shown before a run, where the user may change its size and effort. One shows at a time.

use super::{Estimate, Size};
use ot_llm::effort::Effort;
use serde_json::Value;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug, PartialEq)]
pub struct DeskRequest {
    pub id: u64,
    pub playbook: String,
    pub description: String,
    pub phases: Vec<String>,
    /// One line about the arguments.
    pub summary: String,
    pub args: Value,
    pub size: Size,
    pub effort: Option<Effort>,
    /// The cost of each size, so the card follows the choice.
    pub estimates: Vec<(Size, Estimate)>,
    pub warn_requests: u32,
    pub max_requests: Option<u32>,
    pub model: String,
    /// The levels that model takes; none when it is only known once the run starts.
    pub levels: Option<Vec<Effort>>,
    /// Why it asks: this playbook was never approved, rather than the request not allowing runs.
    pub first_time: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    pub run: bool,
    pub size: Size,
    pub effort: Option<Effort>,
    /// Do not ask for this playbook again.
    pub remember: bool,
}

type Listener = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    queue: Vec<(DeskRequest, oneshot::Sender<Decision>)>,
    next: u64,
}

#[derive(Default)]
pub struct Approvals {
    state: Mutex<State>,
    listener: Mutex<Option<Listener>>,
}

impl Approvals {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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

    pub fn on_change(&self, listener: impl Fn() + Send + Sync + 'static) {
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(listener));
    }

    /// Waits for the user. None when the turn ended first: the card goes away.
    pub async fn ask(&self, request: DeskRequest, cancel: &CancellationToken) -> Option<Decision> {
        let (tell, answer) = oneshot::channel();
        let id = {
            let mut state = self.state();
            state.next += 1;
            let id = state.next;
            state.queue.push((DeskRequest { id, ..request }, tell));
            id
        };
        self.changed();
        tokio::select! {
            answer = answer => answer.ok(),
            () = cancel.cancelled() => {
                self.state().queue.retain(|(r, _)| r.id != id);
                self.changed();
                None
            }
        }
    }

    /// The card to show.
    pub fn head(&self) -> Option<DeskRequest> {
        self.state().queue.first().map(|(r, _)| r.clone())
    }

    pub fn answer(&self, decision: Decision) {
        let first = {
            let mut state = self.state();
            if state.queue.is_empty() {
                None
            } else {
                Some(state.queue.remove(0))
            }
        };
        if let Some((_, tell)) = first {
            let _ = tell.send(decision);
            self.changed();
        }
    }
}
