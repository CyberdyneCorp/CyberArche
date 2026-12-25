//! Writing rows. Each row is a document, so the document rules apply too.

use super::values::{coerce, relation_ids, settable};
use super::{CollectionUseCases, RowTitle};
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::use_cases::documents::CreateDocument;
use cyberarche_domain::collections::{Collection, PropertyDef, PropertyType};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{CollectionId, DocumentId, TenantId};
use cyberarche_domain::memberships::Role;
use serde_json::{Map, Value};
use std::collections::HashMap;

impl CollectionUseCases {
    pub async fn add_row(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        title: &str,
    ) -> AppResult<Document> {
        let collection = self.require(caller, id, Role::Editor).await?;
        let new = CreateDocument {
            workspace_id: collection.workspace_id,
            title: title.to_owned(),
            parent_id: None,
            teamspace_id: None,
            folder_id: None,
        };
        let row = Document {
            collection_id: Some(collection.id),
            ..self.documents.create(caller, new).await?
        };
        self.document_rows.update(&row).await?;
        Ok(row)
    }

    /// Sets several properties of a row; nothing is stored if one is invalid.
    pub async fn set_row_values(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        values: &Map<String, Value>,
    ) -> AppResult<Document> {
        let (row, collection) = self.require_row(caller, document).await?;
        let mut properties = row.properties.clone();
        for (property_id, value) in values {
            let property = settable(&collection, property_id)?;
            let stored = match property.kind {
                PropertyType::Relation => {
                    self.valid_links(&caller.tenant_id, property, value).await?
                }
                _ => coerce(property, value)?,
            };
            properties.insert(property_id.clone(), stored);
        }
        let row = row.with_properties(properties, self.clock.now());
        self.document_rows.update(&row).await?;
        Ok(row)
    }

    pub async fn set_row_value(
        &self,
        caller: &CallerContext,
        document: &DocumentId,
        property_id: &str,
        value: &Value,
    ) -> AppResult<Document> {
        let values = Map::from_iter([(property_id.to_owned(), value.clone())]);
        self.set_row_values(caller, document, &values).await
    }

    /// Moves the row's document to the trash, which hides it from views.
    pub async fn remove_row(&self, caller: &CallerContext, document: &DocumentId) -> AppResult<()> {
        self.documents.trash(caller, document).await?;
        Ok(())
    }

    /// Trashes the ids that are live rows of the collection, skips the others,
    /// and returns how many were trashed.
    pub async fn delete_rows(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        documents: &[DocumentId],
    ) -> AppResult<usize> {
        self.require(caller, id, Role::Viewer).await?;
        let rows = self.live_rows(&caller.tenant_id, id, documents).await?;
        for row in &rows {
            self.documents.trash(caller, row).await?;
        }
        Ok(rows.len())
    }

    /// Sets one property on the ids that are live rows of the collection, skips
    /// the others, and returns how many were set. An invalid property or value
    /// fails before any row changes.
    pub async fn set_rows_value(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
        documents: &[DocumentId],
        property_id: &str,
        value: &Value,
    ) -> AppResult<usize> {
        let collection = self.require(caller, id, Role::Viewer).await?;
        let property = settable(&collection, property_id)?;
        if property.kind != PropertyType::Relation {
            coerce(property, value)?;
        }
        let rows = self.live_rows(&caller.tenant_id, id, documents).await?;
        for row in &rows {
            self.set_row_value(caller, row, property_id, value).await?;
        }
        Ok(rows.len())
    }

    /// The live rows a relation can link to.
    pub async fn list_rows(
        &self,
        caller: &CallerContext,
        id: &CollectionId,
    ) -> AppResult<Vec<RowTitle>> {
        self.require(caller, id, Role::Viewer).await?;
        let rows = self
            .document_rows
            .list_by_collection(&caller.tenant_id, id)
            .await?;
        Ok(rows.into_iter().map(|row| (row.id, row.title)).collect())
    }

    /// Keeps the links to live rows of the relation's target collection.
    async fn valid_links(
        &self,
        tenant: &TenantId,
        relation: &PropertyDef,
        value: &Value,
    ) -> AppResult<Value> {
        let target = relation.relation_collection_id.as_str().into();
        let ids = self
            .live_rows(tenant, &target, &relation_ids(value))
            .await?;
        Ok(ids.iter().map(|id| id.as_str()).collect())
    }

    /// The ids that are live rows of the collection, in the given order. Access to
    /// each row is checked when it is changed.
    async fn live_rows(
        &self,
        tenant: &TenantId,
        collection: &CollectionId,
        ids: &[DocumentId],
    ) -> AppResult<Vec<DocumentId>> {
        let documents = self.document_rows.get_many(tenant, ids).await?;
        let found: HashMap<&DocumentId, &Document> = documents
            .iter()
            .map(|document| (&document.id, document))
            .collect();
        let is_row = |id: &&DocumentId| {
            found.get(id).is_some_and(|document| {
                !document.trashed && document.collection_id.as_ref() == Some(collection)
            })
        };
        Ok(ids.iter().filter(is_row).cloned().collect())
    }

    async fn require_row(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<(Document, Collection)> {
        let tenant = &caller.tenant_id;
        let document = self
            .document_rows
            .get(tenant, id)
            .await?
            .filter(|document| !document.trashed)
            .ok_or_else(|| AppError::not_found("row not found"))?;
        self.access
            .require_document(caller, &document, Role::Editor)
            .await?;
        let Some(collection) = &document.collection_id else {
            return Err(AppError::validation("document is not a collection row"));
        };
        let collection = self
            .collections
            .get(tenant, collection)
            .await?
            .ok_or_else(|| AppError::not_found("collection not found"))?;
        Ok((document, collection))
    }
}
