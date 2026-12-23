//! Collections, whose rows are documents (collections-foundation spec).

use crate::ApiState;
use crate::dto::{Time, response};
use crate::extract::{Body, Created, Done, Reply, Session, created, done, list, reply};
use crate::lax;
use axum::extract::Path;
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use cyberarche_application::use_cases::collections::{
    PropertyChanges, RowTitle, ViewChanges, ViewRows,
};
use cyberarche_domain::collections::{
    Collection, Filter, PropertyDef, PropertyType, Sort, View, ViewKind,
};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{CollectionId, DocumentId, WorkspaceId};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

pub fn routes() -> Router<ApiState> {
    let one = "/api/v1/collections/{collection_id}";
    let property = patch(update_property).delete(remove_property);
    let within = Router::new()
        .route("/properties", post(add_property))
        .route("/properties/{property_id}", property)
        .route("/views", post(create_view))
        .route("/views/{view_id}", patch(update_view).delete(delete_view))
        .route("/views/{view_id}/rows", get(query_view))
        .route("/rows", get(list_rows).post(add_row))
        .route("/rows/bulk-delete", post(delete_rows))
        .route("/rows/bulk-set", post(set_rows))
        .route("/rows/{document_id}", patch(set_row).delete(delete_row));
    Router::new()
        .route(
            "/api/v1/workspaces/{workspace_id}/collections",
            get(list_collections).post(create),
        )
        .route(one, get(read).patch(rename).delete(delete))
        .nest(one, within)
}

#[derive(Serialize)]
struct PropertyResponse {
    id: String,
    name: String,
    r#type: PropertyType,
    options: Vec<String>,
    formula: String,
    relation_collection_id: String,
    rollup_relation_property_id: String,
    rollup_target_property_id: String,
    rollup_function: String,
    reminder_minutes: i32,
}

