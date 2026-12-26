//! Random access rows that change at random, and the answers of both evaluators about
//! them (relationship-permissions spec). The same numbers give the same rows, so a
//! failure can be repeated by its seed.
//!
//! The tests of the providers use this file too, for a real Pyloros.

use chrono::Duration;
use cyberarche_application::AppResult;
use cyberarche_application::authz::{AccessControl, BothRules};
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::{
    FixedClock, MemoryAccessChanges, MemoryDocuments, MemoryFolders, MemoryMemberships,
    MemoryShareLinks, MemoryTeamspaces, MemoryWorkspaces, SequentialIds,
};
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_application::ports::relationships::Relationships;
use cyberarche_application::ports::repositories::{
    DocumentRepository, MembershipRepository, WorkspaceRepository,
};
use cyberarche_application::ports::sharing::ShareLinkRepository;
use cyberarche_application::ports::teamspaces::TeamspaceRepository;
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_sync::{AccessSync, SyncState};
use cyberarche_application::use_cases::access_verify::AccessVerify;
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::folders::{Folder, MAX_DEPTH, level, subtree};
use cyberarche_domain::ids::{FolderId, TeamspaceId, TenantId, UserId, WorkspaceId};
use cyberarche_domain::memberships::{DocumentGrant, FolderGrant, Role, WorkspaceMembership};
use cyberarche_domain::placement::{Container, DocumentMove, FolderMove, Scope};
use cyberarche_domain::relationships::{ObjectRef, ObjectType};
use cyberarche_domain::sharing::{ShareLink, ShareLinkOpening, SharePermission};
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use cyberarche_domain::workspaces::Workspace;
use std::collections::BTreeSet;
use std::fmt::Display;
use std::sync::Arc;

const TENANTS: [&str; 2] = ["acme", "globex"];
/// The tenant of each workspace, and the workspace of each teamspace, by their places.
const WORKSPACES: [usize; 3] = [0, 0, 1];
const TEAMSPACES: [usize; 5] = [0, 0, 1, 1, 2];
const ROLES: [Role; 5] = [
    Role::Viewer,
    Role::Commenter,
    Role::Annotator,
    Role::Editor,
    Role::Owner,
];

/// The SplitMix64 generator.
pub struct Random(pub u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        usize::try_from((mixed ^ (mixed >> 31)) % limit as u64).unwrap()
    }

    fn percent(&mut self, chance: usize) -> bool {
        self.below(100) < chance
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> Option<&'a T> {
        (!from.is_empty()).then(|| &from[self.below(from.len())])
    }
}

/// Finds what changed by comparing, as the in-memory rows have no triggers, and delivers
/// it. Returns how many objects there were.
pub async fn deliver_changes(relay: &AccessSync) -> usize {
    let changed = relay.compare().await.unwrap();
    let delivered = relay.deliver_waiting().await.unwrap();
    assert_eq!(delivered, changed);
    delivered
}

fn place_of(id: &impl Display, workspace: &WorkspaceId, container: &Container) -> String {
    let Container { scope, folder_id } = container;
    format!("{id} to {workspace}, {scope:?}, {folder_id:?}")
}

fn given(user: &UserId, role: Role, on: &impl Display) -> String {
    format!("{user} is {role:?} of {on}")
}

/// Where an item is to be, whether or not it fits there.
struct Spot {
    workspace: WorkspaceId,
    tenant: TenantId,
    teamspace: Option<TeamspaceId>,
    owner: UserId,
    folder: Option<FolderId>,
}

pub struct RandomRows {
    random: Random,
    /// Makes the ids of this run its own, in a graph that is used again.
    prefix: String,
    users: Vec<UserId>,
    clock: Arc<FixedClock>,
    workspaces: Arc<MemoryWorkspaces>,
    memberships: Arc<MemoryMemberships>,
    teamspaces: Arc<MemoryTeamspaces>,
    folders: Arc<MemoryFolders>,
    documents: Arc<MemoryDocuments>,
    links: Arc<MemoryShareLinks>,
    relay: AccessSync,
    local: AccessControl,
    graph: AccessControl,
    created: usize,
    /// What was done, for the message of a failure.
    done: Vec<String>,
    /// Every role that somebody had on something.
    pub seen: BTreeSet<Option<Role>>,
}

