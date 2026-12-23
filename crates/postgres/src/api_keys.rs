use crate::PostgresApiKeys;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::api_keys::ApiKeyRepository;
use cyberarche_domain::api_keys::ApiKey;
use cyberarche_domain::ids::{TenantId, UserId};
use sqlx::query;

impl Record for ApiKey {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.get("id")?,
            tenant_id: row.id("tenant_id")?,
            user_id: row.id("user_id")?,
            name: row.get("name")?,
            secret_hash: row.get("secret_hash")?,
            prefix: row.get("prefix")?,
            created_at: row.get("created_at")?,
            expires_at: row.get("expires_at")?,
            revoked_at: row.get("revoked_at")?,
            last_used_at: row.get("last_used_at")?,
        })
    }
}

#[async_trait]
impl ApiKeyRepository for PostgresApiKeys {
    async fn add(&self, key: &ApiKey) -> AppResult<()> {
        let insert = query(
            "INSERT INTO api_keys
                 (id, tenant_id, user_id, name, secret_hash, prefix,
                  created_at, expires_at, revoked_at, last_used_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(&key.id)
        .bind(key.tenant_id.as_str())
        .bind(key.user_id.as_str())
        .bind(&key.name)
        .bind(&key.secret_hash)
        .bind(&key.prefix)
        .bind(key.created_at)
        .bind(key.expires_at)
        .bind(key.revoked_at)
        .bind(key.last_used_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn by_hash(&self, secret_hash: &str) -> AppResult<Option<ApiKey>> {
        let select = query("SELECT * FROM api_keys WHERE secret_hash = $1");
        self.0.first(select.bind(secret_hash)).await
    }

    async fn get(&self, user: &UserId, id: &str) -> AppResult<Option<ApiKey>> {
        let select = query("SELECT * FROM api_keys WHERE id = $1 AND user_id = $2");
        self.0.first(select.bind(id).bind(user.as_str())).await
    }

    async fn list_for_user(&self, tenant: &TenantId, user: &UserId) -> AppResult<Vec<ApiKey>> {
        let select = query(
            "SELECT * FROM api_keys WHERE tenant_id = $1 AND user_id = $2 ORDER BY created_at",
        );
        self.0
            .all(select.bind(tenant.as_str()).bind(user.as_str()))
            .await
    }

    async fn update(&self, key: &ApiKey) -> AppResult<()> {
        let update = query("UPDATE api_keys SET revoked_at = $2, last_used_at = $3 WHERE id = $1")
            .bind(&key.id)
            .bind(key.revoked_at)
            .bind(key.last_used_at);
        self.0.execute(update).await?;
        Ok(())
    }
}
