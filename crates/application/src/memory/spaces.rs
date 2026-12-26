use super::documents::MemoryDocuments;
use super::table::Table;
use crate::error::AppResult;
use crate::ports::folders::FolderRepository;
use crate::ports::teamspaces::{FavoriteRepository, TeamspaceRepository};
use anyhow::Context;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_domain::folders::{Folder, GrantedFolder};
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::memberships::FolderGrant;
use cyberarche_domain::placement::{FolderMove, check_new_folder, deleted_with};
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use indexmap::IndexMap;
use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Debug, Default)]
pub struct MemoryFolders {
    folders: Table<FolderId, Folder>,
    grants: Table<(FolderId, UserId), FolderGrant>,
    documents: Arc<MemoryDocuments>,
}

impl MemoryFolders {
    /// Folders whose documents move with them.
    pub fn of(documents: Arc<MemoryDocuments>) -> Self {
        Self {
            documents,
            ..Self::default()
        }
    }

    pub(super) fn ids(&self) -> Vec<FolderId> {
        self.folders.keys()
    }

    /// The folder and all inside it.
    pub(super) fn tree(&self, root: &FolderId) -> Vec<FolderId> {
        let tree = self
            .folders
            .tree(root, |folder| folder.parent_folder_id.as_ref());
        tree.into_iter().map(|folder| folder.id).collect()
    }

    /// Of these folders and of those directly in these teamspaces.
    pub(super) fn workspaces_of(
        &self,
        folders: &[FolderId],
        teamspaces: &[TeamspaceId],
    ) -> HashSet<WorkspaceId> {
        let found = self.folders.select(|folder| {
            let teamspace = folder.teamspace_id.as_ref();
            folders.contains(&folder.id) || teamspace.is_some_and(|id| teamspaces.contains(id))
        });
        found
            .into_iter()
            .map(|folder| folder.workspace_id)
            .collect()
    }

    fn by_name(&self, matches: impl Fn(&Folder) -> bool) -> Vec<Folder> {
        let mut folders = self.folders.select(matches);
        folders.sort_by(|a, b| a.name.cmp(&b.name));
        folders
    }
}

#[async_trait]
impl FolderRepository for MemoryFolders {
    async fn add(&self, folder: &Folder) -> AppResult<()> {
        self.folders.put(folder.id.clone(), folder.clone());
        Ok(())
    }

    async fn create(&self, folder: &Folder) -> AppResult<()> {
        let workspace = &folder.workspace_id;
        let all = self.folders.select(|f| f.workspace_id == *workspace);
        check_new_folder(folder, &all)?;
        self.add(folder).await
    }

    async fn get(&self, tenant: &TenantId, id: &FolderId) -> AppResult<Option<Folder>> {
        Ok(self
            .folders
            .get(id)
            .filter(|folder| folder.tenant_id == *tenant))
    }

