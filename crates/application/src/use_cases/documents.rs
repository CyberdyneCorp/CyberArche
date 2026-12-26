//! Documents: the tree, trash, placement and title search (document-model spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::{DocumentRepository, WorkspaceRepository};
use crate::ports::teamspaces::TeamspaceRepository;
use crate::ports::telemetry::{Clock, IdGenerator};
use crate::use_cases::placement::{Leaving, Placement, Target};
use cyberarche_domain::DomainError;
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{CollectionId, DocumentId, FolderId, TeamspaceId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use cyberarche_domain::placement::{Container, DocumentMove};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Longest folder or parent chain followed for a breadcrumb.
const MAX_CHAIN: usize = 50;

/// Fewest matches that a title search asks for at once.
const SEARCH_BATCH: usize = 200;
/// Matches after which a title search gives up on filling its page.
const SEARCH_CANDIDATES: usize = 1_000;

/// One step of a breadcrumb: a "workspace", "teamspace", "folder" or "document".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathCrumb {
    pub kind: &'static str,
    pub id: String,
    pub label: String,
}

impl PathCrumb {
    fn new(kind: &'static str, id: &str, label: &str) -> Self {
        Self {
            kind,
            id: id.to_owned(),
            label: label.to_owned(),
        }
    }

    fn folder(folder: &Folder) -> Self {
        Self::new("folder", folder.id.as_str(), &folder.name)
    }

    fn document(document: &Document) -> Self {
        Self::new("document", document.id.as_str(), &document.title)
    }
}

#[derive(Debug, Clone)]
pub struct CreateDocument {
    pub workspace_id: WorkspaceId,
    pub title: String,
    /// The new document goes where its parent is.
    pub parent_id: Option<DocumentId>,
    /// Not needed with a parent or a folder, which the teamspace must then match.
    pub teamspace_id: Option<TeamspaceId>,
    /// Not needed with a parent, whose folder it must then match.
    pub folder_id: Option<FolderId>,
}

impl CreateDocument {
    fn target(&self) -> Target {
        match &self.parent_id {
            Some(parent) => Target::Below(parent.clone()),
            None => Target::folder_or_teamspace(self.folder_id.clone(), self.teamspace_id.clone()),
        }
    }

    fn ensure_matches(&self, container: &Container) -> AppResult<()> {
        if self.teamspace_id.is_some() && self.teamspace_id.as_ref() != container.scope.teamspace()
        {
            return Err(AppError::validation(
                "the parent or folder is not in that teamspace",
            ));
        }
        if self.folder_id.is_some() && self.folder_id != container.folder_id {
            return Err(AppError::validation("the parent is not in that folder"));
        }
        Ok(())
    }
}

/// The documents above some documents.
pub(crate) struct Ancestry(HashMap<DocumentId, Document>);

impl Ancestry {
    /// Asks once per level, however many documents there are.
    pub(crate) async fn load(
        repository: &dyn DocumentRepository,
        documents: &[&Document],
    ) -> AppResult<Self> {
        let mut known = HashMap::new();
        let mut parents: HashSet<DocumentId> = documents
            .iter()
            .filter_map(|document| document.parent_id.clone())
            .collect();
        for _ in 0..MAX_CHAIN {
            parents.retain(|id| !known.contains_key(id));
            if parents.is_empty() {
                break;
            }
            let level: Vec<_> = parents.drain().collect();
            for document in repository.get_many_any_tenant(&level).await? {
                parents.extend(document.parent_id.clone());
                known.insert(document.id.clone(), document);
            }
        }
        Ok(Self(known))
    }

    /// Topmost first. Stops at a repeated id, so a corrupt parent cycle cannot hang
    /// the request.
    pub(crate) fn of(&self, document: &Document) -> Vec<&Document> {
        let mut ancestors = Vec::new();
        let mut visited = HashSet::from([&document.id]);
        let mut next = document.parent_id.as_ref();
        while let Some(id) = next.filter(|_| ancestors.len() < MAX_CHAIN) {
            let parent = self.0.get(id);
            let parent = parent.filter(|parent| parent.tenant_id == document.tenant_id);
            let Some(parent) = parent.filter(|parent| visited.insert(&parent.id)) else {
                break;
            };
            next = parent.parent_id.as_ref();
            ancestors.push(parent);
        }
        ancestors.reverse();
        ancestors
    }

