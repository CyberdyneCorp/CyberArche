//! What a process does on its own when the relationship graph has a part in its decisions
//! about access (relationship-permissions spec).

use crate::access::access_setup;
use crate::access_comparison::compare;
use crate::container::Container;
use crate::settings::{AccessDecisions, Settings};
use tokio::task::JoinSet;

/// Starts what `access_decisions` calls for. It stops when the returned set is dropped.
pub fn start_access_decisions(settings: &Settings, container: &Container) -> JoinSet<()> {
    let mut running = JoinSet::new();
    match settings.access_decisions {
        AccessDecisions::Local => return running,
        AccessDecisions::Compare => compare(&mut running, settings, container),
        AccessDecisions::Pyloros => {
            announce(settings);
            follow_changes(&mut running, container);
        }
    }
    let settings = settings.clone();
    running.spawn(async move { check_setup(&settings).await });
    running
}

fn announce(settings: &Settings) {
    tracing::info!("Pyloros decides about access");
    if !settings.access_sync {
        tracing::error!("Pyloros decides about access, but access_sync_enabled is off");
    }
}

/// Lets this process remember decisions, and check its open connections at once when access
/// changes in another process.
fn follow_changes(running: &mut JoinSet<()>, container: &Container) {
    if let Some(graph) = &container.services.access_graph {
        let news = graph.news.clone();
        running.spawn(async move { news.follow().await });
    }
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
