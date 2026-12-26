//! The relationships that describe who may do what (relationship-permissions spec),
//! and how they follow from the stored rows.

use crate::documents::Document;
use crate::folders::Folder;
use crate::ids::{DocumentId, FolderId, TeamspaceId, UserId, WorkspaceId};
use crate::memberships::{DocumentGrant, FolderGrant, Role, WorkspaceMembership};
use crate::teamspaces::{Teamspace, TeamspaceMembership};
use std::collections::BTreeSet;

pub const USER: &str = "user";
pub const PARENT: &str = "parent";
pub const TEAMSPACE: &str = "teamspace";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ObjectType {
    Workspace,
    Teamspace,
    Folder,
    Document,
}

impl ObjectType {
    pub const ALL: [Self; 4] = [
        Self::Workspace,
        Self::Teamspace,
        Self::Folder,
        Self::Document,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Teamspace => TEAMSPACE,
            Self::Folder => "folder",
            Self::Document => "document",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectRef {
    pub kind: ObjectType,
    pub id: String,
}

impl ObjectRef {
    pub fn new(kind: ObjectType, id: impl Into<String>) -> Self {
        let id = id.into();
        Self { kind, id }
    }
}

macro_rules! object_ids {
    ($($id:ident => $kind:ident),+ $(,)?) => {$(
        impl From<&$id> for ObjectRef {
            fn from(id: &$id) -> Self {
                Self::new(ObjectType::$kind, id.as_str())
            }
        }
    )+};
}

object_ids!(
    WorkspaceId => Workspace,
    TeamspaceId => Teamspace,
    FolderId => Folder,
    DocumentId => Document,
);

/// What may be done with an object. Each needs a role, or a stronger one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    Read,
    Comment,
    Annotate,
    Write,
    Manage,
}

impl Permission {
    pub const ALL: [Self; 5] = [
        Self::Read,
        Self::Comment,
        Self::Annotate,
        Self::Write,
        Self::Manage,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Comment => "comment",
            Self::Annotate => "annotate",
            Self::Write => "write",
            Self::Manage => "manage",
        }
    }

    /// The name of the permission with which a folder gives this one on everything inside
    /// it. Unlike this one, it does not come from the teamspace of the folder.
    pub fn inside(self) -> &'static str {
        match self {
            Self::Read => "read_inside",
            Self::Comment => "comment_inside",
            Self::Annotate => "annotate_inside",
            Self::Write => "write_inside",
            Self::Manage => "manage_inside",
        }
    }

    /// The weakest role that has it.
    pub fn role(self) -> Role {
        match self {
            Self::Read => Role::Viewer,
            Self::Comment => Role::Commenter,
            Self::Annotate => Role::Annotator,
            Self::Write => Role::Editor,
            Self::Manage => Role::Owner,
        }
    }
}

/// What an object is related to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Subject {
    /// Someone who has a role on it.
    User(Role, UserId),
    /// What it is in. All roles on a workspace or teamspace also count for it, but of
    /// a folder only those on that folder and the ones above.
    Parent(ObjectRef),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Relationship {
    pub object: ObjectRef,
    pub subject: Subject,
}

impl Relationship {
    pub fn role(object: impl Into<ObjectRef>, role: Role, user: &UserId) -> Self {
        Self {
            object: object.into(),
            subject: Subject::User(role, user.clone()),
        }
    }

    pub fn parent(object: impl Into<ObjectRef>, parent: impl Into<ObjectRef>) -> Self {
        Self {
            object: object.into(),
            subject: Subject::Parent(parent.into()),
        }
    }

    /// What the object is in, if this tells it.
    pub fn parent_object(&self) -> Option<&ObjectRef> {
        match &self.subject {
            Subject::Parent(parent) => Some(parent),
            Subject::User(..) => None,
        }
    }

    /// The name of the relation in the model.
    pub fn relation(&self) -> &'static str {
        match &self.subject {
            Subject::User(role, _) => role.as_str(),
            Subject::Parent(parent) if parent.kind == ObjectType::Teamspace => TEAMSPACE,
            Subject::Parent(_) => PARENT,
        }
    }

    /// Type and id of the subject.
    pub fn subject(&self) -> (&'static str, &str) {
        match &self.subject {
            Subject::User(_, user) => (USER, user.as_str()),
            Subject::Parent(parent) => (parent.kind.as_str(), &parent.id),
        }
    }

    /// `None` for a relation and a type of subject that do not go together.
    pub fn parse(object: ObjectRef, relation: &str, subject: (&str, &str)) -> Option<Self> {
        let (kind, id) = subject;
        let subject = match kind {
            USER => Subject::User(Role::parse(relation)?, id.into()),
            _ => Subject::Parent(ObjectRef::new(ObjectType::parse(kind)?, id)),
        };
        let read = Self { object, subject };
        (read.relation() == relation).then_some(read)
    }
}

/// The people who have a role on an object.
fn roles<'a>(
    object: &ObjectRef,
    members: impl Iterator<Item = (Role, &'a UserId)>,
) -> BTreeSet<Relationship> {
    members
        .map(|(role, user)| Relationship::role(object.clone(), role, user))
        .collect()
}

/// What a folder or document is in. Its folder does not lead to its teamspace, because
/// items may be in a folder of another one (`db/reports/misplaced_items.sql`).
fn places(
    object: &ObjectRef,
    folder: Option<&FolderId>,
    teamspace: Option<&TeamspaceId>,
) -> impl Iterator<Item = Relationship> {
    let folder = folder.map(|folder| Relationship::parent(object.clone(), folder));
    let teamspace = teamspace.map(|teamspace| Relationship::parent(object.clone(), teamspace));
    folder.into_iter().chain(teamspace)
}

pub fn of_workspace(
    workspace: &WorkspaceId,
    members: &[WorkspaceMembership],
) -> BTreeSet<Relationship> {
    let members = members.iter().map(|member| (member.role, &member.user_id));
    roles(&workspace.into(), members)
}

pub fn of_teamspace(
    teamspace: &Teamspace,
    members: &[TeamspaceMembership],
) -> BTreeSet<Relationship> {
    let object = ObjectRef::from(&teamspace.id);
    let members = members.iter().map(|member| (member.role, &member.user_id));
    let mut all = roles(&object, members);
    all.insert(Relationship::parent(object, &teamspace.workspace_id));
    all
}

pub fn of_folder(folder: &Folder, grants: &[FolderGrant]) -> BTreeSet<Relationship> {
    let object = ObjectRef::from(&folder.id);
    let owner = folder.private_owner().map(|owner| (Role::Owner, owner));
    let grants = grants.iter().map(|grant| (grant.role, &grant.user_id));
    let mut all = roles(&object, grants.chain(owner));
    let (above, teamspace) = (&folder.parent_folder_id, &folder.teamspace_id);
    all.extend(places(&object, above.as_ref(), teamspace.as_ref()));
    all
}

pub fn of_document(document: &Document, grants: &[DocumentGrant]) -> BTreeSet<Relationship> {
    let object = ObjectRef::from(&document.id);
    let owner = document.private_owner().map(|owner| (Role::Owner, owner));
    let grants = grants.iter().map(|grant| (grant.role, &grant.user_id));
    let mut all = roles(&object, grants.chain(owner));
    let (folder, teamspace) = (&document.folder_id, &document.teamspace_id);
    all.extend(places(&object, folder.as_ref(), teamspace.as_ref()));
    all
}
