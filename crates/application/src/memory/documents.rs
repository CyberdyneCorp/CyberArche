use super::table::Table;
use crate::error::AppResult;
use crate::ports::repositories::{DocumentRepository, MembershipRepository, WorkspaceRepository};
use anyhow::Context;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{
    CollectionId, DocumentId, FolderId, TeamspaceId, TenantId, UserId, WorkspaceId,
};
use cyberarche_domain::memberships::{DocumentGrant, WorkspaceMembership};
use cyberarche_domain::placement::{
    Container, DocumentMove, FolderMove, check_new_document, purged_with, unmoved,
};
use cyberarche_domain::teamspaces::Teamspace;
use cyberarche_domain::workspaces::Workspace;
use std::cmp::Reverse;
use std::collections::HashSet;

#[derive(Debug, Default)]
pub struct MemoryWorkspaces(Table<WorkspaceId, Workspace>);

impl MemoryWorkspaces {
    pub(super) fn ids(&self) -> Vec<WorkspaceId> {
        self.0.keys()
    }
}

#[async_trait]
impl WorkspaceRepository for MemoryWorkspaces {
    async fn add(&self, workspace: &Workspace) -> AppResult<()> {
        self.update(workspace).await
    }

    async fn get(&self, tenant: &TenantId, id: &WorkspaceId) -> AppResult<Option<Workspace>> {
        Ok(self
            .0
            .get(id)
            .filter(|workspace| workspace.tenant_id == *tenant))
    }

    async fn get_any_tenant(&self, id: &WorkspaceId) -> AppResult<Option<Workspace>> {
        Ok(self.0.get(id))
    }

    async fn list_for_tenant(&self, tenant: &TenantId) -> AppResult<Vec<Workspace>> {
        Ok(self.0.select(|workspace| workspace.tenant_id == *tenant))
    }

