//! Share links and comments.

use crate::support::*;
use cyberarche_application::ports::sharing::{CommentRepository, ShareLinkRepository};
use cyberarche_domain::sharing::{Comment, ShareLink, ShareLinkOpening, SharePermission};
use cyberarche_postgres::{PostgresComments, PostgresShareLinks};

#[tokio::test]
async fn share_links_round_trip() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresShareLinks(db.clone());
    let link = |id: &str, permission, minutes| ShareLink {
        id: id.into(),
        document_id: "d-1".into(),
        permission,
        created_by: alice(),
        created_at: minutes_later(minutes),
        expires_at: None,
        revoked_at: None,
    };
    let links = [
        link("l-1", SharePermission::View, 0),
        link("l-2", SharePermission::Comment, 1),
        link("l-3", SharePermission::Edit, 2),
    ];
    for link in links.iter().rev() {
        repository.add(link).await.unwrap();
    }
    assert_eq!(
        repository.list_for_document(&"d-1".into()).await.unwrap(),
        links
    );
    let [mut changed, ..] = links;
    changed.expires_at = Some(minutes_later(5));
    let changed = changed.revoke(minutes_later(6));
    repository.update(&changed).await.unwrap();
    assert_eq!(repository.get(&"l-1".into()).await.unwrap(), Some(changed));
    assert_eq!(repository.get(&"nope".into()).await.unwrap(), None);
}

#[tokio::test]
async fn comments_round_trip() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresComments(db.clone());
    let comment = |id: &str, minutes| Comment {
        id: id.into(),
        document_id: "d-1".into(),
        block_id: "b-1".into(),
        author_id: bob(),
        body: "Why? 🤔".into(),
        created_at: minutes_later(minutes),
        resolved_at: None,
        resolved_by: None,
    };
    for comment in [comment("c-2", 1), comment("c-1", 0)] {
        repository.add(&comment).await.unwrap();
    }
    let document = "d-1".into();
    let listed = repository.list_for_document(&document).await.unwrap();
    assert_eq!(listed, [comment("c-1", 0), comment("c-2", 1)]);
    let resolved = comment("c-1", 0).resolve(alice(), minutes_later(3));
    repository.update(&resolved).await.unwrap();
    assert_eq!(
        repository.get(&document, "c-1").await.unwrap(),
        Some(resolved)
    );
    assert_eq!(repository.get(&"d-2".into(), "c-1").await.unwrap(), None);
}

#[tokio::test]
async fn openings_go_with_their_link() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresShareLinks(db.clone());
    let link = ShareLink {
        id: "l-1".into(),
        document_id: "d-1".into(),
        permission: SharePermission::View,
        created_by: alice(),
        created_at: now(),
        expires_at: None,
        revoked_at: None,
    };
    repository.add(&link).await.unwrap();
    let opening = ShareLinkOpening {
        link,
        user_id: bob(),
        opened_at: now(),
    };
    repository.add_opening(&opening).await.unwrap();
    db.sql("DELETE FROM share_links WHERE id = 'l-1'").await;
    let openings = "SELECT count(*)::text FROM share_link_openings";
    assert_eq!(db.text(openings).await, "0");
}