impl RandomRows {
    pub async fn new(
        seed: u64,
        prefix: &str,
        users: Vec<UserId>,
        relationships: Arc<dyn Relationships>,
    ) -> Self {
        let clock = Arc::new(FixedClock::default());
        let workspaces = Arc::new(MemoryWorkspaces::default());
        let memberships = Arc::new(MemoryMemberships::default());
        let teamspaces = Arc::new(MemoryTeamspaces::default());
        let documents = Arc::new(MemoryDocuments::default());
        let folders = Arc::new(MemoryFolders::of(documents.clone()));
        let links = Arc::new(MemoryShareLinks::default());
        let changes = Arc::new(MemoryAccessChanges::of(
            workspaces.clone(),
            teamspaces.clone(),
            folders.clone(),
            documents.clone(),
        ));
        let relay = AccessSync {
            changes: changes.clone(),
            rows: AccessRows {
                memberships: memberships.clone(),
                teamspaces: teamspaces.clone(),
                folders: folders.clone(),
                documents: documents.clone(),
            },
            relationships: relationships.clone(),
            clock: clock.clone(),
            ids: Arc::new(SequentialIds::default()),
            state: SyncState::default(),
        };
        let local = AccessControl::new(
            memberships.clone(),
            teamspaces.clone(),
            links.clone(),
            folders.clone(),
            clock.clone(),
        );
        let rows = Self {
            random: Random(seed),
            prefix: prefix.to_owned(),
            users,
            clock,
            workspaces,
            memberships,
            teamspaces,
            folders,
            documents,
            links,
            relay,
            graph: local.clone().decided_by(relationships, changes),
            local,
            created: 0,
            done: vec![format!("seed {seed}")],
            seen: BTreeSet::new(),
        };
        rows.add_spaces().await;
        rows
    }

    async fn add_spaces(&self) {
        for (number, tenant) in WORKSPACES.into_iter().enumerate() {
            let workspace = Workspace {
                id: self.workspace(number),
                tenant_id: TENANTS[tenant].into(),
                name: "WS".into(),
                created_by: self.users[0].clone(),
                created_at: self.clock.now(),
                rag_project_slug: None,
            };
            self.workspaces.add(&workspace).await.unwrap();
        }
        for (number, workspace) in TEAMSPACES.into_iter().enumerate() {
            let teamspace = Teamspace {
                id: self.teamspace(number),
                workspace_id: self.workspace(workspace),
                tenant_id: TENANTS[WORKSPACES[workspace]].into(),
                name: "Team".into(),
                icon: "T".into(),
                created_by: self.users[0].clone(),
                created_at: self.clock.now(),
            };
            self.teamspaces.add(&teamspace).await.unwrap();
        }
    }

    fn workspace(&self, number: usize) -> WorkspaceId {
        format!("{}w{number}", self.prefix).into()
    }

    fn teamspace(&self, number: usize) -> TeamspaceId {
        format!("{}t{number}", self.prefix).into()
    }

    fn user(&mut self) -> UserId {
        self.random.pick(&self.users).unwrap().clone()
    }

    fn role(&mut self) -> Role {
        ROLES[self.random.below(ROLES.len())]
    }

    fn new_id(&mut self, kind: &str) -> String {
        self.created += 1;
        format!("{}{kind}{}", self.prefix, self.created)
    }

    async fn all_folders(&self) -> Vec<Folder> {
        let mut all = Vec::new();
        for (number, tenant) in WORKSPACES.into_iter().enumerate() {
            let (tenant, workspace) = (TENANTS[tenant].into(), self.workspace(number));
            let found = self.folders.list_for_workspace(&tenant, &workspace).await;
            all.extend(found.unwrap());
        }
        all
    }

    /// Those in the trash included.
    async fn all_documents(&self) -> Vec<Document> {
        let mut all = Vec::new();
        for (number, tenant) in WORKSPACES.into_iter().enumerate() {
            let (tenant, workspace) = (TENANTS[tenant].into(), self.workspace(number));
            let live = self.documents.list_in_workspace(&tenant, &workspace).await;
            all.extend(live.unwrap());
            let trashed = self.documents.list_trashed(&tenant, &workspace).await;
            all.extend(trashed.unwrap());
        }
        all
    }

    async fn some_folder(&mut self) -> Option<Folder> {
        let all = self.all_folders().await;
        self.random.pick(&all).cloned()
    }

    async fn some_document(&mut self) -> Option<Document> {
        let all = self.all_documents().await;
        self.random.pick(&all).cloned()
    }

