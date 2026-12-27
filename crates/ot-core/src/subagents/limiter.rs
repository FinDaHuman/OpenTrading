//! How many agents run at once. Over the limit a new one waits its turn instead of failing.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::oneshot;

struct State {
    max: usize,
    running: usize,
    waiting: VecDeque<oneshot::Sender<Slot>>,
}

#[derive(Clone)]
pub struct Limiter(Arc<Mutex<State>>);

/// A running agent's place, given back when dropped.
pub struct Slot(Option<Limiter>);

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(limiter) = self.0.take() {
            limiter.state().running -= 1;
            limiter.serve();
        }
    }
}

impl Limiter {
    pub fn new(max: usize) -> Self {
        Self(Arc::new(Mutex::new(State {
            max: max.max(1),
            running: 0,
            waiting: VecDeque::new(),
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a place in the line now; the receiver gets the slot when it is free. Dropping it leaves the line.
    pub fn queue(&self) -> oneshot::Receiver<Slot> {
        let (give, take) = oneshot::channel();
        self.state().waiting.push_back(give);
        self.serve();
        take
    }

    /// Lowering the limit stops nobody.
    pub fn set_max(&self, max: usize) {
        self.state().max = max.max(1);
        self.serve();
    }

    fn serve(&self) {
        loop {
            let next = {
                let mut state = self.state();
                state.waiting.retain(|w| !w.is_closed());
                if state.running >= state.max {
                    return;
                }
                let Some(next) = state.waiting.pop_front() else {
                    return;
                };
                state.running += 1;
                next
            };
            // Gone meanwhile: its slot is taken back without serving again from inside.
            if let Err(mut slot) = next.send(Slot(Some(self.clone()))) {
                slot.0 = None;
                self.state().running -= 1;
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn first_come_first_served() {
        let limiter = Limiter::new(1);
        let mut a = limiter.queue();
        let (mut b, c, mut d) = (limiter.queue(), limiter.queue(), limiter.queue());
        let slot = a.try_recv().unwrap();
        assert!(b.try_recv().is_err());
        drop(c);
        drop(slot);
        let slot = b.try_recv().unwrap();
        assert!(d.try_recv().is_err());
        // Raised: the next one starts. Lowered: nobody stops, and 0 counts as 1.
        limiter.set_max(2);
        let other = d.try_recv().unwrap();
        limiter.set_max(0);
        let mut e = limiter.queue();
        drop(slot);
        assert!(e.try_recv().is_err());
        drop(other);
        assert!(e.try_recv().is_ok());
    }
}
