//! Reading rows through a view: linked rows, rollups and formulas.

use super::CollectionUseCases;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use chrono::{DateTime, Utc};
use cyberarche_domain::DomainResult;
use cyberarche_domain::collections::{
    Collection, PropertyDef, PropertyType, TITLE_PROPERTY, apply_view,
};
use cyberarche_domain::documents::Document;
use cyberarche_domain::formula::{FormulaValue, evaluate_formula};
use cyberarche_domain::ids::{CollectionId, DocumentId, TenantId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::pyvalue::py_str;
use cyberarche_domain::rollup::aggregate;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};

/// A row's id and title.
pub type RowTitle = (DocumentId, String);

type Linked = HashMap<DocumentId, Document>;

#[derive(Debug, Clone, PartialEq)]
pub struct ViewRows {
    /// Rows with their stored and computed values.
    pub rows: Vec<Document>,
    /// Every row linked from a relation cell, so clients can show its title.
    pub related: Vec<RowTitle>,
}

impl CollectionUseCases {
    pub async fn query_view(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        view_id: &str,
    ) -> AppResult<ViewRows> {
        let collection = self.require(caller, id, Role::Viewer).await?;
        let view = collection
            .view(view_id)
            .ok_or_else(|| AppError::not_found("view not found"))?;
        let rows = self
            .document_rows
            .list_by_collection(&caller.tenant_id, id)
            .await?;
        let linked = self
            .load_linked(&caller.tenant_id, &collection, &rows)
            .await?;

        let now = self.clock.now();
        let mut enriched = Vec::with_capacity(rows.len());
        let mut computed = HashMap::new();
        for mut row in rows {
            row.properties.extend(rollups(&collection, &row, &linked));
            let formulas = formulas(&collection, &row, now)?;
            // Views compare dates in another form than the API returns.
            let comparable = formulas
                .iter()
                .map(|(id, v)| (id.clone(), v.to_comparable()));
            row.properties.extend(comparable);
            computed.insert(row.id.clone(), formulas);
            enriched.push(row);
        }
        let mut rows = apply_view(enriched, view);
        for row in &mut rows {
            let formulas = computed.remove(&row.id).unwrap_or_default();
            let values = formulas.into_iter().map(|(id, v)| (id, v.to_json()));
            row.properties.extend(values);
        }
        let related = related_titles(&collection, &rows, &linked);
        Ok(ViewRows { rows, related })
    }

    /// The live documents that any relation cell of `rows` links to.
    async fn load_linked(
        &self,
        tenant: &TenantId,
        collection: &Collection,
        rows: &[Document],
    ) -> AppResult<Linked> {
        let ids: HashSet<DocumentId> = rows
            .iter()
            .flat_map(|row| row_links(collection, row))
            .collect();
        if ids.is_empty() {
            return Ok(Linked::new());
        }
        let ids: Vec<DocumentId> = ids.into_iter().collect();
        let documents = self.document_rows.get_many(tenant, &ids).await?;
        let live = documents.into_iter().filter(|document| !document.trashed);
        Ok(live
            .map(|document| (document.id.clone(), document))
            .collect())
    }
}

fn of_kind(collection: &Collection, kind: PropertyType) -> impl Iterator<Item = &PropertyDef> {
    collection
        .properties
        .iter()
        .filter(move |property| property.kind == kind)
}

/// The ids stored in one relation cell.
fn cell_links(row: &Document, property_id: &str) -> Vec<DocumentId> {
    let cell = row.properties.get(property_id).and_then(Value::as_array);
    let ids = cell.into_iter().flatten().map(|id| py_str(id).into());
    ids.collect()
}

fn row_links(collection: &Collection, row: &Document) -> Vec<DocumentId> {
    of_kind(collection, PropertyType::Relation)
        .flat_map(|property| cell_links(row, &property.id))
        .collect()
}

fn rollups(collection: &Collection, row: &Document, linked: &Linked) -> Map<String, Value> {
    of_kind(collection, PropertyType::Rollup)
        .map(|property| {
            (
                property.id.clone(),
                rollup(collection, row, property, linked),
            )
        })
        .collect()
}

fn rollup(
    collection: &Collection,
    row: &Document,
    property: &PropertyDef,
    linked: &Linked,
) -> Value {
    let relation = collection
        .property(&property.rollup_relation_property_id)
        .filter(|relation| relation.kind == PropertyType::Relation);
    let Some(relation) = relation else {
        return Value::Null;
    };
    let values: Vec<Value> = cell_links(row, &relation.id)
        .iter()
        .filter_map(|id| linked.get(id))
        .map(|document| target_value(document, &property.rollup_target_property_id))
        .collect();
    aggregate(&property.rollup_function, &values)
}

fn target_value(document: &Document, property_id: &str) -> Value {
    if property_id == TITLE_PROPERTY {
        return document.title.clone().into();
    }
    let value = document.properties.get(property_id);
    value.cloned().unwrap_or(Value::Null)
}

/// Formulas read stored values and rollups, never each other. `prop("Title")` is
/// the row's title.
fn formulas(
    collection: &Collection,
    row: &Document,
    now: DateTime<Utc>,
) -> DomainResult<Vec<(String, FormulaValue)>> {
    let resolve = |name: &str| {
        if name == "Title" {
            return FormulaValue::Str(row.title.clone());
        }
        // The last of several properties with the same name wins.
        let mut properties = collection.properties.iter().rev();
        properties
            .find(|property| property.name == name)
            .and_then(|property| row.properties.get(&property.id))
            .map_or(FormulaValue::None, FormulaValue::from)
    };
    of_kind(collection, PropertyType::Formula)
        .map(|property| {
            let value = evaluate_formula(&property.formula, &resolve, now)?;
            Ok((property.id.clone(), value))
        })
        .collect()
}

fn related_titles(collection: &Collection, rows: &[Document], linked: &Linked) -> Vec<RowTitle> {
    let mut seen = HashSet::new();
    rows.iter()
        .flat_map(|row| row_links(collection, row))
        .filter_map(|id| linked.get(&id))
        .filter(|document| seen.insert(&document.id))
        .map(|document| (document.id.clone(), document.title.clone()))
        .collect()
}
