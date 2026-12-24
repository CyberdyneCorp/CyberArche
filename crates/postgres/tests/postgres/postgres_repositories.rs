use crate::support::*;
use cyberarche_application::ports::collections::CollectionRepository;
use cyberarche_application::ports::repositories::*;
use cyberarche_domain::DomainError;
use cyberarche_domain::documents::Document;
use cyberarche_domain::memberships::{DocumentGrant, Role, WorkspaceMembership};
use cyberarche_domain::snapshots::Snapshot;
use cyberarche_postgres::*;
use serde_json::{Value, json};

fn ids(documents: &[Document]) -> Vec<&str> {
    documents
        .iter()
        .map(|document| document.id.as_str())
        .collect()
}

fn object(value: Value) -> serde_json::Map<String, Value> {
    value.as_object().unwrap().clone()
}

// Workspaces

#[tokio::test]
async fn workspace_add_binds_every_column() {
    let Some(db) = TestDatabase::create().await else {
        return;
    };
    let repository = PostgresWorkspaces(db.clone());
    repository.add(&workspace("ws-1")).await.unwrap();
    let stored = "SELECT concat_ws('|', id, tenant_id, name, created_by, rag_project_slug,
                      extract(epoch FROM created_at)::bigint) FROM workspaces";
    assert_eq!(
        db.text(stored).await,
        "ws-1|acme|WS|alice|slug-1|1767225600"
    );
}

#[tokio::test]
async fn workspace_get_maps_row_and_scopes_by_tenant() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresWorkspaces(db.clone());
    let found = repository.get(&acme(), &ws_1()).await.unwrap();
    assert_eq!(found, Some(workspace("ws-1")));
    assert_eq!(repository.get(&globex(), &ws_1()).await.unwrap(), None);
}

#[tokio::test]
async fn workspace_get_returns_none_when_missing() {
    let Some(db) = TestDatabase::create().await else {
        return;
    };
    let found = PostgresWorkspaces(db.clone())
        .get(&acme(), &"nope".into())
        .await;
    assert_eq!(found.unwrap(), None);
}

#[tokio::test]
async fn workspace_list_for_tenant_maps_rows() {
    let Some(db) = TestDatabase::create().await else {
        return;
    };
    let repository = PostgresWorkspaces(db.clone());
    let mut second = workspace("ws-2");
    second.created_at = minutes_later(1);
    let mut first = workspace("ws-1");
    first.rag_project_slug = None;
    let mut foreign = workspace("ws-3");
    foreign.tenant_id = globex();
    for workspace in [&second, &first, &foreign] {
        repository.add(workspace).await.unwrap();
    }
    let listed = repository.list_for_tenant(&acme()).await.unwrap();
    assert_eq!(listed, [first, second]);
}

#[tokio::test]
async fn workspace_update_binds_name_and_slug() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresWorkspaces(db.clone());
    let mut renamed = workspace("ws-1");
    renamed.name = "Renamed".into();
    renamed.rag_project_slug = Some("slug-2".into());
    repository.update(&renamed).await.unwrap();
    assert_eq!(
        repository.get(&acme(), &ws_1()).await.unwrap(),
        Some(renamed)
    );
}

// Documents

/// A document with a value in every column.
fn full_document(id: &str) -> Document {
    Document {
        parent_id: Some("p-1".into()),
        position: 3,
        updated_at: minutes_later(5),
        trashed: true,
        trashed_from_parent_id: Some("p-1".into()),
        teamspace_id: Some("ts-1".into()),
        folder_id: Some("f-1".into()),
        collection_id: Some("col-1".into()),
        properties: object(json!({"p": 1, "tags": ["a", "b"], "none": null})),
        ..document(id)
    }
}

async fn database_with_places() -> Option<TestDatabase> {
    let db = TestDatabase::seeded().await?;
    db.add_places().await;
    let collections = PostgresCollections(db.clone());
    collections
        .add(&collection("col-1", "Tasks"))
        .await
        .unwrap();
    Some(db)
}

#[tokio::test]
async fn document_add_binds_all_columns() {
    let Some(db) = database_with_places().await else {
        return;
    };
    db.add_document(&full_document("d-9")).await;
    let stored = "SELECT concat_ws('|', id, workspace_id, tenant_id, title, parent_id, position,
                      created_by, trashed, trashed_from_parent_id, teamspace_id, folder_id,
                      collection_id, properties->>'p', jsonb_typeof(properties))
                  FROM documents WHERE id = 'd-9'";
    let expected = "d-9|ws-1|acme|Doc|p-1|3|alice|t|p-1|ts-1|f-1|col-1|1|object";
    assert_eq!(db.text(stored).await, expected);
}

