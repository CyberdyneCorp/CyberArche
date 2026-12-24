use crate::PostgresMemberships;
use crate::database::{Columns, Record, texts};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::repositories::MembershipRepository;
use cyberarche_domain::ids::{DocumentId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{DocumentGrant, WorkspaceMembership};
use sqlx::query;

impl Record for WorkspaceMembership {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            workspace_id: row.id("workspace_id")?,
            user_id: row.id("user_id")?,
            role: row.role()?,
            granted_at: row.get("granted_at")?,
        })
    }
}

impl Record for DocumentGrant {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            document_id: row.id("document_id")?,
            user_id: row.id("user_id")?,
            role: row.role()?,
            granted_at: row.get("granted_at")?,
        })
    }
}

#[async_trait]
impl MembershipRepository for PostgresMemberships {
    async fn add_workspace_member(&self, membership: &WorkspaceMembership) -> AppResult<()> {
        let upsert = query(
            "INSERT INTO workspace_memberships (workspace_id, user_id, role, granted_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (workspace_id, user_id) DO UPDATE
                 SET role = EXCLUDED.role, granted_at = EXCLUDED.granted_at",
        )
        .bind(membership.workspace_id.as_str())
        .bind(membership.user_id.as_str())
        .bind(membership.role.as_str())
        .bind(membership.granted_at);
        self.0.execute(upsert).await?;
        Ok(())
    }

    async fn workspace_role(
        &self,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<Option<WorkspaceMembership>> {
        let select =
            query("SELECT * FROM workspace_memberships WHERE workspace_id = $1 AND user_id = $2");
        let select = select.bind(workspace.as_str()).bind(user.as_str());
        self.0.first(select).await
    }

    async fn workspace_roles(
        &self,
        workspaces: &[WorkspaceId],
        user: &UserId,
    ) -> AppResult<Vec<WorkspaceMembership>> {
        if workspaces.is_empty() {
            return Ok(Vec::new());
        }
        let select = query(
            "SELECT * FROM workspace_memberships WHERE workspace_id = ANY($1) AND user_id = $2",
        );
        let select = select.bind(texts(workspaces)).bind(user.as_str());
        self.0.all(select).await
    }

    async fn list_workspace_members(
        &self,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<WorkspaceMembership>> {
        let select = query(
            "SELECT * FROM workspace_memberships
             WHERE workspace_id = $1 ORDER BY granted_at, user_id",
        );
        self.0.all(select.bind(workspace.as_str())).await
    }

    async fn remove_workspace_member(
        &self,
        workspace: &WorkspaceId,
        user: &UserId,
    ) -> AppResult<()> {
        let delete =
            query("DELETE FROM workspace_memberships WHERE workspace_id = $1 AND user_id = $2");
        let delete = delete.bind(workspace.as_str()).bind(user.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }

    async fn add_document_grant(&self, grant: &DocumentGrant) -> AppResult<()> {
        let upsert = query(
            "INSERT INTO document_grants (document_id, user_id, role, granted_at)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (document_id, user_id) DO UPDATE
                 SET role = EXCLUDED.role, granted_at = EXCLUDED.granted_at",
        )
        .bind(grant.document_id.as_str())
        .bind(grant.user_id.as_str())
        .bind(grant.role.as_str())
        .bind(grant.granted_at);
        self.0.execute(upsert).await?;
        Ok(())
    }

    async fn document_grant(
        &self,
        document: &DocumentId,
        user: &UserId,
    ) -> AppResult<Option<DocumentGrant>> {
        let select = query("SELECT * FROM document_grants WHERE document_id = $1 AND user_id = $2");
        let select = select.bind(document.as_str()).bind(user.as_str());
        self.0.first(select).await
    }

    async fn document_grants(
        &self,
        documents: &[DocumentId],
        user: &UserId,
    ) -> AppResult<Vec<DocumentGrant>> {
        if documents.is_empty() {
            return Ok(Vec::new());
        }
        let select =
            query("SELECT * FROM document_grants WHERE document_id = ANY($1) AND user_id = $2");
        let select = select.bind(texts(documents)).bind(user.as_str());
        self.0.all(select).await
    }

    async fn list_document_grants(&self, document: &DocumentId) -> AppResult<Vec<DocumentGrant>> {
        let select = query(
            "SELECT * FROM document_grants
             WHERE document_id = $1 ORDER BY granted_at, user_id",
        );
        self.0.all(select.bind(document.as_str())).await
    }

    async fn remove_document_grant(&self, document: &DocumentId, user: &UserId) -> AppResult<bool> {
        let delete = query("DELETE FROM document_grants WHERE document_id = $1 AND user_id = $2");
        let delete = delete.bind(document.as_str()).bind(user.as_str());
        Ok(self.0.execute(delete).await? > 0)
    }

    async fn document_grants_for_user(&self, user: &UserId) -> AppResult<Vec<DocumentGrant>> {
        let select =
            query("SELECT * FROM document_grants WHERE user_id = $1 ORDER BY granted_at DESC");
        self.0.all(select.bind(user.as_str())).await
    }
}