    /// All of them, in any order.
    pub(crate) fn documents(&self) -> Vec<Document> {
        self.0.values().cloned().collect()
    }
}

/// A document of the caller's tenant, or of another tenant when the caller has a
/// role on it. It may be in the trash.
pub(crate) async fn reachable(
    documents: &dyn DocumentRepository,
    access: &AccessControl,
    caller: &CallerContext,
    id: &DocumentId,
) -> AppResult<Document> {
    if let Some(document) = documents.get(&caller.tenant_id, id).await? {
        return Ok(document);
    }
    let not_found = || AppError::not_found("document not found");
    let document = documents.get_any_tenant(id).await?;
    let document = document.ok_or_else(not_found)?;
    let level = access.document_level(caller, &document).await?;
    match level.reaches(Role::Viewer)? {
        true => Ok(document),
        false => Err(not_found()),
    }
}

/// The documents found for `ids`, in the order of `ids`.
pub(crate) fn in_order(ids: &[DocumentId], found: Vec<Document>) -> Vec<Document> {
    let mut found: HashMap<_, _> = found
        .into_iter()
        .map(|document| (document.id.clone(), document))
        .collect();
    ids.iter().filter_map(|id| found.remove(id)).collect()
}

pub struct DocumentUseCases {
    pub documents: Arc<dyn DocumentRepository>,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub teamspaces: Arc<dyn TeamspaceRepository>,
    pub folders: Arc<dyn FolderRepository>,
    pub workspaces: Arc<dyn WorkspaceRepository>,
    pub placement: Placement,
}

impl DocumentUseCases {
    /// Creates a document as the last sibling. Who may write in the teamspace or
    /// folder may do so without a workspace role.
    ///
    /// Fails, and leaves nothing behind, when its creator could not open it yet.
    pub async fn create(&self, caller: &CallerContext, new: CreateDocument) -> AppResult<Document> {
        self.create_row(caller, new, None).await
    }

    /// As `create`, as a row of the collection if there is one.
    pub(crate) async fn create_row(
        &self,
        caller: &CallerContext,
        new: CreateDocument,
        collection_id: Option<CollectionId>,
    ) -> AppResult<Document> {
        let container = self
            .placement
            .enter(caller, &new.workspace_id, &new.target(), Role::Editor)
            .await?;
        new.ensure_matches(&container)?;
        let siblings = self
            .documents
            .children(&caller.tenant_id, &new.workspace_id, new.parent_id.as_ref())
            .await?;
        let document = Document::create(NewDocument {
            id: self.ids.new_id().into(),
            workspace_id: new.workspace_id,
            tenant_id: caller.tenant_id.clone(),
            title: new.title,
            parent_id: new.parent_id,
            position: position(siblings.len()),
            created_by: caller.user_id.clone(),
            created_at: self.clock.now(),
            teamspace_id: None,
            collection_id,
        })?
        .placed(&container);
        self.documents.create(&document).await?;
        if !self.access.created(&document.id).await {
            self.withdraw(&document).await;
            let message = "access to a new document cannot be given right now, try again";
            return Err(DomainError::UpstreamUnavailable(message.to_owned()).into());
        }
        Ok(document)
    }

    /// Removes a new document for good. Without that, a request that goes on with it would
    /// be refused, and repeating the request would leave another one.
    async fn withdraw(&self, document: &Document) {
        let trashed = self.documents.set_trashed(document, true, self.clock.now());
        let removed = match trashed.await {
            Ok(trashed) => self.documents.purge(&trashed).await,
            Err(error) => Err(error),
        };
        if let Err(error) = removed {
            let id = document.id.as_str();
            tracing::error!(document = id, "a new document is left over: {error:#}");
        }
    }

    pub async fn get(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        self.with_role(caller, id, Role::Viewer).await
    }

