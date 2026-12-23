use crate::PostgresCollections;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::collections::CollectionRepository;
use cyberarche_domain::collections::{
    Collection, Filter, PropertyDef, PropertyType, Sort, View, ViewKind,
};
use cyberarche_domain::ids::{CollectionId, TenantId, WorkspaceId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::query;
use sqlx::types::Json;

const NO_REMINDER: i32 = -1;

/// A property as stored in JSON. Rows written before a kind of property existed
/// lack its fields.
#[derive(Serialize, Deserialize)]
struct StoredProperty {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: PropertyType,
    options: Option<Vec<String>>,
    formula: Option<String>,
    relation_collection_id: Option<String>,
    rollup_relation_property_id: Option<String>,
    rollup_target_property_id: Option<String>,
    rollup_function: Option<String>,
    reminder_minutes: Option<i32>,
}

impl From<&PropertyDef> for StoredProperty {
    fn from(property: &PropertyDef) -> Self {
        let property = property.clone();
        Self {
            id: property.id,
            name: property.name,
            kind: property.kind,
            options: Some(property.options),
            formula: Some(property.formula),
            relation_collection_id: Some(property.relation_collection_id),
            rollup_relation_property_id: Some(property.rollup_relation_property_id),
            rollup_target_property_id: Some(property.rollup_target_property_id),
            rollup_function: Some(property.rollup_function),
            reminder_minutes: Some(property.reminder_minutes),
        }
    }
}

impl From<StoredProperty> for PropertyDef {
    fn from(stored: StoredProperty) -> Self {
        Self {
            id: stored.id,
            name: stored.name,
            kind: stored.kind,
            options: stored.options.unwrap_or_default(),
            formula: stored.formula.unwrap_or_default(),
            relation_collection_id: stored.relation_collection_id.unwrap_or_default(),
            rollup_relation_property_id: stored.rollup_relation_property_id.unwrap_or_default(),
            rollup_target_property_id: stored.rollup_target_property_id.unwrap_or_default(),
            rollup_function: stored.rollup_function.unwrap_or_default(),
            reminder_minutes: stored.reminder_minutes.unwrap_or(NO_REMINDER),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredFilter {
    property_id: String,
    op: String,
    #[serde(default)]
    value: Value,
}

#[derive(Serialize, Deserialize)]
struct StoredSort {
    property_id: String,
    direction: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct StoredView {
    id: String,
    name: String,
    kind: ViewKind,
    filters: Option<Vec<StoredFilter>>,
    sorts: Option<Vec<StoredSort>>,
    group_by: Option<String>,
    date_by: Option<String>,
}

impl From<&View> for StoredView {
    fn from(view: &View) -> Self {
        let view = view.clone();
        let filters = view.filters.into_iter().map(|filter| StoredFilter {
            property_id: filter.property_id,
            op: filter.op,
            value: filter.value,
        });
        let sorts = view.sorts.into_iter().map(|sort| StoredSort {
            property_id: sort.property_id,
            direction: Some(sort.direction),
        });
        Self {
            id: view.id,
            name: view.name,
            kind: view.kind,
            filters: Some(filters.collect()),
            sorts: Some(sorts.collect()),
            group_by: view.group_by,
            date_by: view.date_by,
        }
    }
}

impl From<StoredView> for View {
    fn from(stored: StoredView) -> Self {
        let filters = stored.filters.into_iter().flatten().map(|filter| Filter {
            property_id: filter.property_id,
            op: filter.op,
            value: filter.value,
        });
        let sorts = stored.sorts.into_iter().flatten().map(|sort| Sort {
            property_id: sort.property_id,
            direction: sort.direction.unwrap_or_else(|| "asc".to_owned()),
        });
        Self {
            id: stored.id,
            name: stored.name,
            kind: stored.kind,
            filters: filters.collect(),
            sorts: sorts.collect(),
            group_by: stored.group_by,
            date_by: stored.date_by,
        }
    }
}

fn stored_properties(collection: &Collection) -> Json<Vec<StoredProperty>> {
    Json(
        collection
            .properties
            .iter()
            .map(StoredProperty::from)
            .collect(),
    )
}

fn stored_views(collection: &Collection) -> Json<Vec<StoredView>> {
    Json(collection.views.iter().map(StoredView::from).collect())
}

impl Record for Collection {
    fn read(row: &Columns) -> AppResult<Self> {
        let properties: Vec<StoredProperty> = row.json("properties")?;
        let views: Vec<StoredView> = row.json("views")?;
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            workspace_id: row.id("workspace_id")?,
            name: row.get("name")?,
            properties: properties.into_iter().map(PropertyDef::from).collect(),
            views: views.into_iter().map(View::from).collect(),
            created_at: row.get("created_at")?,
        })
    }
}

#[async_trait]
impl CollectionRepository for PostgresCollections {
    async fn add(&self, collection: &Collection) -> AppResult<()> {
        let insert = query(
            "INSERT INTO collections
                 (id, tenant_id, workspace_id, name, properties, views, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(collection.id.as_str())
        .bind(collection.tenant_id.as_str())
        .bind(collection.workspace_id.as_str())
        .bind(&collection.name)
        .bind(stored_properties(collection))
        .bind(stored_views(collection))
        .bind(collection.created_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, tenant: &TenantId, id: &CollectionId) -> AppResult<Option<Collection>> {
        let select = query("SELECT * FROM collections WHERE id = $1 AND tenant_id = $2");
        self.0
            .first(select.bind(id.as_str()).bind(tenant.as_str()))
            .await
    }

    async fn list_in_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Collection>> {
        let select = query(
            "SELECT * FROM collections
             WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn list_all(&self) -> AppResult<Vec<Collection>> {
        self.0
            .all(query("SELECT * FROM collections ORDER BY created_at"))
            .await
    }

    async fn update(&self, collection: &Collection) -> AppResult<()> {
        let update =
            query("UPDATE collections SET name = $2, properties = $3, views = $4 WHERE id = $1")
                .bind(collection.id.as_str())
                .bind(&collection.name)
                .bind(stored_properties(collection))
                .bind(stored_views(collection));
        self.0.execute(update).await?;
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &CollectionId) -> AppResult<()> {
        let delete = query("DELETE FROM collections WHERE id = $1 AND tenant_id = $2");
        let delete = delete.bind(id.as_str()).bind(tenant.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}
