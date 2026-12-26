//! Delivers a change of access within the request that made it, so that its people can use
//! it right away, and tells every process of it (relationship-permissions spec).

use crate::authz::AccessNews;
use crate::error::AppResult;
use crate::use_cases::access_sync::AccessSync;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::relationships::ObjectRef;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, sleep, timeout, timeout_at};

/// A request waits so long for one change. The relay delivers what takes longer.
const TIME_LIMIT: Duration = Duration::from_secs(2);
/// The news of a change waits so long for its delivery, so that usually both are there at
/// once. Access that is removed ends without the delivery.
const NEWS_LIMIT: Duration = Duration::from_millis(250);
/// Between two attempts for a new object.
const SHORT_WAIT: Duration = Duration::from_millis(50);

#[derive(Clone)]
pub struct AccessDelivery {
    pub sync: Arc<AccessSync>,
    pub news: Arc<AccessNews>,
}

impl AccessDelivery {
    /// `reached` are the workspaces in which the change matters to somebody.
    pub async fn deliver(&self, object: ObjectRef, reached: Vec<WorkspaceId>) {
        let until = Instant::now() + TIME_LIMIT;
        let (delivery, changed) = (self.clone(), object.clone());
        let work = async move { delivery.run(&changed, &reached, until).await };
        wait_for(work, &object, until).await;
    }

    /// As `deliver` for a new object, about which nobody has to be told. Before its
    /// delivery not even its creator has access, so a failed attempt is repeated. Returns
    /// whether it is delivered.
    pub async fn deliver_new(&self, object: ObjectRef) -> bool {
        let until = Instant::now() + TIME_LIMIT;
        let (sync, new) = (self.sync.clone(), object.clone());
        let work = async move {
            while !sync.deliver_object(&new, until).await? {
                if Instant::now() >= until {
                    return Ok(false);
                }
                sleep(SHORT_WAIT).await;
            }
            Ok(true)
        };
        wait_for(work, &object, until).await
    }

    async fn run(
        &self,
        object: &ObjectRef,
        reached: &[WorkspaceId],
        until: Instant,
    ) -> AppResult<bool> {
        let mut delivery = pin!(self.sync.deliver_object(object, until));
        let in_time = timeout(NEWS_LIMIT, &mut delivery).await;
        self.publish(reached).await;
        if let Ok(is_delivered) = in_time {
            return is_delivered;
        }
        let is_delivered = delivery.await?;
        if is_delivered {
            // Whoever was given access has it only now.
            self.publish(reached).await;
        }
        Ok(is_delivered)
    }

    async fn publish(&self, reached: &[WorkspaceId]) {
        if !reached.is_empty() {
            self.news.publish(reached).await;
        }
    }
}

/// Returns whether the work delivered the object in time.
async fn wait_for(
    work: impl Future<Output = AppResult<bool>> + Send + 'static,
    object: &ObjectRef,
    until: Instant,
) -> bool {
    // It goes on when the request ends or stops waiting. Dropped halfway it would keep
    // the relay from the object until the lease ends.
    let running = tokio::spawn(work);
    let problem = match timeout_at(until, running).await {
        Ok(Ok(Ok(true))) => return true,
        Ok(Ok(Err(error))) => format!("{error:#}"),
        Ok(Err(error)) => error.to_string(),
        Ok(Ok(Ok(false))) | Err(_) => "not delivered in time".to_owned(),
    };
    tracing::warn!(
        object_type = object.kind.as_str(),
        object = object.id,
        problem,
        "a change of access is left to the relay"
    );
    false
}
