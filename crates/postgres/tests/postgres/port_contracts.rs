//! One behaviour for the in-memory and the PostgreSQL adapter of each port.

use crate::support::*;
use cyberarche_application::memory::*;
use cyberarche_application::ports::annotations::AnnotationRepository;
use cyberarche_application::ports::api_keys::ApiKeyRepository;
use cyberarche_application::ports::collections::CollectionRepository;
use cyberarche_application::ports::crdt::UpdateLog;
use cyberarche_application::ports::folders::FolderRepository;
use cyberarche_application::ports::mcp::ConnectorRepository;
use cyberarche_application::ports::repositories::*;
use cyberarche_application::ports::sharing::ShareLinkRepository;
use cyberarche_application::ports::teamspaces::{FavoriteRepository, TeamspaceRepository};
use cyberarche_domain::DomainError;
use cyberarche_domain::annotations::{Anchor, Annotation, AnnotationColour};
use cyberarche_domain::api_keys::ApiKey;
use cyberarche_domain::collections::{PropertyDef, PropertyType, View, ViewKind};
use cyberarche_domain::connectors::Connector;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::{Folder, MAX_DEPTH};
use cyberarche_domain::ids::{FolderId, UserId};
use cyberarche_domain::memberships::{DocumentGrant, FolderGrant, Role, WorkspaceMembership};
use cyberarche_domain::placement::{Container, DocumentMove, FolderMove, Scope};
use cyberarche_domain::sharing::{ShareLink, ShareLinkOpening, SharePermission};
use cyberarche_domain::teamspaces::TeamspaceMembership;
use cyberarche_postgres::*;
use serde_json::json;
use std::sync::Arc;

macro_rules! assert_fails {
    ($result:expr, $variant:ident) => {{
        let result = $result;
        let error = result.as_ref().err().and_then(|error| error.domain());
        assert!(
            matches!(error, Some(DomainError::$variant(_))),
            "{result:?}"
        );
    }};
}

struct Adapters {
    workspaces: Box<dyn WorkspaceRepository>,
    documents: Arc<dyn DocumentRepository>,
    updates: Box<dyn UpdateLog>,
    api_keys: Box<dyn ApiKeyRepository>,
    teamspaces: Box<dyn TeamspaceRepository>,
    collections: Box<dyn CollectionRepository>,
    favorites: Box<dyn FavoriteRepository>,
    memberships: Box<dyn MembershipRepository>,
    share_links: Box<dyn ShareLinkRepository>,
    connectors: Box<dyn ConnectorRepository>,
    folders: Box<dyn FolderRepository>,
    annotations: Box<dyn AnnotationRepository>,
    /// Kept so that the database outlives its adapters; absent in memory.
    database: Option<TestDatabase>,
}

impl Adapters {
    fn memory() -> Self {
        let documents = Arc::new(MemoryDocuments::default());
        Self {
            workspaces: Box::new(MemoryWorkspaces::default()),
            documents: documents.clone(),
            updates: Box::new(MemoryUpdateLog::new(Arc::new(FixedClock::default()))),
            api_keys: Box::new(MemoryApiKeys::default()),
            teamspaces: Box::new(MemoryTeamspaces::default()),
            collections: Box::new(MemoryCollections::default()),
            favorites: Box::new(MemoryFavorites::default()),
            memberships: Box::new(MemoryMemberships::default()),
            share_links: Box::new(MemoryShareLinks::default()),
            connectors: Box::new(MemoryConnectors::default()),
            folders: Box::new(MemoryFolders::of(documents)),
            annotations: Box::new(MemoryAnnotations::default()),
            database: None,
        }
    }

    async fn postgres() -> Option<Self> {
        let db = TestDatabase::create().await?;
        Some(Self {
            workspaces: Box::new(PostgresWorkspaces(db.clone())),
            documents: Arc::new(PostgresDocuments(db.clone())),
            updates: Box::new(PostgresUpdateLog(db.clone())),
            api_keys: Box::new(PostgresApiKeys(db.clone())),
            teamspaces: Box::new(PostgresTeamspaces(db.clone())),
            collections: Box::new(PostgresCollections(db.clone())),
            favorites: Box::new(PostgresFavorites(db.clone())),
            memberships: Box::new(PostgresMemberships(db.clone())),
            share_links: Box::new(PostgresShareLinks(db.clone())),
            connectors: Box::new(PostgresConnectors(db.clone())),
            folders: Box::new(PostgresFolders(db.clone())),
            annotations: Box::new(PostgresAnnotations(db.clone())),
            database: Some(db),
        })
    }

    /// Both kinds, each with the workspace "ws-1".
    async fn all() -> Vec<Self> {
        let mut all = vec![Self::memory()];
        all.extend(Self::postgres().await);
        for adapters in &all {
            adapters.workspaces.add(&workspace("ws-1")).await.unwrap();
        }
        all
    }

    async fn document(&self, id: &str) -> Option<Document> {
        self.documents.get(&acme(), &id.into()).await.unwrap()
    }
}

async fn trash(adapters: &Adapters, id: &str) -> Document {
    let document = adapters.document(id).await.unwrap();
    let trashed = adapters.documents.set_trashed(&document, true, now());
    trashed.await.unwrap()
}

fn ids(documents: &[Document]) -> Vec<&str> {
    documents
        .iter()
        .map(|document| document.id.as_str())
        .collect()
}

#[tokio::test]
async fn workspace_repository_contract() {
    for adapters in Adapters::all().await {
        let repository = adapters.workspaces;
        let found = repository.get(&acme(), &ws_1()).await.unwrap();
        assert_eq!(found, Some(workspace("ws-1")));
        assert_eq!(repository.get(&globex(), &ws_1()).await.unwrap(), None);
        let found = repository.get_any_tenant(&ws_1()).await.unwrap();
        assert_eq!(found, Some(workspace("ws-1")));
        assert_eq!(
            repository.get_any_tenant(&"none".into()).await.unwrap(),
            None
        );
        assert_eq!(repository.list_for_tenant(&acme()).await.unwrap().len(), 1);

        let mut renamed = workspace("ws-1");
        renamed.name = "Renamed".into();
        renamed.rag_project_slug = Some("ws-slug".into());
        repository.update(&renamed).await.unwrap();
        assert_eq!(
            repository.get(&acme(), &ws_1()).await.unwrap(),
            Some(renamed)
        );
    }
}

#[tokio::test]
async fn document_repository_contract() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        let titled = |id: &str, title: &str, position| Document {
            title: title.into(),
            position,
            ..document(id)
        };
        repository
            .add(&titled("d-1", "Alpha Plan", 1))
            .await
            .unwrap();
        repository
            .add(&titled("d-2", "beta plan", 0))
            .await
            .unwrap();

        assert_eq!(adapters.document("d-1").await.unwrap().title, "Alpha Plan");
        assert_eq!(
            repository.get(&globex(), &"d-1".into()).await.unwrap(),
            None
        );
        assert!(
            repository
                .get_any_tenant(&"d-1".into())
                .await
                .unwrap()
                .is_some()
        );
        let ordered = repository.children(&acme(), &ws_1(), None).await.unwrap();
        assert_eq!(ids(&ordered), ["d-2", "d-1"]);
        let found = repository
            .search_by_title(&acme(), "PLAN", 0, 20)
            .await
            .unwrap();
        assert_eq!(found.len(), 2);

        let first = adapters.document("d-1").await.unwrap();
        repository.set_trashed(&first, true, now()).await.unwrap();
        let trash = repository.list_trashed(&acme(), &ws_1()).await.unwrap();
        assert_eq!(ids(&trash), ["d-1"]);
        let left = repository.children(&acme(), &ws_1(), None).await.unwrap();
        assert_eq!(ids(&left), ["d-2"]);
        let found = repository
            .search_by_title(&acme(), "alpha", 0, 20)
            .await
            .unwrap();
        assert!(found.is_empty());
    }
}

