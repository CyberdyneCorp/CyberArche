use crate::world::*;
use chrono::{DateTime, Duration, Utc};
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::MemoryDirectory;
use cyberarche_application::ports::identity::{Directory, DirectoryPage, DirectoryUser};
use cyberarche_application::ports::repositories::{DocumentRepository, MembershipRepository};
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::{AppError, AppResult};
use cyberarche_domain::DomainError;
use cyberarche_domain::documents::Document;
use cyberarche_domain::memberships::{DocumentGrant, Role};
use cyberarche_domain::relationships::Permission;
use cyberarche_domain::sharing::{Comment, ShareLink, ShareLinkOpening, SharePermission};
use cyberarche_domain::teamspaces::TeamspaceMembership;
use cyberarche_domain::workspaces::Workspace;
use std::collections::HashMap;
use std::sync::Arc;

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
async fn a_document_grant_adds_to_the_workspace_role_and_never_lowers_it() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    world.grant(&document, &bob(), Role::Viewer).await;
    world.edit(&bob(), &document).await.unwrap();

    world.invite(&workspace, &carol(), Role::Viewer).await;
    assert_fails!(world.edit(&carol(), &document).await, NotAuthorized);
    world.grant(&document, &carol(), Role::Editor).await;
    world.edit(&carol(), &document).await.unwrap();
}

/// Regression: opening a link to one's own private document left a viewer grant,
/// which replaced the ownership.
#[tokio::test]
async fn a_creator_with_a_viewer_grant_still_owns_their_private_document() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Private").await;
    let grant = DocumentGrant {
        document_id: document.id.clone(),
        user_id: alice().user_id,
        role: Role::Viewer,
        granted_at: world.clock.now(),
    };
    world.memberships.add_document_grant(&grant).await.unwrap();
    let access = &world.sharing.access;
    let role = access.document_role(&alice(), &document).await.unwrap();
    assert_eq!(role, Some(Role::Owner));
    world.edit(&alice(), &document).await.unwrap();
    // Only an owner may do this.
    link(&world, &document, SharePermission::View).await;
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
        .open_share_link(&bob(), &link.id)
        .await
        .unwrap();
    assert_eq!(opened.id, document.id);
    assert!(
        world
            .sharing
            .list_comments(&bob(), &document.id)
            .await
            .unwrap()
            .is_empty()
    );
    let result = world
        .sharing
        .add_comment(&bob(), &document.id, "b1", "hi")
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
        world.sharing.open_share_link(&bob(), &link.id).await,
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
            .list_shared_with_me(&bob())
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
        world.sharing.open_share_link(&bob(), &link.id).await,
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
        world.sharing.open_share_link(&bob(), &link.id).await,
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
            .list_shared_with_me(&bob())
            .await
            .unwrap()
            .is_empty()
    );
    world.grant(&document, &bob(), Role::Viewer).await;
    let shared = world.sharing.list_shared_with_me(&bob()).await.unwrap();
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
    world.grant(&document, &bob(), Role::Viewer).await;
    assert_eq!(
        world
            .sharing
            .list_shared_with_me(&bob())
            .await
            .unwrap()
            .len(),
        1
    );
    world.documents.trash(&alice(), &document.id).await.unwrap();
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
async fn shared_with_me_is_scoped_to_the_calling_user() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    world.grant(&document, &bob(), Role::Viewer).await;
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

async fn open(world: &World, visitor: &CallerContext, link: &ShareLink) {
    let opened = world.sharing.open_share_link(visitor, &link.id).await;
    opened.unwrap();
}

async fn revoke(world: &World, link: &ShareLink) {
    let sharing = &world.sharing;
    sharing
        .revoke_share_link(&alice(), &link.document_id, &link.id)
        .await
        .unwrap();
}

async fn can_view(world: &World, visitor: &CallerContext, document: &Document) -> bool {
    let read = world.realtime.current_state(visitor, &document.id).await;
    read.is_ok()
}

/// Regression: opening a link left a grant that outlived the link.
#[tokio::test]
async fn revoking_a_link_ends_the_access_it_gave() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let link = link(&world, &document, SharePermission::Edit).await;
    open(&world, &bob(), &link).await;
    world.edit(&bob(), &document).await.unwrap();

    let sharing = &world.sharing;
    revoke(&world, &link).await;
    assert!(!can_view(&world, &bob(), &document).await);
    assert_fails!(world.edit(&bob(), &document).await, NotAuthorized);
    let shared = sharing.list_shared_with_me(&bob()).await.unwrap();
    assert!(shared.is_empty());
}