impl From<PropertyDef> for PropertyResponse {
    fn from(property: PropertyDef) -> Self {
        Self {
            id: property.id,
            name: property.name,
            r#type: property.kind,
            options: property.options,
            formula: property.formula,
            relation_collection_id: property.relation_collection_id,
            rollup_relation_property_id: property.rollup_relation_property_id,
            rollup_target_property_id: property.rollup_target_property_id,
            rollup_function: property.rollup_function,
            reminder_minutes: property.reminder_minutes,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct FilterDto {
    property_id: String,
    op: String,
    #[serde(default)]
    value: Value,
}

#[derive(Serialize, Deserialize)]
struct SortDto {
    property_id: String,
    #[serde(default = "ascending")]
    direction: String,
}

fn ascending() -> String {
    "asc".to_owned()
}

fn convert<A, B: From<A>>(items: Vec<A>) -> Vec<B> {
    items.into_iter().map(B::from).collect()
}

impl From<Filter> for FilterDto {
    fn from(filter: Filter) -> Self {
        Self {
            property_id: filter.property_id,
            op: filter.op,
            value: filter.value,
        }
    }
}

impl From<FilterDto> for Filter {
    fn from(filter: FilterDto) -> Self {
        Self {
            property_id: filter.property_id,
            op: filter.op,
            value: filter.value,
        }
    }
}

impl From<Sort> for SortDto {
    fn from(sort: Sort) -> Self {
        Self {
            property_id: sort.property_id,
            direction: sort.direction,
        }
    }
}

impl From<SortDto> for Sort {
    fn from(sort: SortDto) -> Self {
        Self {
            property_id: sort.property_id,
            direction: sort.direction,
        }
    }
}

#[derive(Serialize)]
struct ViewResponse {
    id: String,
    name: String,
    kind: ViewKind,
    filters: Vec<FilterDto>,
    sorts: Vec<SortDto>,
    group_by: Option<String>,
    date_by: Option<String>,
}

impl From<View> for ViewResponse {
    fn from(view: View) -> Self {
        Self {
            id: view.id,
            name: view.name,
            kind: view.kind,
            filters: convert(view.filters),
            sorts: convert(view.sorts),
            group_by: view.group_by,
            date_by: view.date_by,
        }
    }
}

#[derive(Serialize)]
struct CollectionResponse {
    id: CollectionId,
    workspace_id: WorkspaceId,
    name: String,
    properties: Vec<PropertyResponse>,
    views: Vec<ViewResponse>,
    created_at: Time,
}

impl From<Collection> for CollectionResponse {
    fn from(collection: Collection) -> Self {
        Self {
            id: collection.id,
            workspace_id: collection.workspace_id,
            name: collection.name,
            properties: convert(collection.properties),
            views: convert(collection.views),
            created_at: collection.created_at.into(),
        }
    }
}

#[derive(Deserialize)]
struct NameRequest {
    name: String,
}

async fn create(
    session: Session,
    Path(id): Path<WorkspaceId>,
    Body(body): Body<NameRequest>,
) -> Created<CollectionResponse> {
    let collections = &session.cases.collections;
    created(collections.create(&session.caller, &id, &body.name).await?)
}

async fn list_collections(
    session: Session,
    Path(id): Path<WorkspaceId>,
) -> Reply<Vec<CollectionResponse>> {
    list(session.cases.collections.list(&session.caller, &id).await?)
}

async fn read(session: Session, Path(id): Path<CollectionId>) -> Reply<CollectionResponse> {
    reply(session.cases.collections.get(&session.caller, &id).await?)
}

async fn rename(
    session: Session,
    Path(id): Path<CollectionId>,
    Body(body): Body<NameRequest>,
) -> Reply<CollectionResponse> {
    let collections = &session.cases.collections;
    reply(collections.rename(&session.caller, &id, &body.name).await?)
}

async fn delete(session: Session, Path(id): Path<CollectionId>) -> Done {
    session
        .cases
        .collections
        .delete(&session.caller, &id)
        .await?;
    done()
}

#[derive(Deserialize)]
struct AddPropertyRequest {
    name: String,
    r#type: PropertyType,
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    formula: String,
    #[serde(default)]
    relation_collection_id: String,
    #[serde(default)]
    rollup_relation_property_id: String,
    #[serde(default)]
    rollup_target_property_id: String,
    #[serde(default)]
    rollup_function: String,
    #[serde(default = "no_reminder", deserialize_with = "lax::int")]
    reminder_minutes: i32,
}

fn no_reminder() -> i32 {
    -1
}

async fn add_property(
    session: Session,
    Path(id): Path<CollectionId>,
    Body(body): Body<AddPropertyRequest>,
) -> Created<CollectionResponse> {
    let property = PropertyDef {
        // The use case assigns it.
        id: String::new(),
        name: body.name,
        kind: body.r#type,
        options: body.options,
        formula: body.formula,
        relation_collection_id: body.relation_collection_id,
        rollup_relation_property_id: body.rollup_relation_property_id,
        rollup_target_property_id: body.rollup_target_property_id,
        rollup_function: body.rollup_function,
        reminder_minutes: body.reminder_minutes,
    };
    let collections = &session.cases.collections;
    let changed = collections.add_property(&session.caller, &id, property);
    created(changed.await?)
}

/// What is left out or null stays as it is.
#[derive(Deserialize)]
struct UpdatePropertyRequest {
    name: Option<String>,
    options: Option<Vec<String>>,
    formula: Option<String>,
    relation_collection_id: Option<String>,
    rollup_relation_property_id: Option<String>,
    rollup_target_property_id: Option<String>,
    rollup_function: Option<String>,
    #[serde(default, deserialize_with = "lax::optional_int")]
    reminder_minutes: Option<i32>,
}

async fn update_property(
    session: Session,
    Path((id, property)): Path<(CollectionId, String)>,
    Body(body): Body<UpdatePropertyRequest>,
) -> Reply<CollectionResponse> {
    let changes = PropertyChanges {
        name: body.name,
        options: body.options,
        formula: body.formula,
        relation_collection_id: body.relation_collection_id,
        rollup_relation_property_id: body.rollup_relation_property_id,
        rollup_target_property_id: body.rollup_target_property_id,
        rollup_function: body.rollup_function,
        reminder_minutes: body.reminder_minutes,
    };
    let collections = &session.cases.collections;
    let changed = collections.update_property(&session.caller, &id, &property, changes);
    reply(changed.await?)
}

async fn remove_property(
    session: Session,
    Path((id, property)): Path<(CollectionId, String)>,
) -> Reply<CollectionResponse> {
    let collections = &session.cases.collections;
    let changed = collections.remove_property(&session.caller, &id, &property);
    reply(changed.await?)
}

#[derive(Deserialize)]
struct CreateViewRequest {
    name: String,
    #[serde(default = "table")]
    kind: ViewKind,
}

fn table() -> ViewKind {
    ViewKind::Table
}

async fn create_view(
    session: Session,
    Path(id): Path<CollectionId>,
    Body(body): Body<CreateViewRequest>,
) -> Created<ViewResponse> {
    let collections = &session.cases.collections;
    let view = collections.create_view(&session.caller, &id, &body.name, body.kind);
    created(view.await?)
}

/// What is left out stays as it is. For `group_by` and `date_by`, null removes
/// the setting.
#[derive(Deserialize)]
struct UpdateViewRequest {
    name: Option<String>,
    filters: Option<Vec<FilterDto>>,
    sorts: Option<Vec<SortDto>>,
    #[serde(default, deserialize_with = "given")]
    group_by: Option<Option<String>>,
    #[serde(default, deserialize_with = "given")]
    date_by: Option<Option<String>>,
}

fn given<'de, D: Deserializer<'de>>(input: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(input).map(Some)
}

async fn update_view(
    session: Session,
    Path((id, view)): Path<(CollectionId, String)>,
    Body(body): Body<UpdateViewRequest>,
) -> Reply<ViewResponse> {
    let changes = ViewChanges {
        name: body.name,
        filters: body.filters.map(convert),
        sorts: body.sorts.map(convert),
        group_by: body.group_by,
        date_by: body.date_by,
    };
    let collections = &session.cases.collections;
    let changed = collections.update_view(&session.caller, &id, &view, changes);
    reply(changed.await?)
}

async fn delete_view(session: Session, Path((id, view)): Path<(CollectionId, String)>) -> Done {
    let collections = &session.cases.collections;
    collections.delete_view(&session.caller, &id, &view).await?;
    done()
}

response!(RowResponse from Document {
    id: DocumentId,
    workspace_id: WorkspaceId,
    title: String,
    collection_id: Option<CollectionId>,
    properties: Map<String, Value>,
    created_at: Time,
    updated_at: Time,
});

#[derive(Serialize)]
struct RowTitleResponse {
    id: DocumentId,
    title: String,
}

impl From<RowTitle> for RowTitleResponse {
    fn from((id, title): RowTitle) -> Self {
        Self { id, title }
    }
}

#[derive(Serialize)]
struct ViewRowsResponse {
    rows: Vec<RowResponse>,
    /// The rows that relation cells link to.
    related: Vec<RowTitleResponse>,
}

impl From<ViewRows> for ViewRowsResponse {
    fn from(result: ViewRows) -> Self {
        Self {
            rows: convert(result.rows),
            related: convert(result.related),
        }
    }
}

#[derive(Deserialize)]
struct AddRowRequest {
    #[serde(default)]
    title: String,
}

async fn add_row(
    session: Session,
    Path(id): Path<CollectionId>,
    Body(body): Body<AddRowRequest>,
) -> Created<RowResponse> {
    let collections = &session.cases.collections;
    created(
        collections
            .add_row(&session.caller, &id, &body.title)
            .await?,
    )
}

async fn list_rows(session: Session, Path(id): Path<CollectionId>) -> Reply<Vec<RowTitleResponse>> {
    list(
        session
            .cases
            .collections
            .list_rows(&session.caller, &id)
            .await?,
    )
}

async fn query_view(
    session: Session,
    Path((id, view)): Path<(CollectionId, String)>,
) -> Reply<ViewRowsResponse> {
    let collections = &session.cases.collections;
    reply(collections.query_view(&session.caller, &id, &view).await?)
}

/// Several values, one value, or both.
#[derive(Deserialize)]
struct SetRowRequest {
    values: Option<Map<String, Value>>,
    property_id: Option<String>,
    #[serde(default)]
    value: Value,
}

async fn set_row(
    session: Session,
    Path((_, row)): Path<(CollectionId, DocumentId)>,
    Body(body): Body<SetRowRequest>,
) -> Reply<RowResponse> {
    let mut values = body.values.unwrap_or_default();
    if let Some(property) = body.property_id {
        values.insert(property, body.value);
    }
    let collections = &session.cases.collections;
    let changed = collections.set_row_values(&session.caller, &row, &values);
    reply(changed.await?)
}

async fn delete_row(session: Session, Path((_, row)): Path<(CollectionId, DocumentId)>) -> Done {
    let collections = &session.cases.collections;
    collections.remove_row(&session.caller, &row).await?;
    done()
}

#[derive(Deserialize)]
struct DeleteRowsRequest {
    #[serde(default)]
    ids: Vec<DocumentId>,
}

#[derive(Serialize)]
struct DeletedResponse {
    deleted: usize,
}

async fn delete_rows(
    session: Session,
    Path(id): Path<CollectionId>,
    Body(body): Body<DeleteRowsRequest>,
) -> Reply<DeletedResponse> {
    let collections = &session.cases.collections;
    let deleted = collections.delete_rows(&session.caller, &id, &body.ids);
    let deleted = deleted.await?;
    Ok(Json(DeletedResponse { deleted }))
}

#[derive(Deserialize)]
struct SetRowsRequest {
    #[serde(default)]
    ids: Vec<DocumentId>,
    property_id: String,
    #[serde(default)]
    value: Value,
}

#[derive(Serialize)]
struct UpdatedResponse {
    updated: usize,
}

async fn set_rows(
    session: Session,
    Path(id): Path<CollectionId>,
    Body(body): Body<SetRowsRequest>,
) -> Reply<UpdatedResponse> {
    let collections = &session.cases.collections;
    let updated = collections
        .set_rows_value(
            &session.caller,
            &id,
            &body.ids,
            &body.property_id,
            &body.value,
        )
        .await?;
    Ok(Json(UpdatedResponse { updated }))
}
