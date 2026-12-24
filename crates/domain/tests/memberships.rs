//! What each way to a document gives, alone and together.
#![allow(clippy::unwrap_used)]

use cyberarche_domain::memberships::{DocumentAccess, Place, Role};

const ROLES: [Role; 5] = [
    Role::Viewer,
    Role::Commenter,
    Role::Annotator,
    Role::Editor,
    Role::Owner,
];

fn team(workspace: Option<Role>, teamspace: Option<Role>) -> Place {
    Place::Teamspace {
        workspace,
        teamspace,
    }
}

fn access(place: Place, grant: Option<Role>, link: Option<Role>) -> Option<Role> {
    let folders = None;
    DocumentAccess {
        place,
        folders,
        grant,
        link,
    }
    .role()
}

/// Every other source together with a role on a folder above the document.
#[test]
fn the_stronger_of_a_folder_and_another_source_counts() {
    let with = |place, grant, link, folder| {
        let folders = Some(folder);
        let access = DocumentAccess {
            place,
            folders,
            grant,
            link,
        };
        access.role()
    };
    let none = team(None, None);
    for folder in ROLES {
        assert_eq!(with(none, None, None, folder), Some(folder));
        let owned = Place::Private { is_owner: true };
        assert_eq!(with(owned, None, None, folder), Some(Role::Owner));
        for other in ROLES {
            let expected = Some(folder.max(other));
            let some = Some(other);
            assert_eq!(with(team(some, None), None, None, folder), expected);
            assert_eq!(with(team(None, some), None, None, folder), expected);
            assert_eq!(with(none, some, None, folder), expected);
            assert_eq!(with(none, None, some, folder), expected);
        }
    }
}

#[test]
fn roles_go_from_viewer_to_owner_and_keep_their_names() {
    assert!(ROLES.is_sorted());
    for role in ROLES {
        assert_eq!(Role::parse(role.as_str()), Some(role));
        assert_eq!(serde_json::to_value(role).unwrap(), role.as_str());
    }
    assert_eq!(Role::parse("admin"), None);
}

#[test]
fn a_single_source_gives_its_role() {
    assert_eq!(access(team(None, None), None, None), None);
    assert_eq!(access(Place::Private { is_owner: false }, None, None), None);
    let own = access(Place::Private { is_owner: true }, None, None);
    assert_eq!(own, Some(Role::Owner));
    for role in ROLES.map(Some) {
        assert_eq!(access(team(role, None), None, None), role);
        assert_eq!(access(team(None, role), None, None), role);
        assert_eq!(access(team(None, None), role, None), role);
        assert_eq!(access(team(None, None), None, role), role);
    }
}

/// Every pair of sources, with every pair of roles: the order never matters.
#[test]
fn the_stronger_of_two_sources_counts() {
    let none = team(None, None);
    let owned = Place::Private { is_owner: true };
    for one in ROLES {
        for other in ROLES {
            let (a, b) = (Some(one), Some(other));
            let strongest = Some(one.max(other));
            let cases = [
                (
                    "workspace, teamspace",
                    access(team(a, b), None, None),
                    strongest,
                ),
                (
                    "workspace, grant",
                    access(team(a, None), b, None),
                    strongest,
                ),
                ("workspace, link", access(team(a, None), None, b), strongest),
                (
                    "teamspace, grant",
                    access(team(None, a), b, None),
                    strongest,
                ),
                ("teamspace, link", access(team(None, a), None, b), strongest),
                ("grant, link", access(none, a, b), strongest),
                ("owner, grant", access(owned, b, None), Some(Role::Owner)),
                ("owner, link", access(owned, None, b), Some(Role::Owner)),
            ];
            for (sources, role, expected) in cases {
                assert_eq!(role, expected, "{sources}: {one:?}, {other:?}");
            }
        }
    }
}

#[test]
fn a_document_of_another_organization_gives_nothing_by_its_place() {
    assert_eq!(access(Place::Elsewhere, None, None), None);
    for role in ROLES.map(Some) {
        assert_eq!(access(Place::Elsewhere, role, None), role);
    }
}