    /// Anywhere in an organization, or in the given one. The folder is often of another
    /// workspace, teamspace or owner (`db/reports/misplaced_items.sql`).
    async fn spot(&mut self, tenant: Option<TenantId>) -> Spot {
        let is_in = |number: &usize| {
            let expected = tenant.as_ref().map(TenantId::as_str);
            expected.is_none_or(|expected| TENANTS[WORKSPACES[*number]] == expected)
        };
        let workspaces: Vec<_> = (0..WORKSPACES.len()).filter(is_in).collect();
        let workspace = *self.random.pick(&workspaces).unwrap();
        let tenant = TenantId::from(TENANTS[WORKSPACES[workspace]]);
        let workspace = self.workspace(workspace);
        let teamspaces = self.teamspaces.list_for_workspace(&tenant, &workspace);
        let teamspaces = teamspaces.await.unwrap();
        let teamspace = self.random.pick(&teamspaces);
        let teamspace = teamspace.filter(|_| self.random.percent(50));
        let mut folders = self.all_folders().await;
        folders.retain(|folder| folder.tenant_id == tenant);
        let folder = self.random.pick(&folders).cloned();
        let folder = folder.filter(|_| self.random.percent(75));
        Spot {
            workspace,
            tenant,
            teamspace: teamspace.map(|teamspace| teamspace.id.clone()),
            owner: self.user(),
            folder: folder.map(|folder| folder.id),
        }
    }

    /// Changes something at random. Now and then that is impossible and nothing changes.
    async fn change(&mut self) {
        let what = self.random.below(100);
        let done = match what {
            0..12 => self.put_folder(None).await,
            12..26 => self.put_document(None).await,
            26..74 => self.change_access(what).await,
            74..76 => self.wait(),
            76..80 => self.misplace_folder().await,
            80..84 => self.misplace_document().await,
            84..89 => self.move_folder().await,
            89..94 => self.move_document().await,
            94..97 => self.delete_folder().await,
            97..99 => self.purge_document().await,
            _ => self.delete_teamspace().await,
        };
        self.done
            .push(done.unwrap_or_else(|| format!("nothing ({what})")));
    }

    async fn change_access(&mut self, what: usize) -> Option<String> {
        match what {
            26..36 => self.change_workspace_member().await,
            36..46 => self.change_teamspace_member().await,
            46..58 => self.change_folder_grant().await,
            58..66 => self.change_document_grant().await,
            _ => self.change_link().await,
        }
    }

    /// Adds a folder, or puts one somewhere else.
    async fn put_folder(&mut self, known: Option<Folder>) -> Option<String> {
        let tenant = known.as_ref().map(|folder| folder.tenant_id.clone());
        let spot = self.spot(tenant).await;
        let id = known.map(|folder| folder.id);
        let all = self.all_folders().await;
        if let Some(parent) = &spot.folder {
            let moved = id.as_ref().map(|id| subtree(&all, id)).unwrap_or_default();
            let height = moved.iter().map(|(_, level)| *level).max().unwrap_or(1);
            let is_cycle = moved.iter().any(|(folder, _)| folder.id == *parent);
            if is_cycle || level(&all, parent) + height > MAX_DEPTH {
                return None;
            }
        }
        let folder = Folder {
            id: id.unwrap_or_else(|| self.new_id("f").into()),
            workspace_id: spot.workspace,
            tenant_id: spot.tenant,
            name: "Folder".into(),
            created_by: self.users[0].clone(),
            created_at: self.clock.now(),
            teamspace_id: spot.teamspace,
            parent_folder_id: spot.folder,
            owner_id: spot.owner,
        };
        self.folders.add(&folder).await.unwrap();
        Some(place_of(
            &folder.id,
            &folder.workspace_id,
            &folder.container(),
        ))
    }

    async fn put_document(&mut self, known: Option<Document>) -> Option<String> {
        let tenant = known.as_ref().map(|document| document.tenant_id.clone());
        let spot = self.spot(tenant).await;
        let id = known.map(|document| document.id);
        let new = NewDocument {
            id: id.unwrap_or_else(|| self.new_id("d").into()),
            workspace_id: spot.workspace,
            tenant_id: spot.tenant,
            title: "Document".into(),
            parent_id: None,
            position: 0,
            created_by: self.users[0].clone(),
            created_at: self.clock.now(),
            teamspace_id: spot.teamspace,
            collection_id: None,
        };
        let document = Document {
            folder_id: spot.folder,
            owner_id: spot.owner,
            ..Document::create(new).unwrap()
        };
        self.documents.add(&document).await.unwrap();
        Some(place_of(
            &document.id,
            &document.workspace_id,
            &document.container(),
        ))
    }