#[tokio::test]
async fn document_get_maps_optional_columns_when_null() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    let found = repository.get(&acme(), &"d-1".into()).await.unwrap();
    assert_eq!(found, Some(document("d-1")));
    assert_eq!(
        repository.get(&globex(), &"d-1".into()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn document_get_maps_optional_columns_when_set() {
    let Some(db) = database_with_places().await else {
        return;
    };
    db.add_document(&full_document("d-9")).await;
    let found = PostgresDocuments(db.clone())
        .get(&acme(), &"d-9".into())
        .await;
    assert_eq!(found.unwrap(), Some(full_document("d-9")));
}

#[tokio::test]
async fn document_get_returns_none_when_missing() {
    let Some(db) = TestDatabase::create().await else {
        return;
    };
    let found = PostgresDocuments(db.clone())
        .get(&acme(), &"nope".into())
        .await;
    assert_eq!(found.unwrap(), None);
}

#[tokio::test]
async fn document_get_many_returns_known_documents_of_the_tenant() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    let wanted = ["d-1".into(), "nope".into(), "d-2".into()];
    let mut found = repository.get_many(&acme(), &wanted).await.unwrap();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(ids(&found), ["d-1", "d-2"]);
    assert!(
        repository
            .get_many(&globex(), &wanted)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(repository.get_many(&acme(), &[]).await.unwrap().is_empty());
}

#[tokio::test]
async fn document_get_any_tenant_maps_row_without_tenant_filter() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let foreign = Document {
        tenant_id: globex(),
        ..document("d-9")
    };
    db.add_document(&foreign).await;
    let found = PostgresDocuments(db.clone())
        .get_any_tenant(&"d-9".into())
        .await;
    assert_eq!(found.unwrap(), Some(foreign));
}

#[tokio::test]
async fn document_get_any_tenant_returns_none_when_missing() {
    let Some(db) = TestDatabase::create().await else {
        return;
    };
    let found = PostgresDocuments(db.clone())
        .get_any_tenant(&"nope".into())
        .await;
    assert_eq!(found.unwrap(), None);
}

#[tokio::test]
async fn document_children_defaults_to_excluding_trashed() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    let trashed = document("d-2").trash(now());
    repository.update(&trashed).await.unwrap();
    let nested = Document {
        parent_id: Some("d-1".into()),
        ..document("c-1")
    };
    db.add_document(&nested).await;

    let roots = repository.children(&acme(), &ws_1(), None).await.unwrap();
    assert_eq!(ids(&roots), ["d-1"]);
    let nested = repository
        .children(&acme(), &ws_1(), Some(&"d-1".into()))
        .await;
    assert_eq!(ids(&nested.unwrap()), ["c-1"]);
}

#[tokio::test]
async fn document_list_trashed_scopes_by_tenant_and_workspace() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    for (id, minutes) in [("d-1", 1), ("d-2", 2)] {
        let trashed = document(id).trash(minutes_later(minutes));
        repository.update(&trashed).await.unwrap();
    }
    let trashed = repository.list_trashed(&acme(), &ws_1()).await.unwrap();
    assert_eq!(ids(&trashed), ["d-2", "d-1"]);
    assert!(
        repository
            .list_trashed(&globex(), &ws_1())
            .await
            .unwrap()
            .is_empty()
    );
    let elsewhere = repository.list_trashed(&acme(), &"ws-2".into()).await;
    assert!(elsewhere.unwrap().is_empty());
}

#[tokio::test]
async fn document_list_in_workspace_maps_rows() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    for (id, title) in [("d-1", "beta"), ("d-2", "Alpha")] {
        let titled = Document {
            title: title.into(),
            ..document(id)
        };
        repository.update(&titled).await.unwrap();
    }
    let listed = repository
        .list_in_workspace(&acme(), &ws_1())
        .await
        .unwrap();
    assert_eq!(ids(&listed), ["d-2", "d-1"]);
}

