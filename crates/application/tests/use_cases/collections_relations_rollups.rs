use crate::collections::{add_property, collection, property, property_id, row, rows, set};
use crate::world::*;
use cyberarche_application::use_cases::collections::PropertyChanges;
use cyberarche_domain::collections::{Collection, PropertyDef, PropertyType, TITLE_PROPERTY};
use cyberarche_domain::workspaces::Workspace;
use serde_json::json;

fn relation(name: &str, target: &str) -> PropertyDef {
    let relation_collection_id = target.to_owned();
    PropertyDef {
        relation_collection_id,
        ..property(name, PropertyType::Relation)
    }
}

fn rollup(name: &str, relation: &str, target: &str, function: &str) -> PropertyDef {
    PropertyDef {
        rollup_relation_property_id: relation.to_owned(),
        rollup_target_property_id: target.to_owned(),
        rollup_function: function.to_owned(),
        ..property(name, PropertyType::Rollup)
    }
}

/// Projects, with a relation to Tasks, and Tasks, with Hours and Due.
async fn projects_and_tasks(world: &World) -> (Workspace, Collection, Collection) {
    let workspace = world.workspace("WS").await;
    let tasks = collection(world, &workspace, "Tasks").await;
    add_property(world, &tasks, property("Hours", PropertyType::Number)).await;
    let tasks = add_property(world, &tasks, property("Due", PropertyType::Date)).await;
    let projects = collection(world, &workspace, "Projects").await;
    let projects = add_property(world, &projects, relation("Tasks", tasks.id.as_str())).await;
    (workspace, projects, tasks)
}

async fn projects_with_rollups(world: &World) -> (Collection, Collection) {
    let (_, projects, tasks) = projects_and_tasks(world).await;
    let (link, hours) = (
        property_id(&projects, "Tasks"),
        property_id(&tasks, "Hours"),
    );
    add_property(
        world,
        &projects,
        rollup("Task count", &link, TITLE_PROPERTY, "count"),
    )
    .await;
    let total = rollup("Total hours", &link, &hours, "sum");
    (add_property(world, &projects, total).await, tasks)
}

#[tokio::test]
async fn add_relation_property_persists_valid_target() {
    let world = World::default();
    let (_, projects, tasks) = projects_and_tasks(&world).await;
    let link = &projects.properties[0];
    assert_eq!(link.kind, PropertyType::Relation);
    assert_eq!(link.relation_collection_id, tasks.id.as_str());
}

#[tokio::test]
async fn add_relation_property_rejects_missing_target() {
    let world = World::default();
    let (_, projects, _) = projects_and_tasks(&world).await;
    for target in ["does-not-exist", ""] {
        let bad = relation("Bad", target);
        let result = world
            .collections
            .add_property(&alice(), &projects.id, bad)
            .await;
        assert_fails!(result, ValidationFailed);
    }
}

#[tokio::test]
async fn add_rollup_property_persists_valid_config() {
    let world = World::default();
    let (projects, _) = projects_with_rollups(&world).await;
    let total = projects.properties.last().unwrap();
    assert_eq!(
        (total.kind, total.rollup_function.as_str()),
        (PropertyType::Rollup, "sum")
    );
    assert_eq!(
        total.rollup_relation_property_id,
        property_id(&projects, "Tasks")
    );
}

#[tokio::test]
async fn add_rollup_property_rejects_bad_config() {
    let world = World::default();
    let (_, projects, tasks) = projects_and_tasks(&world).await;
    let projects = add_property(&world, &projects, property("Budget", PropertyType::Number)).await;
    let (link, budget) = (
        property_id(&projects, "Tasks"),
        property_id(&projects, "Budget"),
    );
    let hours = property_id(&tasks, "Hours");
    for bad in [
        rollup("R", &link, &hours, "median"),
        rollup("R", &budget, &hours, "sum"),
        rollup("R", &link, "nope", "sum"),
    ] {
        let result = world
            .collections
            .add_property(&alice(), &projects.id, bad)
            .await;
        assert_fails!(result, ValidationFailed);
    }
}

