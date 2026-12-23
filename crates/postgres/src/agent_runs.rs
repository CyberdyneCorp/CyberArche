use crate::PostgresAgentRuns;
use crate::database::{Columns, Record};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::agent::{AgentRun, AgentRunRepository};
use cyberarche_domain::ids::{DocumentId, TenantId};
use sqlx::query;
use sqlx::types::Json;

impl Record for AgentRun {
    fn read(row: &Columns) -> AppResult<Self> {
        Ok(Self {
            id: row.id("id")?,
            tenant_id: row.id("tenant_id")?,
            user_id: row.id("user_id")?,
            document_id: row.optional_id("document_id")?,
            model: row.get("model")?,
            prompt: row.get("prompt")?,
            tools_used: row.json("tools_used")?,
            outcome: row.get("outcome")?,
            started_at: row.get("started_at")?,
            finished_at: row.get("finished_at")?,
        })
    }
}

#[async_trait]
impl AgentRunRepository for PostgresAgentRuns {
    async fn add(&self, run: &AgentRun) -> AppResult<()> {
        let insert = query(
            "INSERT INTO agent_runs
                 (id, tenant_id, document_id, user_id, model, prompt,
                  tools_used, outcome, started_at, finished_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(run.id.as_str())
        .bind(run.tenant_id.as_str())
        .bind(run.document_id.as_ref().map(DocumentId::as_str))
        .bind(run.user_id.as_str())
        .bind(&run.model)
        .bind(&run.prompt)
        .bind(Json(&run.tools_used))
        .bind(&run.outcome)
        .bind(run.started_at)
        .bind(run.finished_at);
        self.0.execute(insert).await?;
        Ok(())
    }

    async fn list_for_document(
        &self,
        tenant: &TenantId,
        document: &DocumentId,
    ) -> AppResult<Vec<AgentRun>> {
        let select = query(
            "SELECT * FROM agent_runs
             WHERE tenant_id = $1 AND document_id = $2 ORDER BY started_at DESC",
        );
        let select = select.bind(tenant.as_str()).bind(document.as_str());
        self.0.all(select).await
    }
}
