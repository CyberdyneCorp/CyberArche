//! What the agent knows about a workspace (ai-agent spec): instructions of the
//! workspace and of the user, and durable memories.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::agent_memory::{AgentMemoryRepository, CustomInstructionsRepository};
use crate::ports::telemetry::{Clock, IdGenerator};
use cyberarche_domain::agent_persona::{AgentMemory, CustomInstructions, looks_like_secret};
use cyberarche_domain::ids::{AgentMemoryId, UserId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use std::cmp::Reverse;
use std::sync::Arc;

// Limits in characters, so that the persona does not crowd out the document.
const WORKSPACE_INSTRUCTIONS_MAX: usize = 4000;
const PERSONAL_INSTRUCTIONS_MAX: usize = 2000;
const MEMORIES_MAX: usize = 2000;
/// How many recent and how many relevant memories to consider.
const MEMORY_CANDIDATES: usize = 10;

fn clip(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let kept: String = text.chars().take(limit - 1).collect();
    format!("{}…", kept.trim_end())
}

/// Which instructions a caller addresses: the shared layer or their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstructionScope {
    Workspace,
    Personal,
}

impl InstructionScope {
    fn user(self, caller: &CallerContext) -> Option<&UserId> {
        (self == Self::Personal).then_some(&caller.user_id)
    }

    /// Members may always change their own layer.
    fn role_to_change(self) -> Role {
        match self {
            Self::Workspace => Role::Editor,
            Self::Personal => Role::Viewer,
        }
    }
}

pub struct AgentPersonaUseCases {
    pub instructions: Arc<dyn CustomInstructionsRepository>,
    pub memories: Arc<dyn AgentMemoryRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
}

