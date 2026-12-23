use crate::PostgresTemplates;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::templates::TemplateRepository;
use cyberarche_domain::ids::{TemplateId, TenantId, WorkspaceId};
use cyberarche_domain::templates::Template;
use sqlx::query;
use sqlx::types::Json;

impl Record for Template {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            workspace_id: row.id("workspace_id")?,
            name: row.get("name")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
            content: row.json("content")?,
        })
    }
}

#[async_trait]
impl TemplateRepository for PostgresTemplates {
    async fn add(&self, template: &Template) -> AppResult<()> {
        let insert = query(
            "INSERT INTO templates
                 (id, tenant_id, workspace_id, name, created_by, created_at, content)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(template.id.as_str())
        .bind(template.tenant_id.as_str())
        .bind(template.workspace_id.as_str())
        .bind(&template.name)
        .bind(template.created_by.as_str())
        .bind(template.created_at)
        .bind(Json(&template.content));
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Template>> {
        let select = query(
            "SELECT * FROM templates
             WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at DESC",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn get(&self, tenant: &TenantId, id: &TemplateId) -> AppResult<Option<Template>> {
        let select = query("SELECT * FROM templates WHERE tenant_id = $1 AND id = $2");
        self.0
            .first(select.bind(tenant.as_str()).bind(id.as_str()))
            .await
    }

    async fn delete(&self, tenant: &TenantId, id: &TemplateId) -> AppResult<()> {
        let delete = query("DELETE FROM templates WHERE tenant_id = $1 AND id = $2");
        let delete = delete.bind(tenant.as_str()).bind(id.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}
