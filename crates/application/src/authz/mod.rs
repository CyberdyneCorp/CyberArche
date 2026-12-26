//! Role resolution and permission checks (permissions-sharing spec). They live
//! here so the HTTP, realtime and MCP adapters cannot diverge.
//!
//! What people have by standing, that is by roles, grants and ownership, comes from the
//! stored rows or from the relationship graph. Share links and the limit to the
//! organization are always decided here.

mod both;
mod cache;
mod comparison;
mod enforced;
mod failures;
mod graph;
mod level;
mod news;
mod rows;

pub use both::{BothRules, Difference, Verdict};
pub use comparison::{AccessComparison, ComparisonReport};
pub(crate) use level::Level;
pub use news::{AccessListener, AccessNews};
pub(crate) use rows::{FoldersAbove, Located, SpaceRoles};

use crate::error::AppResult;
use crate::kernel::CallerContext;
use crate::ports::access_changes::AccessChanges;
use crate::ports::folders::FolderRepository;
use crate::ports::relationships::Relationships;
use crate::ports::repositories::MembershipRepository;
use crate::ports::sharing::ShareLinkRepository;
use crate::ports::teamspaces::TeamspaceRepository;
use crate::ports::telemetry::Clock;
use crate::use_cases::access_delivery::AccessDelivery;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::{ObjectRef, Permission};
use cyberarche_domain::sharing::SharePermission;
use cyberarche_domain::teamspaces::Teamspace;
use enforced::EnforcedGraph;
use graph::{GraphRules, Item};
use rows::LocalRules;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

#[derive(Clone)]
pub struct AccessControl {
    local: LocalRules,
    /// Decides instead of the local rules when it is there.
    graph: Option<EnforcedGraph>,
    /// Brings changes of access to the graph that decides.
    delivery: Option<Arc<AccessDelivery>>,
    /// Is told what the local rules decide.
    comparison: Option<Arc<AccessComparison>>,
    share_links: Arc<dyn ShareLinkRepository>,
    clock: Arc<dyn Clock>,
}

/// The workspaces in which a change of access matters to somebody.
pub(crate) struct Reached(Vec<WorkspaceId>);

/// Each id once, so that a query gets no more of them than it needs.
pub(crate) fn distinct<T: Clone + Eq + Hash>(ids: impl Iterator<Item = T>) -> Vec<T> {
    ids.collect::<HashSet<_>>().into_iter().collect()
}

/// `own` belongs to the items of the caller's organization. On the others there is no
/// access.
fn with_foreign(is_own: impl Iterator<Item = bool>, own: Vec<Level>) -> Vec<Level> {
    let mut own = own.into_iter();
    let level = |is_own: bool| is_own.then(|| own.next()).flatten();
    is_own
        .map(level)
        .map(|level| level.unwrap_or(Level::exactly(None)))
        .collect()
}

