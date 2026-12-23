use crate::world::*;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::use_cases::collections::{PropertyChanges, ViewChanges};
use cyberarche_domain::collections::{
    Collection, Filter, PropertyDef, PropertyType, Sort, View, ViewKind,
};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::DocumentId;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::workspaces::Workspace;
use serde_json::{Value, json};

pub async fn collection(world: &World, workspace: &Workspace, name: &str) -> Collection {
    world
        .collections
        .create(&alice(), &workspace.id, name)
        .await
        .unwrap()
}

pub async fn add_property(
    world: &World,
    collection: &Collection,
    definition: PropertyDef,
) -> Collection {
    world
        .collections
        .add_property(&alice(), &collection.id, definition)
        .await
        .unwrap()
}

pub fn property(name: &str, kind: PropertyType) -> PropertyDef {
    PropertyDef::new("", name, kind)
}

pub fn select(name: &str, options: &[&str]) -> PropertyDef {
    let options = options.iter().map(|option| (*option).to_owned()).collect();
    PropertyDef {
        options,
        ..property(name, PropertyType::Select)
    }
}

pub fn property_id(collection: &Collection, name: &str) -> String {
    let found = collection
        .properties
        .iter()
        .find(|property| property.name == name);
    found.unwrap().id.clone()
}

pub async fn row(world: &World, collection: &Collection, title: &str) -> Document {
    world
        .collections
        .add_row(&alice(), &collection.id, title)
        .await
        .unwrap()
}

pub async fn set(world: &World, row: &Document, property: &str, value: Value) -> Document {
    world
        .collections
        .set_row_value(&alice(), &row.id, property, &value)
        .await
        .unwrap()
}

/// The rows of the collection's first view.
pub async fn rows(world: &World, collection: &Collection) -> Vec<Document> {
    let view = &collection.views[0].id;
    world
        .collections
        .query_view(&alice(), &collection.id, view)
        .await
        .unwrap()
        .rows
}

pub async fn change_view(world: &World, collection: &Collection, changes: ViewChanges) -> View {
    let view = &collection.views[0].id;
    world
        .collections
        .update_view(&alice(), &collection.id, view, changes)
        .await
        .unwrap()
}

pub fn filter(property: &str, op: &str, value: Value) -> Filter {
    Filter {
        property_id: property.to_owned(),
        op: op.to_owned(),
        value,
    }
}

pub fn sort(property: &str, direction: &str) -> Sort {
    Sort {
        property_id: property.to_owned(),
        direction: direction.to_owned(),
    }
}

/// A workspace with one empty collection.
async fn setup(world: &World) -> (Workspace, Collection) {
    let workspace = world.workspace("WS").await;
    let collection = collection(world, &workspace, "C").await;
    (workspace, collection)
}

/// Adds a Status select and a Score number, and returns their ids.
async fn bulk_setup(world: &World) -> (Workspace, Collection, String, String) {
    let (workspace, collection) = setup(world).await;
    add_property(world, &collection, select("Status", &["todo", "done"])).await;
    let score = property("Score", PropertyType::Number);
    let collection = add_property(world, &collection, score).await;
    let (status, score) = (
        property_id(&collection, "Status"),
        property_id(&collection, "Score"),
    );
    (workspace, collection, status, score)
}

async fn viewer_setup(world: &World) -> (Workspace, Collection) {
    let (workspace, collection) = setup(world).await;
    world.join(&workspace, &bob(), Role::Viewer).await;
    (workspace, collection)
}

fn row_ids(rows: &[&Document], extra: &[&str]) -> Vec<DocumentId> {
    let rows = rows.iter().map(|row| row.id.clone());
    rows.chain(extra.iter().map(|id| (*id).into())).collect()
}

#[tokio::test]
async fn create_collection_has_a_default_table_view() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let collection = collection(&world, &workspace, "Tasks").await;
    assert_eq!(collection.name, "Tasks");
    assert_eq!(collection.views.len(), 1);
    assert_eq!(collection.views[0].kind, ViewKind::Table);
    assert!(collection.properties.is_empty());
}