#[tokio::test]
async fn an_expired_link_ends_the_access_it_gave() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let expires_at = Some(world.clock.now() + Duration::hours(1));
    let link = expiring_link(&world, &document, SharePermission::View, expires_at).await;
    open(&world, &bob(), &link).await;
    world.clock.tick(3599);
    assert!(can_view(&world, &bob(), &document).await);
    world.clock.tick(1);
    assert!(!can_view(&world, &bob(), &document).await);
    let shared = world.sharing.list_shared_with_me(&bob()).await.unwrap();
    assert!(shared.is_empty());
}

/// Regression: the link replaced the caller's role with its own.
#[tokio::test]
async fn opening_a_link_never_lowers_access() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let private = world.document(&workspace, "Private").await;
    let view = link(&world, &private, SharePermission::View).await;
    open(&world, &alice(), &view).await;
    world.edit(&alice(), &private).await.unwrap();
    // Only an owner may do this.
    link(&world, &private, SharePermission::View).await;

    world.grant(&private, &bob(), Role::Editor).await;
    open(&world, &bob(), &view).await;
    world.edit(&bob(), &private).await.unwrap();

    world.grant(&private, &carol(), Role::Commenter).await;
    open(&world, &carol(), &view).await;
    comment(&world, &carol(), &private, "still allowed").await;
}

#[tokio::test]
async fn the_strongest_usable_link_counts() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let view = link(&world, &document, SharePermission::View).await;
    let edit = link(&world, &document, SharePermission::Edit).await;
    // Opening again is harmless.
    for link in [&edit, &view, &edit] {
        open(&world, &bob(), link).await;
    }
    world.edit(&bob(), &document).await.unwrap();
    revoke(&world, &edit).await;
    assert_fails!(world.edit(&bob(), &document).await, NotAuthorized);
    assert!(can_view(&world, &bob(), &document).await);
}

#[tokio::test]
async fn the_grant_applies_again_when_a_stronger_link_ends() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Viewer).await;
    world.grant(&document, &bob(), Role::Commenter).await;
    let edit = link(&world, &document, SharePermission::Edit).await;
    open(&world, &bob(), &edit).await;
    world.edit(&bob(), &document).await.unwrap();
    revoke(&world, &edit).await;
    assert_fails!(world.edit(&bob(), &document).await, NotAuthorized);
    comment(&world, &bob(), &document, "still allowed").await;
}

#[tokio::test]
async fn a_link_opens_no_other_document_and_for_nobody_else() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    let teamspace = document.teamspace_id.clone();
    let other = world
        .document_in(&workspace.id, "Other", None, teamspace)
        .await
        .unwrap();
    let edit = link(&world, &document, SharePermission::Edit).await;
    open(&world, &bob(), &edit).await;
    assert!(!can_view(&world, &bob(), &other).await);
    assert!(!can_view(&world, &carol(), &document).await);
}

#[tokio::test]
async fn shared_with_me_lists_documents_reached_through_links_once() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    let teamspace = document.teamspace_id.clone();
    let granted = world
        .document_in(&workspace.id, "Granted", None, teamspace)
        .await
        .unwrap();
    let view = link(&world, &document, SharePermission::View).await;
    let edit = link(&world, &document, SharePermission::Edit).await;
    open(&world, &bob(), &view).await;
    world.clock.tick(1);
    world.grant(&granted, &bob(), Role::Viewer).await;
    let shared = async || {
        let shared = world.sharing.list_shared_with_me(&bob()).await;
        shared.unwrap()
    };
    assert_eq!(ids(&shared().await), [&granted.id, &document.id]);

    // The latest comes first, and a document with a grant and links comes once.
    world.clock.tick(1);
    open(&world, &bob(), &edit).await;
    world.grant(&document, &bob(), Role::Viewer).await;
    assert_eq!(ids(&shared().await), [&document.id, &granted.id]);
}

