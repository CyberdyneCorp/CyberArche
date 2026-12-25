//! The read-only reports in `db/reports` that an operator runs before a release.

use crate::support::TestDatabase;

#[tokio::test]
async fn grants_below_the_inherited_role_are_reported() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    db.add_places().await;
    // In "ts-1" are d-1 and d-2; p-1 is a private document of alice.
    db.sql(
        "UPDATE documents SET teamspace_id = 'ts-1' WHERE id IN ('d-1', 'd-2');
         INSERT INTO workspace_memberships (workspace_id, user_id, role, granted_at)
         VALUES ('ws-1', 'bob', 'editor', now()), ('ws-1', 'carol', 'viewer', now());
         INSERT INTO teamspace_memberships (teamspace_id, user_id, role, granted_at)
         VALUES ('ts-1', 'bob', 'commenter', now()), ('ts-1', 'carol', 'owner', now());
         INSERT INTO share_links (id, document_id, permission, created_by, created_at)
         VALUES ('l-1', 'p-1', 'view', 'alice', now() - interval '1 day');
         INSERT INTO document_grants (document_id, user_id, role, granted_at)
         VALUES ('d-1', 'bob', 'viewer', now()),
                ('d-1', 'carol', 'annotator', now()),
                ('d-2', 'bob', 'editor', now()),
                ('d-2', 'dave', 'viewer', now()),
                ('p-1', 'alice', 'viewer', now()),
                ('p-1', 'bob', 'viewer', now());",
    )
    .await;
    let report = include_str!("../../../../db/reports/grants_below_inherited_role.sql");
    let rows = db.report(report).await;
    let rows: Vec<_> = rows.iter().map(|row| row[1..7].join(" ")).collect();
    let expected = [
        "d-1 bob viewer editor place f",
        "d-1 carol annotator owner place f",
        "p-1 alice viewer owner creator t",
    ];
    assert_eq!(rows, expected);
}

#[tokio::test]
async fn items_that_do_not_fit_their_folder_are_reported() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    // The folder "f-1" is private to alice, and "team" is in "ts-1".
    db.add_places().await;
    db.sql(
        "INSERT INTO workspaces (id, tenant_id, name, created_by, created_at)
         VALUES ('ws-2', 'acme', 'Other', 'alice', now());
         INSERT INTO folders (id, workspace_id, tenant_id, name, created_by, created_at,
             teamspace_id, parent_folder_id)
         VALUES ('team', 'ws-1', 'acme', 'T', 'bob', now(), 'ts-1', NULL),
                ('of-bob', 'ws-1', 'acme', 'B', 'bob', now(), NULL, 'f-1');
         INSERT INTO folders (id, workspace_id, tenant_id, name, created_by, created_at,
             parent_folder_id)
         SELECT 'deep-' || n, 'ws-1', 'acme', 'D', 'alice', now(),
             CASE WHEN n > 1 THEN 'deep-' || (n - 1) END
         FROM generate_series(1, 11) AS n ORDER BY n;
         INSERT INTO folders (id, workspace_id, tenant_id, name, created_by, created_at)
         VALUES ('loop-1', 'ws-1', 'acme', 'L', 'alice', now()),
                ('loop-2', 'ws-1', 'acme', 'L', 'alice', now());
         UPDATE folders SET parent_folder_id = 'loop-2' WHERE id = 'loop-1';
         UPDATE folders SET parent_folder_id = 'loop-1' WHERE id = 'loop-2';
         INSERT INTO documents (id, workspace_id, tenant_id, title, created_by, created_at,
             updated_at, teamspace_id, folder_id)
         VALUES ('fits', 'ws-1', 'acme', 'D', 'alice', now(), now(), NULL, 'f-1'),
                ('fits-team', 'ws-1', 'acme', 'D', 'carol', now(), now(), 'ts-1', 'team'),
                ('of-other', 'ws-1', 'acme', 'D', 'bob', now(), now(), NULL, 'f-1'),
                ('of-team', 'ws-1', 'acme', 'D', 'alice', now(), now(), 'ts-1', 'f-1'),
                ('of-ws', 'ws-2', 'acme', 'D', 'alice', now(), now(), NULL, 'f-1');",
    )
    .await;
    let expected = [
        "other_owner document of-other",
        "other_owner folder of-bob",
        "other_teamspace document of-team",
        "other_workspace document of-ws",
        "too_deep folder deep-11",
        "too_deep folder loop-1",
        "too_deep folder loop-2",
    ];
    let report = include_str!("../../../../db/reports/misplaced_items.sql");
    let found = async || {
        let rows = db.report(report).await;
        let mut rows: Vec<_> = rows.iter().map(|row| row[0..3].join(" ")).collect();
        rows.sort_unstable();
        rows
    };
    assert_eq!(found().await, expected);
    // It runs before migration 0025 too, when items had no owner_id.
    db.sql(
        "ALTER TABLE documents DROP COLUMN owner_id CASCADE;
         ALTER TABLE folders DROP COLUMN owner_id CASCADE;",
    )
    .await;
    assert_eq!(found().await, expected);
}