#[tokio::test]
async fn schema_edit_add_update_remove_property() {
    let world = World::default();
    let (_, col) = setup(&world).await;
    let col = add_property(&world, &col, select("Status", &["todo", "done"])).await;
    let id = col.properties[0].id.clone();
    assert_eq!(col.properties[0].options, ["todo", "done"]);

    let changes = PropertyChanges {
        name: Some("State".to_owned()),
        options: Some(vec!["todo".to_owned(), "done".to_owned(), "wip".to_owned()]),
        ..PropertyChanges::default()
    };
    let cases = &world.collections;
    let col = cases
        .update_property(&alice(), &col.id, &id, changes)
        .await
        .unwrap();
    assert_eq!(col.properties[0].name, "State");
    assert_eq!(col.properties[0].options, ["todo", "done", "wip"]);

    let col = cases.remove_property(&alice(), &col.id, &id).await.unwrap();
    assert!(col.properties.is_empty());
    assert_fails!(
        cases.remove_property(&alice(), &col.id, &id).await,
        NotFound
    );
}

#[tokio::test]
async fn view_crud_cannot_delete_last_view() {
    let world = World::default();
    let (_, col) = setup(&world).await;
    let cases = &world.collections;
    let board = cases
        .create_view(&alice(), &col.id, "Board", ViewKind::Board)
        .await
        .unwrap();
    let changes = ViewChanges {
        name: Some("My Board".to_owned()),
        group_by: Some(Some("p-1".to_owned())),
        ..ViewChanges::default()
    };
    let updated = cases
        .update_view(&alice(), &col.id, &board.id, changes)
        .await
        .unwrap();
    assert_eq!(
        (updated.name.as_str(), updated.group_by.as_deref()),
        ("My Board", Some("p-1"))
    );
    let cleared = ViewChanges {
        group_by: Some(None),
        ..ViewChanges::default()
    };
    let updated = cases
        .update_view(&alice(), &col.id, &board.id, cleared)
        .await
        .unwrap();
    assert_eq!(
        (updated.name.as_str(), updated.group_by),
        ("My Board", None)
    );

    cases
        .delete_view(&alice(), &col.id, &board.id)
        .await
        .unwrap();
    let last = cases.delete_view(&alice(), &col.id, &col.views[0].id).await;
    assert_fails!(last, ValidationFailed);
}

#[tokio::test]
async fn add_row_creates_an_openable_document() {
    let world = World::default();
    let (_, col) = setup(&world).await;
    let row = row(&world, &col, "First").await;
    assert_eq!(
        (row.collection_id.as_ref(), row.title.as_str()),
        (Some(&col.id), "First")
    );
    assert_eq!(world.documents.get(&alice(), &row.id).await.unwrap(), row);
}

#[tokio::test]
async fn set_row_value_validates_and_coerces() {
    let world = World::default();
    let (_, col, status, score) = bulk_setup(&world).await;
    let col = add_property(&world, &col, property("Done", PropertyType::Checkbox)).await;
    let done = property_id(&col, "Done");
    let row = row(&world, &col, "").await;

    for (id, value, stored) in [
        (&done, json!("yes"), json!(true)),
        (&done, json!(null), json!(false)),
        (&score, json!("42"), json!(42)),
        (&score, json!(2.5), json!(2.5)),
        (&score, json!(""), json!(null)),
        (&status, json!("todo"), json!("todo")),
    ] {
        assert_eq!(
            set(&world, &row, id, value).await.properties[id.as_str()],
            stored
        );
    }
    for (id, value) in [
        (status.as_str(), "nope"),
        (score.as_str(), "abc"),
        (score.as_str(), "nan"),
        ("ghost", "x"),
    ] {
        let result = world
            .collections
            .set_row_value(&alice(), &row.id, id, &json!(value))
            .await;
        assert_fails!(result, ValidationFailed);
    }
}

