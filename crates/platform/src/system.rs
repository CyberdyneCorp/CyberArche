use chrono::{DateTime, SubsecRound, Utc};
use cyberarche_application::ports::telemetry::{Clock, IdGenerator};
use uuid::Uuid;

/// Digits after the second that PostgreSQL stores.
const MICROSECONDS: u16 = 6;

/// The current time in microseconds, so that a value reads back unchanged.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now().trunc_subsecs(MICROSECONDS)
    }
}

/// Random ids of 32 hex digits.
#[derive(Debug, Clone, Copy, Default)]
pub struct UuidIds;

impl IdGenerator for UuidIds {
    fn new_id(&self) -> String {
        Uuid::new_v4().simple().to_string()
    }
}