    async fn update(&self, workspace: &Workspace) -> AppResult<()> {
        self.0.put(workspace.id.clone(), workspace.clone());
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryDocuments(Table<DocumentId, Document>);

impl MemoryDocuments {
    pub(super) fn ids(&self) -> Vec<DocumentId> {
        self.0.keys()
    }

    /// Of the documents directly in these folders or teamspaces, without the trash.
    pub(super) fn workspaces_of(
        &self,
        folders: &[FolderId],
        teamspaces: &[TeamspaceId],
    ) -> HashSet<WorkspaceId> {
        let found = self.0.select(|document| {
            let folder = document.folder_id.as_ref();
            let teamspace = document.teamspace_id.as_ref();
            let is_inside = folder.is_some_and(|id| folders.contains(id))
                || teamspace.is_some_and(|id| teamspaces.contains(id));
            is_inside && !document.trashed
        });
        let workspaces = found.into_iter().map(|document| document.workspace_id);
        workspaces.collect()
    }

    /// Puts the documents that move with a folder where it is now.
    pub(super) fn follow(&self, relocation: &FolderMove, moved: &[Folder]) {
        let folders = moved.iter().map(|folder| &folder.id).collect();
        self.0.update_where(
            |document| relocation.takes_along(document, &folders),
            |document| {
                let to = Container {
                    scope: relocation.to.scope.clone(),
                    folder_id: document.folder_id.clone(),
                };
                *document = document.clone().placed(&to);
            },
        );
    }

    /// Trashes the documents in these folders and takes them out.
    pub(super) fn trash_inside(&self, folders: &[&FolderId], at: DateTime<Utc>) {
        self.0.update_where(
            |document| {
                let folder = document.folder_id.as_ref();
                !document.trashed && folder.is_some_and(|folder| folders.contains(&folder))
            },
            |document| {
                document.folder_id = None;
                *document = document.clone().trash(at);
            },
        );
    }

    fn live(&self, tenant: &TenantId, matches: impl Fn(&Document) -> bool) -> Vec<Document> {
        self.0.select(|document| {
            document.tenant_id == *tenant && !document.trashed && matches(document)
        })
    }

    fn by_position(&self, tenant: &TenantId, matches: impl Fn(&Document) -> bool) -> Vec<Document> {
        let mut documents = self.live(tenant, matches);
        documents.sort_by_key(|document| document.position);
        documents
    }
}

#[async_trait]
impl DocumentRepository for MemoryDocuments {
    async fn add(&self, document: &Document) -> AppResult<()> {
        self.0.put(document.id.clone(), document.clone());
        Ok(())
    }

    // Folders are stored elsewhere, and in memory nothing moves one in between.
    async fn create(&self, document: &Document) -> AppResult<()> {
        if let Some(parent) = &document.parent_id {
            check_new_document(document, self.0.get(parent).as_ref(), None)?;
        }
        self.add(document).await
    }

    async fn get(&self, tenant: &TenantId, id: &DocumentId) -> AppResult<Option<Document>> {
        Ok(self
            .0
            .get(id)
            .filter(|document| document.tenant_id == *tenant))
    }

    async fn get_many(&self, tenant: &TenantId, ids: &[DocumentId]) -> AppResult<Vec<Document>> {
        Ok(self
            .0
            .select(|document| document.tenant_id == *tenant && ids.contains(&document.id)))
    }

    async fn get_any_tenant(&self, id: &DocumentId) -> AppResult<Option<Document>> {
        Ok(self.0.get(id))
    }

    async fn get_many_any_tenant(&self, ids: &[DocumentId]) -> AppResult<Vec<Document>> {
        Ok(self.0.select(|document| ids.contains(&document.id)))
    }

    async fn children(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        parent: Option<&DocumentId>,
    ) -> AppResult<Vec<Document>> {
        Ok(self.by_position(tenant, |document| {
            document.workspace_id == *workspace && document.parent_id.as_ref() == parent
        }))
    }

    async fn list_trashed(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        Ok(self.0.select(|document| {
            document.tenant_id == *tenant && document.workspace_id == *workspace && document.trashed
        }))
    }

    async fn list_in_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        let mut documents = self.live(tenant, |document| document.workspace_id == *workspace);
        documents.sort_by_key(|document| document.title.to_lowercase());
        Ok(documents)
    }

    async fn list_private(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        owner: &UserId,
    ) -> AppResult<Vec<Document>> {
        Ok(self.by_position(tenant, |document| {
            document.workspace_id == *workspace
                && document.folder_id.is_none()
                && document.private_owner() == Some(owner)
        }))
    }

    async fn list_for_teamspace(
        &self,
        tenant: &TenantId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Vec<Document>> {
        Ok(self.by_position(tenant, |document| {
            document.teamspace_id.as_ref() == Some(teamspace)
        }))
    }

    async fn list_for_folder(
        &self,
        tenant: &TenantId,
        folder: &FolderId,
    ) -> AppResult<Vec<Document>> {
        Ok(self.live(tenant, |document| {
            document.folder_id.as_ref() == Some(folder)
        }))
    }

    async fn list_by_collection(
        &self,
        tenant: &TenantId,
        collection: &CollectionId,
    ) -> AppResult<Vec<Document>> {
        Ok(self.by_position(tenant, |document| {
            document.collection_id.as_ref() == Some(collection)
        }))
    }

    async fn update(&self, document: &Document) -> AppResult<()> {
        self.0.update_where(
            |stored| stored.id == document.id,
            |stored| {
                stored.title.clone_from(&document.title);
                stored.collection_id.clone_from(&document.collection_id);
                stored.properties.clone_from(&document.properties);
                stored.updated_at = document.updated_at;
            },
        );
        Ok(())
    }

    async fn set_trashed(
        &self,
        document: &Document,
        trashed: bool,
        at: DateTime<Utc>,
    ) -> AppResult<Document> {
        let stored = unmoved(self.0.get(&document.id), document)?;
        let changed = stored.with_trashed(trashed, at);
        self.add(&changed).await?;
        Ok(changed)
    }

    async fn trash_teamspace(&self, teamspace: &Teamspace, at: DateTime<Utc>) -> AppResult<()> {
        self.0.update_where(
            |document| !document.trashed && document.teamspace_id.as_ref() == Some(&teamspace.id),
            |document| {
                (document.teamspace_id, document.folder_id) = (None, None);
                *document = document.clone().trash(at);
            },
        );
        Ok(())
    }

    async fn relocate(&self, relocation: &DocumentMove) -> AppResult<Document> {
        let id = &relocation.document.id;
        let subtree = self.0.tree(id, |document| document.parent_id.as_ref());
        let parent = relocation.parent_id.as_ref();
        let parent = parent.and_then(|parent| self.0.get(parent));
        let moved = relocation.apply(subtree, parent.as_ref())?;
        for document in &moved {
            self.0.put(document.id.clone(), document.clone());
        }
        Ok(moved.into_iter().next().context("no moved document")?)
    }

    async fn set_positions(
        &self,
        positions: &[(DocumentId, i32)],
        updated_at: DateTime<Utc>,
    ) -> AppResult<()> {
        for (id, position) in positions {
            self.0.update_where(
                |document| document.id == *id,
                |document| {
                    document.position = *position;
                    document.updated_at = updated_at;
                },
            );
        }
        Ok(())
    }

    async fn search_by_title(
        &self,
        tenant: &TenantId,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> AppResult<Vec<Document>> {
        let needle = query.to_lowercase();
        let mut found = self.live(tenant, |document| {
            document.title.to_lowercase().contains(&needle)
        });
        found.sort_by(|a, b| (&a.title, &a.id).cmp(&(&b.title, &b.id)));
        Ok(found.into_iter().skip(offset).take(limit).collect())
    }

    async fn purge(&self, document: &Document) -> AppResult<Vec<DocumentId>> {
        let subtree = self
            .0
            .tree(&document.id, |document| document.parent_id.as_ref());
        let purged = purged_with(document, &subtree)?;
        self.0.retain(|document| !purged.contains(&document.id));
        self.0.update_where(
            |document| {
                let parent = document.parent_id.as_ref();
                parent.is_some_and(|parent| purged.contains(parent))
            },
            |document| {
                document.parent_id = None;
                document.trashed_from_parent_id = None;
            },
        );
        Ok(purged)
    }
}

#[derive(Debug, Default)]
pub struct MemoryMemberships {
    workspaces: Table<(WorkspaceId, UserId), WorkspaceMembership>,
    documents: Table<(DocumentId, UserId), DocumentGrant>,
}

#[async_trait]
impl MembershipRepository for MemoryMemberships {
    async fn add_workspace_member(&self, membership: &WorkspaceMembership) -> AppResult<()> {
        let key = (membership.workspace_id.clone(), membership.user_id.clone());
        self.workspaces.put(key, membership.clone());
        Ok(())
    }

    async fn workspace_role(
        &self,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<Option<WorkspaceMembership>> {
        Ok(self.workspaces.get(&(workspace.clone(), user.clone())))
    }

    async fn workspace_roles(
        &self,
        workspaces: &[WorkspaceId],
        user: &UserId,
    ) -> AppResult<Vec<WorkspaceMembership>> {
        Ok(self
            .workspaces
            .select(|member| member.user_id == *user && workspaces.contains(&member.workspace_id)))
    }

    async fn list_workspace_members(
        &self,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<WorkspaceMembership>> {
        let mut members = self
            .workspaces
            .select(|member| member.workspace_id == *workspace);
        members.sort_by_key(|member| (member.granted_at, member.user_id.clone()));
        Ok(members)
    }

    async fn remove_workspace_member(
        &self,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<()> {
        self.workspaces.remove(&(workspace.clone(), user.clone()));
        Ok(())
    }

    async fn add_document_grant(&self, grant: &DocumentGrant) -> AppResult<()> {
        self.documents.put(
            (grant.document_id.clone(), grant.user_id.clone()),
            grant.clone(),
        );
        Ok(())
    }

    async fn document_grant(
        &self,
        document: &DocumentId,
        user: &UserId,
    ) -> AppResult<Option<DocumentGrant>> {
        Ok(self.documents.get(&(document.clone(), user.clone())))
    }

    async fn document_grants(
        &self,
        documents: &[DocumentId],
        user: &UserId,
    ) -> AppResult<Vec<DocumentGrant>> {
        Ok(self
            .documents
            .select(|grant| grant.user_id == *user && documents.contains(&grant.document_id)))
    }

    async fn list_document_grants(&self, document: &DocumentId) -> AppResult<Vec<DocumentGrant>> {
        let mut grants = self
            .documents
            .select(|grant| grant.document_id == *document);
        grants.sort_by_key(|grant| (grant.granted_at, grant.user_id.clone()));
        Ok(grants)
    }

    async fn remove_document_grant(&self, document: &DocumentId, user: &UserId) -> AppResult<bool> {
        let removed = self.documents.remove(&(document.clone(), user.clone()));
        Ok(removed.is_some())
    }

    async fn document_grants_for_user(&self, user: &UserId) -> AppResult<Vec<DocumentGrant>> {
        let mut grants = self.documents.select(|grant| grant.user_id == *user);
        grants.sort_by_key(|grant| Reverse(grant.granted_at));
        Ok(grants)
    }
}