    async fn change_workspace_member(&mut self) -> Option<String> {
        let number = self.random.below(WORKSPACES.len());
        let (workspace_id, user_id) = (self.workspace(number), self.user());
        if self.random.percent(40) {
            let removed = self
                .memberships
                .remove_workspace_member(&workspace_id, &user_id);
            removed.await.unwrap();
            return Some(format!("{user_id} leaves {workspace_id}"));
        }
        let member = WorkspaceMembership {
            workspace_id,
            user_id,
            role: self.role(),
            granted_at: self.clock.now(),
        };
        let added = self.memberships.add_workspace_member(&member).await;
        added.unwrap();
        Some(given(&member.user_id, member.role, &member.workspace_id))
    }

    async fn change_teamspace_member(&mut self) -> Option<String> {
        let number = self.random.below(TEAMSPACES.len());
        let (teamspace_id, user_id) = (self.teamspace(number), self.user());
        // It may be deleted by now.
        self.teamspaces
            .get_any_tenant(&teamspace_id)
            .await
            .unwrap()?;
        if self.random.percent(40) {
            let removed = self.teamspaces.remove_member(&teamspace_id, &user_id);
            removed.await.unwrap();
            return Some(format!("{user_id} leaves {teamspace_id}"));
        }
        let member = TeamspaceMembership {
            teamspace_id,
            user_id,
            role: self.role(),
            granted_at: self.clock.now(),
        };
        self.teamspaces.add_member(&member).await.unwrap();
        Some(given(&member.user_id, member.role, &member.teamspace_id))
    }

    async fn change_folder_grant(&mut self) -> Option<String> {
        let folder_id = self.some_folder().await?.id;
        let user_id = self.user();
        if self.random.percent(35) {
            let removed = self.folders.remove_grant(&folder_id, &user_id).await;
            let removed = removed.unwrap();
            return removed.then(|| format!("{user_id} loses {folder_id}"));
        }
        let grant = FolderGrant {
            folder_id,
            granted_by: user_id.clone(),
            user_id,
            role: self.role(),
            granted_at: self.clock.now(),
        };
        self.folders.add_grant(&grant).await.unwrap();
        Some(given(&grant.user_id, grant.role, &grant.folder_id))
    }

    async fn change_document_grant(&mut self) -> Option<String> {
        let document_id = self.some_document().await?.id;
        let user_id = self.user();
        if self.random.percent(35) {
            let removed = self
                .memberships
                .remove_document_grant(&document_id, &user_id);
            let removed = removed.await.unwrap();
            return removed.then(|| format!("{user_id} loses {document_id}"));
        }
        let grant = DocumentGrant {
            document_id,
            user_id,
            role: self.role(),
            granted_at: self.clock.now(),
        };
        self.memberships.add_document_grant(&grant).await.unwrap();
        Some(given(&grant.user_id, grant.role, &grant.document_id))
    }

    async fn change_link(&mut self) -> Option<String> {
        let document_id = self.some_document().await?.id;
        let links = self.links.list_for_document(&document_id).await.unwrap();
        if let Some(link) = self.random.pick(&links).cloned()
            && self.random.percent(30)
        {
            let revoked = link.revoke(self.clock.now());
            self.links.update(&revoked).await.unwrap();
            return Some(format!("revoke {}", revoked.id));
        }
        let (now, user_id) = (self.clock.now(), self.user());
        let expires = self.random.percent(50);
        let permissions = [
            SharePermission::View,
            SharePermission::Comment,
            SharePermission::Edit,
        ];
        let link = ShareLink {
            id: self.new_id("l").into(),
            document_id,
            permission: permissions[self.random.below(permissions.len())],
            created_by: user_id.clone(),
            created_at: now,
            expires_at: expires.then(|| now + Duration::seconds(60)),
            revoked_at: None,
        };
        self.links.add(&link).await.unwrap();
        let opening = ShareLinkOpening {
            link,
            user_id,
            opened_at: now,
        };
        self.links.add_opening(&opening).await.unwrap();
        let ShareLinkOpening { link, user_id, .. } = opening;
        let (id, role, document) = (link.id, link.permission.as_role(), link.document_id);
        Some(format!(
            "{user_id} opens {id} as {role:?} of {document}, expiring: {expires}"
        ))
    }