#[tokio::test]
async fn shared_with_me_leaves_out_links_to_documents_of_ones_workspace() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    world.invite(&workspace, &bob(), Role::Viewer).await;
    let edit = link(&world, &document, SharePermission::Edit).await;
    open(&world, &bob(), &edit).await;
    let shared = world.sharing.list_shared_with_me(&bob()).await.unwrap();
    assert!(shared.is_empty());
}

/// Regression: a private document below a hidden one was in no list at all.
#[tokio::test]
async fn shared_with_me_lists_documents_that_the_tree_hides() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    let parent = world.document(&workspace, "Parent").await;
    let granted = world.child(&parent, "Granted").await;
    let linked = world.child(&parent, "Linked").await;
    let root = world.document(&workspace, "Root").await;
    for document in [&granted, &root] {
        world.grant(document, &bob(), Role::Viewer).await;
    }
    world.clock.tick(1);
    let view = link(&world, &linked, SharePermission::View).await;
    open(&world, &bob(), &view).await;
    open(&world, &alice(), &view).await;
    let shared = async |caller| {
        let shared = world.sharing.list_shared_with_me(&caller).await;
        shared.unwrap()
    };
    // The root is in the tree of the workspace.
    assert_eq!(ids(&shared(bob()).await), [&linked.id, &granted.id]);
    assert!(shared(alice()).await.is_empty());

    world.grant(&parent, &bob(), Role::Viewer).await;
    assert!(shared(bob()).await.is_empty());
}

/// Regression: links and grants could not be taken away in the trash, where they
/// still let their users restore or purge the document.
#[tokio::test]
async fn an_owner_ends_access_to_a_trashed_document() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Doc").await;
    let edit = link(&world, &document, SharePermission::Edit).await;
    open(&world, &bob(), &edit).await;
    world.grant(&document, &carol(), Role::Editor).await;
    world.documents.trash(&alice(), &document.id).await.unwrap();

    let sharing = &world.sharing;
    let id = &document.id;
    let grants = sharing.list_document_grants(&alice(), id).await.unwrap();
    assert_eq!(grants.len(), 1);
    let links = sharing.list_share_links(&alice(), id).await.unwrap();
    assert_eq!(links.len(), 1);
    revoke(&world, &edit).await;
    sharing
        .remove_document_grant(&alice(), id, &carol().user_id)
        .await
        .unwrap();
    for former in [bob(), carol()] {
        let restored = world.documents.restore(&former, id).await;
        assert_fails!(restored, NotAuthorized);
        let listed = sharing.list_document_grants(&former, id).await;
        assert_fails!(listed, NotAuthorized);
    }
}

/// Regression: a mention sent the comment to members who may not view the document.
#[tokio::test]
async fn mentions_reach_only_members_who_may_view_the_document() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    world.invite(&workspace, &bob(), Role::Viewer).await;
    let private = world.document(&workspace, "Private").await;
    let unread = async || world.notifications.unread_count(&bob()).await.unwrap();
    comment(&world, &alice(), &private, "@[bob] secret").await;
    assert_eq!(unread().await, 0);
    world.grant(&private, &bob(), Role::Viewer).await;
    comment(&world, &alice(), &private, "@[bob] welcome").await;
    assert_eq!(unread().await, 1);
}

/// Regression: owners who invited themselves lost the document.
#[tokio::test]
async fn an_owner_cannot_lower_their_own_role() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Doc").await;
    let grant = async |by: CallerContext, to: CallerContext, role| {
        let sharing = &world.sharing;
        let to = to.user_id;
        sharing.grant_on_document(&by, &document.id, to, role).await
    };
    let lowered = grant(alice(), alice(), Role::Editor).await;
    assert_fails!(lowered, ValidationFailed);
    grant(alice(), alice(), Role::Owner).await.unwrap();
    // Another owner may, as one owner then remains.
    grant(alice(), bob(), Role::Owner).await.unwrap();
    grant(bob(), alice(), Role::Viewer).await.unwrap();
}

/// Regression: a document could be shared with any user id.
#[tokio::test]
async fn people_outside_the_organization_cannot_be_given_a_grant() {
    // More people than one page of the directory holds.
    let mut people: Vec<_> = (0..250).map(|n| person(&format!("user-{n}"))).collect();
    people.push(person("bob"));
    people.push(DirectoryUser {
        is_active: false,
        ..person("carol")
    });
    let world = World::with_users(people);
    let (_, document) = setup(&world).await;
    let grant = async |user: CallerContext| {
        let sharing = &world.sharing;
        let user = user.user_id;
        sharing
            .grant_on_document(&alice(), &document.id, user, Role::Viewer)
            .await
    };
    assert_fails!(grant(outsider()).await, ValidationFailed);
    assert_fails!(grant(carol()).await, ValidationFailed);
    grant(bob()).await.unwrap();
}

