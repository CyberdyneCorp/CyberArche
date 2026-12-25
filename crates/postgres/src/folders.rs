use crate::PostgresFolders;
use crate::database::{Columns, Record, Statement, all_in, commit, execute_in, lock_moves, texts};
use anyhow::Context;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_domain::folders::{Folder, GrantedFolder};
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::memberships::FolderGrant;
use cyberarche_domain::placement::{FolderMove, Scope, check_new_folder, deleted_with};
use sqlx::{Postgres, Transaction, query};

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

impl Record for GrantedFolder {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            folder: Folder::read(row)?,
            grant: row.optional_role("granted_role")?,
        })
    }
}

impl Record for FolderGrant {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            folder_id: row.id("folder_id")?,
            user_id: row.id("user_id")?,
            role: row.role()?,
            granted_by: row.id("granted_by")?,
            granted_at: row.get("granted_at")?,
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

fn insert(folder: &Folder) -> Statement<'_> {
    query(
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
    .bind(folder.owner_id.as_str())
}

async fn of_workspace(
    transaction: &mut Transaction<'static, Postgres>,
    workspace: &WorkspaceId,
) -> AppResult<Vec<Folder>> {
    let select = query("SELECT * FROM folders WHERE workspace_id = $1");
    all_in(transaction, select.bind(workspace.as_str())).await
}

#[async_trait]
impl FolderRepository for PostgresFolders {
    async fn add(&self, folder: &Folder) -> AppResult<()> {
        self.0.execute(insert(folder)).await?;
        Ok(())
    }

    async fn create(&self, folder: &Folder) -> AppResult<()> {
        let mut transaction = self.0.begin().await?;
        lock_moves(&mut transaction, &folder.workspace_id).await?;
        let all = of_workspace(&mut transaction, &folder.workspace_id).await?;
        check_new_folder(folder, &all)?;
        execute_in(&mut transaction, insert(folder)).await?;
        commit(transaction).await
    }

    async fn get(&self, tenant: &TenantId, id: &FolderId) -> AppResult<Option<Folder>> {
        let select = query("SELECT * FROM folders WHERE id = $1 AND tenant_id = $2");
        self.0
            .first(select.bind(id.as_str()).bind(tenant.as_str()))
            .await
    }

    async fn get_any_tenant(&self, id: &FolderId) -> AppResult<Option<Folder>> {
        let select = query("SELECT * FROM folders WHERE id = $1");
        self.0.first(select.bind(id.as_str())).await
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
        let all = of_workspace(&mut transaction, workspace).await?;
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
               AND ($5::text IS NULL OR COALESCE(owner_id, created_by) = $5)
               AND workspace_id = $6",
        );
        let documents = place(documents, &ids, &to.scope)
            .bind(from.teamspace().map(TeamspaceId::as_str))
            .bind(from.owner().map(UserId::as_str))
            .bind(workspace.as_str());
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

    async fn delete_with_documents(&self, folder: &Folder, at: DateTime<Utc>) -> AppResult<()> {
        let mut transaction = self.0.begin().await?;
        lock_moves(&mut transaction, &folder.workspace_id).await?;
        let all = of_workspace(&mut transaction, &folder.workspace_id).await?;
        let trash = query(
            "UPDATE documents SET trashed = TRUE, trashed_from_parent_id = parent_id,
                 folder_id = NULL, updated_at = $2
             WHERE folder_id = ANY($1) AND trashed = FALSE",
        );
        let trash = trash.bind(texts(&deleted_with(folder, &all)?)).bind(at);
        execute_in(&mut transaction, trash).await?;
        let delete = query("DELETE FROM folders WHERE id = $1");
        execute_in(&mut transaction, delete.bind(folder.id.as_str())).await?;
        commit(transaction).await
    }

    async fn with_above(
        &self,
        tenant: &TenantId,
        folders: &[FolderId],
        user: &UserId,
    ) -> AppResult<Vec<GrantedFolder>> {
        if folders.is_empty() {
            return Ok(Vec::new());
        }
        // UNION drops folders that were found before, so a cycle ends too. Joining
        // folders and grants after a recursion over ids alone was measured to be much
        // slower on a large table.
        let select = query(
            "WITH RECURSIVE above AS (
                 SELECT * FROM folders WHERE id = ANY($1) AND tenant_id = $2
                 UNION
                 SELECT f.* FROM folders f JOIN above ON f.id = above.parent_folder_id
                 WHERE f.tenant_id = $2
             )
             SELECT above.*, (
                 SELECT role FROM folder_grants g
                 WHERE g.folder_id = above.id AND g.user_id = $3
             ) AS granted_role
             FROM above",
        );
        let select = select.bind(texts(folders)).bind(tenant.as_str());
        self.0.all(select.bind(user.as_str())).await
    }

    async fn add_grant(&self, grant: &FolderGrant) -> AppResult<()> {
        let upsert = query(
            "INSERT INTO folder_grants (folder_id, user_id, role, granted_by, granted_at)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (folder_id, user_id) DO UPDATE
                 SET role = EXCLUDED.role, granted_by = EXCLUDED.granted_by,
                     granted_at = EXCLUDED.granted_at",
        )
        .bind(grant.folder_id.as_str())
        .bind(grant.user_id.as_str())
        .bind(grant.role.as_str())
        .bind(grant.granted_by.as_str())
        .bind(grant.granted_at);
        self.0.execute(upsert).await?;
        Ok(())
    }

    async fn grant(&self, folder: &FolderId, user: &UserId) -> AppResult<Option<FolderGrant>> {
        let select = query("SELECT * FROM folder_grants WHERE folder_id = $1 AND user_id = $2");
        let select = select.bind(folder.as_str()).bind(user.as_str());
        self.0.first(select).await
    }

    async fn list_grants(&self, folders: &[FolderId]) -> AppResult<Vec<FolderGrant>> {
        let select = query(
            "SELECT * FROM folder_grants
             WHERE folder_id = ANY($1) ORDER BY granted_at, user_id",
        );
        self.0.all(select.bind(texts(folders))).await
    }

    async fn grants_for_user(&self, user: &UserId) -> AppResult<Vec<FolderGrant>> {
        let select =
            query("SELECT * FROM folder_grants WHERE user_id = $1 ORDER BY granted_at DESC");
        self.0.all(select.bind(user.as_str())).await
    }

    async fn remove_grant(&self, folder: &FolderId, user: &UserId) -> AppResult<bool> {
        let delete = query("DELETE FROM folder_grants WHERE folder_id = $1 AND user_id = $2");
        let delete = delete.bind(folder.as_str()).bind(user.as_str());
        Ok(self.0.execute(delete).await? > 0)
    }
}
