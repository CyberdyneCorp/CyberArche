//! Installs the relationship model, or checks it, on behalf of an operator
//! (relationship-permissions spec).

use crate::ports::relationships::Relationships;
use cyberarche_domain::relationship_model::RelationshipModel;
use std::sync::{Arc, LazyLock};

static MODEL: LazyLock<RelationshipModel> = LazyLock::new(|| {
    let model = include_str!("../../../../deploy/pyloros/rebac-model.json");
    serde_json::from_str(model).expect("valid relationship model")
});

/// The model that this version of the service works with.
pub fn access_model() -> &'static RelationshipModel {
    &MODEL
}

pub struct AccessSetup {
    pub relationships: Arc<dyn Relationships>,
}

impl AccessSetup {
    /// Installs the model and checks the result. Returns what is wrong, as `check`.
    pub async fn install(&self) -> Vec<String> {
        match self.relationships.write_model(access_model()).await {
            Ok(()) => self.check().await,
            Err(error) => vec![format!("the model was not installed: {error}")],
        }
    }

    /// Everything that keeps the service from using relationships, one line each.
    /// It changes nothing.
    pub async fn check(&self) -> Vec<String> {
        let mut problems: Vec<String> = match self.relationships.missing_scopes().await {
            Ok(missing) => missing
                .into_iter()
                .map(|scope| format!("the service client lacks the permission {scope}"))
                .collect(),
            Err(error) => return vec![error.to_string()],
        };
        match self.relationships.read_model().await {
            Ok(Some(installed)) => problems.extend(access_model().differences(&installed)),
            Ok(None) => problems.push("no relationship model is installed".to_owned()),
            Err(error) => problems.push(error.to_string()),
        }
        problems
    }
}
