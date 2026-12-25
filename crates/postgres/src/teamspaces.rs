use crate::database::{Columns, Record, texts};
use crate::{PostgresFavorites, PostgresTeamspaces};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::teamspaces::{FavoriteRepository, TeamspaceRepository};
use cyberarche_domain::ids::{DocumentId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use sqlx::query;

impl Record for Teamspace {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            workspace_id: row.id("workspace_id")?,
            tenant_id: row.id("tenant_id")?,
            name: row.get("name")?,
            icon: row.get("icon")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
        })
    }
}

impl Record for TeamspaceMembership {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            teamspace_id: row.id("teamspace_id")?,
            user_id: row.id("user_id")?,
            role: row.role()?,
            granted_at: row.get("granted_at")?,
        })
    }
}

/// The document id of a favorite.
struct Favorite(DocumentId);

impl Record for Favorite {
    fn read(row: &Columns) -> AppResult<Self> {
        row.id("document_id").map(Self)
    }
}

#[async_trait]
impl TeamspaceRepository for PostgresTeamspaces {
    async fn add(&self, teamspace: &Teamspace) -> AppResult<()> {
        let insert = query(
            "INSERT INTO teamspaces
                 (id, workspace_id, tenant_id, name, icon, created_by, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(teamspace.id.as_str())
        .bind(teamspace.workspace_id.as_str())
        .bind(teamspace.tenant_id.as_str())
        .bind(&teamspace.name)
        .bind(&teamspace.icon)
        .bind(teamspace.created_by.as_str())
        .bind(teamspace.created_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn get(&self, tenant: &TenantId, id: &TeamspaceId) -> AppResult<Option<Teamspace>> {
        let select = query("SELECT * FROM teamspaces WHERE id = $1 AND tenant_id = $2");
        self.0
            .first(select.bind(id.as_str()).bind(tenant.as_str()))
            .await
    }

    async fn get_any_tenant(&self, id: &TeamspaceId) -> AppResult<Option<Teamspace>> {
        let select = query("SELECT * FROM teamspaces WHERE id = $1");
        self.0.first(select.bind(id.as_str())).await
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Teamspace>> {
        let select = query(
            "SELECT * FROM teamspaces
             WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn add_member(&self, membership: &TeamspaceMembership) -> AppResult<()> {
        let upsert = query(
            "INSERT INTO teamspace_memberships (teamspace_id, user_id, role, granted_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (teamspace_id, user_id) DO UPDATE
                 SET role = EXCLUDED.role, granted_at = EXCLUDED.granted_at",
        )
        .bind(membership.teamspace_id.as_str())
        .bind(membership.user_id.as_str())
        .bind(membership.role.as_str())
        .bind(membership.granted_at);
        self.0.execute(upsert).await?;
        Ok(())
    }

    async fn remove_member(&self, teamspace: &TeamspaceId, user: &UserId) -> AppResult<()> {
        let delete =
            query("DELETE FROM teamspace_memberships WHERE teamspace_id = $1 AND user_id = $2");
        let delete = delete.bind(teamspace.as_str()).bind(user.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }

    async fn member_role(
        &self,
        teamspace: &TeamspaceId,
        user: &UserId,
    ) -> AppResult<Option<TeamspaceMembership>> {
        let select =
            query("SELECT * FROM teamspace_memberships WHERE teamspace_id = $1 AND user_id = $2");
        let select = select.bind(teamspace.as_str()).bind(user.as_str());
        self.0.first(select).await
    }

    async fn member_roles(
        &self,
        teamspaces: &[TeamspaceId],
        user: &UserId,
    ) -> AppResult<Vec<TeamspaceMembership>> {
        if teamspaces.is_empty() {
            return Ok(Vec::new());
        }
        let select = query(
            "SELECT * FROM teamspace_memberships WHERE teamspace_id = ANY($1) AND user_id = $2",
        );
        let select = select.bind(texts(teamspaces)).bind(user.as_str());
        self.0.all(select).await
    }

    async fn members(&self, teamspace: &TeamspaceId) -> AppResult<Vec<TeamspaceMembership>> {
        let select = query(
            "SELECT * FROM teamspace_memberships WHERE teamspace_id = $1 ORDER BY granted_at",
        );
        self.0.all(select.bind(teamspace.as_str())).await
    }

    async fn teamspaces_for_user(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<Vec<Teamspace>> {
        let select = query(
            "SELECT t.* FROM teamspaces t
             JOIN teamspace_memberships m ON m.teamspace_id = t.id
             WHERE t.tenant_id = $1 AND t.workspace_id = $2 AND m.user_id = $3
             ORDER BY t.created_at",
        )
        .bind(tenant.as_str())
        .bind(workspace.as_str())
        .bind(user.as_str());
        self.0.all(select).await
    }

    /// Memberships and folders go with it; its documents, which the use case has
    /// moved to the trash, only lose their teamspace.
    async fn delete(&self, tenant: &TenantId, id: &TeamspaceId) -> AppResult<()> {
        let delete = query("DELETE FROM teamspaces WHERE id = $1 AND tenant_id = $2");
        let delete = delete.bind(id.as_str()).bind(tenant.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}

#[async_trait]
impl FavoriteRepository for PostgresFavorites {
    async fn add(&self, user: &UserId, document: &DocumentId) -> AppResult<()> {
        let insert = query(
            "INSERT INTO favorites (user_id, document_id) VALUES ($1, $2)
             ON CONFLICT (user_id, document_id) DO NOTHING",
        );
        let insert = insert.bind(user.as_str()).bind(document.as_str());
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn remove(&self, user: &UserId, document: &DocumentId) -> AppResult<()> {
        let delete = query("DELETE FROM favorites WHERE user_id = $1 AND document_id = $2");
        let delete = delete.bind(user.as_str()).bind(document.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }

    async fn list_for_user(&self, user: &UserId) -> AppResult<Vec<DocumentId>> {
        let select =
            query("SELECT document_id FROM favorites WHERE user_id = $1 ORDER BY created_at");
        let favorites: Vec<Favorite> = self.0.all(select.bind(user.as_str())).await?;
        Ok(favorites.into_iter().map(|favorite| favorite.0).collect())
    }

    async fn is_favorite(&self, user: &UserId, document: &DocumentId) -> AppResult<bool> {
        let select =
            query("SELECT document_id FROM favorites WHERE user_id = $1 AND document_id = $2");
        let select = select.bind(user.as_str()).bind(document.as_str());
        Ok(self.0.first::<Favorite>(select).await?.is_some())
    }
}
