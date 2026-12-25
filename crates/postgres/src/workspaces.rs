use crate::PostgresWorkspaces;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::repositories::WorkspaceRepository;
use cyberarche_domain::ids::{TenantId, WorkspaceId};
use cyberarche_domain::workspaces::Workspace;
use sqlx::query;

impl Record for Workspace {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            name: row.get("name")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
            rag_project_slug: row.get("rag_project_slug")?,
        })
    }
}

#[async_trait]
impl WorkspaceRepository for PostgresWorkspaces {
    async fn add(&self, workspace: &Workspace) -> AppResult<()> {
        let insert = query(
            "INSERT INTO workspaces (id, tenant_id, name, created_by, created_at, rag_project_slug)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(workspace.id.as_str())
        .bind(workspace.tenant_id.as_str())
        .bind(&workspace.name)
        .bind(workspace.created_by.as_str())
        .bind(workspace.created_at)
        .bind(&workspace.rag_project_slug);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, tenant: &TenantId, id: &WorkspaceId) -> AppResult<Option<Workspace>> {
        let select = query("SELECT * FROM workspaces WHERE id = $1 AND tenant_id = $2");
        self.0
            .first(select.bind(id.as_str()).bind(tenant.as_str()))
            .await
    }

    async fn get_any_tenant(&self, id: &WorkspaceId) -> AppResult<Option<Workspace>> {
        let select = query("SELECT * FROM workspaces WHERE id = $1");
        self.0.first(select.bind(id.as_str())).await
    }

    async fn list_for_tenant(&self, tenant: &TenantId) -> AppResult<Vec<Workspace>> {
        let select = query("SELECT * FROM workspaces WHERE tenant_id = $1 ORDER BY created_at");
        self.0.all(select.bind(tenant.as_str())).await
    }

    async fn update(&self, workspace: &Workspace) -> AppResult<()> {
        let update = query("UPDATE workspaces SET name = $2, rag_project_slug = $3 WHERE id = $1")
            .bind(workspace.id.as_str())
            .bind(&workspace.name)
            .bind(&workspace.rag_project_slug);
        self.0.execute(update).await?;
        Ok(())
    }
}