#[tokio::test]
async fn a_link_does_not_open_for_another_organization() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let edit = link(&world, &document, SharePermission::Edit).await;
    let refused = world.sharing.open_share_link(&outsider(), &edit.id).await;
    assert_fails!(refused, NotAuthorized);
    // Nor does the answer tell that the document is in the trash.
    world.documents.trash(&alice(), &document.id).await.unwrap();
    let refused = world.sharing.open_share_link(&outsider(), &edit.id).await;
    assert_fails!(refused, NotAuthorized);
}

/// Links used to open for everyone, so such openings are stored.
#[tokio::test]
async fn a_link_that_an_outsider_opened_before_gives_nothing() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let link = link(&world, &document, SharePermission::Edit).await;
    let opening = ShareLinkOpening {
        link,
        user_id: outsider().user_id,
        opened_at: world.clock.now(),
    };
    let sharing = &world.sharing;
    sharing.share_links.add_opening(&opening).await.unwrap();

    // They are not told that the document exists.
    let comments = sharing.list_comments(&outsider(), &document.id).await;
    assert_fails!(comments, NotFound);
    let edited = world.edit(&outsider(), &document).await;
    assert!(edited.is_err());
    let shared = sharing.list_shared_with_me(&outsider()).await.unwrap();
    assert!(shared.is_empty());
}

/// Regression: grants from before invitations were limited to the organization,
/// among them those that opening a link used to store, still gave access.
#[tokio::test]
async fn a_grant_that_an_outsider_holds_gives_nothing() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    let sharing = &world.sharing;
    let id = &document.id;
    for role in [Role::Viewer, Role::Owner] {
        let grant = DocumentGrant {
            document_id: id.clone(),
            user_id: outsider().user_id,
            role,
            granted_at: world.clock.now(),
        };
        let grants = &sharing.memberships;
        grants.add_document_grant(&grant).await.unwrap();

        let role = sharing.access.document_role(&outsider(), &document).await;
        assert_eq!(role.unwrap(), None);
        let comments = sharing.list_comments(&outsider(), id).await;
        assert_fails!(comments, NotFound);
        assert_fails!(world.edit(&outsider(), &document).await, NotFound);
        let grants = sharing.list_document_grants(&outsider(), id).await;
        assert_fails!(grants, NotFound);
        let shared = sharing.list_shared_with_me(&outsider()).await.unwrap();
        assert!(shared.is_empty());
    }

    // Owners still see the grant and can remove it.
    let grants = sharing.list_document_grants(&alice(), id).await.unwrap();
    assert!(
        grants
            .iter()
            .any(|grant| grant.user_id == outsider().user_id)
    );
    let user = outsider().user_id;
    let removed = sharing.remove_document_grant(&alice(), id, &user).await;
    removed.unwrap();
}

/// Memberships from before someone changed organization stay stored.
#[tokio::test]
async fn no_role_counts_in_another_organization() {
    let world = World::default();
    let (workspace, document) = setup(&world).await;
    let private = world.document(&workspace, "Private").await;
    world.join(&workspace, &outsider(), Role::Owner).await;
    let access = &world.sharing.access;
    let role = async |caller, document| access.document_role(&caller, document).await.unwrap();
    assert_eq!(role(outsider(), &document).await, None);
    let alice_elsewhere = caller("alice", "globex");
    assert_eq!(role(alice_elsewhere, &private).await, None);
}

struct UnreachableDirectory;

#[async_trait::async_trait]
impl Directory for UnreachableDirectory {
    async fn list_org_users(
        &self,
        _: &str,
        _: Option<&str>,
        _: usize,
        _: usize,
    ) -> AppResult<DirectoryPage> {
        let error: AppError = DomainError::UpstreamUnavailable("down".to_owned()).into();
        Err(error)
    }

    async fn find_member(&self, _: &str, _: &str) -> AppResult<Option<DirectoryUser>> {
        Err(DomainError::UpstreamUnavailable("down".to_owned()).into())
    }
}

