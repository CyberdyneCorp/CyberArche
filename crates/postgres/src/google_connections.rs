use crate::PostgresGoogleConnections;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::ports::google_workspace::{
    ConnectionOwner, EncryptedTokens, GoogleConnectionRepository,
};
use cyberarche_domain::google_workspace::GoogleConnection;
use sqlx::query;
use sqlx::types::Json;

impl Record for GoogleConnection {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            workspace_id: row.id("workspace_id")?,
            user_id: row.id("user_id")?,
            google_email: row.get("google_email")?,
            status: row.get("status")?,
            scopes: row.json("scopes")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
            token_expires_at: row.get("token_expires_at")?,
        })
    }
}

impl Record for EncryptedTokens {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            access: row.get("access_token_encrypted")?,
            refresh: row.get("refresh_token_encrypted")?,
        })
    }
}

#[async_trait]
impl GoogleConnectionRepository for PostgresGoogleConnections {
    async fn upsert(
        &self,
        connection: &GoogleConnection,
        tokens: &EncryptedTokens,
    ) -> AppResult<()> {
        let upsert = query(
            "INSERT INTO google_connections
                 (id, tenant_id, workspace_id, user_id, google_email,
                  access_token_encrypted, refresh_token_encrypted,
                  token_expires_at, scopes, status, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (tenant_id, workspace_id, user_id) DO UPDATE SET
                 google_email = EXCLUDED.google_email,
                 access_token_encrypted = EXCLUDED.access_token_encrypted,
                 refresh_token_encrypted = EXCLUDED.refresh_token_encrypted,
                 token_expires_at = EXCLUDED.token_expires_at,
                 scopes = EXCLUDED.scopes,
                 status = EXCLUDED.status,
                 updated_at = EXCLUDED.updated_at",
        )
        .bind(connection.id.as_str())
        .bind(connection.tenant_id.as_str())
        .bind(connection.workspace_id.as_str())
        .bind(connection.user_id.as_str())
        .bind(&connection.google_email)
        .bind(&tokens.access)
        .bind(&tokens.refresh)
        .bind(connection.token_expires_at)
        .bind(Json(&connection.scopes))
        .bind(&connection.status)
        .bind(connection.created_at)
        .bind(connection.updated_at);
        self.0.execute(upsert).await?;
        Ok(())
    }

    async fn get(&self, owner: &ConnectionOwner) -> AppResult<Option<GoogleConnection>> {
        let select = query(
            "SELECT * FROM google_connections
             WHERE tenant_id = $1 AND workspace_id = $2 AND user_id = $3",
        )
        .bind(owner.tenant_id.as_str())
        .bind(owner.workspace_id.as_str())
        .bind(owner.user_id.as_str());
        self.0.first(select).await
    }

    async fn read_tokens(&self, owner: &ConnectionOwner) -> AppResult<Option<EncryptedTokens>> {
        let select = query(
            "SELECT access_token_encrypted, refresh_token_encrypted FROM google_connections
             WHERE tenant_id = $1 AND workspace_id = $2 AND user_id = $3",
        )
        .bind(owner.tenant_id.as_str())
        .bind(owner.workspace_id.as_str())
        .bind(owner.user_id.as_str());
        self.0.first(select).await
    }

    async fn set_status(
        &self,
        owner: &ConnectionOwner,
        status: &str,
        updated_at: DateTime<Utc>,
    ) -> AppResult<()> {
        let update = query(
            "UPDATE google_connections SET status = $4, updated_at = $5
             WHERE tenant_id = $1 AND workspace_id = $2 AND user_id = $3",
        )
        .bind(owner.tenant_id.as_str())
        .bind(owner.workspace_id.as_str())
        .bind(owner.user_id.as_str())
        .bind(status)
        .bind(updated_at);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn delete(&self, owner: &ConnectionOwner) -> AppResult<()> {
        let delete = query(
            "DELETE FROM google_connections
             WHERE tenant_id = $1 AND workspace_id = $2 AND user_id = $3",
        )
        .bind(owner.tenant_id.as_str())
        .bind(owner.workspace_id.as_str())
        .bind(owner.user_id.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}
