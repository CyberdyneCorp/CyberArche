//! Invites, grants, share links and comments (permissions-sharing spec).

use crate::authz::{AccessControl, distinct};
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::repositories::{DocumentRepository, MembershipRepository};
use crate::ports::sharing::{CommentRepository, ShareLinkRepository};
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::documents::{Ancestry, in_order, reachable};
use crate::use_cases::members::ensure_another_owner;
use crate::use_cases::notifications::NotificationDispatcher;
use crate::use_cases::org_directory::{OrgDirectoryUseCases, not_a_colleague};
use chrono::{DateTime, Utc};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, ShareLinkId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{DocumentGrant, Place, Role, WorkspaceMembership};
use cyberarche_domain::notifications::Notification;
use cyberarche_domain::sharing::{Comment, ShareLink, ShareLinkOpening, SharePermission};
use indexmap::IndexSet;
use regex::Regex;
use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::{Arc, LazyLock};

/// Length of the comment excerpt in a mention notification.
const SNIPPET_CHARS: usize = 140;

/// `@[user-id]`
static MENTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@\[([^\]\s]+)\]").expect("valid pattern"));

pub struct SharingUseCases {
    pub documents: Arc<dyn DocumentRepository>,
    pub memberships: Arc<dyn MembershipRepository>,
    pub share_links: Arc<dyn ShareLinkRepository>,
    pub comments: Arc<dyn CommentRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub notifications: Arc<NotificationDispatcher>,
    pub org_directory: OrgDirectoryUseCases,
}

