use async_trait::async_trait;
use cyberarche_application::memory::MemoryRelationships;
use cyberarche_application::ports::relationships::{
    Check, Decision, RelationshipBatch, RelationshipError, RelationshipResult, Relationships,
};
use cyberarche_application::use_cases::access_setup::{AccessSetup, access_model};
use cyberarche_domain::ids::UserId;
use cyberarche_domain::relationship_model::{Proof, RelationshipModel};
use cyberarche_domain::relationships::{ObjectRef, ObjectType, Permission, Relationship};
use std::collections::BTreeSet;
use std::sync::Arc;

/// Without anything about highlighting.
fn older_model() -> RelationshipModel {
    let mut model = access_model().clone();
    for definition in model.types.values_mut() {
        definition.relations.remove("annotator");
        definition.permissions.remove("annotate");
        for proofs in definition.permissions.values_mut() {
            proofs.retain(|proof| *proof != annotator());
        }
    }
    model
}

fn annotator() -> Proof {
    let relation = "annotator".to_owned();
    Proof::Direct { relation }
}

fn setup(relationships: &Arc<MemoryRelationships>) -> AccessSetup {
    AccessSetup {
        relationships: relationships.clone(),
    }
}

#[tokio::test]
async fn the_check_reports_a_missing_model_and_does_not_install_it() {
    let relationships = Arc::new(MemoryRelationships::default());
    let problems = setup(&relationships).check().await;
    assert_eq!(problems, ["no relationship model is installed"]);
    assert_eq!(relationships.read_model().await, Ok(None));
}

#[tokio::test]
async fn the_check_reports_a_different_model_and_does_not_change_it() {
    let relationships = Arc::new(MemoryRelationships::default());
    let older = older_model();
    relationships.write_model(&older).await.unwrap();
    let problems = setup(&relationships).check().await;
    let named = |text: &str| problems.iter().any(|problem| problem == text);
    assert!(named("folder: permission annotate is not installed"));
    assert!(named("document: relation annotator is not installed"));
    assert_eq!(relationships.read_model().await, Ok(Some(older)));
}

#[tokio::test]
async fn the_model_can_be_installed_again() {
    let relationships = Arc::new(MemoryRelationships::default());
    for _ in 0..2 {
        assert_eq!(setup(&relationships).install().await, [""; 0]);
        assert_eq!(setup(&relationships).check().await, [""; 0]);
    }
}

/// A client without any permission for relationships.
struct NotPermitted;

fn refused<T>(scope: &str) -> RelationshipResult<T> {
    Err(RelationshipError::NotPermitted(format!("{scope} required")))
}

#[async_trait]
impl Relationships for NotPermitted {
    async fn write(&self, _: &RelationshipBatch) -> RelationshipResult<()> {
        refused("rebac:manage")
    }

    async fn check_bulk(&self, _: &UserId, _: &[Check]) -> RelationshipResult<Vec<Decision>> {
        refused("rebac:check")
    }

    async fn of_object(&self, _: &ObjectRef) -> RelationshipResult<BTreeSet<Relationship>> {
        refused("rebac:read")
    }

    async fn read_model(&self) -> RelationshipResult<Option<RelationshipModel>> {
        refused("rebac:read")
    }

    async fn write_model(&self, _: &RelationshipModel) -> RelationshipResult<()> {
        refused("rebac:manage")
    }

    async fn missing_scopes(&self) -> RelationshipResult<Vec<&'static str>> {
        Ok(vec!["rebac:manage", "rebac:read"])
    }
}

#[tokio::test]
async fn missing_permissions_are_named() {
    let setup = AccessSetup {
        relationships: Arc::new(NotPermitted),
    };
    let problems = setup.check().await;
    assert_eq!(
        problems[..2],
        [
            "the service client lacks the permission rebac:manage",
            "the service client lacks the permission rebac:read",
        ]
    );
    let problems = setup.install().await;
    assert!(problems[0].contains("rebac:manage"), "{problems:?}");
}

/// Beyond what a check may look at there is no answer, unless a proof comes first.
#[tokio::test]
async fn a_check_ends_without_an_answer_when_it_is_too_much_work() {
    let relationships = MemoryRelationships::default();
    relationships.write_model(access_model()).await.unwrap();
    let document = ObjectRef::new(ObjectType::Document, "d");
    let folder = |number| ObjectRef::new(ObjectType::Folder, format!("{number:04}"));
    let ana = UserId::from("ana");
    let numbers: Vec<_> = (0..1_100).collect();
    for numbers in numbers.chunks(100) {
        let writes = numbers
            .iter()
            .map(|number| Relationship::parent(document.clone(), folder(*number)));
        let batch = RelationshipBatch {
            writes: writes.collect(),
            ..RelationshipBatch::default()
        };
        relationships.write(&batch).await.unwrap();
    }
    let check = Check {
        object: document.clone(),
        permission: Permission::Manage,
    };
    let decision = relationships.check(&ana, &check).await;
    assert_eq!(decision, Ok(Decision::NoAnswer));
    let grant = Relationship::role(document, Permission::Manage.role(), &ana);
    let batch = RelationshipBatch {
        writes: vec![grant],
        ..RelationshipBatch::default()
    };
    relationships.write(&batch).await.unwrap();
    let decision = relationships.check(&ana, &check).await;
    assert_eq!(decision, Ok(Decision::Allowed));
}
