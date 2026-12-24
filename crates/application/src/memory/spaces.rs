use super::documents::MemoryDocuments;
use super::table::Table;
use crate::error::AppResult;
use crate::ports::folders::FolderRepository;
use crate::ports::teamspaces::{FavoriteRepository, TeamspaceRepository};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::placement::FolderMove;
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use std::sync::Arc;

#[derive(Debug, Default)]
pub struct MemoryFolders {
    folders: Table<FolderId, Folder>,
    documents: Arc<MemoryDocuments>,
}

impl MemoryFolders {
    /// Folders whose documents move with them.
    pub fn of(documents: Arc<MemoryDocuments>) -> Self {
        Self {
            folders: Table::default(),
            documents,
        }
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
        self.update(folder).await
    }

    async fn get(&self, tenant: &TenantId, id: &FolderId) -> AppResult<Option<Folder>> {
        Ok(self
            .folders
            .get(id)
            .filter(|folder| folder.tenant_id == *tenant))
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
        self.folders.put(folder.id.clone(), folder.clone());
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
            self.folders
                .remove_tree(id, |folder| folder.parent_folder_id.as_ref());
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct MemoryTeamspaces {
    teamspaces: Table<TeamspaceId, Teamspace>,
    members: Table<(TeamspaceId, UserId), TeamspaceMembership>,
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
