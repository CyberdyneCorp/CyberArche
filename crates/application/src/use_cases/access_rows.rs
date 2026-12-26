//! The relationships that the stored rows of an object call for
//! (relationship-permissions spec).

use crate::error::AppResult;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::{DocumentRepository, MembershipRepository};
use crate::ports::teamspaces::TeamspaceRepository;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, UserId, WorkspaceId};
use cyberarche_domain::relationships::{
    ObjectRef, ObjectType, Relationship, Subject, of_document, of_folder, of_teamspace,
    of_workspace,
};
use std::collections::BTreeSet;
use std::slice::from_ref;
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub struct AccessRows {
    pub memberships: Arc<dyn MembershipRepository>,
    pub teamspaces: Arc<dyn TeamspaceRepository>,
    pub folders: Arc<dyn FolderRepository>,
    pub documents: Arc<dyn DocumentRepository>,
}

impl AccessRows {
    /// None for an object that does not exist.
    pub async fn relationships(&self, object: &ObjectRef) -> AppResult<BTreeSet<Relationship>> {
        let id = object.id.as_str();
        let all = match object.kind {
            ObjectType::Workspace => {
                let workspace = WorkspaceId::from(id);
                let members = self.memberships.list_workspace_members(&workspace).await?;
                of_workspace(&workspace, &members)
            }
            ObjectType::Teamspace => self.of_teamspace(&id.into()).await?,
            ObjectType::Folder => self.of_folder(&id.into()).await?,
            ObjectType::Document => self.of_document(&id.into()).await?,
        };
        Ok(all.into_iter().map(with_canonical_user).collect())
    }

    async fn of_teamspace(&self, id: &TeamspaceId) -> AppResult<BTreeSet<Relationship>> {
        let Some(teamspace) = self.teamspaces.get_any_tenant(id).await? else {
            return Ok(BTreeSet::new());
        };
        let members = self.teamspaces.members(id).await?;
        Ok(of_teamspace(&teamspace, &members))
    }

    async fn of_folder(&self, id: &FolderId) -> AppResult<BTreeSet<Relationship>> {
        let Some(folder) = self.folders.get_any_tenant(id).await? else {
            return Ok(BTreeSet::new());
        };
        let grants = self.folders.list_grants(from_ref(id)).await?;
        Ok(of_folder(&folder, &grants))
    }

    async fn of_document(&self, id: &DocumentId) -> AppResult<BTreeSet<Relationship>> {
        let Some(document) = self.documents.get_any_tenant(id).await? else {
            return Ok(BTreeSet::new());
        };
        let grants = self.memberships.list_document_grants(id).await?;
        Ok(of_document(&document, &grants))
    }
}

/// The identity service reads every spelling of a UUID and answers with this one.
/// Otherwise the same person would look like two. `None` for an id that is no UUID, which
/// the service knows nobody by.
pub fn canonical_user(user: &UserId) -> Option<UserId> {
    let id = Uuid::parse_str(user.as_str()).ok()?;
    Some(UserId(id.hyphenated().to_string()))
}

fn with_canonical_user(relationship: Relationship) -> Relationship {
    let Relationship { object, subject } = relationship;
    let subject = match subject {
        Subject::User(role, user) => Subject::User(role, canonical_user(&user).unwrap_or(user)),
        parent @ Subject::Parent(_) => parent,
    };
    Relationship { object, subject }
}
