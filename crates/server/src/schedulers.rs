//! What the API process does on its own from time to time.

use crate::settings::{Backend, Schedule, Settings};
use anyhow::anyhow;
use chrono::Utc;
use cyberarche_application::{AppResult, UseCases};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;

/// Runs `tick` after every interval, forever. A tick that fails, or even
/// panics, does not stop the next ones.
pub async fn repeat<F>(name: &str, interval: Duration, tick: impl Fn() -> F)
where
    F: Future<Output = AppResult<usize>>,
{
    loop {
        tokio::time::sleep(interval).await;
        run_once(name, tick()).await;
    }
}

/// Returns whether the work was done.
pub(crate) async fn run_once(name: &str, work: impl Future<Output = AppResult<usize>>) -> bool {
    let caught = AssertUnwindSafe(work).catch_unwind().await;
    let outcome = caught.unwrap_or_else(|_| Err(anyhow!("panicked").into()));
    let is_done = outcome.is_ok();
    report(name, outcome);
    is_done
}

fn report(name: &str, outcome: AppResult<usize>) {
    match outcome {
        Ok(0) => {}
        Ok(count) => tracing::info!(name, count, "scheduled work done"),
        Err(error) => tracing::error!(name, error = format!("{error:#}"), "scheduled work failed"),
    }
}

/// Starts what is enabled. It stops when the returned set is dropped. Without a
/// database there is nothing to do later, so nothing is started.
pub fn start_schedulers(settings: &Settings, cases: &Arc<UseCases>) -> JoinSet<()> {
    let mut running = JoinSet::new();
    if settings.backend != Backend::Postgres {
        return running;
    }
    let enabled = |schedule: Schedule| schedule.enabled.then_some(schedule.interval);
    if let Some(interval) = enabled(settings.scheduled_agents) {
        let cases = cases.clone();
        running.spawn(async move {
            let tick = || cases.scheduled_agents.run_due(Utc::now());
            repeat("scheduled agents", interval, tick).await;
        });
    }
    if let Some(interval) = enabled(settings.digest) {
        let cases = cases.clone();
        running.spawn(async move {
            let tick = || cases.notification_digest.run_due(Utc::now());
            repeat("notification digest", interval, tick).await;
        });
    }
    if let Some(interval) = enabled(settings.reminders) {
        let cases = cases.clone();
        running.spawn(async move {
            let tick = || cases.collection_reminders.run_due(Utc::now());
            repeat("collection reminders", interval, tick).await;
        });
    }
    running
}
