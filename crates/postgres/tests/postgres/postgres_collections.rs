use crate::support::*;
use cyberarche_application::ports::collections::{CollectionRepository, ReminderStateRepository};
use cyberarche_domain::collections::{
    Collection, Filter, PropertyDef, PropertyType, Sort, View, ViewKind,
};
use cyberarche_postgres::{PostgresCollections, PostgresReminderState};
use serde_json::{Value, json};

fn property(id: &str, name: &str, kind: PropertyType) -> PropertyDef {
    PropertyDef::new(id, name, kind)
}

fn tasks() -> Collection {
    let mut status = property("p-1", "Status", PropertyType::Select);
    status.options = vec!["todo".into(), "done".into()];
    let mut view = View::new("v-1", "Table", ViewKind::Table);
    view.filters = vec![Filter {
        property_id: "p-1".into(),
        op: "eq".into(),
        value: json!("todo"),
    }];
    view.sorts = vec![Sort {
        property_id: "__title__".into(),
        direction: "desc".into(),
    }];
    view.group_by = Some("p-1".into());
    Collection {
        properties: vec![status],
        views: vec![view],
        ..collection("col-1", "Tasks")
    }
}

async fn collections() -> Option<(TestDatabase, PostgresCollections)> {
    let db = TestDatabase::seeded().await?;
    let repository = PostgresCollections(db.clone());
    Some((db, repository))
}

async fn stored(db: &TestDatabase, sql: &'static str) -> Value {
    serde_json::from_str(&db.text(sql).await).unwrap()
}

/// Stores the collection and reads it back.
async fn round_trip(properties: Vec<PropertyDef>) {
    let Some((_db, repository)) = collections().await else {
        return;
    };
    let collection = Collection {
        properties,
        ..tasks()
    };
    repository.add(&collection).await.unwrap();
    let found = repository.get(&acme(), &"col-1".into()).await.unwrap();
    assert_eq!(found, Some(collection));
}

/// The property as read from a row of an earlier version.
async fn read_legacy(kind: &str) -> Option<PropertyDef> {
    let (db, repository) = collections().await?;
    repository.add(&tasks()).await.unwrap();
    let legacy = json!([{"id": "p-9", "name": "Old", "type": kind, "options": []}]);
    db.sql(&format!("UPDATE collections SET properties = '{legacy}'"))
        .await;
    let found = repository.get(&acme(), &"col-1".into()).await.unwrap();
    found.unwrap().properties.pop()
}

#[tokio::test]
async fn add_serializes_schema_and_views_to_jsonb() {
    let Some((db, repository)) = collections().await else {
        return;
    };
    repository.add(&tasks()).await.unwrap();
    let properties = stored(&db, "SELECT properties::text FROM collections").await;
    let expected = json!([{
        "id": "p-1", "name": "Status", "type": "select", "options": ["todo", "done"],
        "formula": "", "relation_collection_id": "", "rollup_relation_property_id": "",
        "rollup_target_property_id": "", "rollup_function": "", "reminder_minutes": -1,
    }]);
    assert_eq!(properties, expected);
    let views = stored(&db, "SELECT views::text FROM collections").await;
    let expected = json!([{
        "id": "v-1", "name": "Table", "kind": "table",
        "filters": [{"property_id": "p-1", "op": "eq", "value": "todo"}],
        "sorts": [{"property_id": "__title__", "direction": "desc"}],
        "group_by": "p-1", "date_by": null,
    }]);
    assert_eq!(views, expected);
}

#[tokio::test]
async fn get_maps_row_and_scopes_by_tenant() {
    let Some((_db, repository)) = collections().await else {
        return;
    };
    repository.add(&tasks()).await.unwrap();
    let id = "col-1".into();
    assert_eq!(repository.get(&acme(), &id).await.unwrap(), Some(tasks()));
    assert_eq!(repository.get(&globex(), &id).await.unwrap(), None);
}

#[tokio::test]
async fn get_returns_none_when_missing() {
    let Some((_db, repository)) = collections().await else {
        return;
    };
    assert_eq!(repository.get(&acme(), &"nope".into()).await.unwrap(), None);
}

#[tokio::test]
async fn get_handles_dict_jsonb_from_driver() {
    let Some((db, repository)) = collections().await else {
        return;
    };
    repository.add(&tasks()).await.unwrap();
    for empty in ["[]", "null"] {
        db.sql(&format!(
            "UPDATE collections SET properties = '{empty}', views = '{empty}'"
        ))
        .await;
        let found = repository.get(&acme(), &"col-1".into()).await.unwrap();
        assert_eq!(found, Some(collection("col-1", "Tasks")));
    }
}

