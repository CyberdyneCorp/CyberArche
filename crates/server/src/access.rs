//! What the service and its operators do about relationships.

use crate::container::{Container, failure};
use crate::settings::{Backend, Settings};
use anyhow::{Result, bail};
use cyberarche_application::ports::relationships::Relationships;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_setup::AccessSetup;
use cyberarche_application::use_cases::access_sync::{AccessSync, SyncState, queue_everything};
use cyberarche_postgres::{Database, PostgresAccessChanges};
use cyberarche_providers::{
    ClientCredentials, PylorosRelationships, READ_TIMEOUT, RelationshipLimits,
};
use std::sync::Arc;

fn relationships(settings: &Settings) -> Result<Arc<dyn Relationships>> {
    let config = &settings.auth;
    let needed = [&config.base_url, &config.client_id, &config.client_secret];
    if needed.iter().any(|setting| setting.is_empty()) {
        bail!("auth_base_url, auth_client_id and auth_client_secret are required");
    }
    let http = cyberarche_providers::client(READ_TIMEOUT).map_err(failure)?;
    let credentials = ClientCredentials::new(config, http.clone()).map_err(failure)?;
    let limits = RelationshipLimits::default();
    let relationships = PylorosRelationships::new(config, http, Arc::new(credentials), limits);
    Ok(Arc::new(relationships.map_err(failure)?))
}

/// It needs neither the database nor the other adapters.
pub fn access_setup(settings: &Settings) -> Result<AccessSetup> {
    Ok(AccessSetup {
        relationships: relationships(settings)?,
    })
}

pub fn access_sync(settings: &Settings, container: &Container) -> Result<AccessSync> {
    let rows = &container.repositories;
    Ok(AccessSync {
        changes: rows.access_changes.clone(),
        rows: AccessRows {
            memberships: rows.memberships.clone(),
            teamspaces: rows.teamspaces.clone(),
            folders: rows.folders.clone(),
            documents: rows.documents.clone(),
        },
        relationships: relationships(settings)?,
        clock: container.services.clock.clone(),
        ids: container.services.ids.clone(),
        state: SyncState::default(),
    })
}

/// Returns how many objects were not queued already. It needs only the database.
pub async fn queue_all_access(settings: &Settings) -> Result<usize> {
    if settings.backend != Backend::Postgres {
        bail!("the postgres backend is required");
    }
    let database = Database::connect(&settings.database_url).await;
    let database = database.map_err(failure)?;
    let queued = queue_everything(&PostgresAccessChanges(database.clone())).await;
    database.close().await;
    queued.map_err(failure)
}
