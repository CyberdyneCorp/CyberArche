//! What the workers do on their own to keep the relationships in the identity service in
//! step with the stored access (relationship-permissions spec).

use crate::access::access_sync;
use crate::container::Container;
use crate::schedulers::{repeat, run_once};
use crate::settings::{Backend, Settings};
use chrono::{DateTime, NaiveTime, TimeDelta, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::use_cases::access_sync::{AccessSync, SyncReport};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;

/// How many objects are delivered at the same time.
const RELAYS: usize = 4;
const RELAY_INTERVAL: Duration = Duration::from_secs(1);
const REPORT_INTERVAL: Duration = Duration::from_secs(60);
/// In UTC. A fixed time, because an interval would start again with every deployment.
const COMPARISON_HOUR: u32 = 3;
const COMPARISON_RETRY: Duration = Duration::from_secs(60 * 60);

/// Starts the relay if it is enabled. It stops when the returned set is dropped, which
/// is safe at any moment. Bad settings leave it out, as the other jobs do not need it.
pub fn start_access_relay(settings: &Settings, container: &Container) -> JoinSet<()> {
    let mut running = JoinSet::new();
    if !settings.access_sync || settings.backend != Backend::Postgres {
        return running;
    }
    let sync = match access_sync(settings, container) {
        Ok(sync) => Arc::new(sync),
        Err(error) => {
            tracing::error!("access is not delivered: {error:#}");
            return running;
        }
    };
    for _ in 0..RELAYS {
        let sync = sync.clone();
        running.spawn(async move {
            let tick = || sync.deliver_waiting();
            repeat("access relay", RELAY_INTERVAL, tick).await;
        });
    }
    let reporting = sync.clone();
    running.spawn(async move {
        repeat("access report", REPORT_INTERVAL, || report(&reporting)).await;
    });
    running.spawn(async move { compare_daily(&sync).await });
    tracing::info!("access relay started");
    running
}

/// The service has no endpoint for metrics, so they are fields of a log line. It is an
/// error when somebody has to look.
async fn report(sync: &AccessSync) -> AppResult<usize> {
    log(&sync.report().await?);
    Ok(0)
}

fn log(report: &SyncReport) {
    let waiting = &report.waiting;
    let oldest_seconds = report.oldest_change.num_seconds();
    macro_rules! line {
        ($level:ident, $text:literal) => {
            tracing::$level!(
                changes = waiting.changes,
                looked_at_again = waiting.again,
                oldest_seconds,
                attempts = waiting.attempts,
                refused = report.refused,
                $text
            )
        };
    }
    if report.is_late() {
        line!(error, "changes of access are not delivered in time");
    } else if waiting.changes + waiting.again + report.refused > 0 {
        line!(info, "changes of access");
    }
}

/// The time from `now` until the next daily comparison.
pub fn until_comparison(now: DateTime<Utc>) -> Duration {
    let hour = NaiveTime::from_hms_opt(COMPARISON_HOUR, 0, 0).unwrap_or_default();
    let today = now.date_naive().and_time(hour).and_utc();
    let next = if today > now {
        today
    } else {
        today + TimeDelta::days(1)
    };
    (next - now).to_std().unwrap_or_default()
}

async fn compare_daily(sync: &AccessSync) {
    let mut wait = until_comparison(Utc::now());
    loop {
        tokio::time::sleep(wait).await;
        wait = match run_once("access comparison", sync.compare()).await {
            true => until_comparison(Utc::now()),
            false => COMPARISON_RETRY,
        };
    }
}
