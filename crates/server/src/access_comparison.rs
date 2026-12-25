//! What a process does on its own to compare its decisions about access with those of the
//! relationship graph (relationship-permissions spec).

use crate::access::access_setup;
use crate::container::Container;
use crate::schedulers::repeat;
use crate::settings::Settings;
use cyberarche_application::AppResult;
use cyberarche_application::authz::ComparisonReport;
use std::time::Duration;
use tokio::task::JoinSet;

/// Few of the 10 database connections and of the 32 calls at once that a process has.
const COMPARED_AT_ONCE: usize = 4;
const REPORT_INTERVAL: Duration = Duration::from_secs(60);
/// Before it goes on after a panic.
const PAUSE: Duration = Duration::from_secs(1);

/// Starts comparing if `access_decisions` says so. It stops when the returned set is
/// dropped.
pub fn start_access_comparison(settings: &Settings, container: &Container) -> JoinSet<()> {
    let mut running = JoinSet::new();
    let Some(comparison) = &container.services.access_comparison else {
        return running;
    };
    if !settings.access_sync {
        tracing::warn!("access is compared, but the relationships are not kept up to date");
    }
    for _ in 0..COMPARED_AT_ONCE {
        let comparison = comparison.clone();
        running.spawn(async move {
            let tick = || endless(comparison.compare_notes());
            repeat("access comparison", PAUSE, tick).await;
        });
    }
    let again = comparison.clone();
    running.spawn(async move {
        let tick = || endless(again.look_again());
        repeat("second look at access", PAUSE, tick).await;
    });
    let reporting = comparison.clone();
    running.spawn(async move {
        let tick = || async {
            log(&reporting.take_report());
            Ok(0)
        };
        repeat("access comparison report", REPORT_INTERVAL, tick).await;
    });
    let settings = settings.clone();
    running.spawn(async move { check_setup(&settings).await });
    tracing::info!("access comparison started");
    running
}

async fn endless(work: impl Future<Output = ()>) -> AppResult<usize> {
    work.await;
    Ok(0)
}

async fn check_setup(settings: &Settings) {
    let problems = match access_setup(settings) {
        Ok(setup) => setup.check().await,
        Err(error) => return tracing::error!("relationships are not ready: {error:#}"),
    };
    for problem in problems {
        tracing::error!("relationships are not ready: {problem}");
    }
}

/// The service has no endpoint for metrics, so they are fields of a log line.
fn log(report: &ComparisonReport) {
    if report.is_empty() {
        return;
    }
    tracing::info!(
        equal = report.equal,
        different = report.different,
        different_objects = report.differences,
        no_answer = report.no_answer,
        unsettled = report.unsettled,
        dropped = report.dropped,
        single = report.single,
        single_within_50_ms = report.single_fast,
        slowest_ms = report.slowest.as_millis(),
        "access comparison"
    );
}
