use crate::ports::relationships::RelationshipError;
use parking_lot::Mutex;
use std::time::Duration;
use tokio::time::Instant;

const INTERVAL: Duration = Duration::from_secs(60);

/// Logs why the graph does not decide. While it lasts every decision fails, so of each
/// kind of failure there is a line once a minute at most.
#[derive(Default)]
pub(super) struct Failures {
    no_answer: Mutex<Kind>,
    refusal: Mutex<Kind>,
}

#[derive(Default)]
struct Kind {
    logged_at: Option<Instant>,
    /// How many had no line since the last one.
    left_out: u64,
}

impl Kind {
    /// The number that were left out before this one, if this one gets a line.
    fn admit(&mut self) -> Option<u64> {
        if self.logged_at.is_some_and(|at| at.elapsed() < INTERVAL) {
            self.left_out += 1;
            return None;
        }
        self.logged_at = Some(Instant::now());
        Some(std::mem::take(&mut self.left_out))
    }
}

impl Failures {
    pub fn report(&self, error: &RelationshipError) {
        if let RelationshipError::Unavailable(reason) = error {
            if let Some(left_out) = self.no_answer.lock().admit() {
                tracing::warn!(reason, left_out, "no decision about access");
            }
        } else if let Some(left_out) = self.refusal.lock().admit() {
            // Somebody has to act: the client, the model or the request is wrong.
            tracing::error!(reason = %error, left_out, "access cannot be decided");
        }
    }
}
