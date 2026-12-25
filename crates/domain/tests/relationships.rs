//! Which relationships each stored row leads to: one test for each row of the table
//! in the design of `pyloros-permissions`.
#![allow(clippy::unwrap_used)]

use chrono::{DateTime, Utc};
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{FolderId, TeamspaceId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{DocumentGrant, FolderGrant, Role, WorkspaceMembership};
use cyberarche_domain::relationships::{
    ObjectRef, ObjectType, Permission, Relationship, of_document, of_folder, of_teamspace,
    of_workspace,
};
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use std::collections::BTreeSet;

const AT: DateTime<Utc> = DateTime::UNIX_EPOCH;

fn folder(id: &str, teamspace: Option<&str>, parent: Option<&str>) -> Folder {
    Folder {
        id: id.into(),
        workspace_id: "w".into(),
        tenant_id: "acme".into(),
        name: id.into(),
        created_by: "author".into(),
        created_at: AT,
        teamspace_id: teamspace.map(TeamspaceId::from),
        parent_folder_id: parent.map(FolderId::from),
        owner_id: "owner".into(),
    }
}

fn document(teamspace: Option<&str>, folder: Option<&str>) -> Document {
    let new = NewDocument {
        id: "d".into(),
        workspace_id: "w".into(),
        tenant_id: "acme".into(),
        title: "D".into(),
        parent_id: Some("above".into()),
        position: 0,
        created_by: "author".into(),
        created_at: AT,
        teamspace_id: teamspace.map(TeamspaceId::from),
        collection_id: None,
    };
    Document {
        folder_id: folder.map(FolderId::from),
        owner_id: "owner".into(),
        ..Document::create(new).unwrap()
    }
}

/// Relationships as `object#relation@subject`.
fn texts(relationships: &BTreeSet<Relationship>) -> BTreeSet<String> {
    let text = |known: &Relationship| {
        let (kind, id) = known.subject();
        let object = &known.object;
        let relation = known.relation();
        format!(
            "{}:{}#{relation}@{kind}:{id}",
            object.kind.as_str(),
            object.id
        )
    };
    relationships.iter().map(text).collect()
}

fn assert_are(relationships: &BTreeSet<Relationship>, expected: &[&str]) {
    let expected = expected.iter().map(|&text| text.to_owned()).collect();
    assert_eq!(texts(relationships), expected);
}

#[test]
fn a_workspace_membership_is_a_role_on_the_workspace() {
    let member = |user: &str, role| WorkspaceMembership {
        workspace_id: "w".into(),
        user_id: user.into(),
        role,
        granted_at: AT,
    };
    let members = [member("ana", Role::Owner), member("bo", Role::Annotator)];
    let expected = [
        "workspace:w#owner@user:ana",
        "workspace:w#annotator@user:bo",
    ];
    assert_are(&of_workspace(&WorkspaceId::from("w"), &members), &expected);
}

#[test]
fn a_teamspace_is_in_its_workspace_and_its_memberships_are_roles() {
    let teamspace = Teamspace {
        id: "t".into(),
        workspace_id: "w".into(),
        tenant_id: "acme".into(),
        name: "T".into(),
        icon: "T".into(),
        created_by: "author".into(),
        created_at: AT,
    };
    let member = TeamspaceMembership {
        teamspace_id: "t".into(),
        user_id: "ana".into(),
        role: Role::Editor,
        granted_at: AT,
    };
    let expected = [
        "teamspace:t#parent@workspace:w",
        "teamspace:t#editor@user:ana",
    ];
    assert_are(&of_teamspace(&teamspace, &[member]), &expected);
}

#[test]
fn a_folder_grant_is_a_role_on_the_folder() {
    let grant = FolderGrant {
        folder_id: "f".into(),
        user_id: "ana".into(),
        role: Role::Commenter,
        granted_by: "owner".into(),
        granted_at: AT,
    };
    let expected = [
        "folder:f#commenter@user:ana",
        "folder:f#teamspace@teamspace:t",
    ];
    assert_are(
        &of_folder(&folder("f", Some("t"), None), &[grant]),
        &expected,
    );
}

/// Each on its own, because the folder may be in one of another teamspace.
#[test]
fn a_folder_is_in_its_folder_and_in_its_teamspace() {
    let top = folder("f", Some("t"), None);
    assert_are(&of_folder(&top, &[]), &["folder:f#teamspace@teamspace:t"]);
    let nested = folder("f", Some("t"), Some("above"));
    let expected = [
        "folder:f#parent@folder:above",
        "folder:f#teamspace@teamspace:t",
    ];
    assert_are(&of_folder(&nested, &[]), &expected);
}

#[test]
fn a_private_folder_belongs_to_its_owner_and_not_to_its_author() {
    let top = folder("f", None, None);
    assert_are(&of_folder(&top, &[]), &["folder:f#owner@user:owner"]);
    let nested = folder("f", None, Some("above"));
    let expected = ["folder:f#owner@user:owner", "folder:f#parent@folder:above"];
    assert_are(&of_folder(&nested, &[]), &expected);
}

#[test]
fn a_document_grant_is_a_role_on_the_document() {
    let grant = DocumentGrant {
        document_id: "d".into(),
        user_id: "ana".into(),
        role: Role::Viewer,
        granted_at: AT,
    };
    let expected = [
        "document:d#viewer@user:ana",
        "document:d#teamspace@teamspace:t",
    ];
    let document = document(Some("t"), None);
    assert_are(&of_document(&document, &[grant]), &expected);
}

/// The document above it, its parent in the tree, gives nothing.
#[test]
fn a_document_is_in_its_folder_and_in_its_teamspace() {
    let top = document(Some("t"), None);
    let expected = ["document:d#teamspace@teamspace:t"];
    assert_are(&of_document(&top, &[]), &expected);
    let filed = document(Some("t"), Some("f"));
    let expected = [
        "document:d#parent@folder:f",
        "document:d#teamspace@teamspace:t",
    ];
    assert_are(&of_document(&filed, &[]), &expected);
}

#[test]
fn a_private_document_belongs_to_its_owner_and_not_to_its_author() {
    let expected = ["document:d#owner@user:owner"];
    assert_are(&of_document(&document(None, None), &[]), &expected);
    let expected = ["document:d#owner@user:owner", "document:d#parent@folder:f"];
    let filed = document(None, Some("f"));
    assert_are(&of_document(&filed, &[]), &expected);
}

#[test]
fn relationships_can_be_read_back_from_their_names() {
    let object = ObjectRef::new(ObjectType::Folder, "f");
    let ana = UserId::from("ana");
    let role = Relationship::role(object.clone(), Role::Annotator, &ana);
    let place = |kind| Relationship::parent(object.clone(), ObjectRef::new(kind, "p"));
    let places = [place(ObjectType::Folder), place(ObjectType::Teamspace)];
    for known in [role].into_iter().chain(places) {
        let read = Relationship::parse(object.clone(), known.relation(), known.subject());
        assert_eq!(read, Some(known));
    }
    let unknown = [
        ("parent", ("user", "ana")),
        ("viewer", ("folder", "f")),
        ("guest", ("user", "ana")),
        ("parent", ("organization", "o")),
        ("parent", ("teamspace", "t")),
        ("teamspace", ("folder", "f")),
    ];
    for (relation, subject) in unknown {
        assert_eq!(Relationship::parse(object.clone(), relation, subject), None);
    }
}

#[test]
fn each_permission_needs_another_role() {
    let roles: BTreeSet<Role> = Permission::ALL.into_iter().map(Permission::role).collect();
    assert_eq!(roles.len(), Permission::ALL.len());
}
