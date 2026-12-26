//! News of changed access between the processes (relationship-permissions and
//! realtime-collaboration specs, design D-6 and D-10).

use super::cache::DecisionCache;
use crate::error::AppResult;
use crate::ports::bus::PeerBus;
use cyberarche_domain::ids::WorkspaceId;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::{sleep, timeout};

const CHANNEL: &str = "cyberarche:access_changed";
/// The change is stored and this process knows, so a request does not wait long for the
/// others.
const PUBLISH_LIMIT: Duration = Duration::from_secs(1);
const SUBSCRIBE_LIMIT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_secs(1);
/// How many changes may wait for a connection.
const WAITING: usize = 256;

/// Tells every process in which workspaces access changed.
pub struct AccessNews {
    /// Names this process, which does not need its own news back.
    process: String,
    bus: Arc<dyn PeerBus>,
    cache: Arc<DecisionCache>,
    changes: broadcast::Sender<Arc<[WorkspaceId]>>,
}

/// The changes since someone began to listen.
pub struct AccessListener(broadcast::Receiver<Arc<[WorkspaceId]>>);

impl AccessListener {
    /// Completes when access in the workspace changed, or may have. It can be dropped and
    /// called again without missing a change.
    pub async fn changed(&mut self, workspace: &WorkspaceId) {
        loop {
            match self.0.recv().await {
                Ok(workspaces) if !workspaces.contains(workspace) => {}
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => return,
                Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
            }
        }
    }

    /// Passes over the changes so far, for whoever is about to look at access anyway.
    pub fn skip_past(&mut self) {
        self.0 = self.0.resubscribe();
    }
}

fn message(process: &str, workspaces: &[WorkspaceId]) -> Vec<u8> {
    let ids: Vec<_> = workspaces.iter().map(WorkspaceId::as_str).collect();
    let message = json!({"process": process, "workspaces": ids});
    message.to_string().into_bytes()
}

/// The process that a message comes from, and the workspaces in it.
fn parse(message: &[u8]) -> Option<(String, Vec<WorkspaceId>)> {
    let message: Value = serde_json::from_slice(message).ok()?;
    let ids = message["workspaces"].as_array()?.iter();
    let workspaces = ids.map(|id| id.as_str().map(Into::into));
    let process = message["process"].as_str()?.to_owned();
    Some((process, workspaces.collect::<Option<_>>()?))
}

impl AccessNews {
    /// `process` is an id that no other process has.
    pub fn new(process: String, bus: Arc<dyn PeerBus>) -> Self {
        Self {
            process,
            bus,
            cache: Arc::default(),
            changes: broadcast::channel(WAITING).0,
        }
    }

    pub(super) fn cache(&self) -> &Arc<DecisionCache> {
        &self.cache
    }

    /// For the changes from now on.
    pub fn listen(&self) -> AccessListener {
        AccessListener(self.changes.subscribe())
    }

    /// Tells everybody that access in these workspaces changed. Whoever does not hear of
    /// it finds out a little later, so a failure is only logged.
    pub async fn publish(&self, workspaces: &[WorkspaceId]) {
        self.apply(workspaces);
        let message = message(&self.process, workspaces);
        let publish = self.bus.publish(CHANNEL, &message);
        let problem = match timeout(PUBLISH_LIMIT, publish).await {
            Ok(Ok(())) => return,
            Ok(Err(error)) => format!("{error:#}"),
            Err(_) => "it took too long".to_owned(),
        };
        tracing::warn!(
            problem,
            "other processes are not told of a change of access"
        );
    }

    fn apply(&self, workspaces: &[WorkspaceId]) {
        self.cache.forget(workspaces);
        // It fails only when there is no connection.
        let _ = self.changes.send(workspaces.into());
    }

    /// Follows the changes in other processes for as long as it runs. Only then this
    /// process remembers decisions.
    pub async fn follow(&self) {
        let _informed = Informed(&self.cache);
        loop {
            if let Err(error) = self.follow_once().await {
                tracing::warn!("changes of access are not heard of: {error:#}");
            }
            self.cache.set_informed(false);
            sleep(RETRY).await;
        }
    }

    /// Runs until the subscription is lost.
    async fn follow_once(&self) -> AppResult<()> {
        let subscription = timeout(SUBSCRIBE_LIMIT, self.bus.subscribe(CHANNEL)).await;
        let mut news = subscription.map_err(anyhow::Error::from)??;
        self.cache.set_informed(true);
        while let Some(message) = news.recv().await {
            match parse(&message) {
                Some((process, _)) if process == self.process => {}
                Some((_, workspaces)) => self.apply(&workspaces),
                None => tracing::warn!("news of changed access cannot be read"),
            }
        }
        Ok(())
    }
}

/// Stops the remembering when nobody follows the news any more.
struct Informed<'a>(&'a DecisionCache);

impl Drop for Informed<'_> {
    fn drop(&mut self) {
        self.0.set_informed(false);
    }
}
