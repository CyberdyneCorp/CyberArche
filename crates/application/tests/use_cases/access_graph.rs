//! The relationship graph gives the same access as the local rules
//! (relationship-permissions spec), also where an item does not fit the folder that it
//! is in (`db/reports/misplaced_items.sql`).

use crate::random_rows::RandomRows;
use chrono::{DateTime, Utc};
use cyberarche_application::authz::AccessControl;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::memory::{
    FixedClock, MemoryAccessChanges, MemoryDocuments, MemoryFolders, MemoryMemberships,
    MemoryRelationships, MemoryShareLinks, MemoryTeamspaces,
};
use cyberarche_application::ports::relationships::{RelationshipBatch, Relationships};
use cyberarche_application::use_cases::access_rows::AccessRows;
use cyberarche_application::use_cases::access_setup::access_model;
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::memberships::{DocumentGrant, FolderGrant, Role, WorkspaceMembership};
use cyberarche_domain::relationships::{ObjectRef, ObjectType};
use cyberarche_domain::teamspaces::{Teamspace, TeamspaceMembership};
use std::collections::BTreeSet;
use std::sync::Arc;

const AT: DateTime<Utc> = DateTime::UNIX_EPOCH;

/// Where an item can be: the workspace, the teamspace and the owner. An owner has nothing
/// by that in a teamspace.
const SCOPES: [(&str, Option<&str>, &str); 4] = [
    ("w-1", Some("t-1"), "olga"),
    ("w-2", Some("t-2"), "olga"),
    ("w-1", None, "olga"),
    ("w-1", None, "pat"),
];

const PEOPLE: [&str; 9] = [
    "in-workspace",
    "in-teamspace-1",
    "in-teamspace-2",
    "on-outer-folders",
    "on-inner-folders",
    "on-documents",
    "olga",
    "pat",
    "nobody",
];

struct Access {
    rows: AccessRows,
    rules: AccessControl,
    by_graph: AccessControl,
    graph: Arc<MemoryRelationships>,
}

impl Access {
    /// The workspaces "w-1" and "w-2" with the teamspaces "t-1" and "t-2".
    async fn new() -> Self {
        let memberships = Arc::new(MemoryMemberships::default());
        let teamspaces = Arc::new(MemoryTeamspaces::default());
        let documents = Arc::new(MemoryDocuments::default());
        let folders = Arc::new(MemoryFolders::of(documents.clone()));
        let rules = AccessControl::new(
            memberships.clone(),
            teamspaces.clone(),
            Arc::new(MemoryShareLinks::default()),
            folders.clone(),
            Arc::new(FixedClock::default()),
        );
        let graph = Arc::new(MemoryRelationships::default());
        graph.write_model(access_model()).await.unwrap();
        let access = Self {
            rows: AccessRows {
                memberships,
                teamspaces,
                folders,
                documents,
            },
            by_graph: rules
                .clone()
                .decided_by(graph.clone(), Arc::new(MemoryAccessChanges::default())),
            rules,
            graph,
        };
        access.add_spaces().await;
        access
    }

    async fn add_spaces(&self) {
        let member = WorkspaceMembership {
            workspace_id: "w-1".into(),
            user_id: "in-workspace".into(),
            role: Role::Annotator,
            granted_at: AT,
        };
        let memberships = &self.rows.memberships;
        memberships.add_workspace_member(&member).await.unwrap();
        self.deliver(ObjectType::Workspace, "w-1").await;
        for (id, workspace, user, role) in [
            ("t-1", "w-1", "in-teamspace-1", Role::Editor),
            ("t-2", "w-2", "in-teamspace-2", Role::Commenter),
        ] {
            let teamspace = Teamspace {
                id: id.into(),
                workspace_id: workspace.into(),
                tenant_id: "acme".into(),
                name: id.into(),
                icon: "T".into(),
                created_by: "olga".into(),
                created_at: AT,
            };
            self.rows.teamspaces.add(&teamspace).await.unwrap();
            let member = TeamspaceMembership {
                teamspace_id: id.into(),
                user_id: user.into(),
                role,
                granted_at: AT,
            };
            self.rows.teamspaces.add_member(&member).await.unwrap();
            self.deliver(ObjectType::Teamspace, id).await;
        }
    }

    async fn add_folder(
        &self,
        id: &str,
        scope: usize,
        parent: Option<&str>,
        grant: (&str, Role),
    ) -> Folder {
        let (workspace, teamspace, owner) = SCOPES[scope];
        let folder = Folder {
            id: id.into(),
            workspace_id: workspace.into(),
            tenant_id: "acme".into(),
            name: id.into(),
            created_by: "nobody".into(),
            created_at: AT,
            teamspace_id: teamspace.map(Into::into),
            parent_folder_id: parent.map(Into::into),
            owner_id: owner.into(),
        };
        self.rows.folders.add(&folder).await.unwrap();
        let grant = FolderGrant {
            folder_id: id.into(),
            user_id: grant.0.into(),
            role: grant.1,
            granted_by: owner.into(),
            granted_at: AT,
        };
        self.rows.folders.add_grant(&grant).await.unwrap();
        self.deliver(ObjectType::Folder, id).await;
        folder
    }