#[tokio::test]
async fn multi_select_requires_allowed_options() {
    let world = World::default();
    let (_, col) = setup(&world).await;
    let tags = PropertyDef {
        kind: PropertyType::MultiSelect,
        ..select("Tags", &["a", "b"])
    };
    let col = add_property(&world, &col, tags).await;
    let tags = &col.properties[0].id;
    let row = row(&world, &col, "").await;
    assert_eq!(
        set(&world, &row, tags, json!(["a", "b"])).await.properties[tags],
        json!(["a", "b"])
    );
    for value in [json!(["a", "c"]), json!("a")] {
        let result = world
            .collections
            .set_row_value(&alice(), &row.id, tags, &value)
            .await;
        assert_fails!(result, ValidationFailed);
    }
}

#[tokio::test]
async fn remove_row_drops_it_from_queries() {
    let world = World::default();
    let (_, col) = setup(&world).await;
    let row = row(&world, &col, "Doomed").await;
    world
        .collections
        .remove_row(&alice(), &row.id)
        .await
        .unwrap();
    assert!(rows(&world, &col).await.is_empty());
}

#[tokio::test]
async fn query_view_applies_filters_and_sorts() {
    let world = World::default();
    let (_, col, status, _) = bulk_setup(&world).await;
    for (title, value) in [("Alpha", "todo"), ("Bravo", "done"), ("Charlie", "todo")] {
        let row = row(&world, &col, title).await;
        set(&world, &row, &status, json!(value)).await;
    }
    let changes = ViewChanges {
        filters: Some(vec![filter(&status, "eq", json!("todo"))]),
        sorts: Some(vec![sort("__title__", "desc")]),
        ..ViewChanges::default()
    };
    change_view(&world, &col, changes).await;
    assert_eq!(titles(&rows(&world, &col).await), ["Charlie", "Alpha"]);
}

#[tokio::test]
async fn viewer_can_read_but_not_edit() {
    let world = World::default();
    let (workspace, col) = viewer_setup(&world).await;
    let cases = &world.collections;
    assert_eq!(
        cases.list(&bob(), &workspace.id).await.unwrap(),
        std::slice::from_ref(&col)
    );
    assert_eq!(cases.get(&bob(), &col.id).await.unwrap().id, col.id);
    let view = cases
        .query_view(&bob(), &col.id, &col.views[0].id)
        .await
        .unwrap();
    assert!(view.rows.is_empty());

    assert_fails!(cases.rename(&bob(), &col.id, "Nope").await, NotAuthorized);
    let text = property("P", PropertyType::Text);
    assert_fails!(
        cases.add_property(&bob(), &col.id, text).await,
        NotAuthorized
    );
    assert_fails!(cases.add_row(&bob(), &col.id, "").await, NotAuthorized);
}

#[tokio::test]
async fn non_member_is_refused() {
    let world = World::default();
    let (_, col) = setup(&world).await;
    let get = async |caller: CallerContext| world.collections.get(&caller, &col.id).await;
    assert_fails!(get(bob_other_tenant()).await, NotFound);
    assert_fails!(get(carol()).await, NotAuthorized);
}

#[tokio::test]
async fn get_missing_collection_raises_not_found() {
    let world = World::default();
    assert_fails!(
        world.collections.get(&alice(), &"ghost".into()).await,
        NotFound
    );
}

#[tokio::test]
async fn set_value_on_non_row_document_is_rejected() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Plain").await;
    let result = world
        .collections
        .set_row_value(&alice(), &document.id, "p", &json!("v"))
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn rename_and_delete_collection() {
    let world = World::default();
    let (_, col) = setup(&world).await;
    let cases = &world.collections;
    assert_eq!(
        cases.rename(&alice(), &col.id, " New ").await.unwrap().name,
        "New"
    );
    cases.delete(&alice(), &col.id).await.unwrap();
    assert_fails!(cases.get(&alice(), &col.id).await, NotFound);
}

