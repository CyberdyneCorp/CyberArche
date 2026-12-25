//! What an operator does about relationships. It needs neither the database nor the
//! other adapters.

use crate::container::failure;
use crate::settings::Settings;
use anyhow::{Result, bail};
use cyberarche_application::use_cases::access_setup::AccessSetup;
use cyberarche_providers::{
    ClientCredentials, PylorosRelationships, READ_TIMEOUT, RelationshipLimits,
};
use std::sync::Arc;

pub fn access_setup(settings: &Settings) -> Result<AccessSetup> {
    let config = &settings.auth;
    let needed = [&config.base_url, &config.client_id, &config.client_secret];
    if needed.iter().any(|setting| setting.is_empty()) {
        bail!("auth_base_url, auth_client_id and auth_client_secret are required");
    }
    let http = cyberarche_providers::client(READ_TIMEOUT).map_err(failure)?;
    let credentials = ClientCredentials::new(config, http.clone()).map_err(failure)?;
    let limits = RelationshipLimits::default();
    let relationships = PylorosRelationships::new(config, http, Arc::new(credentials), limits);
    Ok(AccessSetup {
        relationships: Arc::new(relationships.map_err(failure)?),
    })
}
