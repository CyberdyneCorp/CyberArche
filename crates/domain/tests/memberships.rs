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
    DocumentAccess { place, grant, link }.role()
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

/// Every pair of sources, with every pair of roles.
#[test]
fn two_sources_combine() {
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
                ("workspace, grant", access(team(a, None), b, None), b),
                ("workspace, link", access(team(a, None), None, b), strongest),
                ("teamspace, grant", access(team(None, a), b, None), b),
                ("teamspace, link", access(team(None, a), None, b), strongest),
                ("grant, link", access(none, a, b), strongest),
                ("owner, grant", access(owned, b, None), b),
                ("owner, link", access(owned, None, b), Some(Role::Owner)),
            ];
            for (sources, role, expected) in cases {
                assert_eq!(role, expected, "{sources}: {one:?}, {other:?}");
            }
        }
    }
}

#[test]
fn a_link_adds_to_a_grant_that_lowers_the_place() {
    let place = team(Some(Role::Owner), Some(Role::Editor));
    let lowered = access(place, Some(Role::Viewer), Some(Role::Commenter));
    assert_eq!(lowered, Some(Role::Commenter));
}
