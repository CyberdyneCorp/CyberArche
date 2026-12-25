use parking_lot::Mutex;
use std::time::{Duration, Instant};

/// Stops asking a service that does not answer, so that requests fail at once.
pub(super) struct Breaker {
    failures_in_a_row: u32,
    pause: Duration,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    failures: u32,
    paused_until: Option<Instant>,
}

impl Breaker {
    pub fn new(failures_in_a_row: u32, pause: Duration) -> Self {
        Self {
            failures_in_a_row,
            pause,
            state: Mutex::default(),
        }
    }

    /// Whether to ask. After a pause only one call may, until it has an answer.
    pub fn admits(&self) -> bool {
        let mut state = self.state.lock();
        let Some(until) = state.paused_until else {
            return true;
        };
        let now = Instant::now();
        if now < until {
            return false;
        }
        state.paused_until = Some(now + self.pause);
        true
    }

    pub fn record(&self, is_answered: bool) {
        let mut state = self.state.lock();
        if is_answered {
            *state = State::default();
            return;
        }
        state.failures = state.failures.saturating_add(1);
        if state.failures >= self.failures_in_a_row {
            if state.paused_until.is_none() {
                tracing::error!("no answers about relationships; pausing");
            }
            state.paused_until = Some(Instant::now() + self.pause);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_pauses_after_failures_in_a_row_and_then_lets_one_call_through() {
        let breaker = Breaker::new(2, Duration::from_millis(50));
        for is_answered in [false, true, false] {
            breaker.record(is_answered);
            assert!(breaker.admits());
        }
        breaker.record(false);
        assert!(!breaker.admits());
        std::thread::sleep(Duration::from_millis(60));
        assert!(breaker.admits());
        assert!(!breaker.admits());
        breaker.record(true);
        assert!(breaker.admits() && breaker.admits());
    }
}