#[tokio::test]
async fn list_in_workspace_maps_rows() {
    let Some((_db, repository)) = collections().await else {
        return;
    };
    let mut second = collection("col-2", "Two");
    second.created_at = minutes_later(1);
    for collection in [&second, &tasks()] {
        repository.add(collection).await.unwrap();
    }
    let listed = repository
        .list_in_workspace(&acme(), &ws_1())
        .await
        .unwrap();
    assert_eq!(listed, [tasks(), second]);
}

#[tokio::test]
async fn update_binds_name_and_jsonb_columns() {
    let Some((_db, repository)) = collections().await else {
        return;
    };
    repository.add(&collection("col-1", "Empty")).await.unwrap();
    let changed = Collection {
        name: "Renamed".into(),
        ..tasks()
    };
    repository.update(&changed).await.unwrap();
    assert_eq!(
        repository.get(&acme(), &"col-1".into()).await.unwrap(),
        Some(changed)
    );
}

#[tokio::test]
async fn formula_property_round_trips_through_jsonb() {
    let mut formula = property("p-2", "Total", PropertyType::Formula);
    formula.formula = r#"prop("Price") * prop("Qty")"#.into();
    round_trip(vec![formula]).await;
}

#[tokio::test]
async fn property_without_formula_key_defaults_to_empty() {
    let Some(property) = read_legacy("text").await else {
        return;
    };
    assert_eq!(property.formula, "");
}

#[tokio::test]
async fn relation_and_rollup_properties_round_trip_through_jsonb() {
    let mut relation = property("p-rel", "Tasks", PropertyType::Relation);
    relation.relation_collection_id = "col-tasks".into();
    let mut rollup = property("p-roll", "Task count", PropertyType::Rollup);
    rollup.rollup_relation_property_id = "p-rel".into();
    rollup.rollup_target_property_id = "__title__".into();
    rollup.rollup_function = "count".into();
    round_trip(vec![relation, rollup]).await;
}

#[tokio::test]
async fn relation_rollup_keys_default_to_empty_when_absent() {
    let Some(read) = read_legacy("text").await else {
        return;
    };
    assert_eq!(read, property("p-9", "Old", PropertyType::Text));
}

#[tokio::test]
async fn date_reminder_minutes_round_trips_through_jsonb() {
    let mut due = property("p-due", "Due", PropertyType::Date);
    due.reminder_minutes = 1440;
    round_trip(vec![due]).await;
}

#[tokio::test]
async fn reminder_minutes_defaults_to_negative_one_when_absent() {
    let Some(property) = read_legacy("date").await else {
        return;
    };
    assert_eq!(property.reminder_minutes, -1);
}

#[tokio::test]
async fn list_all_fetches_every_collection_cross_tenant() {
    let Some((_db, repository)) = collections().await else {
        return;
    };
    let mut foreign = collection("col-2", "Theirs");
    foreign.tenant_id = globex();
    foreign.created_at = minutes_later(1);
    for collection in [&foreign, &tasks()] {
        repository.add(collection).await.unwrap();
    }
    assert_eq!(repository.list_all().await.unwrap(), [tasks(), foreign]);
}

#[tokio::test]
async fn delete_scopes_by_tenant() {
    let Some((_db, repository)) = collections().await else {
        return;
    };
    repository.add(&tasks()).await.unwrap();
    let id = "col-1".into();
    repository.delete(&globex(), &id).await.unwrap();
    assert!(repository.get(&acme(), &id).await.unwrap().is_some());
    repository.delete(&acme(), &id).await.unwrap();
    assert!(repository.get(&acme(), &id).await.unwrap().is_none());
}

#[tokio::test]
async fn a_new_date_arms_the_reminder_again() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let reminders = PostgresReminderState(db.clone());
    let document = "d-1".into();
    let reminded = async |value: &str| {
        let reminded = reminders.was_reminded(&document, "p-due", value).await;
        reminded.unwrap()
    };
    assert!(!reminded("2026-01-01").await);
    for value in ["2026-01-01", "2026-01-02"] {
        reminders
            .mark_reminded(&document, "p-due", value)
            .await
            .unwrap();
        assert!(reminded(value).await);
    }
    assert!(!reminded("2026-01-01").await);
}
