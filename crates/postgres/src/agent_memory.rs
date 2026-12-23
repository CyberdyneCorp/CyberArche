use crate::database::{Columns, Record, Statement, commit, execute_in, limit};
use crate::{PostgresAgentMemories, PostgresCustomInstructions};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::agent_memory::{
    AgentMemoryRepository, CustomInstructionsRepository, search_tokens,
};
use cyberarche_domain::agent_persona::{AgentMemory, CustomInstructions};
use cyberarche_domain::ids::{AgentMemoryId, TenantId, UserId, WorkspaceId};
use serde_json::json;
use sqlx::query;

impl Record for CustomInstructions {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            workspace_id: row.id("workspace_id")?,
            user_id: row.optional_id("user_id")?,
            instructions: row.get("instructions")?,
            updated_by: row.id("updated_by")?,
            updated_at: row.get("updated_at")?,
        })
    }
}

impl Record for AgentMemory {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            workspace_id: row.id("workspace_id")?,
            text: row.get("text")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
            updated_at: row.get("updated_at")?,
        })
    }
}

fn clear_statement<'q>(
    tenant: &'q TenantId,
    workspace: &'q WorkspaceId,
    user: Option<&'q UserId>,
) -> Statement<'q> {
    query(
        "DELETE FROM agent_custom_instructions
         WHERE tenant_id = $1 AND workspace_id = $2 AND user_id IS NOT DISTINCT FROM $3",
    )
    .bind(tenant.as_str())
    .bind(workspace.as_str())
    .bind(user.map(UserId::as_str))
}

#[async_trait]
impl CustomInstructionsRepository for PostgresCustomInstructions {
    async fn get(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: Option<&UserId>,
    ) -> AppResult<Option<CustomInstructions>> {
        let select = query(
            "SELECT * FROM agent_custom_instructions
             WHERE tenant_id = $1 AND workspace_id = $2 AND user_id IS NOT DISTINCT FROM $3",
        )
        .bind(tenant.as_str())
        .bind(workspace.as_str())
        .bind(user.map(UserId::as_str));
        self.0.first(select).await
    }

    /// Replaces the row by hand: the unique constraint never matches the shared
    /// layer, whose user is NULL, so `ON CONFLICT` would not find it. The lock
    /// makes concurrent saves of one layer wait for each other.
    async fn upsert(&self, instructions: &CustomInstructions) -> AppResult<()> {
        let tenant = instructions.tenant_id.as_str();
        let workspace = instructions.workspace_id.as_str();
        let user = instructions.user_id.as_ref();
        let layer = json!(["custom instructions", tenant, workspace, user]).to_string();

        let mut transaction = self.0.begin().await?;
        let lock = query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))");
        execute_in(&mut transaction, lock.bind(layer)).await?;
        let clear = clear_statement(&instructions.tenant_id, &instructions.workspace_id, user);
        execute_in(&mut transaction, clear).await?;
        let insert = query(
            "INSERT INTO agent_custom_instructions
                 (id, tenant_id, workspace_id, user_id, instructions, updated_by, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(instructions.id.as_str())
        .bind(tenant)
        .bind(workspace)
        .bind(user.map(UserId::as_str))
        .bind(&instructions.instructions)
        .bind(instructions.updated_by.as_str())
        .bind(instructions.updated_at);
        execute_in(&mut transaction, insert).await?;
        commit(transaction).await
    }

    async fn clear(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        user: Option<&UserId>,
    ) -> AppResult<()> {
        self.0
            .execute(clear_statement(tenant, workspace, user))
            .await?;
        Ok(())
    }
}

#[async_trait]
impl AgentMemoryRepository for PostgresAgentMemories {
    async fn add(&self, memory: &AgentMemory) -> AppResult<()> {
        let insert = query(
            "INSERT INTO agent_memories
                 (id, tenant_id, workspace_id, text, created_by, created_at, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(memory.id.as_str())
        .bind(memory.tenant_id.as_str())
        .bind(memory.workspace_id.as_str())
        .bind(&memory.text)
        .bind(memory.created_by.as_str())
        .bind(memory.created_at)
        .bind(memory.updated_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<AgentMemory>> {
        let select = query(
            "SELECT * FROM agent_memories
             WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at DESC",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn recent(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        count: usize,
    ) -> AppResult<Vec<AgentMemory>> {
        let select = query(
            "SELECT * FROM agent_memories
             WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at DESC LIMIT $3",
        )
        .bind(tenant.as_str())
        .bind(workspace.as_str())
        .bind(limit(count));
        self.0.all(select).await
    }

    async fn relevant(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
        text: &str,
        count: usize,
    ) -> AppResult<Vec<AgentMemory>> {
        let tokens = search_tokens(text);
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let patterns: Vec<String> = tokens.iter().map(|token| format!("%{token}%")).collect();
        let select = query(
            "SELECT * FROM agent_memories
             WHERE tenant_id = $1 AND workspace_id = $2 AND text ILIKE ANY($3)
             ORDER BY created_at DESC LIMIT $4",
        )
        .bind(tenant.as_str())
        .bind(workspace.as_str())
        .bind(patterns)
        .bind(limit(count));
        self.0.all(select).await
    }

    async fn get(&self, tenant: &TenantId, id: &AgentMemoryId) -> AppResult<Option<AgentMemory>> {
        let select = query("SELECT * FROM agent_memories WHERE tenant_id = $1 AND id = $2");
        self.0
            .first(select.bind(tenant.as_str()).bind(id.as_str()))
            .await
    }

    async fn update(&self, memory: &AgentMemory) -> AppResult<()> {
        let update = query(
            "UPDATE agent_memories SET text = $3, updated_at = $4 WHERE tenant_id = $1 AND id = $2",
        )
        .bind(memory.tenant_id.as_str())
        .bind(memory.id.as_str())
        .bind(&memory.text)
        .bind(memory.updated_at);
        self.0.execute(update).await?;
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &AgentMemoryId) -> AppResult<()> {
        let delete = query("DELETE FROM agent_memories WHERE tenant_id = $1 AND id = $2");
        let delete = delete.bind(tenant.as_str()).bind(id.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}
