//! CyberdyneAuth: token verification, service tokens, login, user directory and
//! policy decisions (auth-integration and org-directory specs).

mod claims;
mod directory;
mod gateway;
mod iam;
mod relationships;
mod service_tokens;
mod verifier;

use crate::http::Api;
use cyberarche_application::AppResult;
use reqwest::Client;

pub use directory::CyberdyneDirectory;
pub use gateway::CyberdyneGateway;
pub use iam::IamAuthorization;
pub use relationships::{PylorosRelationships, RelationshipLimits};
pub use service_tokens::{ClientCredentials, SharedCredentials, StaticToken};
pub use verifier::JwksTokenVerifier;

#[derive(Clone)]
pub struct AuthConfig {
    pub base_url: String,
    pub client_id: String,
    pub client_secret: String,
    /// The `aud` claim tokens must have, if any.
    pub audience: Option<String>,
    /// The `iss` claim tokens must have, if any.
    pub issuer: Option<String>,
    /// The claim with the organization, or a path to it such as `org.id`.
    pub tenant_claim: String,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            base_url: String::new(),
            client_id: String::new(),
            client_secret: String::new(),
            audience: None,
            issuer: None,
            tenant_claim: "org_id".to_owned(),
        }
    }
}

impl AuthConfig {
    fn api(&self, http: Client) -> AppResult<Api> {
        Api::new(http, &self.base_url)
    }
}