#[tokio::test]
async fn title_search_pages_contract() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        // Equal titles, so only the id orders them.
        for id in ["d-3", "d-1", "d-2"] {
            repository.add(&document(id)).await.unwrap();
        }
        let page = async |offset, limit| {
            let tenant = acme();
            let found = repository.search_by_title(&tenant, "doc", offset, limit);
            found.await.unwrap()
        };
        assert_eq!(ids(&page(0, 2).await), ["d-1", "d-2"]);
        assert_eq!(ids(&page(2, 2).await), ["d-3"]);
        assert!(page(3, 2).await.is_empty());
    }
}

#[tokio::test]
async fn documents_of_any_tenant_contract() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        let foreign = Document {
            tenant_id: globex(),
            ..document("d-2")
        };
        for document in [&document("d-1"), &foreign, &document("d-3")] {
            repository.add(document).await.unwrap();
        }
        let wanted = ["d-1", "d-2", "missing"].map(Into::into);
        let mut found = repository.get_many_any_tenant(&wanted).await.unwrap();
        found.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(found, [document("d-1"), foreign]);
        let nothing = repository.get_many_any_tenant(&[]).await.unwrap();
        assert!(nothing.is_empty());
    }
}

#[tokio::test]
async fn update_log_contract() {
    for adapters in Adapters::all().await {
        adapters.documents.add(&document("d-1")).await.unwrap();
        let (log, id) = (&adapters.updates, "d-1".into());
        let first = log.append(&id, b"u1", Some("alice")).await.unwrap();
        let second = log.append(&id, b"u2", Some("agent:alice")).await.unwrap();
        assert!(second.seq > first.seq);
        assert_eq!(log.count(&id).await.unwrap(), 2);
        assert_eq!(
            log.list_for_document(&id).await.unwrap(),
            [first, second.clone()]
        );

        log.replace_with(&id, b"merged", second.seq).await.unwrap();
        let left = log.list_for_document(&id).await.unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].update, b"merged");
        assert_eq!(left[0].origin.as_deref(), Some("compaction"));
    }
}

#[tokio::test]
async fn api_key_repository_contract() {
    for adapters in Adapters::all().await {
        let repository = adapters.api_keys;
        let key = ApiKey {
            id: "k-1".into(),
            tenant_id: acme(),
            user_id: alice(),
            name: "Laptop".into(),
            secret_hash: "hash-1".into(),
            prefix: "cak_abcd1234…".into(),
            created_at: now(),
            expires_at: Some(minutes_later(60)),
            revoked_at: None,
            last_used_at: None,
        };
        repository.add(&key).await.unwrap();
        assert_eq!(
            repository.by_hash("hash-1").await.unwrap(),
            Some(key.clone())
        );
        assert_eq!(repository.by_hash("nope").await.unwrap(), None);
        assert!(repository.get(&alice(), "k-1").await.unwrap().is_some());
        assert!(repository.get(&bob(), "k-1").await.unwrap().is_none());
        let listed = repository.list_for_user(&acme(), &alice()).await.unwrap();
        assert_eq!(listed, std::slice::from_ref(&key));

        let used = key.revoke(now()).touched(now());
        repository.update(&used).await.unwrap();
        assert_eq!(repository.by_hash("hash-1").await.unwrap(), Some(used));
    }
}

#[tokio::test]
async fn teamspace_repository_contract() {
    for adapters in Adapters::all().await {
        let repository = adapters.teamspaces;
        let id = "ts-1".into();
        repository.add(&teamspace("ts-1")).await.unwrap();
        assert_eq!(
            repository.get(&acme(), &id).await.unwrap(),
            Some(teamspace("ts-1"))
        );
        assert_eq!(repository.get(&globex(), &id).await.unwrap(), None);
        let any = async |id: &str| repository.get_any_tenant(&id.into()).await.unwrap();
        assert_eq!(any("ts-1").await, Some(teamspace("ts-1")));
        assert_eq!(any("missing").await, None);
        let listed = repository
            .list_for_workspace(&acme(), &ws_1())
            .await
            .unwrap();
        assert_eq!(listed, [teamspace("ts-1")]);

        let member = |user: UserId, role| TeamspaceMembership {
            teamspace_id: "ts-1".into(),
            user_id: user,
            role,
            granted_at: now(),
        };
        let viewer = member(bob(), Role::Viewer);
        repository.add_member(&viewer).await.unwrap();
        let editor = member(bob(), Role::Editor);
        repository.add_member(&editor).await.unwrap();
        let found = repository.member_role(&id, &bob()).await.unwrap();
        assert_eq!(found, Some(editor.clone()));
        assert_eq!(repository.member_role(&id, &carol()).await.unwrap(), None);
        assert_eq!(repository.members(&id).await.unwrap(), [editor]);
        let mine = repository
            .teamspaces_for_user(&acme(), &ws_1(), &bob())
            .await;
        assert_eq!(mine.unwrap(), [teamspace("ts-1")]);
        repository.remove_member(&id, &bob()).await.unwrap();
        assert_eq!(repository.member_role(&id, &bob()).await.unwrap(), None);

        repository
            .add_member(&member(alice(), Role::Owner))
            .await
            .unwrap();
        repository.delete(&globex(), &id).await.unwrap();
        assert!(repository.get(&acme(), &id).await.unwrap().is_some());
        repository.delete(&acme(), &id).await.unwrap();
        assert_eq!(repository.get(&acme(), &id).await.unwrap(), None);
        assert!(
            repository
                .list_for_workspace(&acme(), &ws_1())
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(repository.member_role(&id, &alice()).await.unwrap(), None);
    }
}

#[tokio::test]
async fn document_teamspace_listing_contract() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        let inside = |id: &str| Document {
            teamspace_id: Some("ts-1".into()),
            ..document(id)
        };
        repository.add(&inside("d-1")).await.unwrap();
        repository.add(&document("d-2")).await.unwrap();
        let listed = repository
            .list_for_teamspace(&acme(), &"ts-1".into())
            .await
            .unwrap();
        assert_eq!(listed, [inside("d-1")]);
        assert_eq!(adapters.document("d-2").await.unwrap().teamspace_id, None);

        let relocation = moving(&adapters, "d-2", in_teamspace(None)).await;
        let moved = repository.relocate(&relocation).await.unwrap();
        assert_eq!(moved.teamspace_id, Some("ts-1".into()));
        let listed = repository
            .list_for_teamspace(&acme(), &"ts-1".into())
            .await
            .unwrap();
        assert_eq!(listed.len(), 2);
    }
}

#[tokio::test]
async fn collection_repository_contract() {
    for adapters in Adapters::all().await {
        let repository = adapters.collections;
        let id = "col-1".into();
        let mut tasks = collection("col-1", "Tasks");
        tasks.views = vec![View::new("view-1", "Table", ViewKind::Table)];
        repository.add(&tasks).await.unwrap();
        assert_eq!(
            repository.get(&acme(), &id).await.unwrap(),
            Some(tasks.clone())
        );
        assert_eq!(repository.get(&globex(), &id).await.unwrap(), None);
        let listed = repository
            .list_in_workspace(&acme(), &ws_1())
            .await
            .unwrap();
        assert_eq!(listed, [tasks.clone()]);
        assert_eq!(repository.list_all().await.unwrap(), [tasks.clone()]);

        let mut status = PropertyDef::new("p-1", "Status", PropertyType::Select);
        status.options = vec!["todo".into(), "done".into()];
        let mut changed = tasks.with_name("Todos").unwrap();
        changed.properties = vec![status];
        repository.update(&changed).await.unwrap();
        assert_eq!(repository.get(&acme(), &id).await.unwrap(), Some(changed));

        repository.delete(&acme(), &id).await.unwrap();
        assert_eq!(repository.get(&acme(), &id).await.unwrap(), None);
    }
}

#[tokio::test]
async fn document_collection_listing_contract() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        adapters
            .collections
            .add(&collection("col-1", "Tasks"))
            .await
            .unwrap();
        let row = |status: &str| Document {
            collection_id: Some("col-1".into()),
            properties: [("p-1".to_owned(), json!(status))].into_iter().collect(),
            ..document("d-1")
        };
        repository.add(&row("todo")).await.unwrap();
        repository.add(&document("d-2")).await.unwrap();
        let listed = repository
            .list_by_collection(&acme(), &"col-1".into())
            .await
            .unwrap();
        assert_eq!(listed, [row("todo")]);

        repository.update(&row("done")).await.unwrap();
        assert_eq!(adapters.document("d-1").await, Some(row("done")));
        trash(&adapters, "d-1").await;
        let listed = repository
            .list_by_collection(&acme(), &"col-1".into())
            .await
            .unwrap();
        assert!(listed.is_empty());
    }
}