/// Regression: anyone could be given access while the directory was down.
#[tokio::test]
async fn nobody_new_is_given_access_while_the_directory_cannot_answer() {
    let world = World::with_directory(Arc::new(UnreachableDirectory));
    let (workspace, document) = setup(&world).await;
    let (alice, bob) = (alice(), bob().user_id);
    let grant = async |role| {
        let sharing = &world.sharing;
        sharing
            .grant_on_document(&alice, &document.id, bob.clone(), role)
            .await
    };
    assert_fails!(grant(Role::Viewer).await, UpstreamUnavailable);
    let grants = &world.memberships;
    assert!(
        grants
            .document_grant(&document.id, &bob)
            .await
            .unwrap()
            .is_none()
    );
    let invited = world
        .sharing
        .invite_to_workspace(&alice, &workspace.id, bob.clone(), Role::Viewer)
        .await;
    assert_fails!(invited, UpstreamUnavailable);

    // Changing what somebody already has needs no directory.
    let existing = DocumentGrant {
        document_id: document.id.clone(),
        user_id: bob.clone(),
        role: Role::Editor,
        granted_at: world.clock.now(),
    };
    grants.add_document_grant(&existing).await.unwrap();
    grant(Role::Viewer).await.unwrap();
}

/// Regression: only a first role was checked. Somebody who has left the
/// organization, or never was in it, could be given more.
#[tokio::test]
async fn a_role_is_raised_only_for_an_active_member() {
    for (directory, failure) in [
        (Arc::new(UnreachableDirectory) as Arc<dyn Directory>, "503"),
        (Arc::new(MemoryDirectory::default()), "422"),
    ] {
        let world = World::with_directory(directory);
        let workspace = world.workspace("WS").await;
        let team = world.teamspace(&workspace, "Team").await;
        let document = world.team_document(&team, "Doc").await;
        let user = bob().user_id;
        world.join(&workspace, &bob(), Role::Commenter).await;
        let granted_at = world.clock.now();
        let (memberships, teamspaces) = (&world.memberships, &world.teamspaces);
        let grant = DocumentGrant {
            document_id: document.id.clone(),
            user_id: user.clone(),
            role: Role::Commenter,
            granted_at,
        };
        memberships.add_document_grant(&grant).await.unwrap();
        let member = TeamspaceMembership {
            teamspace_id: team.id.clone(),
            user_id: user.clone(),
            role: Role::Commenter,
            granted_at,
        };
        teamspaces.teamspaces.add_member(&member).await.unwrap();

        let set = async |role| {
            let (alice, user) = (alice(), || user.clone());
            let sharing = &world.sharing;
            [
                sharing
                    .grant_on_document(&alice, &document.id, user(), role)
                    .await
                    .map(|_| ()),
                sharing
                    .invite_to_workspace(&alice, &workspace.id, user(), role)
                    .await
                    .map(|_| ()),
                world
                    .members
                    .set_member_role(&alice, &workspace.id, &user(), role)
                    .await
                    .map(|_| ()),
                teamspaces
                    .add_member(&alice, &team.id, user(), role)
                    .await
                    .map(|_| ()),
            ]
        };
        for raised in set(Role::Editor).await {
            match failure {
                "503" => assert_fails!(raised, UpstreamUnavailable),
                _ => assert_fails!(raised, ValidationFailed),
            }
        }
        let stored = memberships.document_grant(&document.id, &user).await;
        assert_eq!(stored.unwrap().unwrap().role, Role::Commenter);
        for lowered in set(Role::Viewer).await {
            lowered.unwrap();
        }
    }
}

/// Regression: an owner of another organization could bring in people from there.
#[tokio::test]
async fn an_owner_from_outside_changes_nobodys_access() {
    let users = |ids: &[&str]| ids.iter().copied().map(person).collect::<Vec<_>>();
    let directory = MemoryDirectory(HashMap::from([
        ("acme".to_owned(), users(&["alice", "bob"])),
        ("globex".to_owned(), users(&["zed", "yan"])),
    ]));
    let world = World::with_directory(Arc::new(directory));
    let (_, document) = setup(&world).await;
    world.grant(&document, &bob(), Role::Editor).await;
    let owner = DocumentGrant {
        document_id: document.id.clone(),
        user_id: "zed".into(),
        role: Role::Owner,
        granted_at: world.clock.now(),
    };
    world.memberships.add_document_grant(&owner).await.unwrap();
    let zed = caller("zed", "globex");
    let grant = async |user: &str, role| {
        let sharing = &world.sharing;
        sharing
            .grant_on_document(&zed, &document.id, user.into(), role)
            .await
    };
    assert_fails!(grant("yan", Role::Viewer).await, NotFound);
    for role in [Role::Owner, Role::Viewer] {
        assert_fails!(grant("bob", role).await, NotFound);
    }
}

