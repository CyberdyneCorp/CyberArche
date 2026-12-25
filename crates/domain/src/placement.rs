//! Where documents and folders are, and moving them (document-model spec).
//!
//! The functions here decide a move from the stored rows, so that every adapter
//! can do so while it keeps other moves out.

use crate::documents::Document;
use crate::error::{DomainError, DomainResult};
use crate::folders::{Folder, ensure_depth, level, subtree};
use crate::ids::{DocumentId, FolderId, TeamspaceId, UserId};
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};

/// Whom an item is open to without any grant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    Teamspace(TeamspaceId),
    /// Outside any teamspace, open to its owner.
    Private(UserId),
}

impl Scope {
    pub fn new(teamspace: Option<&TeamspaceId>, owner: &UserId) -> Self {
        match teamspace {
            Some(teamspace) => Self::Teamspace(teamspace.clone()),
            None => Self::Private(owner.clone()),
        }
    }

    pub fn teamspace(&self) -> Option<&TeamspaceId> {
        match self {
            Self::Teamspace(teamspace) => Some(teamspace),
            Self::Private(_) => None,
        }
    }

    pub fn owner(&self) -> Option<&UserId> {
        match self {
            Self::Teamspace(_) => None,
            Self::Private(owner) => Some(owner),
        }
    }
}

/// What an item is directly in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub scope: Scope,
    pub folder_id: Option<FolderId>,
}

impl Container {
    pub fn is_private_space(&self) -> bool {
        self.folder_id.is_none() && self.scope.teamspace().is_none()
    }

    /// Whether going from one to the other keeps an item with the same people: in
    /// one teamspace, or among the folders of one owner.
    pub fn is_near(&self, other: &Self) -> bool {
        self.scope == other.scope && !self.is_private_space() && !other.is_private_space()
    }
}

fn changed_meanwhile() -> DomainError {
    DomainError::Conflict("it was moved or changed at the same time; try again".to_owned())
}

/// The stored row of a document, if it is still where it was when a change to it was
/// authorized. Whoever could change it there may not reach the new place.
pub fn unmoved(stored: Option<Document>, authorized: &Document) -> DomainResult<Document> {
    stored
        .filter(|stored| stored.container() == authorized.container())
        .ok_or_else(changed_meanwhile)
}

/// Whether a new document still fits what it is created in: its parent if it has one,
/// or else its folder, as they are stored now.
pub fn check_new_document(
    new: &Document,
    parent: Option<&Document>,
    folder: Option<&Folder>,
) -> DomainResult<()> {
    let fits = match (&new.parent_id, &new.folder_id) {
        (Some(_), _) => {
            parent.is_some_and(|parent| !parent.trashed && parent.container() == new.container())
        }
        (None, Some(_)) => folder.is_some_and(|folder| folder.inside() == new.container()),
        (None, None) => true,
    };
    fits.then_some(()).ok_or_else(changed_meanwhile)
}

/// Whether a new folder still fits the folder it is created in. `all` are the folders
/// of the workspace as they are stored now.
pub fn check_new_folder(new: &Folder, all: &[Folder]) -> DomainResult<()> {
    let Some(parent_id) = &new.parent_folder_id else {
        return Ok(());
    };
    let parent = all.iter().find(|folder| folder.id == *parent_id);
    if parent.is_none_or(|parent| parent.inside() != new.container()) {
        return Err(changed_meanwhile());
    }
    ensure_depth(level(all, parent_id) + 1)
}

/// The folder and those inside it, which go with it when it is deleted. `all` are the
/// folders of the workspace as they are stored now.
pub fn deleted_with<'a>(folder: &Folder, all: &'a [Folder]) -> DomainResult<Vec<&'a FolderId>> {
    let tree = subtree(all, &folder.id);
    let stored = tree.first();
    if stored.is_none_or(|(stored, _)| stored.container() != folder.container()) {
        return Err(changed_meanwhile());
    }
    Ok(tree.into_iter().map(|(folder, _)| &folder.id).collect())
}

/// What goes when a trashed document is purged: itself first, then the documents
/// below it in the same container. Those in another container may be open to other
/// people, so neither they nor what is below them goes. `subtree` is the document and
/// all below it, as they are stored now.
pub fn purged_with(root: &Document, subtree: &[Document]) -> DomainResult<Vec<DocumentId>> {
    let container = root.container();
    let stored = subtree.iter().find(|document| document.id == root.id);
    if stored.is_none_or(|stored| !stored.trashed || stored.container() != container) {
        return Err(changed_meanwhile());
    }
    let mut children: HashMap<&DocumentId, Vec<&DocumentId>> = HashMap::new();
    let inside = subtree
        .iter()
        .filter(|document| document.id != root.id && document.container() == container);
    for document in inside {
        if let Some(parent) = &document.parent_id {
            children.entry(parent).or_default().push(&document.id);
        }
    }
    let mut purged = vec![&root.id];
    let mut at = 0;
    while let Some(id) = purged.get(at).copied() {
        // Taken out, so that a cycle ends.
        purged.extend(children.remove(id).unwrap_or_default());
        at += 1;
    }
    Ok(purged.into_iter().cloned().collect())
}

