//! Saved agent instructions with variables (ai-agent spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::skills::AgentSkillRepository;
use crate::ports::telemetry::{Clock, IdGenerator};
use cyberarche_domain::ids::{AgentSkillId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::skills::{AgentSkill, expand, parse_variables};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct SkillText {
    pub name: String,
    pub instruction: String,
    pub description: String,
}

impl SkillText {
    fn cleaned(&self) -> AppResult<Self> {
        let cleaned = Self {
            name: self.name.trim().to_owned(),
            instruction: self.instruction.trim().to_owned(),
            description: self.description.trim().to_owned(),
        };
        if cleaned.name.is_empty() || cleaned.instruction.is_empty() {
            return Err(AppError::validation(
                "skill name and instruction are required",
            ));
        }
        Ok(cleaned)
    }
}

pub struct AgentSkillUseCases {
    pub skills: Arc<dyn AgentSkillRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

impl AgentSkillUseCases {
    pub async fn list(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<AgentSkill>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.skills
            .list_for_workspace(&caller.tenant_id, workspace)
            .await
    }

    pub async fn save(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        text: &SkillText,
    ) -> AppResult<AgentSkill> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        let text = text.cleaned()?;
        let skill = AgentSkill {
            id: self.ids.new_id().into(),
            tenant_id: caller.tenant_id.clone(),
            workspace_id: workspace.clone(),
            variables: parse_variables(&text.instruction),
            name: text.name,
            instruction: text.instruction,
            description: text.description,
            created_by: caller.user_id.clone(),
            created_at: self.clock.now(),
        };
        self.skills.add(&skill).await?;
        Ok(skill)
    }

    pub async fn update(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &AgentSkillId,
        text: &SkillText,
    ) -> AppResult<AgentSkill> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        let existing = self.skill(caller, workspace, id).await?;
        let text = text.cleaned()?;
        let skill = AgentSkill {
            variables: parse_variables(&text.instruction),
            name: text.name,
            instruction: text.instruction,
            description: text.description,
            ..existing
        };
        self.skills.update(&skill).await?;
        Ok(skill)
    }

    /// Only for the creator and workspace owners.
    pub async fn delete(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &AgentSkillId,
    ) -> AppResult<()> {
        let skill = self.skill(caller, workspace, id).await?;
        let role = self.access.workspace_role(caller, workspace).await?;
        if role != Some(Role::Owner) && skill.created_by != caller.user_id {
            return Err(AppError::not_authorized(
                "only the creator or a workspace owner may delete",
            ));
        }
        self.skills.delete(&caller.tenant_id, id).await
    }

    /// The instruction with its variables filled in, ready for the agent.
    pub async fn instantiate(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &AgentSkillId,
        values: &HashMap<String, String>,
    ) -> AppResult<String> {
        let skill = self.skill(caller, workspace, id).await?;
        Ok(expand(&skill.instruction, &skill.variables, values))
    }

    async fn skill(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &AgentSkillId,
    ) -> AppResult<AgentSkill> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.skills
            .get(&caller.tenant_id, id)
            .await?
            .filter(|skill| skill.workspace_id == *workspace)
            .ok_or_else(|| AppError::not_found("skill not found"))
    }
}