#[tokio::test]
async fn delete_rows_deletes_and_returns_count() {
    let world = World::default();
    let (_, col) = setup(&world).await;
    let (a, b) = (row(&world, &col, "A").await, row(&world, &col, "B").await);
    let c = row(&world, &col, "C").await;
    let chosen = row_ids(&[&a, &b], &[]);
    let count = world
        .collections
        .delete_rows(&alice(), &col.id, &chosen)
        .await
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(ids(&rows(&world, &col).await), [&c.id]);
}

#[tokio::test]
async fn delete_rows_skips_foreign_missing_and_trashed() {
    let world = World::default();
    let (workspace, col) = setup(&world).await;
    let other = collection(&world, &workspace, "Other").await;
    let keep = row(&world, &col, "Keep").await;
    let foreign = row(&world, &other, "Foreign").await;
    let trashed = row(&world, &col, "Trashed").await;
    world
        .collections
        .remove_row(&alice(), &trashed.id)
        .await
        .unwrap();

    let chosen = row_ids(&[&keep, &foreign, &trashed], &["ghost"]);
    let count = world
        .collections
        .delete_rows(&alice(), &col.id, &chosen)
        .await
        .unwrap();
    assert_eq!(count, 1);
    assert!(rows(&world, &col).await.is_empty());
    assert_eq!(ids(&rows(&world, &other).await), [&foreign.id]);
}

#[tokio::test]
async fn delete_rows_propagates_not_authorized_for_in_collection_row() {
    let world = World::default();
    let (_, col) = viewer_setup(&world).await;
    let row = row(&world, &col, "Alice's row").await;
    let result = world
        .collections
        .delete_rows(&bob(), &col.id, &row_ids(&[&row], &[]))
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn set_rows_value_sets_all_selected_and_returns_count() {
    let world = World::default();
    let (_, col, status, _) = bulk_setup(&world).await;
    let (a, b) = (row(&world, &col, "A").await, row(&world, &col, "B").await);
    let (chosen, done) = (row_ids(&[&a, &b], &[]), json!("done"));
    let set = world
        .collections
        .set_rows_value(&alice(), &col.id, &chosen, &status, &done)
        .await;
    assert_eq!(set.unwrap(), 2);
    let rows = rows(&world, &col).await;
    assert!(rows.iter().all(|row| row.properties[&status] == done));
}

#[tokio::test]
async fn set_rows_value_skips_foreign_ids() {
    let world = World::default();
    let (workspace, col, status, _) = bulk_setup(&world).await;
    let other = collection(&world, &workspace, "Other").await;
    let (a, foreign) = (
        row(&world, &col, "A").await,
        row(&world, &other, "Foreign").await,
    );
    let (chosen, todo) = (row_ids(&[&a, &foreign], &["ghost"]), json!("todo"));
    let set = world
        .collections
        .set_rows_value(&alice(), &col.id, &chosen, &status, &todo)
        .await;
    assert_eq!(set.unwrap(), 1);
    assert_eq!(rows(&world, &col).await[0].properties[&status], todo);
}

#[tokio::test]
async fn set_rows_value_rejects_formula_property() {
    let world = World::default();
    let (_, col, ..) = bulk_setup(&world).await;
    let formula = PropertyDef {
        formula: r#"prop("Title")"#.to_owned(),
        ..property("Fx", PropertyType::Formula)
    };
    let col = add_property(&world, &col, formula).await;
    let chosen = row_ids(&[&row(&world, &col, "").await], &[]);
    let (fx, x) = (property_id(&col, "Fx"), json!("x"));
    let result = world
        .collections
        .set_rows_value(&alice(), &col.id, &chosen, &fx, &x)
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn set_rows_value_rejects_unknown_property_and_bad_value() {
    let world = World::default();
    let (_, col, _, score) = bulk_setup(&world).await;
    for (id, value) in [("ghost", "x"), (score.as_str(), "not-a-number")] {
        let result = world
            .collections
            .set_rows_value(&alice(), &col.id, &[], id, &json!(value))
            .await;
        assert_fails!(result, ValidationFailed);
    }
}