    /// Links expire.
    fn wait(&self) -> Option<String> {
        self.clock.tick(40);
        Some("40 seconds pass".into())
    }

    async fn misplace_folder(&mut self) -> Option<String> {
        let folder = self.some_folder().await?;
        self.put_folder(Some(folder)).await
    }

    async fn misplace_document(&mut self) -> Option<String> {
        let document = self.some_document().await?;
        self.put_document(Some(document)).await
    }

    /// A place that the rules allow for an item of the workspace: in a folder and of the
    /// same scope, or in none.
    async fn container(&mut self, workspace: &WorkspaceId) -> Container {
        let mut folders = self.all_folders().await;
        folders.retain(|folder| folder.workspace_id == *workspace);
        match self.random.pick(&folders).cloned() {
            Some(folder) if self.random.percent(80) => folder.inside(),
            _ => Container {
                scope: Scope::Private(self.user()),
                folder_id: None,
            },
        }
    }

    /// With everything inside, as the service does it.
    async fn move_folder(&mut self) -> Option<String> {
        let folder = self.some_folder().await?;
        let to = self.container(&folder.workspace_id).await;
        let relocation = FolderMove { folder, to };
        let moved = self.folders.relocate(&relocation).await.ok()?;
        let place = place_of(&moved.id, &moved.workspace_id, &moved.container());
        Some(format!("move {place}"))
    }

    async fn move_document(&mut self) -> Option<String> {
        let document = self.some_document().await?;
        let relocation = DocumentMove {
            to: self.container(&document.workspace_id).await,
            parent_id: None,
            position: 0,
            at: self.clock.now(),
            document,
        };
        let moved = self.documents.relocate(&relocation).await.ok()?;
        let place = place_of(&moved.id, &moved.workspace_id, &moved.container());
        Some(format!("move {place}"))
    }

    async fn delete_folder(&mut self) -> Option<String> {
        let folder = self.some_folder().await?;
        let now = self.clock.now();
        let deleted = self.folders.delete_with_documents(&folder, now).await;
        deleted.ok()?;
        Some(format!("delete {}", folder.id))
    }

    async fn purge_document(&mut self) -> Option<String> {
        let document = self.some_document().await?;
        let now = self.clock.now();
        let trashed = self.documents.set_trashed(&document, true, now).await;
        let purged = self.documents.purge(&trashed.unwrap()).await.unwrap();
        Some(format!("purge {purged:?}"))
    }

    async fn delete_teamspace(&mut self) -> Option<String> {
        let number = self.random.below(TEAMSPACES.len());
        let id = self.teamspace(number);
        let teamspace = self.teamspaces.get_any_tenant(&id).await.unwrap()?;
        let (tenant, now) = (&teamspace.tenant_id, self.clock.now());
        let trashed = self.documents.trash_teamspace(&teamspace, now).await;
        trashed.unwrap();
        for folder in self.folders.list_for_teamspace(tenant, &id).await.unwrap() {
            // One inside another is gone with it.
            let _ = self.folders.delete_with_documents(&folder, now).await;
        }
        for mut document in self.all_documents().await {
            // From an earlier stay in the trash.
            if document.teamspace_id.as_ref() == Some(&id) {
                document.teamspace_id = None;
                self.documents.add(&document).await.unwrap();
            }
        }
        self.teamspaces.delete(tenant, &id).await.unwrap();
        Some(format!("delete {id}"))
    }

    /// Changes the rows so many times, and compares both evaluators about everybody and
    /// everything after every few of them.
    pub async fn run(&mut self, changes: usize) {
        for number in 0..changes {
            self.change().await;
            if number % 4 == 3 {
                deliver_changes(&self.relay).await;
                self.compare().await;
            }
        }
    }

    /// The command that compares everything finds nothing either.
    pub async fn verify(&self) {
        deliver_changes(&self.relay).await;
        let (rows, changes) = (self.relay.rows.clone(), self.relay.changes.clone());
        let verify = AccessVerify {
            both: BothRules::new(rows, self.relay.relationships.clone(), changes),
            workspaces: self.workspaces.clone(),
        };
        let found = verify.run().await.unwrap();
        assert!(found.is_passed(), "{found:#?} after {:#?}", self.done);
        assert!(found.pairs > 0 && found.not_accounts.is_empty());
    }

