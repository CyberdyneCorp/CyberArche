//! Who has access to a document or folder, and from where (permissions-sharing
//! spec). It lists what is stored. Whether each person is still in the organization
//! is only known when they sign in.

use crate::authz::AccessControl;
use crate::error::{AppError, AppResult};
use crate::kernel::CallerContext;
use crate::ports::folders::FolderRepository;
use crate::ports::repositories::{DocumentRepository, MembershipRepository, WorkspaceRepository};
use crate::ports::sharing::ShareLinkRepository;
use crate::ports::teamspaces::TeamspaceRepository;
use crate::ports::telemetry::Clock;
use crate::use_cases::placement::Placement;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::{DocumentId, FolderId, TeamspaceId, UserId, WorkspaceId};
use cyberarche_domain::memberships::Role;
use indexmap::IndexMap;
use std::cmp::Reverse;
use std::sync::Arc;

/// Something that gives a person a role: a "workspace", "teamspace", "folder",
/// "document", "link", or being the "private_owner" of a document or folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessSource {
    pub kind: &'static str,
    pub id: String,
    /// `None` when the caller may not read it. Links have no name.
    pub name: Option<String>,
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonAccess {
    pub user_id: UserId,
    /// The strongest of the sources.
    pub role: Role,
    pub sources: Vec<AccessSource>,
}

#[derive(Default)]
struct People(IndexMap<UserId, Vec<AccessSource>>);

impl People {
    fn add(&mut self, user: UserId, kind: &'static str, id: &str, name: Option<&str>, role: Role) {
        let source = AccessSource {
            kind,
            id: id.to_owned(),
            name: name.map(str::to_owned),
            role,
        };
        self.0.entry(user).or_default().push(source);
    }

    /// Owning an item and the folders around it counts once, for the first added.
    fn add_owner(&mut self, owner: Option<&UserId>, id: &str, name: Option<&str>) {
        let Some(owner) = owner else {
            return;
        };
        let mut known = self.0.get(owner).into_iter().flatten();
        if !known.any(|source| source.kind == "private_owner") {
            self.add(owner.clone(), "private_owner", id, name, Role::Owner);
        }
    }

    /// The strongest first.
    fn finish(self) -> Vec<PersonAccess> {
        let people = self.0.into_iter().filter_map(|(user_id, sources)| {
            let role = sources.iter().map(|source| source.role).max()?;
            Some(PersonAccess {
                user_id,
                role,
                sources,
            })
        });
        let mut people: Vec<_> = people.collect();
        people.sort_by_key(|person| (Reverse(person.role), person.user_id.clone()));
        people
    }
}

pub struct AccessListUseCases {
    pub documents: Arc<dyn DocumentRepository>,
    pub folders: Arc<dyn FolderRepository>,
    pub workspaces: Arc<dyn WorkspaceRepository>,
    pub memberships: Arc<dyn MembershipRepository>,
    pub teamspaces: Arc<dyn TeamspaceRepository>,
    pub share_links: Arc<dyn ShareLinkRepository>,
    pub placement: Placement,
    pub access: AccessControl,
    pub clock: Arc<dyn Clock>,
}

impl AccessListUseCases {
    pub async fn for_folder(
        &self,
        caller: &CallerContext,
        id: &FolderId,
    ) -> AppResult<Vec<PersonAccess>> {
        let (folder, role) = self.placement.visible_folder(caller, id).await?;
        if role < Role::Owner {
            return Err(AppError::not_authorized("requires owner on the folder"));
        }
        let mut people = People::default();
        if let Some(teamspace) = &folder.teamspace_id {
            self.add_members(caller, &folder.workspace_id, teamspace, &mut people)
                .await?;
        }
        self.add_folders(caller, id, &mut people).await?;
        Ok(people.finish())
    }

    /// For owners in the organization of the document. One from another organization
    /// learns nothing here about the people of this one.
    pub async fn for_document(
        &self,
        caller: &CallerContext,
        id: &DocumentId,
    ) -> AppResult<Vec<PersonAccess>> {
        let document = self.documents.get(&caller.tenant_id, id).await?;
        let document = document.ok_or_else(|| AppError::not_found("document not found"))?;
        self.access
            .require_document(caller, &document, Role::Owner)
            .await?;
        let mut people = People::default();
        if let Some(teamspace) = &document.teamspace_id {
            self.add_members(caller, &document.workspace_id, teamspace, &mut people)
                .await?;
        }
        let title = Some(document.title.as_str());
        people.add_owner(document.private_owner(), id.as_str(), title);
        if let Some(folder) = &document.folder_id {
            self.add_folders(caller, folder, &mut people).await?;
        }
        self.add_direct(&document, &mut people).await?;
        Ok(people.finish())
    }

    async fn add_members(
        &self,
        caller: &CallerContext,
        workspace: &WorkspaceId,
        teamspace: &TeamspaceId,
        people: &mut People,
    ) -> AppResult<()> {
        let is_member = self.access.workspace_role(caller, workspace).await?;
        let name = self.workspaces.get(&caller.tenant_id, workspace).await?;
        let name = name.filter(|_| is_member.is_some()).map(|found| found.name);
        for member in self.memberships.list_workspace_members(workspace).await? {
            let id = workspace.as_str();
            people.add(
                member.user_id,
                "workspace",
                id,
                name.as_deref(),
                member.role,
            );
        }
        let role = self.access.inherited_role(caller, workspace, teamspace);
        let may_read = role.await?.is_some();
        let name = self.teamspaces.get(&caller.tenant_id, teamspace).await?;
        let name = name.filter(|_| may_read).map(|found| found.name);
        for member in self.teamspaces.members(teamspace).await? {
            let id = teamspace.as_str();
            people.add(
                member.user_id,
                "teamspace",
                id,
                name.as_deref(),
                member.role,
            );
        }
        Ok(())
    }

    /// What a folder and those above it give, the innermost first.
    async fn add_folders(
        &self,
        caller: &CallerContext,
        innermost: &FolderId,
        people: &mut People,
    ) -> AppResult<()> {
        let above = self
            .access
            .folders_above(caller, std::slice::from_ref(innermost));
        let above = above.await?;
        let chain = above.chain(Some(innermost));
        let chain: Vec<Folder> = chain.map(|item| item.folder.clone()).collect();
        let ids: Vec<_> = chain.iter().map(|folder| folder.id.clone()).collect();
        let roles = self.access.folder_roles(caller, &chain).await?;
        let grants = self.folders.list_grants(&ids).await?;
        for (folder, role) in chain.iter().zip(roles) {
            let (id, name) = (folder.id.as_str(), role.map(|_| folder.name.as_str()));
            people.add_owner(folder.private_owner(), id, name);
            for grant in grants.iter().filter(|grant| grant.folder_id == folder.id) {
                people.add(grant.user_id.clone(), "folder", id, name, grant.role);
            }
        }
        Ok(())
    }

    async fn add_direct(&self, document: &Document, people: &mut People) -> AppResult<()> {
        let (id, title) = (&document.id, Some(document.title.as_str()));
        for grant in self.memberships.list_document_grants(id).await? {
            people.add(grant.user_id, "document", id.as_str(), title, grant.role);
        }
        let now = self.clock.now();
        let opened = self.share_links.openings_for_document(id).await?;
        for opening in opened
            .into_iter()
            .filter(|opening| opening.link.is_usable(now))
        {
            let (link, role) = (&opening.link.id, opening.link.permission.as_role());
            people.add(opening.user_id, "link", link.as_str(), None, role);
        }
        Ok(())
    }
}