/// A move of a document that has been authorized.
#[derive(Debug, Clone)]
pub struct DocumentMove {
    /// As it was when the move was authorized.
    pub document: Document,
    pub to: Container,
    pub parent_id: Option<DocumentId>,
    pub position: i32,
    pub at: DateTime<Utc>,
}

impl DocumentMove {
    /// The documents that change, the moved one first. `subtree` is that document
    /// and all below it, and `parent` the new parent, as they are stored now.
    pub fn apply(
        &self,
        subtree: Vec<Document>,
        parent: Option<&Document>,
    ) -> DomainResult<Vec<Document>> {
        let from = self.document.container();
        let is_moved = |document: &Document| document.id == self.document.id;
        let current = subtree.iter().find(|document| is_moved(document));
        let unchanged = current.is_some_and(|current| {
            !current.trashed
                && current.container() == from
                && current.parent_id == self.document.parent_id
        });
        if !unchanged {
            return Err(changed_meanwhile());
        }
        if self.parent_id != self.document.parent_id {
            self.check_parent(&subtree, parent)?;
        }
        let (moved, below): (Vec<_>, Vec<_>) = subtree.into_iter().partition(is_moved);
        let moved = moved.into_iter().map(|document| Document {
            parent_id: self.parent_id.clone(),
            position: self.position,
            updated_at: self.at,
            ..document.placed(&self.to)
        });
        // What is in another container already stays there.
        let below = below
            .into_iter()
            .filter(|document| document.container() == from)
            .map(|document| document.placed(&self.to));
        Ok(moved.chain(below).collect())
    }

    fn check_parent(&self, subtree: &[Document], parent: Option<&Document>) -> DomainResult<()> {
        let Some(parent_id) = &self.parent_id else {
            return Ok(());
        };
        if subtree.iter().any(|document| document.id == *parent_id) {
            return Err(DomainError::validation(
                "cannot move a document under itself or its own descendant",
            ));
        }
        match parent {
            Some(parent) if !parent.trashed && parent.container() == self.to => Ok(()),
            _ => Err(changed_meanwhile()),
        }
    }

    /// Whether the folder that the document goes to, as stored now, is still where
    /// it was when the move was authorized.
    pub fn check_folder(&self, folder: Option<&Folder>) -> DomainResult<()> {
        let is_same = match &self.to.folder_id {
            None => true,
            // A document may be in a folder of another scope, from before moves
            // were checked. Moving it within that folder changes nothing there.
            Some(_) if self.to == self.document.container() => true,
            Some(_) => folder.is_some_and(|folder| folder.scope() == self.to.scope),
        };
        is_same.then_some(()).ok_or_else(changed_meanwhile)
    }
}

/// A move of a folder that has been authorized.
#[derive(Debug, Clone)]
pub struct FolderMove {
    /// As it was when the move was authorized.
    pub folder: Folder,
    pub to: Container,
}

impl FolderMove {
    /// The folders that change, the moved one first. `all` are the folders of the
    /// workspace as they are stored now.
    pub fn apply(&self, all: &[Folder]) -> DomainResult<Vec<Folder>> {
        let from = self.folder.container();
        let current = all.iter().find(|folder| folder.id == self.folder.id);
        if current.is_none_or(|current| current.container() != from) {
            return Err(changed_meanwhile());
        }
        let tree = subtree(all, &self.folder.id);
        let above = match &self.to.folder_id {
            Some(parent) => self.level_of_parent(all, &tree, parent)?,
            None => 0,
        };
        let height = tree.iter().map(|(_, level)| *level).max().unwrap_or(0);
        ensure_depth(above + height)?;
        let moved = tree.into_iter().filter_map(|(folder, _)| {
            let folder_id = match folder.id == self.folder.id {
                true => self.to.folder_id.clone(),
                false => folder.parent_folder_id.clone(),
            };
            let scope = self.to.scope.clone();
            // Folders of others that ended up in here keep their scope.
            (folder.scope() == from.scope)
                .then(|| folder.clone().placed(&Container { scope, folder_id }))
        });
        Ok(moved.collect())
    }

    fn level_of_parent(
        &self,
        all: &[Folder],
        tree: &[(&Folder, usize)],
        parent: &FolderId,
    ) -> DomainResult<usize> {
        if tree.iter().any(|(folder, _)| folder.id == *parent) {
            return Err(DomainError::validation(
                "cannot move a folder into itself or a folder inside it",
            ));
        }
        let stored = all.iter().find(|folder| folder.id == *parent);
        if stored.is_none_or(|stored| stored.scope() != self.to.scope) {
            return Err(changed_meanwhile());
        }
        Ok(level(all, parent))
    }

    /// Whether a document in one of the moved folders goes along. One of another
    /// workspace or scope is there from before moves were checked. The mover may
    /// not even see it, so it keeps its scope.
    pub fn takes_along(&self, document: &Document, moved: &HashSet<&FolderId>) -> bool {
        let is_inside = document
            .folder_id
            .as_ref()
            .is_some_and(|folder| moved.contains(folder));
        is_inside
            && document.workspace_id == self.folder.workspace_id
            && document.scope() == self.folder.scope()
    }
}