#[tokio::test]
async fn document_list_for_teamspace_binds_teamspace_id() {
    let Some(db) = database_with_places().await else {
        return;
    };
    let inside = Document {
        teamspace_id: Some("ts-1".into()),
        ..document("d-9")
    };
    db.add_document(&inside).await;
    let listed = PostgresDocuments(db.clone())
        .list_for_teamspace(&acme(), &"ts-1".into())
        .await;
    assert_eq!(listed.unwrap(), [inside]);
}

#[tokio::test]
async fn document_list_for_folder_binds_folder_id() {
    let Some(db) = database_with_places().await else {
        return;
    };
    let inside = Document {
        folder_id: Some("f-1".into()),
        ..document("d-9")
    };
    db.add_document(&inside).await;
    let listed = PostgresDocuments(db.clone())
        .list_for_folder(&acme(), &"f-1".into())
        .await;
    assert_eq!(listed.unwrap(), [inside]);
}

#[tokio::test]
async fn document_update_binds_the_mutable_columns() {
    let Some(db) = database_with_places().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    let changed = Document {
        title: "Renamed".into(),
        ..full_document("d-1")
    };
    repository.update(&changed).await.unwrap();
    let found = repository.get(&acme(), &"d-1".into()).await.unwrap();
    assert_eq!(found, Some(changed));
}

async fn database_with_plans(count: usize) -> Option<TestDatabase> {
    let db = TestDatabase::seeded().await?;
    for number in 0..count {
        let title = format!("Alpha PLAN {number:02}");
        let id = format!("plan-{number}");
        db.add_document(&Document {
            title,
            ..document(&id)
        })
        .await;
    }
    Some(db)
}

/// The default limit of 20 belongs to the search use case.
#[tokio::test]
async fn document_search_by_title_uses_default_limit() {
    let Some(db) = database_with_plans(2).await else {
        return;
    };
    let found = PostgresDocuments(db.clone())
        .search_by_title(&acme(), "plan", 0, 20)
        .await;
    let found = found.unwrap();
    let titles: Vec<&str> = found
        .iter()
        .map(|document| document.title.as_str())
        .collect();
    assert_eq!(titles, ["Alpha PLAN 00", "Alpha PLAN 01"]);
}

#[tokio::test]
async fn document_search_by_title_honors_custom_limit() {
    let Some(db) = database_with_plans(7).await else {
        return;
    };
    let found = PostgresDocuments(db.clone())
        .search_by_title(&acme(), "plan", 0, 5)
        .await;
    assert_eq!(found.unwrap().len(), 5);
}

#[tokio::test]
async fn document_update_many_updates_each_inside_one_transaction() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    let moved = |id: &str, position| Document {
        position,
        ..document(id)
    };
    repository
        .update_many(&[moved("d-1", 4), moved("d-2", 5)])
        .await
        .unwrap();
    let position = async |id: &str| {
        let found = repository.get(&acme(), &id.into()).await.unwrap();
        found.unwrap().position
    };
    assert_eq!((position("d-1").await, position("d-2").await), (4, 5));

    let orphan = Document {
        parent_id: Some("nope".into()),
        ..document("d-2")
    };
    let failed = repository.update_many(&[moved("d-1", 9), orphan]).await;
    assert!(failed.is_err());
    assert_eq!(position("d-1").await, 4, "the first update is rolled back");
}

#[tokio::test]
async fn document_purge_deletes_root_and_reports_the_subtree() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    for (id, parent) in [("c-1", "d-1"), ("c-2", "c-1")] {
        let child = Document {
            parent_id: Some(parent.into()),
            ..document(id)
        };
        db.add_document(&child).await;
    }
    let purged = repository.purge(&acme(), &"d-1".into()).await.unwrap();
    assert_eq!(purged, ["d-1".into(), "c-1".into(), "c-2".into()]);
    let left = repository
        .list_in_workspace(&acme(), &ws_1())
        .await
        .unwrap();
    assert_eq!(ids(&left), ["d-2"]);
}

#[tokio::test]
async fn document_purge_of_missing_document_is_a_noop() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresDocuments(db.clone());
    assert!(
        repository
            .purge(&acme(), &"gone".into())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        repository
            .purge(&globex(), &"d-1".into())
            .await
            .unwrap()
            .is_empty()
    );
    let left = repository
        .list_in_workspace(&acme(), &ws_1())
        .await
        .unwrap();
    assert_eq!(left.len(), 2);
}

// Snapshots

