//! Document aggregate (document-model spec).
//!
//! A document's parent is its workspace (root document) or another document in
//! the same workspace. Sibling order is an explicit position; deletion is soft.

use crate::error::{DomainError, DomainResult};
use crate::ids::{CollectionId, DocumentId, FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use crate::placement::{Container, Scope};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value};

pub const MAX_TITLE_LENGTH: usize = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub id: DocumentId,
    pub workspace_id: WorkspaceId,
    pub tenant_id: TenantId,
    pub title: String,
    /// `None` is a root document, parented by the workspace itself.
    pub parent_id: Option<DocumentId>,
    pub position: i32,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub trashed: bool,
    /// Parent at the moment of trashing, so restore can put it back.
    pub trashed_from_parent_id: Option<DocumentId>,
    pub teamspace_id: Option<TeamspaceId>,
    pub folder_id: Option<FolderId>,
    /// Whose document it is while it is in no teamspace. It may be someone other
    /// than its author, `created_by`.
    pub owner_id: UserId,
    /// The collection this document is a row of.
    pub collection_id: Option<CollectionId>,
    /// Property values keyed by property id, when this is a row.
    pub properties: Map<String, Value>,
}

#[derive(Debug, Clone)]
pub struct NewDocument {
    pub id: DocumentId,
    pub workspace_id: WorkspaceId,
    pub tenant_id: TenantId,
    pub title: String,
    pub parent_id: Option<DocumentId>,
    pub position: i32,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    pub teamspace_id: Option<TeamspaceId>,
    pub collection_id: Option<CollectionId>,
}

impl Document {
    pub fn scope(&self) -> Scope {
        Scope::new(self.teamspace_id.as_ref(), &self.owner_id)
    }

    pub fn container(&self) -> Container {
        Container {
            scope: self.scope(),
            folder_id: self.folder_id.clone(),
        }
    }

    /// The owner while the document is private.
    pub fn private_owner(&self) -> Option<&UserId> {
        self.teamspace_id.is_none().then_some(&self.owner_id)
    }

    pub fn placed(mut self, container: &Container) -> Self {
        self.teamspace_id = container.scope.teamspace().cloned();
        self.folder_id.clone_from(&container.folder_id);
        if let Some(owner) = container.scope.owner() {
            self.owner_id.clone_from(owner);
        }
        self
    }

    pub fn create(new: NewDocument) -> DomainResult<Self> {
        Ok(Self {
            title: valid_title(&new.title)?,
            id: new.id,
            workspace_id: new.workspace_id,
            tenant_id: new.tenant_id,
            parent_id: new.parent_id,
            position: new.position,
            owner_id: new.created_by.clone(),
            created_by: new.created_by,
            created_at: new.created_at,
            updated_at: new.created_at,
            trashed: false,
            trashed_from_parent_id: None,
            teamspace_id: new.teamspace_id,
            folder_id: None,
            collection_id: new.collection_id,
            properties: Map::new(),
        })
    }

    pub fn retitle(mut self, title: &str, now: DateTime<Utc>) -> DomainResult<Self> {
        self.title = valid_title(title)?;
        self.updated_at = now;
        Ok(self)
    }

    pub fn with_properties(mut self, properties: Map<String, Value>, now: DateTime<Utc>) -> Self {
        self.properties = properties;
        self.updated_at = now;
        self
    }

    /// Trashed or restored, or as it is when it is already so.
    pub fn with_trashed(self, trashed: bool, now: DateTime<Utc>) -> Self {
        match (self.trashed, trashed) {
            (false, true) => self.trash(now),
            (true, false) => self.restore(now),
            _ => self,
        }
    }

    pub fn trash(mut self, now: DateTime<Utc>) -> Self {
        self.trashed = true;
        self.trashed_from_parent_id = self.parent_id.clone();
        self.updated_at = now;
        self
    }

    pub fn restore(mut self, now: DateTime<Utc>) -> Self {
        self.trashed = false;
        self.parent_id = self.trashed_from_parent_id.take();
        self.updated_at = now;
        self
    }
}

fn valid_title(title: &str) -> DomainResult<String> {
    let title = title.trim();
    if title.is_empty() {
        return Ok("Untitled".to_owned());
    }
    if title.chars().count() > MAX_TITLE_LENGTH {
        return Err(DomainError::validation(format!(
            "document title exceeds {MAX_TITLE_LENGTH} characters"
        )));
    }
    Ok(title.to_owned())
}