impl AccessControl {
    /// Access by the local rules.
    pub fn new(
        memberships: Arc<dyn MembershipRepository>,
        teamspaces: Arc<dyn TeamspaceRepository>,
        share_links: Arc<dyn ShareLinkRepository>,
        folders: Arc<dyn FolderRepository>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            local: LocalRules {
                memberships,
                teamspaces,
                folders,
            },
            graph: None,
            delivery: None,
            comparison: None,
            share_links,
            clock,
        }
    }

    /// The same with the relationship graph in place of the local rules. While `changes`
    /// has something for an item, the lower of both counts. Everything fails with
    /// `UpstreamUnavailable` when an answer that matters is missing.
    pub fn decided_by(
        self,
        relationships: Arc<dyn Relationships>,
        changes: Arc<dyn AccessChanges>,
    ) -> Self {
        let graph = EnforcedGraph {
            graph: GraphRules {
                relationships,
                memberships: self.local.memberships.clone(),
                folders: self.local.folders.clone(),
                failures: Arc::default(),
            },
            local: self.local.clone(),
            changes,
            cache: None,
        };
        Self {
            graph: Some(graph),
            ..self
        }
    }

    /// The same, with some decisions of the local rules compared with those of the
    /// relationship graph afterwards. That changes no decision and delays none.
    pub fn compared_by(self, comparison: Arc<AccessComparison>) -> Self {
        Self {
            comparison: Some(comparison),
            ..self
        }
    }

    /// The same, with changes of access delivered to the graph and told to every process as
    /// soon as they are stored, and with its decisions remembered for a moment.
    pub fn delivered_by(self, delivery: AccessDelivery) -> Self {
        let cache = Some(delivery.news.cache().clone());
        Self {
            graph: self.graph.map(|graph| EnforcedGraph { cache, ..graph }),
            delivery: Some(Arc::new(delivery)),
            ..self
        }
    }

    /// The same without remembered decisions: for changing access or places, and for what
    /// stays open afterwards.
    pub fn current(&self) -> Self {
        let mut current = self.clone();
        if let Some(graph) = &mut current.graph {
            graph.cache = None;
        }
        current
    }

    /// Every use case calls this once it has stored a change of who has access to
    /// `object`: a membership, a grant, its place or its owner. The change is done then,
    /// so this does not fail, whatever happens to its delivery.
    pub(crate) async fn changed(&self, workspace: &WorkspaceId, object: impl Into<ObjectRef>) {
        if self.delivery.is_none() {
            return;
        }
        let object = object.into();
        let reached = self.reached(workspace, object.clone()).await;
        let reached = reached.unwrap_or_else(|error| {
            tracing::warn!("a change of access is told to its own workspace only: {error:#}");
            Reached(vec![workspace.clone()])
        });
        self.ended(object, reached).await;
    }

    /// As `changed` for a new object, about which nothing was decided so far. Returns
    /// whether those who should have access to it have it already.
    pub(crate) async fn created(&self, object: impl Into<ObjectRef>) -> bool {
        match &self.delivery {
            Some(delivery) => delivery.deliver_new(object.into()).await,
            None => true,
        }
    }

    /// As `changed` for an object that is gone. `reached` was looked up before.
    pub(crate) async fn ended(&self, object: impl Into<ObjectRef>, reached: Reached) {
        if let Some(delivery) = &self.delivery {
            delivery.deliver(object.into(), reached.0).await;
        }
    }

    /// Where the access to an object matters: in its workspace, and in those of items that
    /// ended up in it from elsewhere, before places were checked.
    pub(crate) async fn reached(
        &self,
        workspace: &WorkspaceId,
        object: impl Into<ObjectRef>,
    ) -> AppResult<Reached> {
        let mut reached = HashSet::from([workspace.clone()]);
        if let Some(graph) = &self.graph {
            reached.extend(graph.changes.workspaces_inside(&object.into()).await?);
        }
        Ok(Reached(reached.into_iter().collect()))
    }

    /// As `reached` for an object that is deleted together with these folders, which have
    /// roles of their own on what is inside them.
    pub(crate) async fn reached_with(
        &self,
        workspace: &WorkspaceId,
        object: impl Into<ObjectRef>,
        folders: &[Folder],
    ) -> AppResult<Reached> {
        let mut reached = self.reached(workspace, object).await?;
        for folder in folders {
            let inside = self.reached(&folder.workspace_id, &folder.id).await?;
            reached.0.extend(inside.0);
        }
        Ok(Reached(distinct(reached.0.into_iter())))
    }

    /// Tells every process that access changed in a way that the graph does not know of.
    pub(crate) async fn link_ended(&self, workspace: &WorkspaceId) {
        if let Some(delivery) = &self.delivery {
            delivery.news.publish(std::slice::from_ref(workspace)).await;
        }
    }

    /// Passes on what the local rules decided on items of the caller's organization.
    fn note(
        &self,
        caller: &CallerContext,
        wanted: &[Permission],
        decided: impl FnOnce() -> Vec<(Item, Option<Role>)>,
    ) {
        if let Some(comparison) = &self.comparison {
            comparison.note(caller, wanted, decided);
        }
    }

    pub async fn workspace_role(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Option<Role>> {
        self.workspace_level(caller, workspace).await?.role()
    }

    pub async fn require_workspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        required: Role,
    ) -> AppResult<Role> {
        let level = self.workspace_level(caller, workspace).await?;
        level.require(required, "workspace")
    }

    /// For rules that need only part of it to be known.
    pub(crate) async fn workspace_level(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Level> {
        if let Some(graph) = &self.graph {
            return graph.workspace(caller, workspace).await;
        }
        let role = self.local.workspace_role(caller, workspace).await?;
        let space = Item::space(workspace, workspace);
        self.note(caller, &Permission::ALL, || vec![(space, role)]);
        Ok(Level::exactly(role))
    }

    /// The stronger of the caller's teamspace and workspace roles.
    pub async fn inherited_role(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Option<Role>> {
        let level = self.teamspace_level(caller, workspace, teamspace).await?;
        level.role()
    }

    pub async fn require_teamspace(
        &self,
        caller: &CallerContext,
        teamspace: &Teamspace,
        required: Role,
    ) -> AppResult<Role> {
        let level = self
            .teamspace_level(caller, &teamspace.workspace_id, &teamspace.id)
            .await?;
        level.require(required, "teamspace")
    }

    async fn teamspace_level(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Level> {
        if let Some(graph) = &self.graph {
            return graph.teamspace(caller, workspace, teamspace).await;
        }
        let role = self.local.teamspace_role(caller, workspace, teamspace);
        let role = role.await?;
        let space = Item::space(workspace, teamspace);
        self.note(caller, &Permission::ALL, || vec![(space, role)]);
        Ok(Level::exactly(role))
    }

    pub async fn folder_role(
        &self,
        caller: &CallerContext,
        folder: &Folder,
    ) -> AppResult<Option<Role>> {
        let roles = self.folder_roles(caller, std::slice::from_ref(folder));
        Ok(roles.await?.into_iter().next().flatten())
    }

    /// The caller's effective role on each folder, in their order.
    pub async fn folder_roles(
        &self,
        caller: &CallerContext,
        folders: &[Folder],
    ) -> AppResult<Vec<Option<Role>>> {
        let is_own = |folder: &&Folder| folder.tenant_id == caller.tenant_id;
        let Some(graph) = &self.graph else {
            let roles = self.local.folder_roles(caller, folders).await?;
            self.note(caller, &Permission::ALL, || {
                let decided = folders.iter().zip(roles.iter().copied());
                let own = decided.filter(|(folder, _)| is_own(folder));
                own.map(|(folder, role)| (folder.into(), role)).collect()
            });
            return Ok(roles);
        };
        let own: Vec<_> = folders.iter().filter(is_own).collect();
        let own = graph.folders(caller, &own).await?;
        let levels = with_foreign(folders.iter().map(|it| is_own(&it)), own);
        levels.into_iter().map(Level::role).collect()
    }

    /// The folders that the caller may at least view, in their order, with their role.
    pub async fn visible_folders(
        &self,
        caller: &CallerContext,
        folders: Vec<Folder>,
    ) -> AppResult<Vec<(Folder, Role)>> {
        let roles = self.folder_roles(caller, &folders).await?;
        let visible = folders.into_iter().zip(roles);
        Ok(visible
            .filter_map(|(folder, role)| Some((folder, role?)))
            .collect())
    }

    /// The folders around some folders by the stored rows, with the grants there. For
    /// where things are and why, not for whether the caller may see them. Only folders
    /// of the caller's organization are found, so folder grants never reach into
    /// another one.
    pub(crate) async fn folders_above(
        &self,
        caller: &CallerContext,
        folders: &[FolderId],
    ) -> AppResult<FoldersAbove> {
        self.local.folders_above(caller, folders).await
    }

    /// The memberships that count for the place of each item, as `folders_above`.
    pub(crate) async fn space_roles<'a, T: Into<Located<'a>>>(
        &self,
        caller: &CallerContext,
        items: impl IntoIterator<Item = T>,
    ) -> AppResult<SpaceRoles> {
        self.local.space_roles(caller, items).await
    }

    pub(crate) async fn roles_in(
        &self,
        caller: &CallerContext,
        workspaces: &[WorkspaceId],
        teamspaces: &[TeamspaceId],
    ) -> AppResult<SpaceRoles> {
        self.local.roles_in(caller, workspaces, teamspaces).await
    }

    pub async fn document_role(
        &self,
        caller: &CallerContext,
        document: &Document,
    ) -> AppResult<Option<Role>> {
        self.document_level(caller, document).await?.role()
    }

    /// The role is what the caller has at least. Without an answer about standing access,
    /// a link that suffices is enough.
    pub async fn require_document(
        &self,
        caller: &CallerContext,
        document: &Document,
        required: Role,
    ) -> AppResult<Role> {
        let level = self.document_level(caller, document).await?;
        level.require(required, "document")
    }

    /// As `require_document`, for rules that depend on more than the required role. It
    /// fails unless the role is known for certain.
    pub async fn require_known_role(
        &self,
        caller: &CallerContext,
        document: &Document,
        required: Role,
    ) -> AppResult<Role> {
        let level = self.document_level(caller, document).await?;
        let role = level.require(required, "document")?;
        level.role().map(|_| role)
    }

    /// For rules that need only part of it to be known.
    pub(crate) async fn document_level(
        &self,
        caller: &CallerContext,
        document: &Document,
    ) -> AppResult<Level> {
        let level = self
            .document_levels(caller, &[document], &Permission::ALL)
            .await?;
        let level = level.into_iter().next();
        Ok(level.unwrap_or(Level::exactly(None)))
    }

    /// The caller's effective role on each document, in their order: none on those of
    /// another organization, whatever was given to them there. The number of queries
    /// does not depend on the number of documents.
    pub async fn document_roles(
        &self,
        caller: &CallerContext,
        documents: &[Document],
    ) -> AppResult<Vec<Option<Role>>> {
        let documents: Vec<_> = documents.iter().collect();
        let levels = self.document_levels(caller, &documents, &Permission::ALL);
        levels.await?.into_iter().map(Level::role).collect()
    }

    /// The documents that the caller may at least view, in their order.
    pub async fn visible(
        &self,
        caller: &CallerContext,
        documents: Vec<Document>,
    ) -> AppResult<Vec<Document>> {
        let asked: Vec<_> = documents.iter().collect();
        let levels = self.document_levels(caller, &asked, &[Permission::Read]);
        let levels = levels.await?;
        let mut visible = Vec::new();
        for (document, level) in documents.into_iter().zip(levels) {
            if level.reaches(Role::Viewer)? {
                visible.push(document);
            }
        }
        Ok(visible)
    }

    /// The level on each document, as far as the wanted permissions tell it.
    async fn document_levels(
        &self,
        caller: &CallerContext,
        documents: &[&Document],
        wanted: &[Permission],
    ) -> AppResult<Vec<Level>> {
        let is_own = |document: &&Document| document.tenant_id == caller.tenant_id;
        let own: Vec<_> = documents.iter().copied().filter(is_own).collect();
        let mut levels = self.standing_levels(caller, &own, wanted).await?;
        // No link gives more than this.
        let most = SharePermission::Edit.as_role();
        let needed = wanted.iter().map(|permission| permission.role()).max();
        let needed = needed.min(Some(most));
        let improvable = own.iter().zip(&levels);
        let improvable = improvable
            .filter(|(_, level)| level.known() < needed)
            .map(|(document, _)| document.id.clone());
        let links = self.link_roles(caller, &distinct(improvable)).await?;
        for (document, level) in own.iter().zip(&mut levels) {
            if let Some(role) = links.get(&document.id) {
                *level = level.or(*role);
            }
        }
        Ok(with_foreign(documents.iter().map(is_own), levels))
    }

    /// What the caller has on each document without share links.
    async fn standing_levels(
        &self,
        caller: &CallerContext,
        documents: &[&Document],
        wanted: &[Permission],
    ) -> AppResult<Vec<Level>> {
        if let Some(graph) = &self.graph {
            return graph.documents(caller, documents, wanted).await;
        }
        let roles = self.local.document_roles(caller, documents).await?;
        self.note(caller, wanted, || {
            let decided = documents.iter().zip(roles.iter().copied());
            decided
                .map(|(document, role)| ((*document).into(), role))
                .collect()
        });
        Ok(roles.into_iter().map(Level::exactly).collect())
    }

    /// The strongest role that usable links give on each document.
    async fn link_roles(
        &self,
        caller: &CallerContext,
        documents: &[DocumentId],
    ) -> AppResult<HashMap<DocumentId, Role>> {
        let now = self.clock.now();
        let opened = self
            .share_links
            .opened_links(documents, &caller.user_id)
            .await?;
        let mut roles = HashMap::new();
        for link in opened.into_iter().filter(|link| link.is_usable(now)) {
            let role = link.permission.as_role();
            let strongest = roles.entry(link.document_id).or_insert(role);
            *strongest = role.max(*strongest);
        }
        Ok(roles)
    }
}
