use crate::ports::telemetry::{Clock, IdGenerator};
use chrono::{DateTime, Duration, Utc};
use parking_lot::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A clock that moves only when told to. It starts at 2026-01-01 UTC.
#[derive(Debug)]
pub struct FixedClock(Mutex<DateTime<Utc>>);

const START: i64 = 1_767_225_600;

pub(super) fn start() -> DateTime<Utc> {
    DateTime::UNIX_EPOCH + Duration::seconds(START)
}

impl Default for FixedClock {
    fn default() -> Self {
        Self(Mutex::new(start()))
    }
}

impl FixedClock {
    pub fn tick(&self, seconds: i64) {
        *self.0.lock() += Duration::seconds(seconds);
    }
}

impl Clock for FixedClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock()
    }
}

/// `id-0001`, `id-0002` and so on.
#[derive(Debug, Default)]
pub struct SequentialIds(AtomicUsize);

impl IdGenerator for SequentialIds {
    fn new_id(&self) -> String {
        format!("id-{:04}", self.0.fetch_add(1, Ordering::Relaxed) + 1)
    }
}