#[tokio::test]
async fn a_personal_account_has_nobody_to_invite() {
    let world = World::with_directory(Arc::new(UnreachableDirectory));
    let solo = caller("solo", "solo");
    let workspace = world.workspaces.create(&solo, "Mine").await.unwrap();
    let invited = world
        .sharing
        .invite_to_workspace(&solo, &workspace.id, bob().user_id, Role::Viewer)
        .await;
    assert_fails!(invited, ValidationFailed);
}

/// Regression: workspaces and teamspaces accepted any user id.
#[tokio::test]
async fn people_outside_the_organization_cannot_join_workspaces_or_teamspaces() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "Team").await;
    let zed = outsider().user_id;
    let invited = world
        .sharing
        .invite_to_workspace(&alice(), &workspace.id, zed.clone(), Role::Viewer)
        .await;
    assert_fails!(invited, ValidationFailed);
    let added = world
        .teamspaces
        .add_member(&alice(), &team.id, zed, Role::Viewer)
        .await;
    assert_fails!(added, ValidationFailed);
}

#[tokio::test]
async fn an_annotator_comments_but_does_not_edit() {
    let world = World::default();
    let (_, document) = setup(&world).await;
    world.grant(&document, &bob(), Role::Annotator).await;
    comment(&world, &bob(), &document, "a remark").await;
    assert_fails!(world.edit(&bob(), &document).await, NotAuthorized);
}

/// Several documents at once, each reached in another way.
#[tokio::test]
async fn roles_on_many_documents_keep_their_order() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let teamspace = world.teamspace(&workspace, "Team").await;
    let private = world.document(&workspace, "Private").await;
    let team = world.team_document(&teamspace, "Team").await;
    let raised = world.team_document(&teamspace, "Raised").await;
    let linked = world.document(&workspace, "Linked").await;
    let own = world.document(&workspace, "Own").await;
    world.invite(&workspace, &bob(), Role::Editor).await;
    world.grant(&raised, &bob(), Role::Owner).await;
    let edit = link(&world, &linked, SharePermission::Edit).await;
    open(&world, &bob(), &edit).await;
    let own = Document {
        owner_id: bob().user_id,
        ..own
    };
    world.document_rows.add(&own).await.unwrap();
    let documents = [private, team.clone(), raised, linked, own, team];
    let access = &world.sharing.access;
    let roles = access.document_roles(&bob(), &documents).await.unwrap();
    let expected = [
        None,
        Some(Role::Editor),
        Some(Role::Owner),
        Some(Role::Editor),
        Some(Role::Owner),
        Some(Role::Editor),
    ];
    assert_eq!(roles, expected);
    for (document, role) in documents.iter().zip(expected) {
        let alone = access.document_role(&bob(), document).await.unwrap();
        assert_eq!(alone, role, "{}", document.title);
    }
}

/// Regression: without an answer about a mentioned person the comment was stored all the
/// same, and again when the client repeated the request.
#[tokio::test]
async fn a_comment_that_fails_is_not_stored() {
    let world = World::over_the_graph();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Doc").await;
    let link = link(&world, &document, SharePermission::Comment).await;
    world
        .sharing
        .open_share_link(&bob(), &link.id)
        .await
        .unwrap();
    world.stop_answering(&Permission::ALL);
    let add = async |body: &str| {
        let sharing = &world.sharing;
        sharing.add_comment(&bob(), &document.id, "b1", body).await
    };
    // The link is enough for the author, but nobody knows about Carol.
    add("fine").await.unwrap();
    assert_fails!(add("@[carol] look").await, UpstreamUnavailable);
    world.stop_answering(&[]);
    let comments = world.sharing.list_comments(&alice(), &document.id).await;
    assert_eq!(comments.unwrap().len(), 1);
}
