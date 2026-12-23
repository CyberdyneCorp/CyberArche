use crate::PostgresPushSubscriptions;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::notifications::PushSubscriptionRepository;
use cyberarche_domain::ids::{TenantId, UserId};
use cyberarche_domain::push::PushSubscription;
use sqlx::query;

impl Record for PushSubscription {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            tenant_id: row.id("tenant_id")?,
            user_id: row.id("user_id")?,
            endpoint: row.get("endpoint")?,
            p256dh: row.get("p256dh")?,
            auth: row.get("auth")?,
            created_at: row.get("created_at")?,
        })
    }
}

#[async_trait]
impl PushSubscriptionRepository for PostgresPushSubscriptions {
    async fn add(&self, subscription: &PushSubscription) -> AppResult<()> {
        let upsert = query(
            "INSERT INTO push_subscriptions
                 (tenant_id, user_id, endpoint, p256dh, auth, created_at)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (endpoint) DO UPDATE SET
                 tenant_id = EXCLUDED.tenant_id,
                 user_id = EXCLUDED.user_id,
                 p256dh = EXCLUDED.p256dh,
                 auth = EXCLUDED.auth,
                 created_at = EXCLUDED.created_at",
        )
        .bind(subscription.tenant_id.as_str())
        .bind(subscription.user_id.as_str())
        .bind(&subscription.endpoint)
        .bind(&subscription.p256dh)
        .bind(&subscription.auth)
        .bind(subscription.created_at);
        self.0.execute(upsert).await?;
        Ok(())
    }

    async fn list_for_user(
        &self,
        tenant: &TenantId,
        user: &UserId,
    ) -> AppResult<Vec<PushSubscription>> {
        let select = query(
            "SELECT * FROM push_subscriptions
             WHERE tenant_id = $1 AND user_id = $2 ORDER BY created_at",
        );
        self.0
            .all(select.bind(tenant.as_str()).bind(user.as_str()))
            .await
    }

    async fn remove(&self, tenant: &TenantId, user: &UserId, endpoint: &str) -> AppResult<()> {
        let delete = query(
            "DELETE FROM push_subscriptions
             WHERE tenant_id = $1 AND user_id = $2 AND endpoint = $3",
        )
        .bind(tenant.as_str())
        .bind(user.as_str())
        .bind(endpoint);
        self.0.execute(delete).await?;
        Ok(())
    }

    async fn remove_by_endpoint(&self, endpoint: &str) -> AppResult<()> {
        let delete = query("DELETE FROM push_subscriptions WHERE endpoint = $1");
        self.0.execute(delete.bind(endpoint)).await?;
        Ok(())
    }
}
