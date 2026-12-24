//! Regressions: what others do while an item is moved neither undoes the move nor
//! leaves something open in the place it left (document-model spec). Skipped without
//! `TEST_DATABASE_URL`.

use crate::empty_database::EmptyDatabase;
use crate::support::{Client, Service, id, ids};
use cyberarche_domain::memberships::Role;
use cyberarche_postgres::migrate;
use serde_json::{Value, json};
use tokio::join;

const ROUNDS: usize = 25;

/// Alice, who owns the workspace, and bob, who may write in its teamspace.
struct Team {
    alice: Client,
    bob: Client,
    workspace: Value,
    teamspace: Value,
    _service: Service,
    _database: EmptyDatabase,
}

impl Team {
    async fn start() -> Option<Self> {
        let database = EmptyDatabase::create().await?;
        migrate(&database.url).await.unwrap();
        let service = Service::on(&database).await;
        let (alice, bob) = (service.alice(), service.user("bob"));
        let workspace = alice.workspace("WS").await;
        service.grant(&workspace, "bob", Role::Editor).await;
        let teamspace = alice.teamspace(&workspace).await;
        Some(Self {
            alice,
            bob,
            workspace,
            teamspace,
            _service: service,
            _database: database,
        })
    }

    async fn folder(&self) -> Value {
        let folder = json!({"name": "Box", "teamspace_id": id(&self.teamspace)});
        self.alice.create(&self.folders(), folder).await
    }

    fn folders(&self) -> String {
        format!("/workspaces/{}/folders", id(&self.workspace))
    }
}

#[tokio::test]
async fn saving_titles_during_a_move_does_not_undo_it() {
    let Some(team) = Team::start().await else {
        return;
    };
    for round in 0..ROUNDS {
        let document = team.alice.team_document(&team.teamspace, "Doc").await;
        let path = format!("/documents/{}", id(&document));
        let (title, location) = (format!("{path}/title"), format!("{path}/location"));
        let rename = async {
            for number in 0..5 {
                let title_of = json!({"title": format!("Title {number}")});
                team.bob.patch(&title, title_of).await;
            }
        };
        let (moved, ()) = join!(team.alice.post(&location, json!({})), rename);
        moved.expect(200);
        let stored = team.alice.read(&path).await;
        assert_eq!(stored["teamspace_id"], Value::Null, "round {round}");
        assert_eq!(team.bob.get(&path).await.status, 403, "round {round}");
    }
}

#[tokio::test]
async fn nothing_created_during_a_move_stays_open_to_the_old_place() {
    let Some(team) = Team::start().await else {
        return;
    };
    let mut refused = 0;
    for round in 0..ROUNDS {
        let folder = team.folder().await;
        let location = format!("/folders/{}/location", id(&folder));
        let document = json!({
            "workspace_id": id(&team.workspace), "title": "New", "folder_id": id(&folder)
        });
        let nested = json!({"name": "New", "parent_folder_id": id(&folder)});
        let folders = team.folders();
        let (moved, document, nested) = join!(
            team.alice.post(&location, json!({})),
            team.bob.post("/documents", document),
            team.bob.post(&folders, nested)
        );
        moved.expect(200);
        for created in [document, nested] {
            // Before the move, or refused during or after it.
            assert!(
                [201, 404, 409].contains(&created.status),
                "{}",
                created.status
            );
            refused += usize::from(created.status != 201);
        }
        let inside = |kind: &str| format!("/folders/{}/{kind}", id(&folder));
        for kind in ["documents", "folders"] {
            let listed = team.alice.read(&inside(kind)).await;
            for item in listed.as_array().unwrap() {
                assert_eq!(item["teamspace_id"], Value::Null, "round {round}");
            }
        }
        let visible = team.bob.read(&folders).await;
        assert!(ids(&visible).is_empty(), "round {round}");
    }
    println!("{refused} of {} were refused", 2 * ROUNDS);
}