fn snapshot(id: &str, seq: i64) -> Snapshot {
    Snapshot {
        id: id.into(),
        document_id: "d-1".into(),
        seq,
        content: object(json!({"blocks": [{"id": "b1"}]})),
        state_vector: vec![1, 2, 255],
        created_at: now(),
        restored_from: None,
        created_by: None,
        label: None,
    }
}

/// With the snapshots "s-1" and "s-2" of "d-1".
async fn snapshots() -> Option<(TestDatabase, PostgresSnapshots)> {
    let db = TestDatabase::seeded().await?;
    let repository = PostgresSnapshots(db.clone());
    for (id, seq) in [("s-2", 2), ("s-1", 1)] {
        repository.add(&snapshot(id, seq)).await.unwrap();
    }
    Some((db, repository))
}

fn full_snapshot() -> Snapshot {
    Snapshot {
        restored_from: Some("s-1".into()),
        created_by: Some(alice()),
        label: Some("Milestone".into()),
        ..snapshot("s-3", 3)
    }
}

#[tokio::test]
async fn snapshot_add_serializes_content_to_json() {
    let Some((db, repository)) = snapshots().await else {
        return;
    };
    repository.add(&full_snapshot()).await.unwrap();
    let stored = "SELECT concat_ws('|', document_id, seq, content->'blocks'->0->>'id',
                      encode(state_vector, 'hex'), restored_from, created_by, label)
                  FROM snapshots WHERE id = 's-3'";
    assert_eq!(db.text(stored).await, "d-1|3|b1|0102ff|s-1|alice|Milestone");
}

#[tokio::test]
async fn snapshot_set_label_updates_and_maps_the_row() {
    let Some((_db, repository)) = snapshots().await else {
        return;
    };
    let (document, id) = ("d-1".into(), "s-1".into());
    let updated = repository
        .set_label(&document, &id, Some("Reviewed"))
        .await
        .unwrap();
    assert_eq!(updated.label.as_deref(), Some("Reviewed"));
    assert_eq!(repository.get(&document, &id).await.unwrap(), Some(updated));
    let cleared = repository.set_label(&document, &id, None).await.unwrap();
    assert_eq!(cleared, snapshot("s-1", 1));
}

#[tokio::test]
async fn snapshot_set_label_raises_when_missing() {
    let Some((_db, repository)) = snapshots().await else {
        return;
    };
    for (document, id) in [("d-1", "nope"), ("d-2", "s-1")] {
        let failed = repository
            .set_label(&document.into(), &id.into(), Some("x"))
            .await;
        let failed = failed.unwrap_err();
        assert!(matches!(failed.domain(), Some(DomainError::NotFound(_))));
    }
}

#[tokio::test]
async fn snapshot_get_maps_row_with_optional_columns_set() {
    let Some((_db, repository)) = snapshots().await else {
        return;
    };
    repository.add(&full_snapshot()).await.unwrap();
    let found = repository.get(&"d-1".into(), &"s-3".into()).await.unwrap();
    assert_eq!(found, Some(full_snapshot()));
}