    /// The document and what the caller may do with it, which has to be known for certain.
    pub async fn get_with_role(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<(Document, Role)> {
        let document = self.live(caller, id).await?;
        let role = self
            .access
            .require_known_role(caller, &document, Role::Viewer)
            .await?;
        Ok((document, role))
    }

    /// The breadcrumb, outermost first: workspace, teamspace, folders, ancestor
    /// documents, then the document itself. What the caller may not view is left out.
    pub async fn path(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Vec<PathCrumb>> {
        let document = self.with_role(caller, id, Role::Viewer).await?;
        let tenant = &caller.tenant_id;
        let mut crumbs = Vec::new();
        let workspace = &document.workspace_id;
        if self
            .access
            .workspace_role(caller, workspace)
            .await?
            .is_some()
            && let Some(workspace) = self.workspaces.get(tenant, workspace).await?
        {
            crumbs.push(PathCrumb::new(
                "workspace",
                workspace.id.as_str(),
                &workspace.name,
            ));
        }
        if let Some(id) = &document.teamspace_id
            && self
                .access
                .inherited_role(caller, workspace, id)
                .await?
                .is_some()
            && let Some(teamspace) = self.teamspaces.get(tenant, id).await?
        {
            crumbs.push(PathCrumb::new(
                "teamspace",
                teamspace.id.as_str(),
                &teamspace.name,
            ));
        }
        let folders = self.folder_chain(caller, document.folder_id.as_ref());
        let folders = folders.await?;
        crumbs.extend(folders.iter().map(PathCrumb::folder));
        let ancestry = Ancestry::load(&*self.documents, &[&document]).await?;
        let ancestors = ancestry.of(&document).into_iter().cloned().collect();
        let ancestors = self.access.visible(caller, ancestors).await?;
        crumbs.extend(ancestors.iter().map(PathCrumb::document));
        crumbs.push(PathCrumb::document(&document));
        Ok(crumbs)
    }

    /// The folder and those that contain it, the outermost first, without those that
    /// the caller may not view.
    async fn folder_chain(
        &self,
        caller: &CallerContext,
        folder: Option<&FolderId>,
    ) -> AppResult<Vec<Folder>> {
        let innermost: Vec<_> = folder.cloned().into_iter().collect();
        let above = self.access.folders_above(caller, &innermost).await?;
        let chain = above.chain(folder).take(MAX_CHAIN);
        let mut chain: Vec<_> = chain.map(|item| item.folder.clone()).collect();
        chain.reverse();
        let visible = self.access.visible_folders(caller, chain).await?;
        Ok(visible.into_iter().map(|(folder, _)| folder).collect())
    }

    /// The children that the caller may view.
    pub async fn children(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        parent: Option<&DocumentId>,
    ) -> AppResult<Vec<Document>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let children = self
            .documents
            .children(&caller.tenant_id, workspace, parent)
            .await?;
        self.access.visible(caller, children).await
    }

    pub async fn retitle(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        title: &str,
    ) -> AppResult<Document> {
        let document = self.with_role(caller, id, Role::Editor).await?;
        let document = document.retitle(title, self.clock.now())?;
        self.documents.update(&document).await?;
        Ok(document)
    }

    /// Moves a document to a parent and sibling position. It goes to the container
    /// of a new parent, and stays in its own otherwise. Siblings are then renumbered
    /// from zero without gaps.
    pub async fn move_to(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        parent_id: Option<DocumentId>,
        position: i32,
    ) -> AppResult<Document> {
        let document = self.live(caller, id).await?;
        let role = self
            .access
            .current()
            .require_known_role(caller, &document, Role::Editor)
            .await?;
        let new_parent = parent_id.clone();
        let new_parent = new_parent.filter(|_| parent_id != document.parent_id);
        let to = match new_parent.map(Target::Below) {
            Some(target) => {
                self.placement
                    .enter(caller, &document.workspace_id, &target, Role::Viewer)
                    .await?
            }
            None => document.container(),
        };
        let relocation = DocumentMove {
            document,
            to,
            parent_id,
            position,
            at: self.clock.now(),
        };
        let from = relocation.document.container();
        let moved = self.relocate(caller, role, relocation).await?;
        // Before the wait for the delivery, during which the client may give up.
        let renumbered = self.renumber_siblings(caller, &moved).await;
        self.announce_move(&from, &moved).await;
        renumbered?;
        Ok(moved)
    }

    pub async fn trash(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let document = self.with_role(caller, id, Role::Editor).await?;
        let now = self.clock.now();
        self.documents.set_trashed(&document, true, now).await
    }

    pub async fn restore(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let (document, _) = self
            .trashed(caller, id, "document is not in the trash")
            .await?;
        let now = self.clock.now();
        self.documents.set_trashed(&document, false, now).await
    }

    /// Permanently deletes a trashed document with those below it in the same
    /// container. A live document must go through the trash first. An edit share of
    /// the document is not enough.
    pub async fn purge(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<DocumentId>> {
        let message = "only a trashed document can be purged";
        let (document, role) = self.trashed(caller, id, message).await?;
        let item = Leaving {
            workspace: &document.workspace_id,
            from: &document.container(),
            role: Some(role),
        };
        self.placement.require_removal(caller, item).await?;
        let purged = self.documents.purge(&document).await?;
        self.access
            .changed(&document.workspace_id, &document.id)
            .await;
        Ok(purged)
    }

    /// Files a document in a folder, in a teamspace or in the caller's private
    /// space, whose people then have access to it. The documents below it that are in
    /// the same container move too. It stays below its parent.
    pub async fn place(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        target: &Target,
    ) -> AppResult<Document> {
        let document = self.live(caller, id).await?;
        let role = self
            .access
            .current()
            .require_known_role(caller, &document, Role::Editor)
            .await?;
        let to = self
            .placement
            .enter(caller, &document.workspace_id, target, Role::Viewer)
            .await?;
        let relocation = DocumentMove {
            to,
            parent_id: document.parent_id.clone(),
            position: document.position,
            at: self.clock.now(),
            document,
        };
        let from = relocation.document.container();
        let moved = self.relocate(caller, role, relocation).await?;
        self.announce_move(&from, &moved).await;
        Ok(moved)
    }

    pub async fn place_in_folder(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        folder: &FolderId,
    ) -> AppResult<Document> {
        self.place(caller, id, &Target::Folder(folder.clone()))
            .await
    }

    pub async fn move_to_teamspace(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Document> {
        self.place(caller, id, &Target::Teamspace(teamspace.clone()))
            .await
    }

    /// The caller becomes the owner of the document.
    pub async fn move_to_private(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Document> {
        self.place(caller, id, &Target::PrivateSpace).await
    }

    /// To be called after `relocate`. Who has access follows from the container only.
    async fn announce_move(&self, from: &Container, moved: &Document) {
        if *from != moved.container() {
            self.access.changed(&moved.workspace_id, &moved.id).await;
        }
    }

    async fn relocate(
        &self,
        caller: &CallerContext,
        role: Role,
        relocation: DocumentMove,
    ) -> AppResult<Document> {
        let item = Leaving {
            workspace: &relocation.document.workspace_id,
            from: &relocation.document.container(),
            role: Some(role),
        };
        self.placement
            .require_leave(caller, item, &relocation.to)
            .await?;
        self.documents.relocate(&relocation).await
    }

    /// The caller's own documents outside any teamspace and folder, without those below
    /// another of them. One below a document that is elsewhere is listed, because the
    /// caller may not see that one, and no listing of its place shows what is below it.
    pub async fn list_private(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let mut documents = self
            .documents
            .list_private(&caller.tenant_id, workspace, &caller.user_id)
            .await?;
        let parents: Vec<_> = documents
            .iter()
            .filter_map(|document| document.parent_id.clone())
            .collect();
        let parents = self.documents.get_many(&caller.tenant_id, &parents).await?;
        let containers: HashMap<_, _> = parents
            .iter()
            .map(|parent| (&parent.id, parent.container()))
            .collect();
        documents.retain(|document| {
            let parent = document.parent_id.as_ref();
            let parent = parent.and_then(|parent| containers.get(parent));
            parent != Some(&document.container())
        });
        Ok(documents)
    }

    pub async fn list_for_folder(
        &self,
        caller: &CallerContext,
        folder: &FolderId,
    ) -> AppResult<Vec<Document>> {
        let documents = self
            .documents
            .list_for_folder(&caller.tenant_id, folder)
            .await?;
        self.access.visible(caller, documents).await
    }

    /// The trashed documents that the caller may view.
    pub async fn list_trashed(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let trashed = self
            .documents
            .list_trashed(&caller.tenant_id, workspace)
            .await?;
        self.access.visible(caller, trashed).await
    }

    /// Title search across the tenant, limited to documents the caller may view.
    pub async fn search(
        &self,
        caller: &CallerContext,
        query: &str,
        limit: usize,
    ) -> AppResult<Vec<Document>> {
        // Twice the limit leaves room for candidates the caller may not see.
        let batch = limit.saturating_mul(2).max(SEARCH_BATCH);
        let mut found = Vec::new();
        let mut seen = 0;
        while found.len() < limit && seen < SEARCH_CANDIDATES {
            let candidates = self
                .documents
                .search_by_title(&caller.tenant_id, query, seen, batch)
                .await?;
            let is_last = candidates.len() < batch;
            seen += candidates.len();
            found.extend(self.access.visible(caller, candidates).await?);
            if is_last {
                break;
            }
        }
        found.truncate(limit);
        Ok(found)
    }

    /// Title search in one workspace; an empty query matches every document.
    pub async fn search_in_workspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        query: &str,
        limit: usize,
    ) -> AppResult<Vec<Document>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let needle = query.trim().to_lowercase();
        let mut documents = self
            .documents
            .list_in_workspace(&caller.tenant_id, workspace)
            .await?;
        documents.retain(|document| document.title.to_lowercase().contains(&needle));
        let mut visible = self.access.visible(caller, documents).await?;
        visible.truncate(limit);
        Ok(visible)
    }

    /// A document that exists and is not in the trash.
    async fn live(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let document = self.documents.get(&caller.tenant_id, id).await?;
        document
            .filter(|document| !document.trashed)
            .ok_or_else(|| AppError::not_found("document not found"))
    }

    async fn with_role(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        role: Role,
    ) -> AppResult<Document> {
        let document = self.live(caller, id).await?;
        self.access
            .require_document(caller, &document, role)
            .await?;
        Ok(document)
    }

    /// A trashed document the caller may edit and their role on it, or `otherwise`
    /// when it is live.
    async fn trashed(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        otherwise: &str,
    ) -> AppResult<(Document, Role)> {
        let document = self.documents.get(&caller.tenant_id, id).await?;
        let document = document.ok_or_else(|| AppError::not_found("document not found"))?;
        if !document.trashed {
            return Err(AppError::validation(otherwise));
        }
        let role = self
            .access
            .current()
            .require_known_role(caller, &document, Role::Editor)
            .await?;
        Ok((document, role))
    }

    async fn renumber_siblings(&self, caller: &CallerContext, moved: &Document) -> AppResult<()> {
        let parent = moved.parent_id.as_ref();
        let mut siblings = self
            .documents
            .children(&caller.tenant_id, &moved.workspace_id, parent)
            .await?;
        siblings.retain(|sibling| sibling.id != moved.id);
        let wanted = usize::try_from(moved.position).unwrap_or(0);
        siblings.insert(wanted.min(siblings.len()), moved.clone());
        let renumbered: Vec<_> = siblings
            .into_iter()
            .enumerate()
            .map(|(index, sibling)| (position(index), sibling))
            .filter(|(position, sibling)| sibling.position != *position)
            .map(|(position, sibling)| (sibling.id, position))
            .collect();
        if renumbered.is_empty() {
            return Ok(());
        }
        self.documents
            .set_positions(&renumbered, self.clock.now())
            .await
    }
}

fn position(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}
