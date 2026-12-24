//! Documents: the tree, trash, placement and title search (document-model spec).

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::{DocumentRepository, WorkspaceRepository};
use crate::ports::teamspaces::TeamspaceRepository;
use crate::ports::telemetry::{Clock, IdGenerator};
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, TenantId, WorkspaceId};
use cyberarche_domain::memberships::Role;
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

    fn document(document: &Document) -> Self {
        Self::new("document", document.id.as_str(), &document.title)
    }
}

#[derive(Debug, Clone)]
pub struct CreateDocument {
    pub workspace_id: WorkspaceId,
    pub title: String,
    pub parent_id: Option<DocumentId>,
    pub teamspace_id: Option<TeamspaceId>,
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
    let role = access.document_role(caller, &document).await?;
    role.map(|_| document).ok_or_else(not_found)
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
}

impl DocumentUseCases {
    /// Creates a document as the last sibling. Inside a teamspace, being an
    /// editor there is enough; a workspace role is not needed.
    pub async fn create(&self, caller: &CallerContext, new: CreateDocument) -> AppResult<Document> {
        let CreateDocument {
            workspace_id,
            title,
            parent_id,
            teamspace_id,
        } = new;
        match &teamspace_id {
            Some(teamspace) => {
                self.require_teamspace(caller, &workspace_id, teamspace)
                    .await?
            }
            None => {
                self.access
                    .require_workspace(caller, &workspace_id, Role::Editor)
                    .await?;
            }
        }
        if let Some(parent) = &parent_id
            && self.live(caller, parent).await?.workspace_id != workspace_id
        {
            return Err(AppError::validation(
                "parent document belongs to another workspace",
            ));
        }
        let siblings = self
            .documents
            .children(&caller.tenant_id, &workspace_id, parent_id.as_ref())
            .await?;
        let document = Document::create(NewDocument {
            id: self.ids.new_id().into(),
            workspace_id,
            tenant_id: caller.tenant_id.clone(),
            title,
            parent_id,
            position: position(siblings.len()),
            created_by: caller.user_id.clone(),
            created_at: self.clock.now(),
            teamspace_id,
            collection_id: None,
        })?;
        self.documents.add(&document).await?;
        Ok(document)
    }

    async fn require_teamspace(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        teamspace: &TeamspaceId,
    ) -> AppResult<()> {
        let teamspace = self.teamspaces.get(&caller.tenant_id, teamspace).await?;
        let teamspace = teamspace.ok_or_else(|| AppError::not_found("teamspace not found"))?;
        if teamspace.workspace_id != *workspace {
            return Err(AppError::validation(
                "teamspace belongs to another workspace",
            ));
        }
        self.access
            .require_teamspace(caller, &teamspace, Role::Editor)
            .await?;
        Ok(())
    }

    pub async fn get(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let (document, _) = self.get_with_role(caller, id).await?;
        Ok(document)
    }

