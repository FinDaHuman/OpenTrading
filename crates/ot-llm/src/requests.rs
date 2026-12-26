//! Every request to a model passes here before it leaves: counters (quota, eval ledger) see it, and a
//! guard (a caller's request budget) can refuse it.

use crate::error::{BUDGET, ModelError};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRequest {
    pub provider: String,
    pub model: String,
    /// The request's own conversation (a subagent's); unset: the process's current one.
    pub conversation: Option<String>,
}

type Listener = Arc<dyn Fn(&ModelRequest) + Send + Sync>;
/// Says why a request must not be sent.
type Guard = Arc<dyn Fn(&ModelRequest) -> Option<String> + Send + Sync>;

struct Hooks {
    next: u64,
    listeners: Vec<(u64, Listener)>,
    guards: Vec<(u64, Guard)>,
}

static HOOKS: LazyLock<Mutex<Hooks>> = LazyLock::new(|| {
    Mutex::new(Hooks {
        next: 0,
        listeners: Vec::new(),
        guards: Vec::new(),
    })
});

fn hooks() -> std::sync::MutexGuard<'static, Hooks> {
    HOOKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Removes the listener or guard when dropped.
#[must_use = "dropping this removes the hook at once"]
pub struct Subscription(u64);

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut hooks = hooks();
        hooks.listeners.retain(|(id, _)| *id != self.0);
        hooks.guards.retain(|(id, _)| *id != self.0);
    }
}

pub fn on_request(listener: impl Fn(&ModelRequest) + Send + Sync + 'static) -> Subscription {
    let mut hooks = hooks();
    hooks.next += 1;
    let id = hooks.next;
    hooks.listeners.push((id, Arc::new(listener)));
    Subscription(id)
}

/// Refuse requests before they are sent. A refused request is neither sent, counted nor retried.
pub fn guard(guard: impl Fn(&ModelRequest) -> Option<String> + Send + Sync + 'static) -> Subscription {
    let mut hooks = hooks();
    hooks.next += 1;
    let id = hooks.next;
    hooks.guards.push((id, Arc::new(guard)));
    Subscription(id)
}

pub(crate) fn admit(request: &ModelRequest) -> Result<(), ModelError> {
    // Copied out: a hook may add or remove hooks.
    let (guards, listeners) = {
        let hooks = hooks();
        (hooks.guards.clone(), hooks.listeners.clone())
    };
    if let Some(why) = guards.iter().find_map(|(_, guard)| guard(request)) {
        return Err(ModelError::named(BUDGET, why));
    }
    for (_, listener) in listeners {
        listener(request);
    }
    Ok(())
}