#[tokio::test]
async fn relation_coercion_keeps_only_valid_links() {
    let world = World::default();
    let (workspace, projects, tasks) = projects_and_tasks(&world).await;
    let link = property_id(&projects, "Tasks");
    let (t1, t2) = (
        row(&world, &tasks, "T1").await,
        row(&world, &tasks, "T2").await,
    );
    let trashed = row(&world, &tasks, "Gone").await;
    world
        .collections
        .remove_row(&alice(), &trashed.id)
        .await
        .unwrap();
    let other = collection(&world, &workspace, "Other").await;
    let other = row(&world, &other, "X").await;
    let project = row(&world, &projects, "P").await;

    let (t1, t2) = (t1.id.as_str(), t2.id.as_str());
    let value = json!([
        t2,
        t1,
        t2,
        trashed.id.as_str(),
        other.id.as_str(),
        "bogus-id",
        null,
        ""
    ]);
    let updated = set(&world, &project, &link, value).await;
    assert_eq!(updated.properties[&link], json!([t2, t1]));
    assert_eq!(
        set(&world, &project, &link, json!(t1)).await.properties[&link],
        json!([t1])
    );
    assert_eq!(
        set(&world, &project, &link, json!(null)).await.properties[&link],
        json!([])
    );
}

#[tokio::test]
async fn setting_a_rollup_value_is_rejected() {
    let world = World::default();
    let (projects, _) = projects_with_rollups(&world).await;
    let count = property_id(&projects, "Task count");
    let project = row(&world, &projects, "P").await;
    let result = world
        .collections
        .set_row_value(&alice(), &project.id, &count, &json!(5))
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn query_view_computes_rollups_and_returns_related() {
    let world = World::default();
    let (projects, tasks) = projects_with_rollups(&world).await;
    let hours = property_id(&tasks, "Hours");
    let (t1, t2) = (
        row(&world, &tasks, "Design").await,
        row(&world, &tasks, "Build").await,
    );
    set(&world, &t1, &hours, json!(3)).await;
    set(&world, &t2, &hours, json!(5)).await;
    let project = row(&world, &projects, "Launch").await;
    let links = json!([t1.id.as_str(), t2.id.as_str()]);
    set(&world, &project, &property_id(&projects, "Tasks"), links).await;

    let view = &projects.views[0].id;
    let result = world
        .collections
        .query_view(&alice(), &projects.id, view)
        .await
        .unwrap();
    let values = &result.rows[0].properties;
    assert_eq!(values[&property_id(&projects, "Task count")], json!(2));
    assert_eq!(values[&property_id(&projects, "Total hours")], json!(8));
    assert_eq!(
        result.related,
        [(t1.id, "Design".to_owned()), (t2.id, "Build".to_owned())]
    );
}

#[tokio::test]
async fn rollup_and_formula_coexist() {
    let world = World::default();
    let (projects, tasks) = projects_with_rollups(&world).await;
    let formula = PropertyDef {
        formula: r#"prop("Task count") + 1"#.to_owned(),
        ..property("Count plus one", PropertyType::Formula)
    };
    let projects = add_property(&world, &projects, formula).await;
    let task = row(&world, &tasks, "A").await;
    let project = row(&world, &projects, "P").await;
    let links = json!([task.id.as_str()]);
    set(&world, &project, &property_id(&projects, "Tasks"), links).await;
    let values = &rows(&world, &projects).await[0].properties;
    assert_eq!(values[&property_id(&projects, "Task count")], json!(1));
    assert_eq!(values[&property_id(&projects, "Count plus one")], json!(2));
}

#[tokio::test]
async fn list_rows_returns_non_trashed_id_and_title() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let col = collection(&world, &workspace, "C").await;
    let (a, b) = (
        row(&world, &col, "Alpha").await,
        row(&world, &col, "Beta").await,
    );
    let gone = row(&world, &col, "Gone").await;
    world
        .collections
        .remove_row(&alice(), &gone.id)
        .await
        .unwrap();
    let listed = world
        .collections
        .list_rows(&alice(), &col.id)
        .await
        .unwrap();
    assert_eq!(
        listed,
        [(a.id, "Alpha".to_owned()), (b.id, "Beta".to_owned())]
    );
}

#[tokio::test]
async fn update_property_can_change_relation_target() {
    let world = World::default();
    let (workspace, projects, _) = projects_and_tasks(&world).await;
    let link = property_id(&projects, "Tasks");
    let other = collection(&world, &workspace, "Other").await;
    let retarget = async |target: &str| {
        let relation_collection_id = Some(target.to_owned());
        let changes = PropertyChanges {
            relation_collection_id,
            ..PropertyChanges::default()
        };
        world
            .collections
            .update_property(&alice(), &projects.id, &link, changes)
            .await
    };
    let updated = retarget(other.id.as_str()).await.unwrap();
    assert_eq!(
        updated.properties[0].relation_collection_id,
        other.id.as_str()
    );
    assert_fails!(retarget("missing").await, ValidationFailed);
}