    /// The document and what the caller may do with it.
    pub async fn get_with_role(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<(Document, Role)> {
        let document = self.live(caller, id).await?;
        let role = self
            .access
            .require_document(caller, &document, Role::Viewer)
            .await?;
        Ok((document, role))
    }

    /// The breadcrumb, outermost first: workspace, teamspace, folders, ancestor
    /// documents, then the document itself. Folders and ancestors that the caller
    /// may not view are left out.
    pub async fn path(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Vec<PathCrumb>> {
        let document = self.with_role(caller, id, Role::Viewer).await?;
        let tenant = &caller.tenant_id;
        let mut crumbs = Vec::new();
        if let Some(workspace) = self.workspaces.get(tenant, &document.workspace_id).await? {
            crumbs.push(PathCrumb::new(
                "workspace",
                workspace.id.as_str(),
                &workspace.name,
            ));
        }
        if let Some(id) = &document.teamspace_id
            && let Some(teamspace) = self.teamspaces.get(tenant, id).await?
        {
            crumbs.push(PathCrumb::new(
                "teamspace",
                teamspace.id.as_str(),
                &teamspace.name,
            ));
        }
        let folders = self
            .folder_chain(tenant, document.folder_id.clone())
            .await?;
        for folder in &folders {
            if self.access.folder_role(caller, folder).await?.is_some() {
                crumbs.push(PathCrumb::new("folder", folder.id.as_str(), &folder.name));
            }
        }
        let ancestry = Ancestry::load(&*self.documents, &[&document]).await?;
        let ancestors = ancestry.of(&document).into_iter().cloned().collect();
        let ancestors = self.access.visible(caller, ancestors).await?;
        crumbs.extend(ancestors.iter().map(PathCrumb::document));
        crumbs.push(PathCrumb::document(&document));
        Ok(crumbs)
    }

    async fn folder_chain(
        &self,
        tenant: &TenantId,
        mut next: Option<FolderId>,
    ) -> AppResult<Vec<Folder>> {
        let mut chain = Vec::new();
        while let Some(id) = next.take().filter(|_| chain.len() < MAX_CHAIN) {
            let Some(folder) = self.folders.get(tenant, &id).await? else {
                break;
            };
            next.clone_from(&folder.parent_folder_id);
            chain.push(folder);
        }
        chain.reverse();
        Ok(chain)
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
        self.save(document.retitle(title, self.clock.now())?).await
    }

    /// Moves a document to a parent and sibling position. Siblings are then
    /// renumbered from zero without gaps.
    pub async fn move_to(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        parent_id: Option<DocumentId>,
        position: i32,
    ) -> AppResult<Document> {
        let document = self.with_role(caller, id, Role::Editor).await?;
        if let Some(parent_id) = &parent_id {
            let parent = self.live(caller, parent_id).await?;
            if parent.workspace_id != document.workspace_id {
                return Err(AppError::validation("cannot move across workspaces"));
            }
            self.ensure_not_descendant(caller, &document, parent)
                .await?;
        }
        let moved = self
            .save(document.moved(parent_id, position, self.clock.now())?)
            .await?;
        self.renumber_siblings(caller, &moved).await?;
        Ok(moved)
    }

    pub async fn trash(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let document = self.with_role(caller, id, Role::Editor).await?;
        self.save(document.trash(self.clock.now())).await
    }

    pub async fn restore(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let document = self
            .trashed(caller, id, "document is not in the trash")
            .await?;
        self.save(document.restore(self.clock.now())).await
    }

    /// Permanently deletes a trashed document and its descendants. A live
    /// document must go through the trash first.
    pub async fn purge(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<DocumentId>> {
        self.trashed(caller, id, "only a trashed document can be purged")
            .await?;
        self.documents.purge(&caller.tenant_id, id).await
    }

    /// Puts a document in a folder. It takes on the folder's teamspace, so access
    /// follows the container.
    pub async fn place_in_folder(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        folder_id: &FolderId,
    ) -> AppResult<Document> {
        let document = self.relocatable(caller, id).await?;
        let folder = self.editable_folder(caller, folder_id).await?;
        if folder.workspace_id != document.workspace_id {
            return Err(AppError::validation("folder belongs to another workspace"));
        }
        self.place(document, Some(folder.id), folder.teamspace_id)
            .await
    }

    /// Moves a document directly into a teamspace, out of any folder.
    pub async fn move_to_teamspace(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        teamspace: &TeamspaceId,
    ) -> AppResult<Document> {
        let document = self.relocatable(caller, id).await?;
        self.require_teamspace(caller, &document.workspace_id, teamspace)
            .await?;
        self.place(document, None, Some(teamspace.clone())).await
    }

    /// Takes a document out of any folder and teamspace.
    pub async fn move_to_private(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Document> {
        let document = self.relocatable(caller, id).await?;
        self.place(document, None, None).await
    }

    async fn relocatable(&self, caller: &CallerContext, id: &DocumentId) -> AppResult<Document> {
        let document = self.live(caller, id).await?;
        self.access.require_relocation(caller, &document).await?;
        Ok(document)
    }

    /// A folder the caller cannot see is reported as missing.
    async fn editable_folder(&self, caller: &CallerContext, id: &FolderId) -> AppResult<Folder> {
        let missing = || AppError::not_found("folder not found");
        let folder = self.folders.get(&caller.tenant_id, id).await?;
        let folder = folder.ok_or_else(missing)?;
        let role = self.access.folder_role(caller, &folder).await?;
        if role.ok_or_else(missing)? < Role::Editor {
            return Err(AppError::not_authorized("requires edit on the folder"));
        }
        Ok(folder)
    }

    async fn place(
        &self,
        document: Document,
        folder_id: Option<FolderId>,
        teamspace_id: Option<TeamspaceId>,
    ) -> AppResult<Document> {
        let updated_at = self.clock.now();
        self.save(Document {
            folder_id,
            teamspace_id,
            updated_at,
            ..document
        })
        .await
    }

    /// The caller's own root documents outside any teamspace and folder.
    pub async fn list_private(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
    ) -> AppResult<Vec<Document>> {
        self.access
            .require_workspace(caller, workspace, Role::Viewer)
            .await?;
        let mut roots = self
            .documents
            .children(&caller.tenant_id, workspace, None)
            .await?;
        roots.retain(|document| {
            document.teamspace_id.is_none()
                && document.folder_id.is_none()
                && document.created_by == caller.user_id
        });
        Ok(roots)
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

    async fn save(&self, document: Document) -> AppResult<Document> {
        self.documents.update(&document).await?;
        Ok(document)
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

    /// A trashed document the caller may edit, or `otherwise` when it is live.
    async fn trashed(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
        otherwise: &str,
    ) -> AppResult<Document> {
        let document = self.documents.get(&caller.tenant_id, id).await?;
        let document = document.ok_or_else(|| AppError::not_found("document not found"))?;
        if !document.trashed {
            return Err(AppError::validation(otherwise));
        }
        self.access
            .require_document(caller, &document, Role::Editor)
            .await?;
        Ok(document)
    }

    /// Moving a document below itself would detach the whole subtree.
    async fn ensure_not_descendant(
        &self,
        caller: &CallerContext,
        document: &Document,
        candidate: Document,
    ) -> AppResult<()> {
        let mut visited = HashSet::new();
        let mut next = candidate.parent_id;
        while let Some(id) = next.filter(|id| visited.insert(id.clone())) {
            if id == document.id {
                return Err(AppError::validation(
                    "cannot move a document under its own descendant",
                ));
            }
            let parent = self.documents.get(&caller.tenant_id, &id).await?;
            next = parent.and_then(|parent| parent.parent_id);
        }
        Ok(())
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
        let updated_at = self.clock.now();
        let renumbered: Vec<Document> = siblings
            .into_iter()
            .enumerate()
            .map(|(index, sibling)| (position(index), sibling))
            .filter(|(position, sibling)| sibling.position != *position)
            .map(|(position, sibling)| Document {
                position,
                updated_at,
                ..sibling
            })
            .collect();
        if renumbered.is_empty() {
            return Ok(());
        }
        self.documents.update_many(&renumbered).await
    }
}

fn position(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}