#[tokio::test]
async fn favorite_repository_contract() {
    for adapters in Adapters::all().await {
        adapters.documents.add(&document("d-1")).await.unwrap();
        let (repository, id) = (&adapters.favorites, "d-1".into());
        for _ in 0..2 {
            repository.add(&alice(), &id).await.unwrap();
        }
        assert_eq!(
            repository.list_for_user(&alice()).await.unwrap(),
            ["d-1".into()]
        );
        assert!(repository.is_favorite(&alice(), &id).await.unwrap());
        assert!(!repository.is_favorite(&bob(), &id).await.unwrap());
        assert!(repository.list_for_user(&bob()).await.unwrap().is_empty());
        repository.remove(&alice(), &id).await.unwrap();
        assert!(repository.list_for_user(&alice()).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn membership_repository_contract() {
    for adapters in Adapters::all().await {
        for id in ["d-1", "d-2"] {
            adapters.documents.add(&document(id)).await.unwrap();
        }
        let repository = &adapters.memberships;
        let grant = |document: &str, role, minutes| DocumentGrant {
            document_id: document.into(),
            user_id: carol(),
            role,
            granted_at: minutes_later(minutes),
        };
        repository
            .add_document_grant(&grant("d-1", Role::Viewer, 0))
            .await
            .unwrap();
        let found = repository
            .document_grant(&"d-1".into(), &carol())
            .await
            .unwrap();
        assert_eq!(found, Some(grant("d-1", Role::Viewer, 0)));
        assert_eq!(
            repository
                .document_grant(&"d-2".into(), &carol())
                .await
                .unwrap(),
            None
        );
        // Granting again replaces the role.
        repository
            .add_document_grant(&grant("d-1", Role::Editor, 0))
            .await
            .unwrap();
        let grants = repository.document_grants_for_user(&carol()).await.unwrap();
        assert_eq!(grants, [grant("d-1", Role::Editor, 0)]);
        assert!(
            repository
                .document_grants_for_user(&bob())
                .await
                .unwrap()
                .is_empty()
        );
        repository
            .add_document_grant(&grant("d-2", Role::Viewer, 1))
            .await
            .unwrap();
        let newest_first = repository.document_grants_for_user(&carol()).await.unwrap();
        let expected = [grant("d-2", Role::Viewer, 1), grant("d-1", Role::Editor, 0)];
        assert_eq!(newest_first, expected);
    }
}

/// The roles of one user on several places at once, for each table with roles.
#[tokio::test]
async fn roles_by_ids_contract() {
    for adapters in Adapters::all().await {
        adapters.workspaces.add(&workspace("ws-2")).await.unwrap();
        for id in ["1", "2"] {
            let documents = &adapters.documents;
            documents.add(&document(&format!("d-{id}"))).await.unwrap();
            let teamspace = teamspace(&format!("ts-{id}"));
            adapters.teamspaces.add(&teamspace).await.unwrap();
        }
        let held = [
            ("1", bob(), Role::Annotator),
            ("1", carol(), Role::Viewer),
            ("2", bob(), Role::Owner),
        ];
        for (id, user_id, role) in held {
            let member = WorkspaceMembership {
                workspace_id: format!("ws-{id}").into(),
                user_id: user_id.clone(),
                role,
                granted_at: now(),
            };
            let teammate = TeamspaceMembership {
                teamspace_id: format!("ts-{id}").into(),
                user_id: user_id.clone(),
                role,
                granted_at: now(),
            };
            let grant = DocumentGrant {
                document_id: format!("d-{id}").into(),
                user_id,
                role,
                granted_at: now(),
            };
            let memberships = &adapters.memberships;
            memberships.add_workspace_member(&member).await.unwrap();
            adapters.teamspaces.add_member(&teammate).await.unwrap();
            memberships.add_document_grant(&grant).await.unwrap();
        }
        let roles = async |ids: &[&str]| {
            let id = |kind: &str, id: &&str| format!("{kind}-{id}");
            let workspaces: Vec<_> = ids.iter().map(|i| id("ws", i).into()).collect();
            let teamspaces: Vec<_> = ids.iter().map(|i| id("ts", i).into()).collect();
            let documents: Vec<_> = ids.iter().map(|i| id("d", i).into()).collect();
            let (memberships, bob) = (&adapters.memberships, bob());
            let members = memberships.workspace_roles(&workspaces, &bob).await;
            let teammates = adapters.teamspaces.member_roles(&teamspaces, &bob).await;
            let grants = memberships.document_grants(&documents, &bob).await;
            let mut roles = [
                members.unwrap().iter().map(|m| m.role).collect::<Vec<_>>(),
                teammates.unwrap().iter().map(|m| m.role).collect(),
                grants.unwrap().iter().map(|grant| grant.role).collect(),
            ];
            roles.iter_mut().for_each(|roles| roles.sort());
            roles
        };
        let both = vec![Role::Annotator, Role::Owner];
        let expected = [both.clone(), both.clone(), both];
        assert_eq!(roles(&["1", "2", "missing"]).await, expected);
        let first = vec![Role::Annotator];
        assert_eq!(roles(&["1"]).await, [first.clone(), first.clone(), first]);
        assert_eq!(roles(&[]).await, [vec![], vec![], vec![]]);
    }
}

#[tokio::test]
async fn document_grant_listing_and_removal_contract() {
    for adapters in Adapters::all().await {
        for id in ["d-1", "d-2"] {
            adapters.documents.add(&document(id)).await.unwrap();
        }
        let repository = &adapters.memberships;
        let grant = |document: &str, user: UserId, minutes| DocumentGrant {
            document_id: document.into(),
            user_id: user,
            role: Role::Viewer,
            granted_at: minutes_later(minutes),
        };
        let (first, second) = (grant("d-1", carol(), 0), grant("d-1", bob(), 1));
        let elsewhere = grant("d-2", carol(), 0);
        for grant in [&second, &first, &elsewhere] {
            repository.add_document_grant(grant).await.unwrap();
        }
        let id = "d-1".into();
        let listed = repository.list_document_grants(&id).await.unwrap();
        assert_eq!(listed, [first, second.clone()]);

        let user = carol();
        let remove = || repository.remove_document_grant(&id, &user);
        assert!(remove().await.unwrap());
        assert!(!remove().await.unwrap());
        let listed = repository.list_document_grants(&id).await.unwrap();
        assert_eq!(listed, [second]);
        let kept = repository.list_document_grants(&"d-2".into()).await;
        assert_eq!(kept.unwrap(), [elsewhere]);
    }
}

fn share_link(id: &str, document: &str) -> ShareLink {
    ShareLink {
        id: id.into(),
        document_id: document.into(),
        permission: SharePermission::View,
        created_by: alice(),
        created_at: now(),
        expires_at: None,
        revoked_at: None,
    }
}

fn opening(link: &ShareLink, user: UserId, minutes: i64) -> ShareLinkOpening {
    ShareLinkOpening {
        link: link.clone(),
        user_id: user,
        opened_at: minutes_later(minutes),
    }
}

#[tokio::test]
async fn share_link_opening_contract() {
    for adapters in Adapters::all().await {
        for id in ["d-1", "d-2"] {
            adapters.documents.add(&document(id)).await.unwrap();
        }
        let repository = &adapters.share_links;
        let (one, two) = (share_link("l-1", "d-1"), share_link("l-2", "d-2"));
        for link in [&one, &two] {
            repository.add(link).await.unwrap();
        }
        let (first, second) = (opening(&one, bob(), 0), opening(&two, bob(), 1));
        // The last one opens the first link again, which changes nothing.
        for opening in [&first, &second, &opening(&one, bob(), 5)] {
            repository.add_opening(opening).await.unwrap();
        }
        let opened = async |document: &str, user: UserId| {
            let opened = repository.opened_links(&[document.into()], &user).await;
            opened.unwrap()
        };
        assert_eq!(opened("d-1", bob()).await, std::slice::from_ref(&one));
        assert!(opened("d-1", carol()).await.is_empty());
        let both = ["d-1", "d-2"].map(Into::into);
        let mut links = repository.opened_links(&both, &bob()).await.unwrap();
        links.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(links, [one.clone(), two.clone()]);
        assert!(
            repository
                .opened_links(&[], &bob())
                .await
                .unwrap()
                .is_empty()
        );
        let openings = repository.openings_for_user(&bob()).await.unwrap();
        assert_eq!(openings, [second.clone(), first.clone()]);
        let third = opening(&one, carol(), 2);
        let of_document = async || {
            let openings = repository.openings_for_document(&"d-1".into()).await;
            openings.unwrap()
        };
        assert_eq!(of_document().await, std::slice::from_ref(&first));
        let nobody = repository.openings_for_user(&carol()).await.unwrap();
        assert!(nobody.is_empty());

        // Both show the link as it is now.
        let revoked = one.revoke(minutes_later(6));
        repository.update(&revoked).await.unwrap();
        assert_eq!(opened("d-1", bob()).await, std::slice::from_ref(&revoked));
        let openings = repository.openings_for_user(&bob()).await.unwrap();
        assert_eq!(openings, [second, opening(&revoked, bob(), 0)]);
        repository.add_opening(&third).await.unwrap();
        let both = [opening(&revoked, bob(), 0), opening(&revoked, carol(), 2)];
        assert_eq!(of_document().await, both);
    }
}

#[tokio::test]
async fn workspace_members_contract() {
    for adapters in Adapters::all().await {
        let repository = &adapters.memberships;
        let member = |user: UserId, role, minutes| WorkspaceMembership {
            workspace_id: ws_1(),
            user_id: user,
            role,
            granted_at: minutes_later(minutes),
        };
        let (editor, owner) = (
            member(bob(), Role::Editor, 0),
            member(alice(), Role::Owner, 2),
        );
        for membership in [&owner, &editor] {
            repository.add_workspace_member(membership).await.unwrap();
        }
        let found = repository.workspace_role(&ws_1(), &bob()).await.unwrap();
        assert_eq!(found, Some(editor.clone()));
        assert_eq!(
            repository.workspace_role(&ws_1(), &carol()).await.unwrap(),
            None
        );
        let members = repository.list_workspace_members(&ws_1()).await.unwrap();
        assert_eq!(members, [editor, owner.clone()]);
        repository
            .remove_workspace_member(&ws_1(), &bob())
            .await
            .unwrap();
        assert_eq!(
            repository.workspace_role(&ws_1(), &bob()).await.unwrap(),
            None
        );
        assert_eq!(
            repository.list_workspace_members(&ws_1()).await.unwrap(),
            [owner]
        );
    }
}

#[tokio::test]
async fn document_purge_contract() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        let root = Document {
            trashed: true,
            ..document("p-1")
        };
        repository.add(&root).await.unwrap();
        let child = Document {
            parent_id: Some("p-1".into()),
            ..document("c-1")
        };
        repository.add(&child).await.unwrap();
        let purged = repository.purge(&root).await.unwrap();
        assert_eq!(purged, ["p-1".into(), "c-1".into()]);
        assert_eq!(adapters.document("p-1").await, None);
        assert_eq!(adapters.document("c-1").await, None);
        assert_fails!(repository.purge(&root).await, Conflict);
    }
}

/// Regression: a document that someone had moved to their private space was deleted
/// with the document it was still below.
#[tokio::test]
async fn purging_a_document_keeps_what_is_below_it_elsewhere() {
    for adapters in Adapters::all().await {
        let below = |id: &str, parent: &str| Document {
            parent_id: Some(parent.into()),
            ..document(id)
        };
        let bobs = |id: &str, parent: &str| Document {
            owner_id: bob(),
            ..below(id, parent)
        };
        let root = Document {
            trashed: true,
            ..document("root")
        };
        let trashed = Document {
            trashed: true,
            trashed_from_parent_id: Some("child".into()),
            ..bobs("trashed", "child")
        };
        let others = [bobs("bobs", "root"), below("deep", "bobs"), trashed];
        let repository = &adapters.documents;
        for document in [&root, &below("child", "root")].into_iter().chain(&others) {
            repository.add(document).await.unwrap();
        }
        let purged = repository.purge(&root).await.unwrap();
        assert_eq!(purged, ["root".into(), "child".into()]);
        let [first, deep, trashed] = others;
        let detached = |document: Document| Document {
            parent_id: None,
            trashed_from_parent_id: None,
            ..document
        };
        assert_eq!(adapters.document("bobs").await, Some(detached(first)));
        assert_eq!(adapters.document("deep").await, Some(deep));
        let trashed = detached(trashed);
        assert_eq!(adapters.document("trashed").await, Some(trashed.clone()));
        let restored = repository.set_trashed(&trashed, false, now()).await;
        assert!(!restored.unwrap().trashed);
    }
}

#[tokio::test]
async fn a_document_is_purged_only_in_the_trash_and_where_it_was() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        let root = Document {
            trashed: true,
            ..document("root")
        };
        let live = document("live");
        for document in [&root, &live] {
            repository.add(document).await.unwrap();
        }
        let before_it_was_moved = Document {
            owner_id: bob(),
            ..root.clone()
        };
        for stale in [&live, &before_it_was_moved, &document("gone")] {
            assert_fails!(repository.purge(stale).await, Conflict);
        }
        assert_eq!(adapters.document("live").await, Some(live));
        assert_eq!(adapters.document("root").await, Some(root));
    }
}

