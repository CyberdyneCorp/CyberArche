use crate::PostgresFolders;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, WorkspaceId};
use sqlx::query;

impl Record for Folder {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            workspace_id: row.id("workspace_id")?,
            tenant_id: row.id("tenant_id")?,
            name: row.get("name")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
            teamspace_id: row.optional_id("teamspace_id")?,
            parent_folder_id: row.optional_id("parent_folder_id")?,
        })
    }
}

#[async_trait]
impl FolderRepository for PostgresFolders {
    async fn add(&self, folder: &Folder) -> AppResult<()> {
        let insert = query(
            "INSERT INTO folders
                 (id, workspace_id, tenant_id, name, created_by, created_at,
                  teamspace_id, parent_folder_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(folder.id.as_str())
        .bind(folder.workspace_id.as_str())
        .bind(folder.tenant_id.as_str())
        .bind(&folder.name)
        .bind(folder.created_by.as_str())
        .bind(folder.created_at)
        .bind(folder.teamspace_id.as_ref().map(TeamspaceId::as_str))
        .bind(folder.parent_folder_id.as_ref().map(FolderId::as_str));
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

    async fn delete(&self, tenant: &TenantId, id: &FolderId) -> AppResult<()> {
        let delete = query("DELETE FROM folders WHERE id = $1 AND tenant_id = $2");
        let delete = delete.bind(id.as_str()).bind(tenant.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}
