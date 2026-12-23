use crate::PostgresAgentSkills;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::skills::AgentSkillRepository;
use cyberarche_domain::ids::{AgentSkillId, TenantId, WorkspaceId};
use cyberarche_domain::skills::AgentSkill;
use sqlx::query;
use sqlx::types::Json;

impl Record for AgentSkill {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            workspace_id: row.id("workspace_id")?,
            name: row.get("name")?,
            instruction: row.get("instruction")?,
            created_by: row.id("created_by")?,
            created_at: row.get("created_at")?,
            description: row.get("description")?,
            variables: row.json("variables")?,
        })
    }
}

#[async_trait]
impl AgentSkillRepository for PostgresAgentSkills {
    async fn add(&self, skill: &AgentSkill) -> AppResult<()> {
        let insert = query(
            "INSERT INTO agent_skills
                 (id, tenant_id, workspace_id, name, description, instruction,
                  variables, created_by, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(skill.id.as_str())
        .bind(skill.tenant_id.as_str())
        .bind(skill.workspace_id.as_str())
        .bind(&skill.name)
        .bind(&skill.description)
        .bind(&skill.instruction)
        .bind(Json(&skill.variables))
        .bind(skill.created_by.as_str())
        .bind(skill.created_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn list_for_workspace(
        &self,
        tenant: &TenantId,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<AgentSkill>> {
        let select = query(
            "SELECT * FROM agent_skills
             WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at DESC",
        );
        let select = select.bind(tenant.as_str()).bind(workspace.as_str());
        self.0.all(select).await
    }

    async fn get(&self, tenant: &TenantId, id: &AgentSkillId) -> AppResult<Option<AgentSkill>> {
        let select = query("SELECT * FROM agent_skills WHERE tenant_id = $1 AND id = $2");
        self.0
            .first(select.bind(tenant.as_str()).bind(id.as_str()))
            .await
    }

    async fn update(&self, skill: &AgentSkill) -> AppResult<()> {
        let update = query(
            "UPDATE agent_skills
             SET name = $3, description = $4, instruction = $5, variables = $6
             WHERE tenant_id = $1 AND id = $2",
        )
        .bind(skill.tenant_id.as_str())
        .bind(skill.id.as_str())
        .bind(&skill.name)
        .bind(&skill.description)
        .bind(&skill.instruction)
        .bind(Json(&skill.variables));
        self.0.execute(update).await?;
        Ok(())
    }

    async fn delete(&self, tenant: &TenantId, id: &AgentSkillId) -> AppResult<()> {
        let delete = query("DELETE FROM agent_skills WHERE tenant_id = $1 AND id = $2");
        let delete = delete.bind(tenant.as_str()).bind(id.as_str());
        self.0.execute(delete).await?;
        Ok(())
    }
}
