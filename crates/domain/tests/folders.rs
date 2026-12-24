//! Levels of nested folders, also in damaged trees.

use cyberarche_domain::folders::{Folder, MAX_DEPTH, ensure_depth, level, subtree};
use cyberarche_domain::placement::{Container, FolderMove, Scope};

fn folder(id: &str, parent: Option<&str>) -> Folder {
    Folder {
        id: id.into(),
        workspace_id: "ws".into(),
        tenant_id: "acme".into(),
        name: id.to_owned(),
        created_by: "alice".into(),
        created_at: "2026-01-01T00:00:00Z".parse().unwrap_or_default(),
        teamspace_id: None,
        parent_folder_id: parent.map(Into::into),
        owner_id: "alice".into(),
    }
}

fn levels<'a>(all: &'a [Folder], root: &str) -> Vec<(&'a str, usize)> {
    let tree = subtree(all, &root.into()).into_iter();
    tree.map(|(folder, level)| (folder.id.as_str(), level))
        .collect()
}

#[test]
fn levels_count_from_the_top() {
    let all = [
        folder("c", Some("b")),
        folder("a", None),
        folder("b", Some("a")),
        folder("d", Some("a")),
    ];
    assert_eq!(level(&all, &"a".into()), 1);
    assert_eq!(level(&all, &"c".into()), 3);
    assert_eq!(levels(&all, "a"), [("a", 1), ("b", 2), ("d", 2), ("c", 3)]);
    assert_eq!(levels(&all, "b"), [("b", 1), ("c", 2)]);
    assert!(levels(&all, "gone").is_empty());
}

#[test]
fn a_damaged_tree_does_not_hang() {
    let all = [folder("a", Some("b")), folder("b", Some("a"))];
    assert_eq!(levels(&all, "a"), [("a", 1), ("b", 2)]);
    assert!(ensure_depth(level(&all, &"a".into())).is_err());
    // It can still be taken out of the cycle.
    let relocation = FolderMove {
        folder: all[0].clone(),
        to: Container {
            scope: Scope::Private("alice".into()),
            folder_id: None,
        },
    };
    let moved = relocation.apply(&all).unwrap_or_default();
    assert_eq!(moved, [folder("a", None), folder("b", Some("a"))]);
}

#[test]
fn ten_levels_are_the_limit() {
    assert!(ensure_depth(MAX_DEPTH).is_ok());
    assert!(ensure_depth(MAX_DEPTH + 1).is_err());
}
