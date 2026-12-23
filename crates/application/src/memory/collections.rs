use super::table::Table;
use crate::error::AppResult;
use crate::ports::collections::{CollectionRepository, ReminderStateRepository};
use async_trait::async_trait;
use cyberarche_domain::collections::Collection;
use cyberarche_domain::ids::{CollectionId, DocumentId, TenantId, WorkspaceId};

#[derive(Debug, Default)]
pub struct MemoryCollections(Table<CollectionId, Collection>);

impl MemoryCollections {
    fn by_age(&self, matches: impl Fn(&Collection) -> bool) -> Vec<Collection> {
        let mut collections = self.0.select(matches);
        collections.sort_by_key(|collection| collection.created_at);
        collections
    }
}

#[async_trait]
impl CollectionRepository for MemoryCollections {
    async fn add(&self, collection: &Collection) -> AppResult<()> {
        self.update(collection).await
    }

    async fn get(&self, tenant: &TenantId, id: &CollectionId) -> AppResult<Option<Collection>> {
        let found = self.0.get(id);
        Ok(found.filter(|collection| collection.tenant_id == *tenant))
    }

    async fn list_in_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Collection>> {
        Ok(self.by_age(|collection| {
            collection.tenant_id == *tenant && collection.workspace_id == *workspace
        }))
    }

    async fn list_all(&self) -> AppResult<Vec<Collection>> {
        Ok(self.by_age(|_| true))
    }

    async fn update(&self, collection: &Collection) -> AppResult<()> {
        self.0.put(collection.id.clone(), collection.clone());
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &CollectionId) -> AppResult<()> {
        if self.get(tenant, id).await?.is_some() {
            self.0.remove(id);
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryReminderState(Table<(DocumentId, String), String>);

#[async_trait]
impl ReminderStateRepository for MemoryReminderState {
    async fn was_reminded(
        &self,
        document: &DocumentId,
        property: &str,
        value: &str,
    ) -> AppResult<bool> {
        let last = self.0.get(&(document.clone(), property.to_owned()));
        Ok(last.as_deref() == Some(value))
    }

    async fn mark_reminded(
        &self,
        document: &DocumentId,
        property: &str,
        value: &str,
    ) -> AppResult<()> {
        let key = (document.clone(), property.to_owned());
        self.0.put(key, value.to_owned());
        Ok(())
    }
}
