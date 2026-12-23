use crate::collections::{
    add_property, change_view, collection, filter, property, property_id, row, rows, set, sort,
};
use crate::world::*;
use cyberarche_application::use_cases::collections::{PropertyChanges, ViewChanges};
use cyberarche_domain::collections::{Collection, PropertyDef, PropertyType};
use serde_json::{Value, json};

const TOTAL: &str = r#"prop("Price") * prop("Qty")"#;

fn formula(name: &str, source: &str) -> PropertyDef {
    PropertyDef {
        formula: source.to_owned(),
        ..property(name, PropertyType::Formula)
    }
}

async fn prices(world: &World) -> Collection {
    let workspace = world.workspace("WS").await;
    let col = collection(world, &workspace, "C").await;
    add_property(world, &col, property("Price", PropertyType::Number)).await;
    add_property(world, &col, property("Qty", PropertyType::Number)).await
}

/// `prices` with a Total formula, and the formula's id.
async fn totals(world: &World) -> (Collection, String) {
    let col = prices(world).await;
    let col = add_property(world, &col, formula("Total", TOTAL)).await;
    let total = property_id(&col, "Total");
    (col, total)
}

async fn priced_row(world: &World, col: &Collection, title: &str, price: i32, qty: i32) {
    let row = row(world, col, title).await;
    set(world, &row, &property_id(col, "Price"), json!(price)).await;
    set(world, &row, &property_id(col, "Qty"), json!(qty)).await;
}

#[tokio::test]
async fn add_formula_property_persists_expression() {
    let world = World::default();
    let col = prices(&world).await;
    let options = vec!["ignored".to_owned()];
    let definition = PropertyDef {
        options,
        ..formula("Total", TOTAL)
    };
    let col = add_property(&world, &col, definition).await;
    let total = &col.properties[2];
    assert_eq!(
        (total.kind, total.formula.as_str()),
        (PropertyType::Formula, TOTAL)
    );
    assert!(total.options.is_empty());
}

#[tokio::test]
async fn add_formula_property_rejects_invalid_expression() {
    let world = World::default();
    let col = prices(&world).await;
    for source in [r#"__import__("os")"#, ""] {
        let bad = formula("Bad", source);
        let result = world.collections.add_property(&alice(), &col.id, bad).await;
        assert_fails!(result, ValidationFailed);
    }
}

#[tokio::test]
async fn update_property_revalidates_formula() {
    let world = World::default();
    let col = prices(&world).await;
    let col = add_property(&world, &col, formula("Total", r#"prop("Price")"#)).await;
    let total = property_id(&col, "Total");
    let update = async |source: &str| {
        let formula = Some(source.to_owned());
        let changes = PropertyChanges {
            formula,
            ..PropertyChanges::default()
        };
        world
            .collections
            .update_property(&alice(), &col.id, &total, changes)
            .await
    };
    assert_eq!(update(TOTAL).await.unwrap().properties[2].formula, TOTAL);
    assert_fails!(update("prop.__class__").await, ValidationFailed);
}

#[tokio::test]
async fn query_view_includes_computed_formula() {
    let world = World::default();
    let (col, total) = totals(&world).await;
    priced_row(&world, &col, "Widget", 10, 3).await;
    assert_eq!(rows(&world, &col).await[0].properties[&total], json!(30));
}

#[tokio::test]
async fn query_view_can_filter_and_sort_on_formula() {
    let world = World::default();
    let (col, total) = totals(&world).await;
    for (title, qty) in [("A", 1), ("B", 5), ("C", 3)] {
        priced_row(&world, &col, title, 10, qty).await;
    }
    let changes = ViewChanges {
        filters: Some(vec![filter(&total, "gt", json!(20))]),
        sorts: Some(vec![sort(&total, "desc")]),
        ..ViewChanges::default()
    };
    change_view(&world, &col, changes).await;
    assert_eq!(titles(&rows(&world, &col).await), ["B", "C"]);
    let changes = ViewChanges {
        filters: Some(Vec::new()),
        sorts: Some(vec![sort(&total, "asc")]),
        ..ViewChanges::default()
    };
    change_view(&world, &col, changes).await;
    assert_eq!(titles(&rows(&world, &col).await), ["A", "C", "B"]);
}

#[tokio::test]
async fn setting_a_formula_value_is_rejected() {
    let world = World::default();
    let (col, total) = totals(&world).await;
    let row = row(&world, &col, "X").await;
    let result = world
        .collections
        .set_row_value(&alice(), &row.id, &total, &json!(999))
        .await;
    assert_fails!(result, ValidationFailed);
}

#[tokio::test]
async fn formula_cell_degrades_to_none_without_inputs() {
    let world = World::default();
    let (col, total) = totals(&world).await;
    row(&world, &col, "Empty").await;
    assert_eq!(rows(&world, &col).await[0].properties[&total], Value::Null);
}

#[tokio::test]
async fn formula_can_reference_the_title() {
    let world = World::default();
    let col = prices(&world).await;
    let col = add_property(&world, &col, formula("Upper", r#"upper(prop("Title"))"#)).await;
    row(&world, &col, "widget").await;
    let upper = property_id(&col, "Upper");
    assert_eq!(
        rows(&world, &col).await[0].properties[&upper],
        json!("WIDGET")
    );
}

#[tokio::test]
async fn date_formulas_filter_as_text_and_return_iso() {
    let world = World::default();
    let col = prices(&world).await;
    add_property(
        &world,
        &col,
        formula("Day", r#"date("2026-01-05T10:00:00+00:00")"#),
    )
    .await;
    let elapsed = formula("Elapsed", r#"date("2026-01-05") - date("2026-01-02")"#);
    let col = add_property(&world, &col, elapsed).await;
    let (day, elapsed) = (property_id(&col, "Day"), property_id(&col, "Elapsed"));
    row(&world, &col, "R").await;
    let filters = vec![
        filter(&day, "contains", json!("2026-01-05 10:00")),
        filter(&elapsed, "eq", json!("3 days, 0:00:00")),
    ];
    let changes = ViewChanges {
        filters: Some(filters),
        ..ViewChanges::default()
    };
    change_view(&world, &col, changes).await;
    let rows = rows(&world, &col).await;
    assert_eq!(rows[0].properties[&day], json!("2026-01-05T10:00:00Z"));
    assert_eq!(rows[0].properties[&elapsed], json!("P3D"));
}