/// Regression: a query without an end, on rows that two old moves had left.
#[tokio::test]
async fn purging_a_document_in_a_cycle_ends() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        let trashed = |id: &str| Document {
            trashed: true,
            ..document(id)
        };
        repository.add(&trashed("x")).await.unwrap();
        let y = Document {
            parent_id: Some("x".into()),
            ..document("y")
        };
        repository.add(&y).await.unwrap();
        match &adapters.database {
            Some(database) => {
                let cycle = "UPDATE documents SET parent_id = 'y' WHERE id = 'x'";
                database.sql(cycle).await;
            }
            None => {
                let x = Document {
                    parent_id: Some("y".into()),
                    ..trashed("x")
                };
                repository.add(&x).await.unwrap();
            }
        }
        let purged = repository.purge(&trashed("x")).await.unwrap();
        assert_eq!(purged, ["x".into(), "y".into()]);
    }
}

fn connector(id: &str, slug: &str, document: Option<&str>) -> Connector {
    Connector {
        id: id.into(),
        tenant_id: acme(),
        workspace_id: ws_1(),
        name: slug.to_uppercase(),
        slug: slug.into(),
        endpoint: format!("https://{slug}.example/mcp"),
        enabled: true,
        created_by: alice(),
        created_at: now(),
        document_id: document.map(Into::into),
    }
}

