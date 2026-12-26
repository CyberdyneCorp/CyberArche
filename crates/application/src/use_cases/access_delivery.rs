//! Delivers a change of access within the request that made it, so that its people can use
//! it right away (relationship-permissions spec).

use crate::use_cases::access_sync::AccessSync;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::relationships::ObjectRef;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

/// A request waits so long for one change. The relay delivers what takes longer.
const TIME_LIMIT: Duration = Duration::from_secs(2);

pub struct AccessDelivery(pub Arc<AccessSync>);

impl AccessDelivery {
    pub async fn deliver(&self, workspace: &WorkspaceId, object: ObjectRef) {
        let until = Instant::now() + TIME_LIMIT;
        let (sync, changed) = (self.0.clone(), object.clone());
        // It goes on when the request ends or stops waiting. Dropped halfway it would keep
        // the relay from the object until the lease ends.
        let delivery = tokio::spawn(async move { sync.deliver_object(&changed, until).await });
        let problem = match timeout_at(until, delivery).await {
            Ok(Ok(Ok(true))) => return,
            Ok(Ok(Err(error))) => format!("{error:#}"),
            Ok(Err(error)) => error.to_string(),
            Ok(Ok(Ok(false))) | Err(_) => "not delivered in time".to_owned(),
        };
        tracing::warn!(
            object_type = object.kind.as_str(),
            object = object.id,
            workspace = workspace.as_str(),
            problem,
            "a change of access is left to the relay"
        );
    }
}
