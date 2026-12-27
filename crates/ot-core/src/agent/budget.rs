//! A caller's cap on the model requests of one turn (`ot -p --turn-requests N`, an eval).
//!
//! Every request sent for the turn's conversation counts: retries, stop-gate recoveries, subagents, side
//! calls. The cap is never passed: past it a request is refused before it is sent. When what is left covers
//! only the answer and one retry, the loop forces the summary step.
//!
//! Subagents spend the turn's budget but never its reserve: a child's request is refused once only the
//! reserve is left, and a child sees its own view that closes one request earlier, so it ends on its summary.
//!
//! What is not promised: if a retry spends that reserve, the summary itself may be refused and the turn ends
//! with an error instead of an answer.

use ot_llm::requests::{ModelRequest, Subscription, guard, on_request};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// Requests kept back for the answer step and one retry of it.
const RESERVE: i64 = 2;
/// Fewer requests left for a subagent than this: spawning one is refused.
pub const SUBAGENT_MIN_REQUESTS: i64 = 3;

struct Spent {
    max: u32,
    used: AtomicU32,
    conversation: Option<String>,
}

impl Spent {
    fn remaining(&self) -> i64 {
        i64::from(self.max) - i64::from(self.used.load(Ordering::SeqCst))
    }

    /// Whether the request is of this turn, and whether a subagent makes it. One that names no conversation
    /// counts too: nothing says it is another's.
    fn owns(&self, conversation: Option<&str>) -> Option<bool> {
        let (Some(own), Some(theirs)) = (&self.conversation, conversation) else {
            return Some(conversation.is_some_and(|c| c.contains('/')));
        };
        let rest = theirs.strip_prefix(own.as_str())?;
        (rest.is_empty() || rest.starts_with('/')).then_some(!rest.is_empty())
    }
}

static ACTIVE: Mutex<Vec<Weak<Spent>>> = Mutex::new(Vec::new());

/// The budget of one turn, while it runs.
pub struct RequestBudget {
    spent: Arc<Spent>,
    _hooks: [Subscription; 2],
}

/// What the loop reads of a budget: a turn's own, or a subagent's view of its parent's.
#[derive(Clone)]
pub struct Budget {
    spent: Arc<Spent>,
    child: bool,
}

impl RequestBudget {
    pub fn new(max: u32, conversation: Option<String>) -> Self {
        let spent = Arc::new(Spent {
            max,
            used: AtomicU32::new(0),
            conversation,
        });
        let (at_guard, at_count) = (spent.clone(), spent.clone());
        let refuse = move |request: &ModelRequest| {
            let child = at_guard.owns(request.conversation.as_deref())?;
            let left = at_guard.remaining();
            if left <= 0 {
                return Some(format!(
                    "Đã dùng hết {max} request được phép cho lượt này; không gửi thêm."
                ));
            }
            (child && left <= RESERVE).then(|| {
                format!("Subagent request refused: the last {RESERVE} requests of this turn's budget ({max}) are kept for the main agent's answer.")
            })
        };
        let count = move |request: &ModelRequest| {
            if at_count.owns(request.conversation.as_deref()).is_some() {
                at_count.used.fetch_add(1, Ordering::SeqCst);
            }
        };
        let mut active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        active.retain(|b| b.strong_count() > 0);
        active.push(Arc::downgrade(&spent));
        Self {
            spent,
            _hooks: [guard(refuse), on_request(count)],
        }
    }

    pub fn view(&self) -> Budget {
        Budget {
            spent: self.spent.clone(),
            child: false,
        }
    }
}

impl Budget {
    /// What a subagent of this conversation may still spend, when its turn has a budget.
    pub fn of_child(conversation: Option<&str>) -> Option<Self> {
        let active = ACTIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let mut running = active.iter().rev().filter_map(Weak::upgrade);
        running
            .find(|b| b.owns(conversation).is_some())
            .map(|spent| Self { spent, child: true })
    }

    pub fn max(&self) -> u32 {
        self.spent.max
    }

    pub fn remaining(&self) -> i64 {
        self.spent.remaining() - if self.child { RESERVE } else { 0 }
    }

    /// The next step must be the answer.
    pub fn closing(&self) -> bool {
        self.remaining() <= if self.child { 1 } else { RESERVE }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_never_spends_the_reserve() {
        let budget = RequestBudget::new(6, Some("budget-test".into()));
        let view = budget.view();
        let child = Budget::of_child(Some("budget-test/agent")).map(|b| (b.remaining(), b.closing()));
        assert_eq!(
            (view.remaining(), view.closing(), child),
            (6, false, Some((4, false)))
        );
        budget.spent.used.store(3, Ordering::SeqCst);
        let child = Budget::of_child(Some("budget-test/agent")).map(|b| (b.remaining(), b.closing()));
        assert_eq!((view.closing(), child), (false, Some((1, true))));
        assert!(Budget::of_child(Some("budget-testing")).is_none());
        drop((budget, view));
        assert!(Budget::of_child(Some("budget-test/agent")).is_none());
    }
}
