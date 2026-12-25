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
    let expected = ["folder:f#commenter@user:ana", "folder:f#parent@teamspace:t"];
    assert_are(
        &of_folder(&folder("f", Some("t"), None), &[grant]),
        &expected,
    );
}

#[test]
fn a_folder_is_in_its_folder_or_else_in_its_teamspace() {
    let nested = folder("f", Some("t"), Some("above"));
    assert_are(&of_folder(&nested, &[]), &["folder:f#parent@folder:above"]);
    let top = folder("f", Some("t"), None);
    assert_are(&of_folder(&top, &[]), &["folder:f#parent@teamspace:t"]);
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
        "document:d#parent@teamspace:t",
    ];
    let document = document(Some("t"), None);
    assert_are(&of_document(&document, None, &[grant]), &expected);
}

/// The document above it, its parent in the tree, gives nothing.
#[test]
fn a_document_is_in_its_folder_or_else_in_its_teamspace() {
    let in_folder = document(Some("t"), Some("f"));
    let around = folder("f", Some("t"), None);
    let expected = ["document:d#parent@folder:f"];
    assert_are(&of_document(&in_folder, Some(&around), &[]), &expected);
    let expected = ["document:d#parent@teamspace:t"];
    assert_are(
        &of_document(&document(Some("t"), None), None, &[]),
        &expected,
    );
}

#[test]
fn a_document_of_another_teamspace_than_its_folder_is_in_both() {
    let document = document(Some("t"), Some("f"));
    let expected = [
        "document:d#parent@folder:f",
        "document:d#parent@teamspace:t",
    ];
    for around in [folder("f", Some("other"), None), folder("f", None, None)] {
        assert_are(&of_document(&document, Some(&around), &[]), &expected);
    }
}

#[test]
fn a_private_document_belongs_to_its_owner_and_not_to_its_author() {
    let expected = ["document:d#owner@user:owner"];
    assert_are(&of_document(&document(None, None), None, &[]), &expected);
    let around = folder("f", None, None);
    let expected = ["document:d#owner@user:owner", "document:d#parent@folder:f"];
    let filed = document(None, Some("f"));
    assert_are(&of_document(&filed, Some(&around), &[]), &expected);
}

#[test]
fn relationships_can_be_read_back_from_their_names() {
    let object = ObjectRef::new(ObjectType::Folder, "f");
    let above = ObjectRef::new(ObjectType::Teamspace, "t");
    let ana = UserId::from("ana");
    let role = Relationship::role(object.clone(), Role::Annotator, &ana);
    let parent = Relationship::parent(object.clone(), above);
    for known in [role, parent] {
        let read = Relationship::parse(object.clone(), known.relation(), known.subject());
        assert_eq!(read, Some(known));
    }
    let unknown = [
        ("parent", ("user", "ana")),
        ("viewer", ("folder", "f")),
        ("guest", ("user", "ana")),
        ("parent", ("organization", "o")),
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
