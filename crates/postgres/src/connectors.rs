use crate::PostgresConnectors;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::ports::mcp::ConnectorRepository;
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::connectors::Connector;
use cyberarche_domain::ids::{ConnectorId, DocumentId, TenantId, WorkspaceId};
use sqlx::{query, query_scalar};

impl Record for Connector {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            workspace_id: row.id("workspace_id")?,
            name: row.get("name")?,
            slug: row.get("slug")?,
            endpoint: row.get("endpoint")?,
            enabled: row.get("enabled")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
            document_id: row.optional_id("document_id")?,
        })
    }
}

#[async_trait]
impl ConnectorRepository for PostgresConnectors {
    async fn add(&self, connector: &Connector, encrypted_credentials: &[u8]) -> AppResult<()> {
        let insert = query(
            "INSERT INTO mcp_connectors
                 (id, tenant_id, workspace_id, name, slug, endpoint,
                  credentials_encrypted, enabled, created_by, created_at, document_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(connector.id.as_str())
        .bind(connector.tenant_id.as_str())
        .bind(connector.workspace_id.as_str())
        .bind(&connector.name)
        .bind(&connector.slug)
        .bind(&connector.endpoint)
        .bind(encrypted_credentials)
        .bind(connector.enabled)
        .bind(connector.created_by.as_str())
        .bind(connector.created_at)
        .bind(connector.document_id.as_ref().map(DocumentId::as_str));
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, tenant: &TenantId, id: &ConnectorId) -> AppResult<Option<Connector>> {
        let select = query("SELECT * FROM mcp_connectors WHERE id = $1 AND tenant_id = $2");
        self.0
            .first(select.bind(id.as_str()).bind(tenant.as_str()))
            .await
    }

    async fn credentials(&self, id: &ConnectorId) -> AppResult<Vec<u8>> {
        let select = query_scalar("SELECT credentials_encrypted FROM mcp_connectors WHERE id = $1");
        let stored = select.bind(id.as_str()).fetch_optional(self.0.pool()).await;
        let stored: Option<Option<Vec<u8>>> = stored.map_err(anyhow::Error::from)?;
        let credentials = stored.flatten();
        credentials.ok_or_else(|| AppError::not_found("connector not found"))
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Connector>> {
        let select = query(
            "SELECT * FROM mcp_connectors
             WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn by_slug(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        slug: &str,
    ) -> AppResult<Option<Connector>> {
        let select = query(
            "SELECT * FROM mcp_connectors
             WHERE tenant_id = $1 AND workspace_id = $2 AND slug = $3",
        )
        .bind(tenant.as_str())
        .bind(workspace.as_str())
        .bind(slug);
        self.0.first(select).await
    }

    async fn update(&self, connector: &Connector) -> AppResult<()> {
        let update = query("UPDATE mcp_connectors SET name = $2, enabled = $3 WHERE id = $1")
            .bind(connector.id.as_str())
            .bind(&connector.name)
            .bind(connector.enabled);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &ConnectorId) -> AppResult<()> {
        let delete = query("DELETE FROM mcp_connectors WHERE id = $1 AND tenant_id = $2");
        let delete = delete.bind(id.as_str()).bind(tenant.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}
