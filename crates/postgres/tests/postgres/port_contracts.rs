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
use cyberarche_domain::annotations::{Anchor, Annotation, AnnotationColour};
use cyberarche_domain::api_keys::ApiKey;
use cyberarche_domain::collections::{PropertyDef, PropertyType, View, ViewKind};
use cyberarche_domain::connectors::Connector;
use cyberarche_domain::documents::Document;
use cyberarche_domain::folders::Folder;
use cyberarche_domain::ids::UserId;
use cyberarche_domain::memberships::{DocumentGrant, Role, WorkspaceMembership};
use cyberarche_domain::sharing::{ShareLink, ShareLinkOpening, SharePermission};
use cyberarche_domain::teamspaces::TeamspaceMembership;
use cyberarche_postgres::*;
use serde_json::json;
use std::sync::Arc;

struct Adapters {
    workspaces: Box<dyn WorkspaceRepository>,
    documents: Box<dyn DocumentRepository>,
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
        Self {
            workspaces: Box::new(MemoryWorkspaces::default()),
            documents: Box::new(MemoryDocuments::default()),
            updates: Box::new(MemoryUpdateLog::new(Arc::new(FixedClock::default()))),
            api_keys: Box::new(MemoryApiKeys::default()),
            teamspaces: Box::new(MemoryTeamspaces::default()),
            collections: Box::new(MemoryCollections::default()),
            favorites: Box::new(MemoryFavorites::default()),
            memberships: Box::new(MemoryMemberships::default()),
            share_links: Box::new(MemoryShareLinks::default()),
            connectors: Box::new(MemoryConnectors::default()),
            folders: Box::new(MemoryFolders::default()),
            annotations: Box::new(MemoryAnnotations::default()),
            database: None,
        }
    }

    async fn postgres() -> Option<Self> {
        let db = TestDatabase::create().await?;
        Some(Self {
            workspaces: Box::new(PostgresWorkspaces(db.clone())),
            documents: Box::new(PostgresDocuments(db.clone())),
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

        let trashed = adapters.document("d-1").await.unwrap().trash(now());
        repository.update(&trashed).await.unwrap();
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

        repository.update(&inside("d-2")).await.unwrap();
        assert_eq!(adapters.document("d-2").await, Some(inside("d-2")));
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
        repository.update(&row("done").trash(now())).await.unwrap();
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
        let nobody = repository.openings_for_user(&carol()).await.unwrap();
        assert!(nobody.is_empty());

        // Both show the link as it is now.
        let revoked = one.revoke(minutes_later(6));
        repository.update(&revoked).await.unwrap();
        assert_eq!(opened("d-1", bob()).await, std::slice::from_ref(&revoked));
        let openings = repository.openings_for_user(&bob()).await.unwrap();
        assert_eq!(openings, [second, opening(&revoked, bob(), 0)]);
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
        repository.add(&document("p-1")).await.unwrap();
        let child = Document {
            parent_id: Some("p-1".into()),
            ..document("c-1")
        };
        repository.add(&child).await.unwrap();
        let purged = repository.purge(&acme(), &"p-1".into()).await.unwrap();
        assert_eq!(purged, ["p-1".into(), "c-1".into()]);
        assert_eq!(adapters.document("p-1").await, None);
        assert_eq!(adapters.document("c-1").await, None);
        assert!(
            repository
                .purge(&acme(), &"p-1".into())
                .await
                .unwrap()
                .is_empty()
        );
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

    adapters.documents.purge(&acme(), &id).await.unwrap();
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
    adapters.documents.purge(&acme(), &id).await.unwrap();
    assert_eq!(repository.count(&id).await.unwrap(), 0);
}