impl SharingUseCases {
    /// Invites a user, or changes the role of an existing member. The last owner
    /// cannot be demoted this way either.
    pub async fn invite_to_workspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        user_id: UserId,
        role: Role,
    ) -> AppResult<WorkspaceMembership> {
        self.access
            .current()
            .require_workspace(caller, workspace, Role::Owner)
            .await?;
        let existing = self.memberships.workspace_role(workspace, &user_id).await?;
        if existing
            .as_ref()
            .is_some_and(|member| member.role == Role::Owner)
            && role != Role::Owner
        {
            ensure_another_owner(&*self.memberships, workspace, &user_id).await?;
        }
        let current = existing.map(|member| member.role);
        self.org_directory
            .require_colleague(caller, &user_id, current, role)
            .await?;
        let membership = WorkspaceMembership {
            workspace_id: workspace.clone(),
            user_id,
            role,
            granted_at: self.clock.now(),
        };
        self.memberships.add_workspace_member(&membership).await?;
        self.access.changed(workspace, workspace).await;
        Ok(membership)
    }

    /// Gives a user a role on one document. It adds to what they inherit and never
    /// lowers it. Owners cannot give themselves a lower role, so a document never
    /// loses its last owner this way.
    pub async fn grant_on_document(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        user_id: UserId,
        role: Role,
    ) -> AppResult<DocumentGrant> {
        let document = self.document(caller, id).await?;
        self.require_owned(caller, &document).await?;
        if user_id == caller.user_id && role != Role::Owner {
            return Err(AppError::validation(
                "you cannot lower your own role; another owner can",
            ));
        }
        let existing = self.memberships.document_grant(id, &user_id).await?;
        let current = existing.map(|grant| grant.role);
        if user_id != caller.user_id {
            // The colleagues of an owner from elsewhere are outsiders here.
            if document.tenant_id != caller.tenant_id && Some(role) > current {
                return Err(not_a_colleague());
            }
            self.org_directory
                .require_colleague(caller, &user_id, current, role)
                .await?;
        }
        let grant = DocumentGrant {
            document_id: document.id.clone(),
            user_id,
            role,
            granted_at: self.clock.now(),
        };
        self.memberships.add_document_grant(&grant).await?;
        self.access
            .changed(&document.workspace_id, &document.id)
            .await;
        Ok(grant)
    }

    pub async fn list_document_grants(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<DocumentGrant>> {
        self.require_owner(caller, id).await?;
        self.memberships.list_document_grants(id).await
    }

    /// The user keeps what they inherit and what share links give them.
    pub async fn remove_document_grant(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        user: &UserId,
    ) -> AppResult<()> {
        let document = self.require_owner(caller, id).await?;
        if !self.memberships.remove_document_grant(id, user).await? {
            return Err(AppError::not_found("grant not found"));
        }
        self.access
            .changed(&document.workspace_id, &document.id)
            .await;
        Ok(())
    }

    pub async fn create_share_link(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        permission: SharePermission,
        expires_at: Option<DateTime<Utc>>,
    ) -> AppResult<ShareLink> {
        let document = self.document(caller, id).await?;
        self.require_owned(caller, &document).await?;
        let link = ShareLink {
            id: self.ids.new_id().into(),
            document_id: document.id,
            permission,
            created_by: caller.user_id.clone(),
            created_at: self.clock.now(),
            expires_at,
            revoked_at: None,
        };
        self.share_links.add(&link).await?;
        Ok(link)
    }

    pub async fn revoke_share_link(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        link: &ShareLinkId,
    ) -> AppResult<ShareLink> {
        let document = self.require_owner(caller, id).await?;
        let link = self
            .share_links
            .get(link)
            .await?
            .filter(|link| link.document_id == *id);
        let link = link.ok_or_else(|| AppError::not_found("share link not found"))?;
        let revoked = link.revoke(self.clock.now());
        self.share_links.update(&revoked).await?;
        self.access.link_ended(&document.workspace_id).await;
        Ok(revoked)
    }

    pub async fn list_share_links(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<ShareLink>> {
        self.require_owner(caller, id).await?;
        self.share_links.list_for_document(id).await
    }

    /// Gives the caller the link's permission for as long as the link is usable.
    /// Links work only within the organization of the document, and nobody else is
    /// told more than for an unknown link. The document is checked first, so a link
    /// to a trashed or purged document leaves nothing behind (security audit F-009).
    pub async fn open_share_link(
        &self,
        caller: &CallerContext,
        link: &ShareLinkId,
    ) -> AppResult<Document> {
        let now = self.clock.now();
        let link = self
            .share_links
            .get(link)
            .await?
            .filter(|link| link.is_usable(now));
        let refused = || AppError::not_authorized("share link is invalid, expired, or revoked");
        let link = link.ok_or_else(refused)?;
        let document = self.documents.get_any_tenant(&link.document_id).await?;
        let document = document.ok_or_else(not_found)?;
        if document.tenant_id != caller.tenant_id {
            return Err(refused());
        }
        if document.trashed {
            return Err(not_found());
        }
        let opening = ShareLinkOpening {
            link,
            user_id: caller.user_id.clone(),
            opened_at: now,
        };
        self.share_links.add_opening(&opening).await?;
        Ok(document)
    }

    pub async fn add_comment(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        block_id: &str,
        body: &str,
    ) -> AppResult<Comment> {
        let document = self.with_role(caller, id, Role::Commenter).await?;
        // Asked first: after a failure the client repeats the request, which must not
        // leave the comment twice.
        let mentioned = self.mentioned(caller, &document, body).await?;
        let comment = Comment {
            id: self.ids.new_id(),
            document_id: id.clone(),
            block_id: block_id.to_owned(),
            author_id: caller.user_id.clone(),
            body: body.to_owned(),
            created_at: self.clock.now(),
            resolved_at: None,
            resolved_by: None,
        };
        self.comments.add(&comment).await?;
        self.notify_mentions(&document, &comment, mentioned).await?;
        Ok(comment)
    }

    /// The people that a comment mentions and who may view the document, each once and
    /// without the author.
    async fn mentioned(
        &self,
        caller: &CallerContext,
        document: &Document,
        body: &str,
    ) -> AppResult<Vec<UserId>> {
        let named: IndexSet<UserId> = MENTION
            .captures_iter(body)
            .map(|found| found[1].into())
            .collect();
        let mut mentioned = Vec::new();
        for user in named.into_iter().filter(|user| *user != caller.user_id) {
            // Mentions are for people of the document's organization, also in the
            // comment of someone from elsewhere.
            let person = CallerContext {
                is_changing: caller.is_changing,
                ..CallerContext::new(user.clone(), document.tenant_id.clone())
            };
            let level = self.access.document_level(&person, document).await?;
            if level.reaches(Role::Viewer)? {
                mentioned.push(user);
            }
        }
        Ok(mentioned)
    }

    async fn notify_mentions(
        &self,
        document: &Document,
        comment: &Comment,
        mentioned: Vec<UserId>,
    ) -> AppResult<()> {
        for user in mentioned {
            let notification = Notification {
                id: self.ids.new_id().into(),
                tenant_id: document.tenant_id.clone(),
                recipient_id: user,
                kind: "mention".to_owned(),
                actor_id: comment.author_id.clone(),
                document_id: Some(document.id.clone()),
                comment_id: Some(comment.id.clone()),
                snippet: comment.body.chars().take(SNIPPET_CHARS).collect(),
                created_at: self.clock.now(),
                read: false,
            };
            self.notifications.notify(&notification).await?;
        }
        Ok(())
    }

    pub async fn list_comments(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<Comment>> {
        self.with_role(caller, id, Role::Viewer).await?;
        self.comments.list_for_document(id).await
    }

    /// The author, while they can still comment, or any editor may resolve.
    pub async fn resolve_comment(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        comment: &str,
    ) -> AppResult<Comment> {
        let document = self.document(caller, id).await?;
        let comment = self.comments.get(id, comment).await?;
        let comment = comment.ok_or_else(|| AppError::not_found("comment not found"))?;
        let level = self.access.document_level(caller, &document).await?;
        if comment.author_id == caller.user_id {
            level.require(Role::Commenter, "document")?;
        } else if !level.reaches(Role::Editor)? {
            return Err(AppError::not_authorized(
                "only the author or an editor may resolve",
            ));
        }
        let resolved = comment.resolve(caller.user_id.clone(), self.clock.now());
        self.comments.update(&resolved).await?;
        Ok(resolved)
    }

    /// Documents the caller reaches only through a grant or a usable link, the
    /// latest first. Those open to them through a workspace or teamspace role are
    /// not "shared with" them, nor those that their workspace's tree shows, nor those
    /// in a folder that is shared with them, which is listed instead.
    pub async fn list_shared_with_me(&self, caller: &CallerContext) -> AppResult<Vec<Document>> {
        let reached = self.reached_directly(&caller.user_id).await?;
        let reached: Vec<_> = reached.into_iter().collect();
        let found = self.documents.get_many_any_tenant(&reached).await?;
        let mut shared = in_order(&reached, found);
        shared.retain(|document| !document.trashed);
        // A link that someone of another organization opened gives them nothing.
        let shared = self.access.visible(caller, shared).await?;
        let listed = self.listed_in_workspaces(caller, &shared).await?;
        let shared = shared.into_iter();
        Ok(shared
            .filter(|document| !listed.contains(&document.id))
            .collect())
    }

    /// Those of the documents that the caller finds in a folder open to them, or in
    /// their own workspaces and may view. A private one hangs in the tree below its ancestors, so a hidden
    /// ancestor hides it, and private folders are seen only by their owner.
    async fn listed_in_workspaces(
        &self,
        caller: &CallerContext,
        documents: &[Document],
    ) -> AppResult<HashSet<DocumentId>> {
        let all: Vec<_> = documents.iter().collect();
        let workspaces = documents.iter().map(|found| found.workspace_id.clone());
        let teamspaces = documents
            .iter()
            .filter_map(|found| found.teamspace_id.clone());
        let (workspaces, teamspaces) = (distinct(workspaces), distinct(teamspaces));
        let spaces = self.access.roles_in(caller, &workspaces, &teamspaces);
        let spaces = spaces.await?;
        let folders = distinct(documents.iter().filter_map(|found| found.folder_id.clone()));
        let folders = self.access.folders_above(caller, &folders).await?;
        let private = all
            .iter()
            .filter(|document| document.teamspace_id.is_none());
        let private: Vec<_> = private.copied().collect();
        let ancestry = Ancestry::load(&*self.documents, &private).await?;
        let above = ancestry.documents();
        let visible = self.access.visible(caller, above).await?;
        let visible: HashSet<_> = visible.iter().map(|document| &document.id).collect();
        let is_in_tree = |document: &Document| match spaces.place(caller, document) {
            Place::Elsewhere => false,
            place @ Place::Teamspace { .. } => place.role().is_some(),
            Place::Private { is_owner } => {
                let mut ancestors = ancestry.of(document).into_iter();
                spaces.workspace(&document.workspace_id).is_some()
                    && (is_owner
                        || document.folder_id.is_none()
                            && ancestors.all(|ancestor| visible.contains(&ancestor.id)))
            }
        };
        let is_listed = |document: &&Document| {
            folders.role(document.folder_id.as_ref()).is_some() || is_in_tree(document)
        };
        let listed = documents.iter().filter(is_listed);
        Ok(listed.map(|document| document.id.clone()).collect())
    }

    /// The documents of the user's grants and usable links, the latest first.
    async fn reached_directly(&self, user: &UserId) -> AppResult<IndexSet<DocumentId>> {
        let now = self.clock.now();
        let grants = self.memberships.document_grants_for_user(user).await?;
        let openings = self.share_links.openings_for_user(user).await?;
        let granted = grants
            .into_iter()
            .map(|grant| (grant.granted_at, grant.document_id));
        let opened = openings
            .into_iter()
            .filter(|opening| opening.link.is_usable(now))
            .map(|opening| (opening.opened_at, opening.link.document_id));
        let mut reached: Vec<_> = granted.chain(opened).collect();
        reached.sort_by_key(|(since, _)| Reverse(*since));
        Ok(reached.into_iter().map(|(_, document)| document).collect())
    }

    async fn document(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let document = self.live_or_trashed(caller, id).await?;
        if document.trashed {
            Err(not_found())
        } else {
            Ok(document)
        }
    }

    /// Access can be taken away in the trash too, where editors still have some.
    async fn require_owner(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let document = self.live_or_trashed(caller, id).await?;
        self.require_owned(caller, &document).await?;
        Ok(document)
    }

    async fn require_owned(&self, caller: &CallerContext, document: &Document) -> AppResult<Role> {
        self.access
            .current()
            .require_document(caller, document, Role::Owner)
            .await
    }

    async fn live_or_trashed(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Document> {
        reachable(&*self.documents, &self.access, caller, id).await
    }

    async fn with_role(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        role: Role,
    ) -> AppResult<Document> {
        let document = self.document(caller, id).await?;
        self.access
            .require_document(caller, &document, role)
            .await?;
        Ok(document)
    }
}

fn not_found() -> AppError {
    AppError::not_found("document not found")
}
