//! Stops calling a server that keeps failing at the connection level. During an outage the model repeats its
//! calls and moves on to the same server's other tools, and each call waits out its retries and costs quota.
//! After a few failures in a row calls are refused without being sent; after a while one goes through to test.
//!
//! Only the connection counts. A data source that failed, a tool error, a timeout or a rate limit come from a
//! server that is up: one bad source must not cut off its healthy tools.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use tokio::time::Instant;

pub const THRESHOLD: u32 = 3;
pub const OPEN_FOR: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    failures: u32,
    open_until: Option<Instant>,
    /// The test let through, by its number.
    probe: Option<u64>,
    probes: u64,
}

pub struct Breaker {
    threshold: u32,
    open_for: Duration,
    state: Mutex<State>,
}

/// A call let through. Tells the breaker how it went; dropped without a word (cancelled, timed out), it had no
/// verdict, and a reconnect may test the server again.
pub struct Admitted<'a> {
    breaker: &'a Breaker,
    probe: Option<u64>,
}

impl Breaker {
    pub fn new(threshold: u32, open_for: Duration) -> Self {
        Self {
            threshold,
            open_for,
            state: Mutex::default(),
        }
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.state.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The error is the time left before a call may go. A call let through while open is the test: the others
    /// wait a full period more, so a test without a verdict just delays the next one.
    pub fn admit(&self) -> Result<Admitted<'_>, Duration> {
        let now = Instant::now();
        let probe = self.with(|s| {
            if s.failures < self.threshold {
                return Ok(None);
            }
            if let Some(until) = s.open_until.filter(|until| *until > now) {
                return Err(until - now);
            }
            s.open_until = Some(now + self.open_for);
            s.probes += 1;
            s.probe = Some(s.probes);
            Ok(s.probe)
        })?;
        Ok(Admitted { breaker: self, probe })
    }

    /// The connection came back: the next call tests it without waiting out the period.
    pub fn reconnected(&self) {
        let now = Instant::now();
        self.with(|s| {
            if s.probe.is_none() || s.open_until.is_none_or(|until| until <= now) {
                (s.probe, s.open_until) = (None, None);
            }
        });
    }
}

impl Admitted<'_> {
    /// The server answered, whatever the answer.
    pub fn answered(&self) {
        self.breaker
            .with(|s| (s.failures, s.open_until, s.probe) = (0, None, None));
    }

    pub fn failed(&self) {
        let breaker = self.breaker;
        breaker.with(|s| {
            s.failures += 1;
            if self.probe.is_some() && self.probe == s.probe {
                s.probe = None;
            }
            if s.failures >= breaker.threshold {
                s.open_until = Some(Instant::now() + breaker.open_for);
            }
        });
    }
}

impl Drop for Admitted<'_> {
    fn drop(&mut self) {
        if self.probe.is_some() {
            self.breaker.with(|s| {
                if s.probe == self.probe {
                    s.probe = None;
                }
            });
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tokio::time::advance;

    fn open() -> Breaker {
        let b = Breaker::new(THRESHOLD, OPEN_FOR);
        (0..THRESHOLD).for_each(|_| b.admit().unwrap_or_else(|_| panic!()).failed());
        b
    }

    fn refused(b: &Breaker) -> Option<u64> {
        b.admit().err().map(|left| left.as_secs())
    }

    #[tokio::test(start_paused = true)]
    async fn opens_after_failures_in_a_row_and_lets_one_test_through() {
        let b = Breaker::new(THRESHOLD, OPEN_FOR);
        for _ in 0..3 {
            b.admit().unwrap_or_else(|_| panic!()).failed();
            b.admit().unwrap_or_else(|_| panic!()).answered();
        }
        assert_eq!(refused(&b), None);
        let b = open();
        advance(Duration::from_secs(20)).await;
        assert_eq!(refused(&b), Some(40));
        advance(Duration::from_secs(40)).await;
        let probe = b.admit().unwrap_or_else(|_| panic!());
        assert_eq!(refused(&b), Some(60));
        probe.failed();
        assert_eq!(refused(&b), Some(60));
        advance(OPEN_FOR).await;
        b.admit().unwrap_or_else(|_| panic!()).answered();
        assert_eq!(refused(&b), None);
    }

    #[tokio::test(start_paused = true)]
    async fn a_reconnect_lets_one_call_test_at_once() {
        let b = open();
        b.reconnected();
        let probe = b.admit().unwrap_or_else(|_| panic!());
        // While the test runs neither a reconnect nor an older call's failure lets another through.
        b.reconnected();
        assert_eq!(refused(&b), Some(60));
        Admitted {
            breaker: &b,
            probe: None,
        }
        .failed();
        b.reconnected();
        assert_eq!(refused(&b), Some(60));
        // Without a verdict the next reconnect may test again.
        drop(probe);
        b.reconnected();
        assert_eq!(refused(&b), None);
    }
}
