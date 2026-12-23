//! Invites, grants, share links and comments (permissions-sharing spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::repositories::{DocumentRepository, MembershipRepository};
use crate::ports::sharing::{CommentRepository, ShareLinkRepository};
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::members::ensure_another_owner;
use crate::use_cases::notifications::NotificationDispatcher;
use chrono::{DateTime, Utc};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::{DocumentId, ShareLinkId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{DocumentGrant, Role, WorkspaceMembership};
use cyberarche_domain::notifications::Notification;
use cyberarche_domain::sharing::{Comment, ShareLink, SharePermission};
use indexmap::IndexSet;
use regex::Regex;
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
            .require_workspace(caller, workspace, Role::Owner)
            .await?;
        let existing = self.memberships.workspace_role(workspace, &user_id).await?;
        if existing.is_some_and(|member| member.role == Role::Owner) && role != Role::Owner {
            ensure_another_owner(&*self.memberships, workspace, &user_id).await?;
        }
        let membership = WorkspaceMembership {
            workspace_id: workspace.clone(),
            user_id,
            role,
            granted_at: self.clock.now(),
        };
        self.memberships.add_workspace_member(&membership).await?;
        Ok(membership)
    }

    /// Overrides a user's inherited role on one document.
    pub async fn grant_on_document(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        user_id: UserId,
        role: Role,
    ) -> AppResult<DocumentGrant> {
        let document_id = self.with_role(caller, id, Role::Owner).await?.id;
        self.grant(document_id, user_id, role).await
    }

    async fn grant(
        &self,
        document_id: DocumentId,
        user_id: UserId,
        role: Role,
    ) -> AppResult<DocumentGrant> {
        let grant = DocumentGrant {
            document_id,
            user_id,
            role,
            granted_at: self.clock.now(),
        };
        self.memberships.add_document_grant(&grant).await?;
        Ok(grant)
    }

    pub async fn create_share_link(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        permission: SharePermission,
        expires_at: Option<DateTime<Utc>>,
    ) -> AppResult<ShareLink> {
        let document_id = self.with_role(caller, id, Role::Owner).await?.id;
        let link = ShareLink {
            id: self.ids.new_id().into(),
            document_id,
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
        self.with_role(caller, id, Role::Owner).await?;
        let link = self
            .share_links
            .get(link)
            .await?
            .filter(|link| link.document_id == *id);
        let link = link.ok_or_else(|| AppError::not_found("share link not found"))?;
        let revoked = link.revoke(self.clock.now());
        self.share_links.update(&revoked).await?;
        Ok(revoked)
    }

    pub async fn list_share_links(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<ShareLink>> {
        self.with_role(caller, id, Role::Owner).await?;
        self.share_links.list_for_document(id).await
    }

    /// Grants the caller the link's permission. Links work across tenants by
    /// design. The document is checked first, so a link to a trashed or purged
    /// document leaves no grant behind (security audit F-009).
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
        let link = link.ok_or_else(|| {
            AppError::not_authorized("share link is invalid, expired, or revoked")
        })?;
        let document = self.documents.get_any_tenant(&link.document_id).await?;
        let document = document
            .filter(|document| !document.trashed)
            .ok_or_else(not_found)?;
        self.grant(
            link.document_id,
            caller.user_id.clone(),
            link.permission.as_role(),
        )
        .await?;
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
        self.notify_mentions(caller, &document, &comment).await?;
        Ok(comment)
    }

    /// Notifies each mentioned workspace member once, and never the author.
    async fn notify_mentions(
        &self,
        caller: &CallerContext,
        document: &Document,
        comment: &Comment,
    ) -> AppResult<()> {
        let mentioned: IndexSet<UserId> = MENTION
            .captures_iter(&comment.body)
            .map(|found| found[1].into())
            .collect();
        for user in mentioned.into_iter().filter(|user| *user != caller.user_id) {
            let member = self
                .memberships
                .workspace_role(&document.workspace_id, &user)
                .await?;
            if member.is_none() {
                continue;
            }
            let notification = Notification {
                id: self.ids.new_id().into(),
                tenant_id: caller.tenant_id.clone(),
                recipient_id: user,
                kind: "mention".to_owned(),
                actor_id: caller.user_id.clone(),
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
        if comment.author_id == caller.user_id {
            self.access
                .require_document(caller, &document, Role::Commenter)
                .await?;
        } else if self.access.document_role(caller, &document).await? < Some(Role::Editor) {
            return Err(AppError::not_authorized(
                "only the author or an editor may resolve",
            ));
        }
        let resolved = comment.resolve(caller.user_id.clone(), self.clock.now());
        self.comments.update(&resolved).await?;
        Ok(resolved)
    }

    /// Documents the caller reaches only through a grant. Those open to them
    /// through a workspace or teamspace role are not "shared with" them.
    pub async fn list_shared_with_me(&self, caller: &CallerContext) -> AppResult<Vec<Document>> {
        let mut shared = Vec::new();
        for grant in self
            .memberships
            .document_grants_for_user(&caller.user_id)
            .await?
        {
            let document = self.documents.get_any_tenant(&grant.document_id).await?;
            let Some(document) = document.filter(|document| !document.trashed) else {
                continue;
            };
            let workspace = &document.workspace_id;
            let inherited = match &document.teamspace_id {
                Some(teamspace) => {
                    self.access
                        .inherited_role(caller, workspace, teamspace)
                        .await?
                }
                None => self.access.workspace_role(caller, workspace).await?,
            };
            if inherited.is_none() {
                shared.push(document);
            }
        }
        Ok(shared)
    }

    /// A live document of the caller's tenant, or of another tenant when the
    /// caller has a role on it.
    async fn document(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let own = self.documents.get(&caller.tenant_id, id).await?;
        let document = match own {
            Some(document) => document,
            None => {
                let document = self
                    .documents
                    .get_any_tenant(id)
                    .await?
                    .ok_or_else(not_found)?;
                let role = self.access.document_role(caller, &document).await?;
                role.map(|_| document).ok_or_else(not_found)?
            }
        };
        if document.trashed {
            Err(not_found())
        } else {
            Ok(document)
        }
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