    async fn get_any_tenant(&self, id: &FolderId) -> AppResult<Option<Folder>> {
        Ok(self.folders.get(id))
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Folder>> {
        Ok(self.by_name(|f| f.tenant_id == *tenant && f.workspace_id == *workspace))
    }

    async fn list_for_teamspace(
        &self,
        tenant: &TenantId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Vec<Folder>> {
        Ok(self.by_name(|f| f.tenant_id == *tenant && f.teamspace_id.as_ref() == Some(teamspace)))
    }

    async fn update(&self, folder: &Folder) -> AppResult<()> {
        self.folders.update_where(
            |stored| stored.id == folder.id,
            |stored| stored.name.clone_from(&folder.name),
        );
        Ok(())
    }

    async fn relocate(&self, relocation: &FolderMove) -> AppResult<Folder> {
        let workspace = &relocation.folder.workspace_id;
        let all = self.folders.select(|f| f.workspace_id == *workspace);
        let moved = relocation.apply(&all)?;
        for folder in &moved {
            self.folders.put(folder.id.clone(), folder.clone());
        }
        self.documents.follow(relocation, &moved);
        Ok(moved.into_iter().next().context("no moved folder")?)
    }

    async fn delete(&self, tenant: &TenantId, id: &FolderId) -> AppResult<()> {
        if self.get(tenant, id).await?.is_some() {
            let removed = self
                .folders
                .remove_tree(id, |folder| folder.parent_folder_id.as_ref());
            self.grants
                .retain(|grant| !removed.contains(&grant.folder_id));
        }
        Ok(())
    }

    async fn delete_with_documents(&self, folder: &Folder, at: DateTime<Utc>) -> AppResult<()> {
        let workspace = &folder.workspace_id;
        let all = self.folders.select(|f| f.workspace_id == *workspace);
        self.documents
            .trash_inside(&deleted_with(folder, &all)?, at);
        self.delete(&folder.tenant_id, &folder.id).await
    }

    async fn with_above(
        &self,
        tenant: &TenantId,
        folders: &[FolderId],
        user: &UserId,
    ) -> AppResult<Vec<GrantedFolder>> {
        let mut above = IndexMap::new();
        let mut next = folders.to_vec();
        while let Some(id) = next.pop() {
            let folder = self.get(tenant, &id).await?;
            let Some(folder) = folder.filter(|_| !above.contains_key(&id)) else {
                continue;
            };
            next.extend(folder.parent_folder_id.clone());
            let grant = self.grants.get(&(id.clone(), user.clone()));
            let grant = grant.map(|grant| grant.role);
            above.insert(id, GrantedFolder { folder, grant });
        }
        Ok(above.into_values().collect())
    }

    async fn add_grant(&self, grant: &FolderGrant) -> AppResult<()> {
        let key = (grant.folder_id.clone(), grant.user_id.clone());
        self.grants.put(key, grant.clone());
        Ok(())
    }

    async fn grant(&self, folder: &FolderId, user: &UserId) -> AppResult<Option<FolderGrant>> {
        Ok(self.grants.get(&(folder.clone(), user.clone())))
    }

    async fn list_grants(&self, folders: &[FolderId]) -> AppResult<Vec<FolderGrant>> {
        let mut grants = self
            .grants
            .select(|grant| folders.contains(&grant.folder_id));
        grants.sort_by_key(|grant| (grant.granted_at, grant.user_id.clone()));
        Ok(grants)
    }

    async fn grants_for_user(&self, user: &UserId) -> AppResult<Vec<FolderGrant>> {
        let mut grants = self.grants.select(|grant| grant.user_id == *user);
        grants.sort_by_key(|grant| Reverse(grant.granted_at));
        Ok(grants)
    }

    async fn remove_grant(&self, folder: &FolderId, user: &UserId) -> AppResult<bool> {
        let removed = self.grants.remove(&(folder.clone(), user.clone()));
        Ok(removed.is_some())
    }
}

#[derive(Debug, Default)]
pub struct MemoryTeamspaces {
    teamspaces: Table<TeamspaceId, Teamspace>,
    members: Table<(TeamspaceId, UserId), TeamspaceMembership>,
}

impl MemoryTeamspaces {
    pub(super) fn ids(&self) -> Vec<TeamspaceId> {
        self.teamspaces.keys()
    }

    pub(super) fn ids_in(&self, workspace: &WorkspaceId) -> Vec<TeamspaceId> {
        let inside = self
            .teamspaces
            .select(|teamspace| teamspace.workspace_id == *workspace);
        inside.into_iter().map(|teamspace| teamspace.id).collect()
    }
}

#[async_trait]
impl TeamspaceRepository for MemoryTeamspaces {
    async fn add(&self, teamspace: &Teamspace) -> AppResult<()> {
        self.teamspaces.put(teamspace.id.clone(), teamspace.clone());
        Ok(())
    }

    async fn get(&self, tenant: &TenantId, id: &TeamspaceId) -> AppResult<Option<Teamspace>> {
        Ok(self
            .teamspaces
            .get(id)
            .filter(|teamspace| teamspace.tenant_id == *tenant))
    }

    async fn get_any_tenant(&self, id: &TeamspaceId) -> AppResult<Option<Teamspace>> {
        Ok(self.teamspaces.get(id))
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Teamspace>> {
        Ok(self
            .teamspaces
            .select(|t| t.tenant_id == *tenant && t.workspace_id == *workspace))
    }

    async fn add_member(&self, membership: &TeamspaceMembership) -> AppResult<()> {
        let key = (membership.teamspace_id.clone(), membership.user_id.clone());
        self.members.put(key, membership.clone());
        Ok(())
    }

    async fn remove_member(&self, teamspace: &TeamspaceId, user: &UserId) -> AppResult<()> {
        self.members.remove(&(teamspace.clone(), user.clone()));
        Ok(())
    }

    async fn member_role(
        &self,
        teamspace: &TeamspaceId,
        user: &UserId,
    ) -> AppResult<Option<TeamspaceMembership>> {
        Ok(self.members.get(&(teamspace.clone(), user.clone())))
    }

    async fn member_roles(
        &self,
        teamspaces: &[TeamspaceId],
        user: &UserId,
    ) -> AppResult<Vec<TeamspaceMembership>> {
        Ok(self
            .members
            .select(|member| member.user_id == *user && teamspaces.contains(&member.teamspace_id)))
    }

    async fn members(&self, teamspace: &TeamspaceId) -> AppResult<Vec<TeamspaceMembership>> {
        Ok(self
            .members
            .select(|member| member.teamspace_id == *teamspace))
    }

    async fn teamspaces_for_user(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<Vec<Teamspace>> {
        let mut teamspaces = self.list_for_workspace(tenant, workspace).await?;
        teamspaces.retain(|t| self.members.get(&(t.id.clone(), user.clone())).is_some());
        Ok(teamspaces)
    }

    async fn delete(&self, tenant: &TenantId, id: &TeamspaceId) -> AppResult<()> {
        if self.get(tenant, id).await?.is_some() {
            self.teamspaces.remove(id);
            self.members.retain(|member| member.teamspace_id != *id);
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryFavorites(Table<(UserId, DocumentId), (UserId, DocumentId)>);

#[async_trait]
impl FavoriteRepository for MemoryFavorites {
    async fn add(&self, user: &UserId, document: &DocumentId) -> AppResult<()> {
        let favorite = (user.clone(), document.clone());
        self.0.put(favorite.clone(), favorite);
        Ok(())
    }

    async fn remove(&self, user: &UserId, document: &DocumentId) -> AppResult<()> {
        self.0.remove(&(user.clone(), document.clone()));
        Ok(())
    }

    async fn list_for_user(&self, user: &UserId) -> AppResult<Vec<DocumentId>> {
        let own = self.0.select(|(owner, _)| owner == user);
        Ok(own.into_iter().map(|(_, document)| document).collect())
    }

    async fn is_favorite(&self, user: &UserId, document: &DocumentId) -> AppResult<bool> {
        Ok(self.0.get(&(user.clone(), document.clone())).is_some())
    }
}