#[tokio::test]
async fn snapshot_get_returns_none_when_missing() {
    let Some((_db, repository)) = snapshots().await else {
        return;
    };
    assert_eq!(
        repository.get(&"d-1".into(), &"nope".into()).await.unwrap(),
        None
    );
    assert_eq!(
        repository.get(&"d-2".into(), &"s-1".into()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn snapshot_list_for_document_maps_rows() {
    let Some((_db, repository)) = snapshots().await else {
        return;
    };
    let listed = repository.list_for_document(&"d-1".into()).await.unwrap();
    assert_eq!(listed, [snapshot("s-1", 1), snapshot("s-2", 2)]);
}

#[tokio::test]
async fn snapshot_latest_maps_the_row() {
    let Some((_db, repository)) = snapshots().await else {
        return;
    };
    let latest = repository.latest(&"d-1".into()).await.unwrap();
    assert_eq!(latest, Some(snapshot("s-2", 2)));
}

#[tokio::test]
async fn snapshot_latest_returns_none_without_snapshots() {
    let Some((_db, repository)) = snapshots().await else {
        return;
    };
    assert_eq!(repository.latest(&"d-2".into()).await.unwrap(), None);
}

// Memberships and grants

fn member(user: &str, role: Role, minutes: i64) -> WorkspaceMembership {
    WorkspaceMembership {
        workspace_id: ws_1(),
        user_id: user.into(),
        role,
        granted_at: minutes_later(minutes),
    }
}

fn grant(document: &str, role: Role, minutes: i64) -> DocumentGrant {
    DocumentGrant {
        document_id: document.into(),
        user_id: carol(),
        role,
        granted_at: minutes_later(minutes),
    }
}

async fn memberships() -> Option<(TestDatabase, PostgresMemberships)> {
    let db = TestDatabase::seeded().await?;
    let repository = PostgresMemberships(db.clone());
    Some((db, repository))
}

#[tokio::test]
async fn add_workspace_member_upserts_with_role_value() {
    let Some((db, repository)) = memberships().await else {
        return;
    };
    for role in [Role::Viewer, Role::Editor] {
        repository
            .add_workspace_member(&member("bob", role, 0))
            .await
            .unwrap();
    }
    let stored = "SELECT string_agg(user_id || '=' || role, ',') FROM workspace_memberships";
    assert_eq!(db.text(stored).await, "bob=editor");
}

#[tokio::test]
async fn workspace_role_maps_the_row() {
    let Some((_db, repository)) = memberships().await else {
        return;
    };
    for role in [
        Role::Viewer,
        Role::Commenter,
        Role::Annotator,
        Role::Editor,
        Role::Owner,
    ] {
        repository
            .add_workspace_member(&member("bob", role, 1))
            .await
            .unwrap();
        let found = repository.workspace_role(&ws_1(), &bob()).await.unwrap();
        assert_eq!(found, Some(member("bob", role, 1)));
    }
}

#[tokio::test]
async fn workspace_role_returns_none_for_non_members() {
    let Some((_db, repository)) = memberships().await else {
        return;
    };
    assert_eq!(
        repository.workspace_role(&ws_1(), &carol()).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn list_workspace_members_maps_rows_oldest_grant_first() {
    let Some((_db, repository)) = memberships().await else {
        return;
    };
    let ordered = [
        member("zoe", Role::Owner, 0),
        member("alice", Role::Editor, 1),
        member("bob", Role::Viewer, 1),
    ];
    for membership in ordered.iter().rev() {
        repository.add_workspace_member(membership).await.unwrap();
    }
    assert_eq!(
        repository.list_workspace_members(&ws_1()).await.unwrap(),
        ordered
    );
}

#[tokio::test]
async fn remove_workspace_member_deletes_the_row() {
    let Some((_db, repository)) = memberships().await else {
        return;
    };
    for user in ["alice", "bob"] {
        repository
            .add_workspace_member(&member(user, Role::Editor, 0))
            .await
            .unwrap();
    }
    repository
        .remove_workspace_member(&ws_1(), &bob())
        .await
        .unwrap();
    let left = repository.list_workspace_members(&ws_1()).await.unwrap();
    assert_eq!(left, [member("alice", Role::Editor, 0)]);
}

#[tokio::test]
async fn add_document_grant_upserts_with_role_value() {
    let Some((db, repository)) = memberships().await else {
        return;
    };
    for role in [Role::Editor, Role::Viewer] {
        repository
            .add_document_grant(&grant("d-1", role, 0))
            .await
            .unwrap();
    }
    let stored = "SELECT string_agg(user_id || '=' || role, ',') FROM document_grants";
    assert_eq!(db.text(stored).await, "carol=viewer");
}

#[tokio::test]
async fn document_grant_maps_the_row() {
    let Some((_db, repository)) = memberships().await else {
        return;
    };
    let granted = grant("d-1", Role::Viewer, 3);
    repository.add_document_grant(&granted).await.unwrap();
    let found = repository
        .document_grant(&"d-1".into(), &carol())
        .await
        .unwrap();
    assert_eq!(found, Some(granted));
}

#[tokio::test]
async fn document_grant_returns_none_when_absent() {
    let Some((_db, repository)) = memberships().await else {
        return;
    };
    let found = repository.document_grant(&"d-1".into(), &bob()).await;
    assert_eq!(found.unwrap(), None);
}

#[tokio::test]
async fn document_grants_for_user_maps_rows() {
    let Some((_db, repository)) = memberships().await else {
        return;
    };
    let (old, new) = (grant("d-1", Role::Viewer, 0), grant("d-2", Role::Editor, 1));
    for granted in [&old, &new] {
        repository.add_document_grant(granted).await.unwrap();
    }
    let grants = repository.document_grants_for_user(&carol()).await.unwrap();
    assert_eq!(grants, [new, old]);
}
