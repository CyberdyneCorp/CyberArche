use crate::world::*;
use chrono::{DateTime, Duration, Utc};
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_domain::documents::Document;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::sharing::{Comment, ShareLink, SharePermission};
use cyberarche_domain::workspaces::Workspace;

fn outsider() -> CallerContext {
    caller("dave", "globex")
}

/// A document in a teamspace, where workspace roles apply.
async fn setup(world: &World) -> (Workspace, Document) {
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "Team").await;
    let document = world.team_document(&team, "Shared Doc").await;
    (workspace, document)
}

async fn link(world: &World, document: &Document, permission: SharePermission) -> ShareLink {
    expiring_link(world, document, permission, None).await
}

async fn expiring_link(
    world: &World,
    document: &Document,
    permission: SharePermission,
    expires_at: Option<DateTime<Utc>>,
) -> ShareLink {
    let sharing = &world.sharing;
    sharing
        .create_share_link(&alice(), &document.id, permission, expires_at)
        .await
        .unwrap()
}

async fn comment(
    world: &World,
    author: &CallerContext,
    document: &Document,
    body: &str,
) -> Comment {
    world
        .sharing
        .add_comment(author, &document.id, "b1", body)
        .await
        .unwrap()
}

#[tokio::test]
async fn invited_commenter_can_comment_but_not_edit() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Commenter).await;
    let comment = comment(&world, &bob(), &document, "looks good").await;
    assert_eq!(comment.author_id, bob().user_id);
    assert_fails!(world.edit(&bob(), &document).await, NotAuthorized);
}

#[tokio::test]
async fn document_grant_overrides_inherited_workspace_role() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    let teamspace = document.teamspace_id.clone();
    let other = world
        .document_in(&workspace.id, "Other", None, teamspace)
        .await
        .unwrap();
    world.edit(&bob(), &other).await.unwrap();
    world.grant(&document, &bob(), Role::Viewer).await;
    assert_fails!(world.edit(&bob(), &document).await, NotAuthorized);
}

#[tokio::test]
async fn only_owner_can_invite() {
    let world = World::default();
    let (workspace, _) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    let carol = carol().user_id;
    let result = world
        .sharing
        .invite_to_workspace(&bob(), &workspace.id, carol, Role::Viewer)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn view_share_link_grants_read_only_access() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let link = link(&world, &document, SharePermission::View).await;
    let opened = world
        .sharing
        .open_share_link(&outsider(), &link.id)
        .await
        .unwrap();
    assert_eq!(opened.id, document.id);
    assert!(
        world
            .sharing
            .list_comments(&outsider(), &document.id)
            .await
            .unwrap()
            .is_empty()
    );
    let result = world
        .sharing
        .add_comment(&outsider(), &document.id, "b1", "hi")
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn edit_share_link_grants_edit() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let link = link(&world, &document, SharePermission::Edit).await;
    world
        .sharing
        .open_share_link(&bob(), &link.id)
        .await
        .unwrap();
    world.edit(&bob(), &document).await.unwrap();
}

#[tokio::test]
async fn redeeming_link_to_trashed_doc_creates_no_grant() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let link = link(&world, &document, SharePermission::View).await;
    world.documents.trash(&alice(), &document.id).await.unwrap();
    assert_fails!(
        world.sharing.open_share_link(&outsider(), &link.id).await,
        NotFound
    );
    world
        .documents
        .restore(&alice(), &document.id)
        .await
        .unwrap();
    assert!(
        world
            .sharing
            .list_shared_with_me(&outsider())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn revoked_link_is_denied() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let link = link(&world, &document, SharePermission::View).await;
    world
        .sharing
        .revoke_share_link(&alice(), &document.id, &link.id)
        .await
        .unwrap();
    assert_fails!(
        world.sharing.open_share_link(&outsider(), &link.id).await,
        NotAuthorized
    );
}

#[tokio::test]
async fn expired_link_is_denied() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let expires_at = Some(world.clock.now() + Duration::hours(1));
    let link = expiring_link(&world, &document, SharePermission::View, expires_at).await;
    world.clock.tick(2 * 3600);
    assert_fails!(
        world.sharing.open_share_link(&outsider(), &link.id).await,
        NotAuthorized
    );
}