    async fn add_document(&self, id: &str, scope: usize, folder: Option<&str>) -> Document {
        let (workspace, teamspace, owner) = SCOPES[scope];
        let new = NewDocument {
            id: id.into(),
            workspace_id: workspace.into(),
            tenant_id: "acme".into(),
            title: id.into(),
            parent_id: None,
            position: 0,
            created_by: "nobody".into(),
            created_at: AT,
            teamspace_id: teamspace.map(Into::into),
            collection_id: None,
        };
        let document = Document {
            folder_id: folder.map(Into::into),
            owner_id: owner.into(),
            ..Document::create(new).unwrap()
        };
        self.rows.documents.add(&document).await.unwrap();
        let grant = DocumentGrant {
            document_id: id.into(),
            user_id: "on-documents".into(),
            role: Role::Commenter,
            granted_at: AT,
        };
        let memberships = &self.rows.memberships;
        memberships.add_document_grant(&grant).await.unwrap();
        self.deliver(ObjectType::Document, id).await;
        document
    }

    async fn deliver(&self, kind: ObjectType, id: &str) {
        let object = ObjectRef::new(kind, id);
        let writes = self.rows.relationships(&object).await.unwrap();
        let batch = RelationshipBatch {
            writes: writes.into_iter().collect(),
            ..RelationshipBatch::default()
        };
        self.graph.write(&batch).await.unwrap();
    }

    /// The people whose role on a folder differs.
    async fn on_folder(&self, folder: &Folder) -> Vec<String> {
        let mut found = Vec::new();
        for user in PEOPLE {
            let caller = CallerContext::new(user, "acme");
            let local = self.rules.folder_role(&caller, folder).await.unwrap();
            let graph = self.by_graph.folder_role(&caller, folder).await.unwrap();
            found.extend(difference(user, folder.id.as_str(), local, graph));
        }
        found
    }

    async fn on_document(&self, document: &Document) -> Vec<String> {
        let mut found = Vec::new();
        for user in PEOPLE {
            let caller = CallerContext::new(user, "acme");
            let local = self.rules.document_role(&caller, document).await.unwrap();
            let graph = self
                .by_graph
                .document_role(&caller, document)
                .await
                .unwrap();
            found.extend(difference(user, document.id.as_str(), local, graph));
        }
        found
    }
}

fn difference(user: &str, id: &str, local: Option<Role>, graph: Option<Role>) -> Option<String> {
    (local != graph).then(|| format!("{user} on {id}: {local:?}, but {graph:?} in the graph"))
}

/// The scopes by their number in `SCOPES`: "d-0-1-2" is a document of scope 2 in the folder
/// "f-0-1", which has scope 1 and is in "f-0".
#[tokio::test]
async fn the_graph_gives_what_the_local_rules_give_wherever_an_item_is() {
    let access = Access::new().await;
    let mut found = Vec::new();
    for outer in 0..SCOPES.len() {
        let id = format!("d-{outer}");
        let document = access.add_document(&id, outer, None).await;
        found.extend(access.on_document(&document).await);
        let outer_id = format!("f-{outer}");
        let grant = ("on-outer-folders", Role::Viewer);
        let folder = access.add_folder(&outer_id, outer, None, grant).await;
        found.extend(access.on_folder(&folder).await);
        for inner in 0..SCOPES.len() {
            let inner_id = format!("f-{outer}-{inner}");
            let grant = ("on-inner-folders", Role::Owner);
            let folder = access.add_folder(&inner_id, inner, Some(&outer_id), grant);
            found.extend(access.on_folder(&folder.await).await);
            for scope in 0..SCOPES.len() {
                let id = format!("d-{outer}-{inner}-{scope}");
                let document = access.add_document(&id, scope, Some(&inner_id)).await;
                found.extend(access.on_document(&document).await);
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}

/// Random trees with grants, links and organizations, that change and move.
#[tokio::test]
async fn both_evaluators_agree_on_random_rows() {
    let mut seen = BTreeSet::new();
    for seed in 0..40 {
        let graph = Arc::new(MemoryRelationships::default());
        graph.write_model(access_model()).await.unwrap();
        let user = |number| UserId(format!("00000000-0000-4000-8000-00000000000{number}"));
        let users = (0..4).map(user).collect();
        let mut rows = RandomRows::new(seed, "", users, graph).await;
        rows.run(80).await;
        rows.verify().await;
        rows.clear().await;
        seen.append(&mut rows.seen);
    }
    // Nobody having anything would be agreement too.
    assert_eq!(seen.len(), 6, "{seen:?}");
}