/// Only the real schema can show a missing or wrong `ON DELETE` clause.
#[tokio::test]
async fn document_purge_cascades_owned_rows_postgres() {
    let Some(adapters) = Adapters::postgres().await else {
        return;
    };
    let id = "d-1".into();
    adapters.workspaces.add(&workspace("ws-1")).await.unwrap();
    adapters.documents.add(&document("d-1")).await.unwrap();
    adapters.favorites.add(&alice(), &id).await.unwrap();
    let grant = DocumentGrant {
        document_id: id.clone(),
        user_id: bob(),
        role: Role::Viewer,
        granted_at: now(),
    };
    adapters
        .memberships
        .add_document_grant(&grant)
        .await
        .unwrap();
    adapters
        .updates
        .append(&id, &[1, 2], Some("alice"))
        .await
        .unwrap();
    let scoped = connector("c-1", "scoped", Some("d-1"));
    adapters.connectors.add(&scoped, b"enc").await.unwrap();

    let link = share_link("l-1", "d-1");
    adapters.share_links.add(&link).await.unwrap();
    let opened = opening(&link, bob(), 0);
    adapters.share_links.add_opening(&opened).await.unwrap();

    let trashed = trash(&adapters, "d-1").await;
    adapters.documents.purge(&trashed).await.unwrap();
    let database = adapters.database.as_ref().unwrap();
    let openings = "SELECT count(*)::text FROM share_link_openings";
    assert_eq!(database.text(openings).await, "0");
    assert!(
        adapters
            .favorites
            .list_for_user(&alice())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        adapters
            .memberships
            .document_grant(&id, &bob())
            .await
            .unwrap(),
        None
    );
    assert!(
        adapters
            .updates
            .list_for_document(&id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        adapters.connectors.get(&acme(), &scoped.id).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn connector_repository_contract() {
    for adapters in Adapters::all().await {
        adapters.documents.add(&document("d-1")).await.unwrap();
        let repository = &adapters.connectors;
        let mut wide = connector("c-ws", "wide", None);
        let scoped = connector("c-doc", "scoped", Some("d-1"));
        repository.add(&wide, b"enc-ws").await.unwrap();
        repository.add(&scoped, b"enc-doc").await.unwrap();
        assert_eq!(
            repository.get(&acme(), &wide.id).await.unwrap(),
            Some(wide.clone())
        );
        assert_eq!(
            repository.get(&acme(), &scoped.id).await.unwrap(),
            Some(scoped.clone())
        );
        assert_eq!(repository.get(&globex(), &scoped.id).await.unwrap(), None);
        assert_eq!(
            repository
                .list_for_workspace(&acme(), &ws_1())
                .await
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            repository.credentials(&scoped.id).await.unwrap(),
            b"enc-doc"
        );
        assert!(
            repository
                .credentials(&"nope".into())
                .await
                .unwrap_err()
                .domain()
                .is_some()
        );

        let found = repository
            .by_slug(&acme(), &ws_1(), "scoped")
            .await
            .unwrap();
        assert_eq!(found, Some(scoped.clone()));
        assert_eq!(
            repository.by_slug(&acme(), &ws_1(), "nope").await.unwrap(),
            None
        );
        wide.name = "Renamed".into();
        wide.enabled = false;
        repository.update(&wide).await.unwrap();
        repository.delete(&globex(), &wide.id).await.unwrap();
        repository.delete(&acme(), &scoped.id).await.unwrap();
        assert_eq!(
            repository
                .list_for_workspace(&acme(), &ws_1())
                .await
                .unwrap(),
            std::slice::from_ref(&wide)
        );
        repository.delete(&acme(), &wide.id).await.unwrap();
        let left = repository.list_for_workspace(&acme(), &ws_1()).await;
        assert!(left.unwrap().is_empty());
    }
}

#[tokio::test]
async fn folder_repository_contract() {
    for adapters in Adapters::all().await {
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        let repository = adapters.folders;
        let child = Folder {
            parent_folder_id: Some("f-root".into()),
            teamspace_id: Some("ts-1".into()),
            ..folder("f-child", "Child")
        };
        repository.add(&folder("f-root", "Root")).await.unwrap();
        repository.add(&child).await.unwrap();
        let id = "f-root".into();
        let found = repository.get(&acme(), &id).await.unwrap();
        assert_eq!(found, Some(folder("f-root", "Root")));
        assert_eq!(repository.get(&globex(), &id).await.unwrap(), None);
        let any = async |id: &str| repository.get_any_tenant(&id.into()).await.unwrap();
        assert_eq!(any("f-root").await, Some(folder("f-root", "Root")));
        assert_eq!(any("missing").await, None);
        let listed = repository
            .list_for_workspace(&acme(), &ws_1())
            .await
            .unwrap();
        assert_eq!(listed, [child.clone(), folder("f-root", "Root")]);
        let listed = repository
            .list_for_teamspace(&acme(), &"ts-1".into())
            .await
            .unwrap();
        assert_eq!(listed, [child]);

        repository
            .update(&folder("f-root", "Renamed"))
            .await
            .unwrap();
        let found = repository.get(&acme(), &id).await.unwrap();
        assert_eq!(found, Some(folder("f-root", "Renamed")));

        repository.delete(&globex(), &id).await.unwrap();
        assert!(repository.get(&acme(), &id).await.unwrap().is_some());
        for id in ["f-child", "f-root"] {
            repository.delete(&acme(), &id.into()).await.unwrap();
        }
        let left = repository.list_for_workspace(&acme(), &ws_1()).await;
        assert!(left.unwrap().is_empty());
        let team = "ts-1".into();
        let left = repository.list_for_teamspace(&acme(), &team).await;
        assert!(left.unwrap().is_empty());
    }
}

fn folder_grant(folder: &str, user: UserId, role: Role, minutes: i64) -> FolderGrant {
    FolderGrant {
        folder_id: folder.into(),
        user_id: user,
        role,
        granted_by: alice(),
        granted_at: minutes_later(minutes),
    }
}

#[tokio::test]
async fn folder_grant_contract() {
    for adapters in Adapters::all().await {
        add_folders(&adapters).await;
        let repository = &adapters.folders;
        let outer = folder_grant("a", bob(), Role::Viewer, 0);
        let inner = folder_grant("b", bob(), Role::Editor, 1);
        let other = folder_grant("a", carol(), Role::Owner, 2);
        for grant in [&other, &inner, &outer] {
            repository.add_grant(grant).await.unwrap();
        }
        let (a, b): (FolderId, FolderId) = ("a".into(), "b".into());
        let found = repository.grant(&a, &bob()).await.unwrap();
        assert_eq!(found, Some(outer.clone()));
        assert_eq!(repository.grant(&b, &carol()).await.unwrap(), None);
        let both = [a.clone(), b.clone()];
        let listed = repository.list_grants(&both).await.unwrap();
        assert_eq!(listed, [outer.clone(), inner.clone(), other.clone()]);
        assert!(repository.list_grants(&[]).await.unwrap().is_empty());
        let listed = repository.grants_for_user(&bob()).await.unwrap();
        assert_eq!(listed, [inner.clone(), outer]);

        let raised = folder_grant("a", bob(), Role::Annotator, 3);
        repository.add_grant(&raised).await.unwrap();
        let listed = repository
            .list_grants(std::slice::from_ref(&a))
            .await
            .unwrap();
        assert_eq!(listed, [other, raised]);

        assert!(repository.remove_grant(&a, &bob()).await.unwrap());
        assert!(!repository.remove_grant(&a, &bob()).await.unwrap());
        // Deleting a folder ends the grants on it and on those inside.
        repository.delete(&acme(), &a).await.unwrap();
        assert!(repository.list_grants(&both).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn folders_above_contract() {
    for adapters in Adapters::all().await {
        add_folders(&adapters).await;
        let repository = &adapters.folders;
        let grant = folder_grant("a", bob(), Role::Editor, 0);
        repository.add_grant(&grant).await.unwrap();
        let above = async |tenant, folders: &[&str], user| {
            let folders: Vec<_> = folders.iter().map(|id| FolderId::from(*id)).collect();
            let found = repository.with_above(&tenant, &folders, &user).await;
            let found = found.unwrap().into_iter();
            let mut found: Vec<_> = found.map(|item| (item.folder.id.0, item.grant)).collect();
            found.sort();
            found
        };
        let (a, b) = (("a".to_owned(), Some(Role::Editor)), ("b".to_owned(), None));
        assert_eq!(above(acme(), &["b"], bob()).await, [a.clone(), b.clone()]);
        // Each once, also when it is above several.
        let all = above(acme(), &["b", "a", "c", "missing"], bob()).await;
        assert_eq!(all, [a.clone(), b.clone(), ("c".to_owned(), None)]);
        assert_eq!(
            above(acme(), &["a"], carol()).await,
            [("a".to_owned(), None)]
        );
        assert!(above(globex(), &["b"], bob()).await.is_empty());
        assert!(above(acme(), &[], bob()).await.is_empty());

        // A damaged row that makes a cycle ends too.
        let cycle = Folder {
            parent_folder_id: Some("y".into()),
            ..folder("x", "x")
        };
        repository.add(&folder("y", "y")).await.unwrap();
        repository.add(&cycle).await.unwrap();
        match &adapters.database {
            Some(database) => {
                let closing = "UPDATE folders SET parent_folder_id = 'x' WHERE id = 'y'";
                database.sql(closing).await;
            }
            None => {
                let closing = Folder {
                    parent_folder_id: Some("x".into()),
                    ..folder("y", "y")
                };
                repository.add(&closing).await.unwrap();
            }
        }
        let found = above(acme(), &["x"], bob()).await;
        assert_eq!(found, [("x".to_owned(), None), ("y".to_owned(), None)]);
    }
}

#[tokio::test]
async fn document_folder_id_roundtrips_and_cascades() {
    for adapters in Adapters::all().await {
        let id = "f-1".into();
        adapters.folders.add(&folder("f-1", "Box")).await.unwrap();
        let inside = Document {
            folder_id: Some("f-1".into()),
            ..document("d-1")
        };
        adapters.documents.add(&inside).await.unwrap();
        let listed = adapters
            .documents
            .list_for_folder(&acme(), &id)
            .await
            .unwrap();
        assert_eq!(listed, [inside]);

        // Only the real schema detaches the document.
        if adapters.database.is_some() {
            adapters.folders.delete(&acme(), &id).await.unwrap();
            assert_eq!(adapters.document("d-1").await, Some(document("d-1")));
        }
    }
}

fn private_to(owner: UserId, folder: Option<&str>) -> Container {
    Container {
        scope: Scope::Private(owner),
        folder_id: folder.map(Into::into),
    }
}

fn in_teamspace(folder: Option<&str>) -> Container {
    Container {
        scope: Scope::Teamspace("ts-1".into()),
        folder_id: folder.map(Into::into),
    }
}

/// A move of the document as it is stored that keeps its parent and position.
async fn moving(adapters: &Adapters, id: &str, to: Container) -> DocumentMove {
    let document = adapters.document(id).await.unwrap();
    DocumentMove {
        to,
        parent_id: document.parent_id.clone(),
        position: document.position,
        at: minutes_later(1),
        document,
    }
}

#[tokio::test]
async fn a_document_is_relocated_with_those_below_it() {
    for adapters in Adapters::all().await {
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        let box_of = |id: &str, owner: UserId| Folder {
            owner_id: owner,
            ..folder(id, id)
        };
        for folder in [box_of("f-1", alice()), box_of("f-2", bob())] {
            adapters.folders.add(&folder).await.unwrap();
        }
        let below = |id: &str, parent: &str| Document {
            parent_id: Some(parent.into()),
            folder_id: Some("f-1".into()),
            ..document(id)
        };
        let top = Document {
            folder_id: Some("f-1".into()),
            ..document("top")
        };
        let loose = Document {
            folder_id: None,
            ..below("loose", "top")
        };
        let trashed = Document {
            trashed: true,
            ..below("trashed", "child")
        };
        // Below one that is in another container.
        let deep = below("deep", "loose");
        for document in [&top, &below("child", "top"), &loose, &trashed, &deep] {
            adapters.documents.add(document).await.unwrap();
        }

        let relocation = moving(&adapters, "top", private_to(bob(), Some("f-2"))).await;
        let moved = adapters.documents.relocate(&relocation).await.unwrap();
        assert_eq!(Some(&moved), adapters.document("top").await.as_ref());
        assert_eq!(moved.updated_at, minutes_later(1));
        for id in ["top", "child", "trashed", "deep"] {
            let stored = adapters.document(id).await.unwrap();
            assert_eq!(stored.container(), relocation.to, "{id}");
            assert_eq!(stored.created_by, alice());
        }
        assert_eq!(adapters.document("loose").await, Some(loose.clone()));

        // The owner is kept for when it is private again.
        let relocation = moving(&adapters, "top", in_teamspace(None)).await;
        let moved = adapters.documents.relocate(&relocation).await.unwrap();
        assert_eq!(moved.container(), relocation.to);
        assert_eq!(moved.owner_id, bob());
        assert_eq!(adapters.document("top").await, Some(moved));
    }
}

#[tokio::test]
async fn a_document_is_not_relocated_below_itself_or_from_where_it_was() {
    for adapters in Adapters::all().await {
        let child = Document {
            parent_id: Some("top".into()),
            ..document("child")
        };
        for document in [&document("top"), &child, &document("other")] {
            adapters.documents.add(document).await.unwrap();
        }
        let here = private_to(alice(), None);
        let below = |relocation: DocumentMove, parent: &str| DocumentMove {
            parent_id: Some(parent.into()),
            position: 4,
            ..relocation
        };
        let stale = moving(&adapters, "top", here).await;
        for parent in ["top", "child"] {
            let cycle = below(stale.clone(), parent);
            let refused = adapters.documents.relocate(&cycle).await;
            assert_fails!(refused, ValidationFailed);
        }
        let gone = below(stale.clone(), "gone");
        assert_fails!(adapters.documents.relocate(&gone).await, Conflict);

        let reparented = below(stale.clone(), "other");
        let moved = adapters.documents.relocate(&reparented).await.unwrap();
        assert_eq!(moved.parent_id, Some("other".into()));
        assert_eq!(moved.position, 4);
        assert_eq!(adapters.document("top").await, Some(moved));
        // Authorized while the document was still at the top.
        assert_fails!(adapters.documents.relocate(&stale).await, Conflict);
    }
}

#[tokio::test]
async fn positions_are_stored_without_touching_the_rest() {
    for adapters in Adapters::all().await {
        for id in ["a", "b", "c"] {
            adapters.documents.add(&document(id)).await.unwrap();
        }
        let positions = [("a".into(), 2), ("b".into(), 1)];
        let stored = adapters
            .documents
            .set_positions(&positions, minutes_later(3));
        stored.await.unwrap();
        for (id, position) in [("a", 2), ("b", 1)] {
            let expected = Document {
                position,
                updated_at: minutes_later(3),
                ..document(id)
            };
            assert_eq!(adapters.document(id).await, Some(expected));
        }
        assert_eq!(adapters.document("c").await, Some(document("c")));
    }
}

/// Regression: saving a title brought a document back to where it had been read.
#[tokio::test]
async fn saving_a_document_does_not_undo_a_move() {
    for adapters in Adapters::all().await {
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        let repository = &adapters.documents;
        let read = Document {
            teamspace_id: Some("ts-1".into()),
            parent_id: Some("parent".into()),
            ..document("d-1")
        };
        for document in [&document("parent"), &read] {
            repository.add(document).await.unwrap();
        }
        let relocation = DocumentMove {
            parent_id: None,
            position: 3,
            ..moving(&adapters, "d-1", private_to(bob(), None)).await
        };
        repository.relocate(&relocation).await.unwrap();
        let moved = trash(&adapters, "d-1").await;

        let properties = json!({"p": 1}).as_object().unwrap().clone();
        let saved = Document {
            title: "New".into(),
            updated_at: minutes_later(5),
            properties: properties.clone(),
            ..read
        };
        repository.update(&saved).await.unwrap();
        let expected = Document {
            title: "New".into(),
            updated_at: minutes_later(5),
            properties,
            ..moved
        };
        assert_eq!(adapters.document("d-1").await, Some(expected));
    }
}

#[tokio::test]
async fn a_document_goes_to_the_trash_and_back_only_where_it_was() {
    for adapters in Adapters::all().await {
        let repository = &adapters.documents;
        let child = Document {
            parent_id: Some("top".into()),
            ..document("child")
        };
        for document in [&document("top"), &child] {
            repository.add(document).await.unwrap();
        }
        let at = minutes_later(1);
        let trashed = repository.set_trashed(&child, true, at).await.unwrap();
        assert_eq!(trashed, child.clone().trash(at));
        assert_eq!(adapters.document("child").await, Some(trashed.clone()));
        let restored = repository.set_trashed(&trashed, false, at).await.unwrap();
        assert_eq!(restored.parent_id, child.parent_id);
        // Someone else was faster: it does not lose its parent.
        let again = repository.set_trashed(&trashed, false, at).await.unwrap();
        assert_eq!(again, restored);

        let relocation = moving(&adapters, "child", private_to(bob(), None)).await;
        let moved = repository.relocate(&relocation).await.unwrap();
        for trashed in [true, false] {
            let refused = repository.set_trashed(&child, trashed, at).await;
            assert_fails!(refused, Conflict);
        }
        assert_eq!(adapters.document("child").await, Some(moved));
    }
}

#[tokio::test]
async fn the_documents_of_a_teamspace_are_trashed_and_detached() {
    for adapters in Adapters::all().await {
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        let inside = |id: &str, parent: Option<&str>| Document {
            teamspace_id: Some("ts-1".into()),
            parent_id: parent.map(Into::into),
            ..document(id)
        };
        let outside = document("outside");
        for document in [&inside("a", None), &inside("b", Some("a")), &outside] {
            adapters.documents.add(document).await.unwrap();
        }
        let at = minutes_later(2);
        let teamspace = teamspace("ts-1");
        let trashed = adapters.documents.trash_teamspace(&teamspace, at).await;
        trashed.unwrap();
        let expected = Document {
            teamspace_id: None,
            ..inside("b", Some("a")).trash(at)
        };
        assert_eq!(adapters.document("b").await, Some(expected));
        assert!(adapters.document("a").await.unwrap().trashed);
        assert_eq!(adapters.document("outside").await, Some(outside));
    }
}

/// Regression: what was created during a move of its folder or parent stayed open to
/// everyone in the place that was left.
#[tokio::test]
async fn nothing_is_created_in_a_place_that_was_moved() {
    for adapters in Adapters::all().await {
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        let team_folder = Folder {
            teamspace_id: Some("ts-1".into()),
            ..folder("f-1", "Box")
        };
        adapters.folders.add(&team_folder).await.unwrap();
        let parent = Document {
            teamspace_id: Some("ts-1".into()),
            ..document("parent")
        };
        adapters.documents.add(&parent).await.unwrap();
        let below = |id: &str| Document {
            parent_id: Some("parent".into()),
            teamspace_id: Some("ts-1".into()),
            ..document(id)
        };
        let nested = |id: &str| Folder {
            parent_folder_id: Some("f-1".into()),
            teamspace_id: Some("ts-1".into()),
            ..folder(id, id)
        };
        let filed = |id: &str| Document {
            folder_id: Some("f-1".into()),
            teamspace_id: Some("ts-1".into()),
            ..document(id)
        };
        adapters.documents.create(&below("d-1")).await.unwrap();
        adapters.documents.create(&filed("d-2")).await.unwrap();
        adapters.folders.create(&nested("f-2")).await.unwrap();
        assert_eq!(adapters.document("d-2").await, Some(filed("d-2")));

        let relocation = moving(&adapters, "parent", private_to(alice(), None)).await;
        adapters.documents.relocate(&relocation).await.unwrap();
        let relocation = FolderMove {
            folder: team_folder,
            to: private_to(alice(), None),
        };
        adapters.folders.relocate(&relocation).await.unwrap();

        assert_fails!(adapters.documents.create(&below("d-3")).await, Conflict);
        assert_fails!(adapters.folders.create(&nested("f-3")).await, Conflict);
        // In memory nothing moves a folder in between.
        if adapters.database.is_some() {
            assert_fails!(adapters.documents.create(&filed("d-4")).await, Conflict);
        }
        for id in ["d-3", "d-4"] {
            assert_eq!(adapters.document(id).await, None);
        }
    }
}

#[tokio::test]
async fn nothing_is_created_below_a_trashed_document() {
    for adapters in Adapters::all().await {
        adapters.documents.add(&document("parent")).await.unwrap();
        trash(&adapters, "parent").await;
        let child = Document {
            parent_id: Some("parent".into()),
            ..document("child")
        };
        assert_fails!(adapters.documents.create(&child).await, Conflict);
    }
}

/// Two at the same time could each find room for one more level.
#[tokio::test]
async fn folders_are_created_only_up_to_the_nesting_limit() {
    for adapters in Adapters::all().await {
        let nested = |level: usize| Folder {
            parent_folder_id: (level > 1).then(|| (level - 1).to_string().into()),
            ..folder(&level.to_string(), "Folder")
        };
        for level in 1..=MAX_DEPTH {
            adapters.folders.create(&nested(level)).await.unwrap();
        }
        let refused = adapters.folders.create(&nested(MAX_DEPTH + 1)).await;
        assert_fails!(refused, ValidationFailed);
    }
}

#[tokio::test]
async fn a_folder_is_deleted_with_what_is_inside_and_only_where_it_was() {
    for adapters in Adapters::all().await {
        let [a, _, _] = add_folders(&adapters).await;
        let filed = |id: &str, folder: &str| Document {
            folder_id: Some(folder.into()),
            ..document(id)
        };
        for document in [&filed("in-b", "b"), &filed("in-c", "c")] {
            adapters.documents.add(document).await.unwrap();
        }
        let at = minutes_later(1);
        let stale = Folder {
            owner_id: bob(),
            ..a.clone()
        };
        let refused = adapters.folders.delete_with_documents(&stale, at).await;
        assert_fails!(refused, Conflict);
        assert_eq!(adapters.document("in-b").await, Some(filed("in-b", "b")));

        let deleted = adapters.folders.delete_with_documents(&a, at).await;
        deleted.unwrap();
        let trashed = document("in-b").trash(at);
        assert_eq!(adapters.document("in-b").await, Some(trashed));
        assert_eq!(adapters.document("in-c").await, Some(filed("in-c", "c")));
        let left = adapters.folders.list_for_workspace(&acme(), &ws_1()).await;
        assert_eq!(left.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn private_documents_are_listed_by_owner() {
    for adapters in Adapters::all().await {
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        adapters.folders.add(&folder("f-1", "Box")).await.unwrap();
        let mine = Document {
            created_by: bob(),
            parent_id: Some("bobs".into()),
            ..document("mine")
        };
        let others = [
            Document {
                owner_id: bob(),
                ..document("bobs")
            },
            Document {
                teamspace_id: Some("ts-1".into()),
                ..document("team")
            },
            Document {
                folder_id: Some("f-1".into()),
                ..document("filed")
            },
            document("gone").trash(now()),
        ];
        for document in others.iter().chain([&mine]) {
            adapters.documents.add(document).await.unwrap();
        }
        let repository = &adapters.documents;
        let listed = repository.list_private(&acme(), &ws_1(), &alice()).await;
        assert_eq!(listed.unwrap(), [mine]);
    }
}

/// Folders "a", "b" in "a", and "c", all private to alice.
async fn add_folders(adapters: &Adapters) -> [Folder; 3] {
    let inner = Folder {
        parent_folder_id: Some("a".into()),
        ..folder("b", "b")
    };
    let folders = [folder("a", "a"), inner, folder("c", "c")];
    for folder in &folders {
        adapters.folders.add(folder).await.unwrap();
    }
    folders
}

#[tokio::test]
async fn a_folder_is_relocated_with_its_contents() {
    for adapters in Adapters::all().await {
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        let [a, b, _] = add_folders(&adapters).await;
        let filed = |id: &str, folder: &str| Document {
            folder_id: Some(folder.into()),
            ..document(id)
        };
        // Bob's document got in there before places were checked.
        let foreign = Document {
            owner_id: bob(),
            ..filed("foreign", "b")
        };
        for document in [&filed("in-a", "a"), &filed("in-b", "b"), &foreign] {
            adapters.documents.add(document).await.unwrap();
        }
        let relocation = FolderMove {
            folder: a.clone(),
            to: in_teamspace(None),
        };
        let moved = adapters.folders.relocate(&relocation).await.unwrap();
        assert_eq!(moved.container(), relocation.to);
        let stored = async |id: &FolderId| {
            let folder = adapters.folders.get(&acme(), id).await.unwrap();
            folder.unwrap().container()
        };
        assert_eq!(stored(&a.id).await, in_teamspace(None));
        assert_eq!(stored(&b.id).await, in_teamspace(Some("a")));
        for (id, folder) in [("in-a", "a"), ("in-b", "b")] {
            let stored = adapters.document(id).await.unwrap();
            assert_eq!(stored.container(), in_teamspace(Some(folder)));
        }
        // It did not become visible to the teamspace.
        assert_eq!(adapters.document("foreign").await, Some(foreign));

        let relocation = FolderMove {
            folder: moved,
            to: private_to(bob(), None),
        };
        adapters.folders.relocate(&relocation).await.unwrap();
        assert_eq!(stored(&b.id).await, private_to(bob(), Some("a")));
        let document = adapters.document("in-b").await.unwrap();
        assert_eq!(document.container(), private_to(bob(), Some("b")));
    }
}

/// Such documents are from before places were checked. A teamspace of the folder's
/// workspace would open them to people who have no role in their own.
#[tokio::test]
async fn a_folder_takes_no_document_of_another_workspace_along() {
    for adapters in Adapters::all().await {
        adapters.teamspaces.add(&teamspace("ts-1")).await.unwrap();
        adapters.workspaces.add(&workspace("ws-2")).await.unwrap();
        let [a, ..] = add_folders(&adapters).await;
        let misplaced = Document {
            workspace_id: "ws-2".into(),
            folder_id: Some("a".into()),
            ..document("misplaced")
        };
        adapters.documents.add(&misplaced).await.unwrap();
        let relocation = FolderMove {
            folder: a,
            to: in_teamspace(None),
        };
        adapters.folders.relocate(&relocation).await.unwrap();
        assert_eq!(adapters.document("misplaced").await, Some(misplaced));
    }
}

#[tokio::test]
async fn a_folder_is_not_relocated_into_itself_or_from_where_it_was() {
    for adapters in Adapters::all().await {
        let [a, b, c] = add_folders(&adapters).await;
        let relocate = async |folder: &Folder, parent: &str| {
            let relocation = FolderMove {
                folder: folder.clone(),
                to: private_to(alice(), Some(parent)),
            };
            adapters.folders.relocate(&relocation).await
        };
        assert_fails!(relocate(&a, "a").await, ValidationFailed);
        assert_fails!(relocate(&a, "b").await, ValidationFailed);
        assert_fails!(relocate(&a, "gone").await, Conflict);
        relocate(&b, "c").await.unwrap();
        // Authorized while the folder was still in "a".
        assert_fails!(relocate(&b, "a").await, Conflict);
        // The parent no longer has the owner it had.
        let given = FolderMove {
            folder: c,
            to: private_to(bob(), None),
        };
        adapters.folders.relocate(&given).await.unwrap();
        assert_fails!(relocate(&a, "c").await, Conflict);
    }
}

/// Each of the two moves is valid, but together they would make a cycle.
#[tokio::test]
async fn two_moves_at_the_same_time_make_no_cycle() {
    for adapters in Adapters::all().await {
        for round in 0..10 {
            let (one, two) = (format!("one-{round}"), format!("two-{round}"));
            for id in [&one, &two] {
                adapters.folders.add(&folder(id, id)).await.unwrap();
                adapters.documents.add(&document(id)).await.unwrap();
            }
            let into = |id: &str, parent: &str| FolderMove {
                folder: folder(id, id),
                to: private_to(alice(), Some(parent)),
            };
            let (first, second) = (into(&one, &two), into(&two, &one));
            let (first, second) = tokio::join!(
                adapters.folders.relocate(&first),
                adapters.folders.relocate(&second)
            );
            assert_ne!(first.is_ok(), second.is_ok());
            let failed = if first.is_ok() { second } else { first };
            assert_fails!(failed, ValidationFailed);

            let below = |id: &str, parent: &str| DocumentMove {
                document: document(id),
                to: private_to(alice(), None),
                parent_id: Some(parent.into()),
                position: 0,
                at: now(),
            };
            let (first, second) = (below(&one, &two), below(&two, &one));
            let (first, second) = tokio::join!(
                adapters.documents.relocate(&first),
                adapters.documents.relocate(&second)
            );
            assert_ne!(first.is_ok(), second.is_ok());
            let failed = if first.is_ok() { second } else { first };
            assert_fails!(failed, ValidationFailed);
        }
    }
}

/// The folder went to another teamspace or owner after the move was authorized. In
/// memory nothing can happen in between.
#[tokio::test]
async fn a_document_does_not_follow_a_folder_that_changed_meanwhile() {
    let Some(adapters) = Adapters::postgres().await else {
        return;
    };
    adapters.workspaces.add(&workspace("ws-1")).await.unwrap();
    adapters.documents.add(&document("d-1")).await.unwrap();
    let given = Folder {
        owner_id: bob(),
        ..folder("f-1", "Box")
    };
    adapters.folders.add(&given).await.unwrap();
    for folder in ["f-1", "gone"] {
        let to = private_to(alice(), Some(folder));
        let relocation = moving(&adapters, "d-1", to).await;
        let refused = adapters.documents.relocate(&relocation).await;
        assert_fails!(refused, Conflict);
    }
    assert_eq!(adapters.document("d-1").await, Some(document("d-1")));
}

fn annotation(id: &str, minutes: i64) -> Annotation {
    Annotation {
        id: id.into(),
        document_id: "d-1".into(),
        author_id: bob(),
        anchor: Anchor {
            block_id: "b-1".into(),
            start: 2,
            end: 4,
            quote: "e\u{301}".into(),
            prefix: "🙂 ".into(),
            suffix: " \"fim\"".into(),
        },
        colour: AnnotationColour::Yellow,
        note: Some("Why? 🤔".into()),
        created_at: minutes_later(minutes),
        updated_at: minutes_later(minutes),
    }
}

#[tokio::test]
async fn annotation_repository_contract() {
    for adapters in Adapters::all().await {
        for id in ["d-1", "d-2"] {
            adapters.documents.add(&document(id)).await.unwrap();
        }
        let repository = &adapters.annotations;
        let (id, other) = ("d-1".into(), "d-2".into());
        // The first two are equally old, so their ids order them.
        for (name, minutes) in [("a-3", 1), ("a-2", 0), ("a-1", 0)] {
            repository.add(&annotation(name, minutes)).await.unwrap();
        }
        let listed = repository.list_for_document(&id).await.unwrap();
        let expected = [("a-1", 0), ("a-2", 0), ("a-3", 1)];
        assert_eq!(listed, expected.map(|(name, at)| annotation(name, at)));
        assert_eq!(repository.count(&id).await.unwrap(), 3);
        assert_eq!(repository.count(&other).await.unwrap(), 0);
        assert!(
            repository
                .list_for_document(&other)
                .await
                .unwrap()
                .is_empty()
        );

        for colour in ["green", "blue", "pink"] {
            let mut changed = annotation("a-1", 0);
            changed.colour = AnnotationColour::parse(colour).unwrap();
            changed.note = None;
            changed.anchor.start = 7;
            changed.updated_at = minutes_later(5);
            repository.update(&changed).await.unwrap();
            let found = repository.get(&id, "a-1").await.unwrap();
            assert_eq!(found, Some(changed));
        }
        assert_eq!(repository.get(&other, "a-1").await.unwrap(), None);

        repository.remove(&other, "a-1").await.unwrap();
        assert!(repository.get(&id, "a-1").await.unwrap().is_some());
        repository.remove(&id, "a-1").await.unwrap();
        repository.update(&annotation("a-1", 0)).await.unwrap();
        assert_eq!(repository.get(&id, "a-1").await.unwrap(), None);
        assert_eq!(repository.count(&id).await.unwrap(), 2);
    }
}

#[tokio::test]
async fn purging_a_document_deletes_its_annotations() {
    let Some(adapters) = Adapters::postgres().await else {
        return;
    };
    adapters.workspaces.add(&workspace("ws-1")).await.unwrap();
    adapters.documents.add(&document("d-1")).await.unwrap();
    let repository = &adapters.annotations;
    repository.add(&annotation("a-1", 0)).await.unwrap();
    let id = "d-1".into();
    let trashed = trash(&adapters, "d-1").await;
    adapters.documents.purge(&trashed).await.unwrap();
    assert_eq!(repository.count(&id).await.unwrap(), 0);
}