    /// Deletes all rows, after which the graph has nothing of them.
    pub async fn clear(&mut self) {
        let mut objects = Vec::new();
        for kind in ObjectType::ALL {
            let known = self.relay.changes.objects(kind, None, usize::MAX).await;
            let known = known.unwrap().into_iter();
            objects.extend(known.map(|id| ObjectRef::new(kind, id)));
        }
        assert!(!objects.is_empty());
        self.delete_items().await;
        self.delete_spaces().await;
        deliver_changes(&self.relay).await;
        for object in objects {
            let left = self.relay.relationships.of_object(&object).await.unwrap();
            assert!(left.is_empty(), "{left:?} after {:#?}", self.done);
        }
    }

    async fn delete_items(&self) {
        for document in self.all_documents().await {
            let at = self.clock.now();
            let trashed = self.documents.set_trashed(&document, true, at).await;
            self.documents.purge(&trashed.unwrap()).await.unwrap();
        }
        for folder in self.all_folders().await {
            let deleted = self.folders.delete(&folder.tenant_id, &folder.id).await;
            deleted.unwrap();
        }
    }

    /// The teamspaces, and the members of the workspaces.
    async fn delete_spaces(&self) {
        for (number, workspace) in TEAMSPACES.into_iter().enumerate() {
            let tenant = TENANTS[WORKSPACES[workspace]].into();
            let id = self.teamspace(number);
            self.teamspaces.delete(&tenant, &id).await.unwrap();
        }
        for workspace in (0..WORKSPACES.len()).map(|number| self.workspace(number)) {
            for user in &self.users {
                let removed = self.memberships.remove_workspace_member(&workspace, user);
                removed.await.unwrap();
            }
        }
    }

    async fn compare(&mut self) {
        let (folders, documents) = (self.all_folders().await, self.all_documents().await);
        for user in self.users.clone() {
            for tenant in TENANTS {
                let caller = CallerContext::new(user.clone(), tenant);
                let local = answers(&self.local, &caller, &folders, &documents).await;
                let graph = answers(&self.graph, &caller, &folders, &documents).await;
                let context = || format!("{caller:?} after {:#?}", self.done);
                assert_eq!(graph.unwrap(), local.unwrap(), "{}", context());
                self.compare_alone(&caller, &folders, &documents).await;
                self.compare_spaces(&caller).await;
            }
        }
    }

    /// One item is asked about in another way than several.
    async fn compare_alone(
        &mut self,
        caller: &CallerContext,
        folders: &[Folder],
        documents: &[Document],
    ) {
        if let Some(folder) = self.random.pick(folders) {
            let local = self.local.folder_role(caller, folder).await.unwrap();
            let graph = self.graph.folder_role(caller, folder).await.unwrap();
            assert_eq!(graph, local, "{caller:?}, {folder:?}, {:#?}", self.done);
        }
        if let Some(document) = self.random.pick(documents) {
            let local = self.local.document_role(caller, document).await.unwrap();
            let graph = self.graph.document_role(caller, document).await.unwrap();
            assert_eq!(graph, local, "{caller:?}, {document:?}, {:#?}", self.done);
            self.seen.insert(local);
        }
    }

    async fn compare_spaces(&self, caller: &CallerContext) {
        for (number, workspace) in TEAMSPACES.into_iter().enumerate() {
            let (id, workspace) = (self.teamspace(number), self.workspace(workspace));
            let mut roles = Vec::new();
            let is_there = self.teamspaces.get_any_tenant(&id).await.unwrap().is_some();
            for access in [&self.local, &self.graph] {
                let of_workspace = access.workspace_role(caller, &workspace).await.unwrap();
                let of_teamspace = match is_there {
                    true => access
                        .inherited_role(caller, &workspace, &id)
                        .await
                        .unwrap(),
                    false => None,
                };
                roles.push((of_workspace, of_teamspace));
            }
            assert_eq!(roles[1], roles[0], "{caller:?}, {id}, {:#?}", self.done);
        }
    }
}

type Answers = (Vec<Option<Role>>, Vec<Option<Role>>, Vec<Document>);

/// The roles on all folders and documents, and the documents to be seen.
async fn answers(
    access: &AccessControl,
    caller: &CallerContext,
    folders: &[Folder],
    documents: &[Document],
) -> AppResult<Answers> {
    Ok((
        access.folder_roles(caller, folders).await?,
        access.document_roles(caller, documents).await?,
        access.visible(caller, documents.to_vec()).await?,
    ))
}