impl AgentPersonaUseCases {
    pub async fn instructions(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        scope: InstructionScope,
    ) -> AppResult<Option<String>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.stored_instructions(caller, workspace, scope).await
    }

    /// Blank text clears the instructions.
    pub async fn set_instructions(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        scope: InstructionScope,
        text: &str,
    ) -> AppResult<()> {
        let text = text.trim();
        if text.is_empty() {
            return self.clear_instructions(caller, workspace, scope).await;
        }
        self.access
            .require_workspace(caller, workspace, scope.role_to_change())
            .await?;
        let (tenant, user) = (&caller.tenant_id, scope.user(caller));
        let existing = self.instructions.get(tenant, workspace, user).await?;
        let id = existing.map_or_else(|| self.ids.new_id().into(), |existing| existing.id);
        self.instructions
            .upsert(&CustomInstructions {
                id,
                tenant_id: tenant.clone(),
                workspace_id: workspace.clone(),
                user_id: user.cloned(),
                instructions: text.to_owned(),
                updated_by: caller.user_id.clone(),
                updated_at: self.clock.now(),
            })
            .await
    }

    pub async fn clear_instructions(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        scope: InstructionScope,
    ) -> AppResult<()> {
        self.access
            .require_workspace(caller, workspace, scope.role_to_change())
            .await?;
        self.instructions
            .clear(&caller.tenant_id, workspace, scope.user(caller))
            .await
    }

    pub async fn list_memories(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<AgentMemory>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        self.memories
            .list_for_workspace(&caller.tenant_id, workspace)
            .await
    }

    pub async fn add_memory(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        text: &str,
    ) -> AppResult<AgentMemory> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        let now = self.clock.now();
        let memory = AgentMemory {
            id: self.ids.new_id().into(),
            tenant_id: caller.tenant_id.clone(),
            workspace_id: workspace.clone(),
            text: memory_text(text)?,
            created_by: caller.user_id.clone(),
            created_at: now,
            updated_at: now,
        };
        self.memories.add(&memory).await?;
        Ok(memory)
    }

    pub async fn update_memory(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &AgentMemoryId,
        text: &str,
    ) -> AppResult<AgentMemory> {
        self.access
            .require_workspace(caller, workspace, Role::Editor)
            .await?;
        let mut memory = self.memory(caller, workspace, id).await?;
        memory.text = memory_text(text)?;
        memory.updated_at = self.clock.now();
        self.memories.update(&memory).await?;
        Ok(memory)
    }

    /// Editors may delete any memory of the workspace, and authors their own.
    pub async fn delete_memory(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &AgentMemoryId,
    ) -> AppResult<()> {
        let level = self.access.workspace_level(caller, workspace).await?;
        level.require(Role::Viewer, "workspace")?;
        let memory = self.memory(caller, workspace, id).await?;
        if memory.created_by != caller.user_id && !level.reaches(Role::Editor)? {
            return Err(AppError::not_authorized(
                "only an editor or the author may delete a memory",
            ));
        }
        self.memories.delete(&caller.tenant_id, id).await
    }

    /// Sections to append to a system prompt. Empty for callers outside the
    /// workspace, who may still have access to a single document.
    pub async fn build_context(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        instruction: &str,
    ) -> AppResult<String> {
        let role = self.access.workspace_role(caller, workspace).await?;
        if role.is_none() {
            return Ok(String::new());
        }
        let house_style = self
            .stored_instructions(caller, workspace, InstructionScope::Workspace)
            .await?
            .map(|text| {
                let text = clip(&text, WORKSPACE_INSTRUCTIONS_MAX);
                format!("## Workspace instructions (house style — follow these)\n{text}")
            });
        let personal = self
            .stored_instructions(caller, workspace, InstructionScope::Personal)
            .await?
            .map(|text| {
                let text = clip(&text, PERSONAL_INSTRUCTIONS_MAX);
                format!("## The current user's personal instructions\n{text}")
            });
        let memories = self
            .recalled_memories(caller, workspace, instruction)
            .await?;
        let facts = memory_list(&memories).map(|list| {
            format!("## Remembered facts about this workspace (durable memory)\n{list}")
        });
        let sections = [house_style, personal, facts].into_iter().flatten();
        Ok(sections.map(|section| format!("\n\n{section}")).collect())
    }

    async fn stored_instructions(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        scope: InstructionScope,
    ) -> AppResult<Option<String>> {
        let stored = self
            .instructions
            .get(&caller.tenant_id, workspace, scope.user(caller))
            .await?;
        Ok(stored.map(|stored| stored.instructions))
    }

    async fn memory(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        id: &AgentMemoryId,
    ) -> AppResult<AgentMemory> {
        self.memories
            .get(&caller.tenant_id, id)
            .await?
            .filter(|memory| memory.workspace_id == *workspace)
            .ok_or_else(|| AppError::validation("memory not found"))
    }

    /// The recent and the relevant memories, newest first.
    async fn recalled_memories(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        instruction: &str,
    ) -> AppResult<Vec<AgentMemory>> {
        let tenant = &caller.tenant_id;
        let mut memories = self
            .memories
            .relevant(tenant, workspace, instruction, MEMORY_CANDIDATES)
            .await?;
        let recent = self
            .memories
            .recent(tenant, workspace, MEMORY_CANDIDATES)
            .await?;
        for memory in recent {
            if memories.iter().all(|known| known.id != memory.id) {
                memories.push(memory);
            }
        }
        memories.sort_by_key(|memory| Reverse(memory.created_at));
        Ok(memories)
    }
}

fn memory_text(text: &str) -> AppResult<String> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AppError::validation("memory text is empty"));
    }
    if looks_like_secret(text) {
        return Err(AppError::validation(
            "refusing to store a memory that looks like a secret or credential",
        ));
    }
    Ok(text.to_owned())
}

/// The memories that fit the limit, one per line.
fn memory_list(memories: &[AgentMemory]) -> Option<String> {
    let mut lines = Vec::new();
    let mut used = 0;
    for memory in memories {
        let text = memory.text.trim().replace('\n', " ");
        used += text.chars().count();
        if used > MEMORIES_MAX {
            break;
        }
        lines.push(format!("- {text}"));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}
