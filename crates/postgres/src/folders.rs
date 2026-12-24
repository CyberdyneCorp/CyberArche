use crate::PostgresFolders;
use crate::database::{Columns, Record, Statement, all_in, commit, execute_in, lock_moves};
use anyhow::Context;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::placement::{FolderMove, Scope};
use sqlx::query;

impl Record for Folder {
    fn read(row: &Columns) -> AppResult<Self> {
        let created_by: UserId = row.id("created_by")?;
        Ok(Self {
            // Versions before migration 0025 store no owner.
            owner_id: row
                .optional_id("owner_id")?
                .unwrap_or_else(|| created_by.clone()),
            created_by,
            id: row.id("id")?,
            workspace_id: row.id("workspace_id")?,
            tenant_id: row.id("tenant_id")?,
            name: row.get("name")?,
            created_at: row.get("created_at")?,
            teamspace_id: row.optional_id("teamspace_id")?,
            parent_folder_id: row.optional_id("parent_folder_id")?,
        })
    }
}

/// Binds the folders and their new teamspace and owner, `$1` to `$3`.
fn place<'q>(
    statement: Statement<'q>,
    folders: &[&'q FolderId],
    scope: &'q Scope,
) -> Statement<'q> {
    let folders: Vec<&str> = folders.iter().map(|id| id.as_str()).collect();
    statement
        .bind(folders)
        .bind(scope.teamspace().map(TeamspaceId::as_str))
        .bind(scope.owner().map(UserId::as_str))
}

#[async_trait]
impl FolderRepository for PostgresFolders {
    async fn add(&self, folder: &Folder) -> AppResult<()> {
        let insert = query(
            "INSERT INTO folders
                 (id, workspace_id, tenant_id, name, created_by, created_at,
                  teamspace_id, parent_folder_id, owner_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(folder.id.as_str())
        .bind(folder.workspace_id.as_str())
        .bind(folder.tenant_id.as_str())
        .bind(&folder.name)
        .bind(folder.created_by.as_str())
        .bind(folder.created_at)
        .bind(folder.teamspace_id.as_ref().map(TeamspaceId::as_str))
        .bind(folder.parent_folder_id.as_ref().map(FolderId::as_str))
        .bind(folder.owner_id.as_str());
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, tenant: &TenantId, id: &FolderId) -> AppResult<Option<Folder>> {
        let select = query("SELECT * FROM folders WHERE id = $1 AND tenant_id = $2");
        self.0
            .first(select.bind(id.as_str()).bind(tenant.as_str()))
            .await
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Folder>> {
        let select =
            query("SELECT * FROM folders WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY name");
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn list_for_teamspace(
        &self,
        tenant: &TenantId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Vec<Folder>> {
        let select =
            query("SELECT * FROM folders WHERE tenant_id = $1 AND teamspace_id = $2 ORDER BY name");
        let select = select.bind(tenant.as_str()).bind(teamspace.as_str());
        self.0.all(select).await
    }

    async fn update(&self, folder: &Folder) -> AppResult<()> {
        let update = query("UPDATE folders SET name = $2 WHERE id = $1");
        let update = update.bind(folder.id.as_str()).bind(&folder.name);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn relocate(&self, relocation: &FolderMove) -> AppResult<Folder> {
        let (from, to) = (relocation.folder.scope(), &relocation.to);
        let workspace = &relocation.folder.workspace_id;
        let mut transaction = self.0.begin().await?;
        lock_moves(&mut transaction, workspace).await?;
        let all = query("SELECT * FROM folders WHERE workspace_id = $1");
        let all = all_in(&mut transaction, all.bind(workspace.as_str())).await?;
        let moved = relocation.apply(&all)?;

        let ids: Vec<_> = moved.iter().map(|folder| &folder.id).collect();
        let folders = query(
            "UPDATE folders SET teamspace_id = $2, owner_id = COALESCE($3, owner_id)
             WHERE id = ANY($1)",
        );
        // As in `FolderMove::takes_along`.
        let documents = query(
            "UPDATE documents SET teamspace_id = $2, owner_id = COALESCE($3, owner_id)
             WHERE folder_id = ANY($1) AND teamspace_id IS NOT DISTINCT FROM $4
               AND ($5::text IS NULL OR COALESCE(owner_id, created_by) = $5)",
        );
        let documents = place(documents, &ids, &to.scope)
            .bind(from.teamspace().map(TeamspaceId::as_str))
            .bind(from.owner().map(UserId::as_str));
        execute_in(&mut transaction, documents).await?;
        execute_in(&mut transaction, place(folders, &ids, &to.scope)).await?;
        let parent = query("UPDATE folders SET parent_folder_id = $2 WHERE id = $1")
            .bind(relocation.folder.id.as_str())
            .bind(to.folder_id.as_ref().map(FolderId::as_str));
        execute_in(&mut transaction, parent).await?;
        commit(transaction).await?;
        Ok(moved.into_iter().next().context("no moved folder")?)
    }

    async fn delete(&self, tenant: &TenantId, id: &FolderId) -> AppResult<()> {
        let delete = query("DELETE FROM folders WHERE id = $1 AND tenant_id = $2");
        let delete = delete.bind(id.as_str()).bind(tenant.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}
