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
