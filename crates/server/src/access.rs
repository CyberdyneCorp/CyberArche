//! What the service and its operators do about relationships.

use crate::container::{Container, failure, in_postgres};
use crate::settings::{AccessDecisions, Backend, Settings};
use anyhow::{Context, Result, bail};
use cyberarche_application::assembly::Repositories;
use cyberarche_application::authz::{AccessComparison, AccessNews, BothRules};
use cyberarche_application::ports::bus::PeerBus;
use cyberarche_application::ports::relationships::Relationships;
use cyberarche_application::ports::telemetry::{Clock, IdGenerator};
use cyberarche_application::use_cases::access_delivery::AccessDelivery;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_setup::AccessSetup;
use cyberarche_application::use_cases::access_sync::{AccessSync, SyncState, queue_everything};
use cyberarche_application::use_cases::access_verify::{AccessVerify, Verification};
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

fn access_rows(rows: &Repositories) -> AccessRows {
    AccessRows {
        memberships: rows.memberships.clone(),
        teamspaces: rows.teamspaces.clone(),
        folders: rows.folders.clone(),
        documents: rows.documents.clone(),
    }
}

fn both_rules(settings: &Settings, rows: &Repositories) -> Result<BothRules> {
    let changes = rows.access_changes.clone();
    Ok(BothRules::new(
        access_rows(rows),
        relationships(settings)?,
        changes,
    ))
}

pub(crate) fn access_comparison(
    settings: &Settings,
    rows: &Repositories,
) -> Result<Option<Arc<AccessComparison>>> {
    if settings.access_decisions != AccessDecisions::Compare {
        return Ok(None);
    }
    require_postgres(settings, "compare")?;
    let both = both_rules(settings, rows).context("access_decisions=compare is not possible")?;
    let comparison = AccessComparison::new(both, settings.access_compare_percent);
    Ok(Some(Arc::new(comparison)))
}

/// The graph that decides in place of the local rules, if `access_decisions` says so.
/// Checks and deliveries share its adapter, so that both stop asking when it is down.
pub(crate) fn access_graph(
    settings: &Settings,
    rows: &Repositories,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    bus: Arc<dyn PeerBus>,
) -> Result<Option<AccessDelivery>> {
    if settings.access_decisions != AccessDecisions::Pyloros {
        return Ok(None);
    }
    require_postgres(settings, "pyloros")?;
    let news = AccessNews::new(ids.new_id(), bus);
    let sync = sync(settings, rows, clock, ids);
    let sync = sync.context("access_decisions=pyloros is not possible")?;
    Ok(Some(AccessDelivery {
        sync: Arc::new(sync),
        news: Arc::new(news),
    }))
}

/// In memory nothing notes the changes of access, so no relationships could follow.
fn require_postgres(settings: &Settings, decisions: &str) -> Result<()> {
    if settings.backend != Backend::Postgres {
        bail!("access_decisions={decisions} requires the postgres backend");
    }
    Ok(())
}

/// Compares both evaluators for all stored access. It changes nothing.
pub async fn verify_access(settings: &Settings) -> Result<Verification> {
    let database = connect(settings).await?;
    let rows = in_postgres(&database);
    let verify = AccessVerify {
        both: both_rules(settings, &rows)?,
        workspaces: rows.workspaces.clone(),
    };
    let verification = verify.run().await;
    database.close().await;
    verification.map_err(failure)
}

async fn connect(settings: &Settings) -> Result<Database> {
    if settings.backend != Backend::Postgres {
        bail!("the postgres backend is required");
    }
    let database = Database::connect(&settings.database_url).await;
    database.map_err(failure)
}

pub fn access_sync(settings: &Settings, container: &Container) -> Result<AccessSync> {
    let services = &container.services;
    let (clock, ids) = (services.clock.clone(), services.ids.clone());
    sync(settings, &container.repositories, clock, ids)
}

fn sync(
    settings: &Settings,
    rows: &Repositories,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
) -> Result<AccessSync> {
    Ok(AccessSync {
        changes: rows.access_changes.clone(),
        rows: access_rows(rows),
        relationships: relationships(settings)?,
        clock,
        ids,
        state: SyncState::default(),
    })
}

/// Returns how many objects were not queued already. It needs only the database.
pub async fn queue_all_access(settings: &Settings) -> Result<usize> {
    let database = connect(settings).await?;
    let queued = queue_everything(&PostgresAccessChanges(database.clone())).await;
    database.close().await;
    queued.map_err(failure)
}
