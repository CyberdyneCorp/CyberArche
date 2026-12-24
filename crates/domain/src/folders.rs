//! Folder aggregate (folders spec). A folder belongs to a teamspace, or is
//! private to its owner. Folders may nest.

use crate::error::{DomainError, DomainResult};
use crate::ids::{FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use crate::memberships::Role;
use crate::placement::{Container, Scope};
use crate::text::valid_name;
use chrono::{DateTime, Utc};
use std::collections::HashSet;

pub const MAX_NAME_LENGTH: usize = 120;
/// How deep folders may nest; a folder in no other is at level 1.
pub const MAX_DEPTH: usize = 10;
/// Where following parents ends, so that damaged rows cannot hang it.
pub const MAX_WALK: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub id: FolderId,
    pub workspace_id: WorkspaceId,
    pub tenant_id: TenantId,
    pub name: String,
    pub created_by: UserId,
    pub created_at: DateTime<Utc>,
    /// `None` is a private folder, visible only to its owner.
    pub teamspace_id: Option<TeamspaceId>,
    pub parent_folder_id: Option<FolderId>,
    /// Whose folder it is while it is in no teamspace.
    pub owner_id: UserId,
}

impl Folder {
    /// Validates the name of a new folder.
    pub fn create(mut self) -> DomainResult<Self> {
        self.name = valid_name("folder", &self.name, MAX_NAME_LENGTH)?;
        Ok(self)
    }

    pub fn scope(&self) -> Scope {
        Scope::new(self.teamspace_id.as_ref(), &self.owner_id)
    }

    /// What the folder is in. For what is in the folder see `inside`.
    pub fn container(&self) -> Container {
        Container {
            scope: self.scope(),
            folder_id: self.parent_folder_id.clone(),
        }
    }

    pub fn inside(&self) -> Container {
        Container {
            scope: self.scope(),
            folder_id: Some(self.id.clone()),
        }
    }

    /// The owner while the folder is private.
    pub fn private_owner(&self) -> Option<&UserId> {
        self.teamspace_id.is_none().then_some(&self.owner_id)
    }

    pub fn placed(mut self, container: &Container) -> Self {
        self.teamspace_id = container.scope.teamspace().cloned();
        self.parent_folder_id.clone_from(&container.folder_id);
        if let Some(owner) = container.scope.owner() {
            self.owner_id.clone_from(owner);
        }
        self
    }

    pub fn rename(mut self, name: &str) -> DomainResult<Self> {
        self.name = valid_name("folder", name, MAX_NAME_LENGTH)?;
        Ok(self)
    }
}

/// A folder with the grant that a user has on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantedFolder {
    pub folder: Folder,
    pub grant: Option<Role>,
}

impl GrantedFolder {
    /// What the folder itself gives the user on it and on all that is inside.
    pub fn role(&self, user: &UserId) -> Option<Role> {
        let is_owner = self.folder.private_owner() == Some(user);
        is_owner.then_some(Role::Owner).max(self.grant)
    }
}

pub fn ensure_depth(level: usize) -> DomainResult<()> {
    if level > MAX_DEPTH {
        return Err(DomainError::validation(format!(
            "folders can be nested at most {MAX_DEPTH} levels deep"
        )));
    }
    Ok(())
}

/// The level of a folder among all folders of its workspace.
pub fn level(all: &[Folder], id: &FolderId) -> usize {
    let parent = |id: &&FolderId| {
        let folder = all.iter().find(|folder| folder.id == **id)?;
        folder.parent_folder_id.as_ref()
    };
    std::iter::successors(Some(id), parent)
        .take(MAX_WALK)
        .count()
}

/// A folder and those inside it at any depth, each with its level from 1 for the
/// folder itself. Parents come before their children.
pub fn subtree<'a>(all: &'a [Folder], root: &FolderId) -> Vec<(&'a Folder, usize)> {
    let root = all.iter().find(|folder| folder.id == *root);
    let mut tree: Vec<(&Folder, usize)> = root.map(|root| (root, 1)).into_iter().collect();
    let mut seen: HashSet<&FolderId> = tree.iter().map(|(folder, _)| &folder.id).collect();
    let mut at = 0;
    while let Some((folder, level)) = tree.get(at).copied() {
        let is_child = |child: &&Folder| child.parent_folder_id.as_ref() == Some(&folder.id);
        for child in all.iter().filter(is_child) {
            if seen.insert(&child.id) {
                tree.push((child, level + 1));
            }
        }
        at += 1;
    }
    tree
}