#[tokio::test]
async fn comment_visible_to_other_participants_and_resolvable() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Commenter).await;
    let comment = comment(&world, &bob(), &document, "typo here").await;
    let seen = world
        .sharing
        .list_comments(&alice(), &document.id)
        .await
        .unwrap();
    assert_eq!(seen, std::slice::from_ref(&comment));
    let resolved = world
        .sharing
        .resolve_comment(&alice(), &document.id, &comment.id)
        .await;
    let resolved = resolved.unwrap();
    assert!(resolved.resolved_at.is_some());
    assert_eq!(resolved.resolved_by, Some(alice().user_id));
}

#[tokio::test]
async fn commenter_cannot_resolve_others_comments() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Commenter).await;
    world.invite(&workspace, &carol(), Role::Commenter).await;
    let comment = comment(&world, &bob(), &document, "mine").await;
    let result = world
        .sharing
        .resolve_comment(&carol(), &document.id, &comment.id)
        .await;
    assert_fails!(result, NotAuthorized);
    world
        .sharing
        .resolve_comment(&bob(), &document.id, &comment.id)
        .await
        .unwrap();
}

#[tokio::test]
async fn shared_with_me_lists_documents_reachable_only_by_grant() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    assert!(
        world
            .sharing
            .list_shared_with_me(&outsider())
            .await
            .unwrap()
            .is_empty()
    );
    world.grant(&document, &outsider(), Role::Viewer).await;
    let shared = world
        .sharing
        .list_shared_with_me(&outsider())
        .await
        .unwrap();
    assert_eq!(ids(&shared), [&document.id]);
}

#[tokio::test]
async fn shared_with_me_excludes_documents_reachable_by_workspace_role() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    world.grant(&document, &bob(), Role::Viewer).await;
    assert!(
        world
            .sharing
            .list_shared_with_me(&bob())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn shared_with_me_excludes_trashed_documents() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    world.grant(&document, &outsider(), Role::Viewer).await;
    assert_eq!(
        world
            .sharing
            .list_shared_with_me(&outsider())
            .await
            .unwrap()
            .len(),
        1
    );
    world.documents.trash(&alice(), &document.id).await.unwrap();
    assert!(
        world
            .sharing
            .list_shared_with_me(&outsider())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn shared_with_me_is_scoped_to_the_calling_user() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    world.grant(&document, &outsider(), Role::Viewer).await;
    assert!(
        world
            .sharing
            .list_shared_with_me(&carol())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn teamspaceless_document_is_private_to_its_creator() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let private = world.document(&workspace, "My private notes").await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    assert_fails!(world.edit(&bob(), &private).await, NotAuthorized);
    world.edit(&alice(), &private).await.unwrap();
}

#[tokio::test]
async fn grant_reaches_a_private_document() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let private = world.document(&workspace, "Private").await;
    world.grant(&private, &bob(), Role::Viewer).await;
    assert!(
        world
            .sharing
            .list_comments(&bob(), &private.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_fails!(world.edit(&bob(), &private).await, NotAuthorized);
}

#[tokio::test]
async fn comment_mention_notifies_workspace_member() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    comment(
        &world,
        &alice(),
        &document,
        "hey @[bob] and @[dave], @[bob] look at this",
    )
    .await;
    let inbox = world.notifications.list(&bob(), 50).await.unwrap();
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].kind, "mention");
    assert_eq!(inbox[0].actor_id, alice().user_id);
    assert_eq!(inbox[0].document_id, Some(document.id));
    assert_eq!(world.notifications.unread_count(&bob()).await.unwrap(), 1);
    assert!(
        world
            .notifications
            .list(&outsider(), 50)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn self_mention_creates_no_notification() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    comment(&world, &alice(), &document, "note to self @[alice]").await;
    assert!(
        world
            .notifications
            .list(&alice(), 50)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn marking_a_notification_read_clears_unread() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    comment(&world, &alice(), &document, "@[bob] hi").await;
    let inbox = world.notifications.list(&bob(), 50).await.unwrap();
    world
        .notifications
        .mark_read(&carol(), &inbox[0].id)
        .await
        .unwrap();
    assert_eq!(world.notifications.unread_count(&bob()).await.unwrap(), 1);
    world
        .notifications
        .mark_read(&bob(), &inbox[0].id)
        .await
        .unwrap();
    assert_eq!(world.notifications.unread_count(&bob()).await.unwrap(), 0);
    world.notifications.mark_all_read(&carol()).await.unwrap();
    assert!(world.notifications.list(&bob(), 50).await.unwrap()[0].read);
}
