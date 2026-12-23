use crate::broken_documents::BrokenDocuments;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use cyberarche_application::AppResult;
use cyberarche_application::memory::*;
use cyberarche_application::ports::collections::{CollectionRepository, ReminderStateRepository};
use cyberarche_application::ports::notifications::NotificationRepository;
use cyberarche_application::ports::repositories::DocumentRepository;
use cyberarche_application::use_cases::collection_reminders::CollectionReminderUseCases;
use cyberarche_application::use_cases::notifications::NotificationDispatcher;
use cyberarche_domain::collections::{Collection, PropertyDef, PropertyType};
use cyberarche_domain::documents::{Document, NewDocument};
use cyberarche_domain::ids::{NotificationId, TenantId, UserId};
use cyberarche_domain::notifications::Notification;
use serde_json::{Value, json};
use std::sync::Arc;

const DUE: &str = "2026-07-19T00:00:00+00:00";

fn now() -> DateTime<Utc> {
    "2026-07-19T12:00:00Z".parse().unwrap()
}

/// An inbox that fails to store anything for one user.
struct Inbox {
    stored: MemoryNotifications,
    fails_for: Option<UserId>,
}

#[async_trait]
impl NotificationRepository for Inbox {
    async fn add(&self, notification: &Notification) -> AppResult<()> {
        if self.fails_for.as_ref() == Some(&notification.recipient_id) {
            return Err(anyhow::anyhow!("boom").into());
        }
        self.stored.add(notification).await
    }

    async fn list_for_user(
        &self,
        tenant: &TenantId,
        user: &UserId,
        limit: usize,
    ) -> AppResult<Vec<Notification>> {
        self.stored.list_for_user(tenant, user, limit).await
    }

    async fn unread_count(&self, tenant: &TenantId, user: &UserId) -> AppResult<usize> {
        self.stored.unread_count(tenant, user).await
    }

    async fn unread_since(
        &self,
        tenant: &TenantId,
        user: &UserId,
        since: Option<DateTime<Utc>>,
    ) -> AppResult<Vec<Notification>> {
        self.stored.unread_since(tenant, user, since).await
    }

    async fn mark_read(
        &self,
        tenant: &TenantId,
        user: &UserId,
        id: &NotificationId,
    ) -> AppResult<()> {
        self.stored.mark_read(tenant, user, id).await
    }

    async fn mark_all_read(&self, tenant: &TenantId, user: &UserId) -> AppResult<()> {
        self.stored.mark_all_read(tenant, user).await
    }
}

struct Sweep {
    cases: CollectionReminderUseCases,
    documents: Arc<MemoryDocuments>,
    reminders: Arc<MemoryReminderState>,
    inbox: Arc<Inbox>,
}

impl Sweep {
    async fn new(collections: Vec<Collection>, rows: Vec<Document>, fails_for: &str) -> Self {
        let stored_collections = Arc::new(MemoryCollections::default());
        for collection in &collections {
            stored_collections.add(collection).await.unwrap();
        }
        let documents = Arc::new(MemoryDocuments::default());
        for row in &rows {
            documents.add(row).await.unwrap();
        }
        let fails_for = Some(fails_for.into());
        let inbox = Arc::new(Inbox {
            stored: MemoryNotifications::default(),
            fails_for,
        });
        let reminders = Arc::new(MemoryReminderState::default());
        let cases = CollectionReminderUseCases {
            collections: stored_collections,
            documents: documents.clone(),
            reminders: reminders.clone(),
            dispatcher: Arc::new(NotificationDispatcher {
                notifications: inbox.clone(),
                preferences: Arc::new(MemoryPreferences::default()),
                channels: Vec::new(),
            }),
            ids: Arc::new(SequentialIds::default()),
        };
        Self {
            cases,
            documents,
            reminders,
            inbox,
        }
    }

    async fn run(&self) -> usize {
        self.cases.run_due(now()).await.unwrap()
    }

    async fn sent_to(&self, user: &str) -> Vec<Notification> {
        self.inbox
            .list_for_user(&"acme".into(), &user.into(), 50)
            .await
            .unwrap()
    }

    async fn reminded(&self, row: &str, value: &str) -> bool {
        self.reminders
            .was_reminded(&row.into(), "due", value)
            .await
            .unwrap()
    }
}

fn due(reminder_minutes: i32) -> PropertyDef {
    PropertyDef {
        reminder_minutes,
        ..PropertyDef::new("due", "Due", PropertyType::Date)
    }
}

fn collection(id: &str, tenant: &str, properties: Vec<PropertyDef>) -> Collection {
    let (tenant, workspace) = (tenant.into(), "ws-1".into());
    let created =
        Collection::with_default_view(id.into(), tenant, workspace, "Tasks", "v", now()).unwrap();
    Collection {
        properties,
        ..created
    }
}

fn row(id: &str, collection: &str, creator: &str, properties: Value) -> Document {
    let new = NewDocument {
        id: id.into(),
        workspace_id: "ws-1".into(),
        tenant_id: "acme".into(),
        title: "First".to_owned(),
        parent_id: None,
        position: 0,
        created_by: creator.into(),
        created_at: now(),
        teamspace_id: None,
        collection_id: Some(collection.into()),
    };
    let row = Document::create(new).unwrap();
    row.with_properties(properties.as_object().unwrap().clone(), now())
}

async fn one_row(lead: i32, date: &str) -> Sweep {
    let row = row("r1", "col-1", "alice", json!({"due": date}));
    Sweep::new(
        vec![collection("col-1", "acme", vec![due(lead)])],
        vec![row],
        "",
    )
    .await
}

#[tokio::test]
async fn fires_for_creator_marks_reminded_and_does_not_repeat() {
    let sweep = one_row(1440, "2026-07-20").await;
    assert_eq!(sweep.run().await, 1);
    let sent = sweep.sent_to("alice").await;
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].kind.as_str(), sent[0].actor_id.as_str()),
        ("reminder", "alice")
    );
    assert_eq!(sent[0].document_id, Some("r1".into()));
    assert_eq!(sent[0].snippet, "Reminder: 'Due' for 'First' is due");
    assert!(sweep.reminded("r1", "2026-07-20").await);
    assert_eq!(sweep.run().await, 0);
    assert_eq!(sweep.sent_to("alice").await.len(), 1);
}

#[tokio::test]
async fn changing_the_date_re_arms_the_reminder() {
    let sweep = one_row(0, "2026-07-19T09:00:00+00:00").await;
    assert_eq!((sweep.run().await, sweep.run().await), (1, 0));
    let changed = row(
        "r1",
        "col-1",
        "alice",
        json!({"due": "2026-07-19T10:00:00+00:00"}),
    );
    sweep.documents.update(&changed).await.unwrap();
    assert_eq!(sweep.run().await, 1);
    assert_eq!(sweep.sent_to("alice").await.len(), 2);
}

#[tokio::test]
async fn does_not_fire_before_the_lead_time() {
    let sweep = one_row(60, "2026-07-25T12:00:00+00:00").await;
    assert_eq!(sweep.run().await, 0);
    assert!(sweep.sent_to("alice").await.is_empty());
}

#[tokio::test]
async fn only_date_props_with_a_reminder_are_considered() {
    let text = PropertyDef::new("t", "T", PropertyType::Text);
    let properties = vec![
        due(-1),
        PropertyDef {
            reminder_minutes: 0,
            ..text
        },
    ];
    let row = row(
        "r1",
        "col-1",
        "alice",
        json!({"due": "2026-07-01", "t": "2026-07-01"}),
    );
    let sweep = Sweep::new(vec![collection("col-1", "acme", properties)], vec![row], "").await;
    assert_eq!(sweep.run().await, 0);
    assert!(sweep.sent_to("alice").await.is_empty());
}

#[tokio::test]
async fn empty_and_unparseable_values_are_skipped_and_a_good_row_still_fires() {
    let rows = vec![
        row("bad", "col-1", "alice", json!({"due": "not-a-date"})),
        row("empty", "col-1", "alice", json!({"due": ""})),
        row("null", "col-1", "alice", json!({"due": null})),
        row("missing", "col-1", "alice", json!({})),
        row("good", "col-1", "bob", json!({"due": DUE})),
    ];
    let sweep = Sweep::new(vec![collection("col-1", "acme", vec![due(0)])], rows, "").await;
    assert_eq!(sweep.run().await, 1);
    assert_eq!(sweep.sent_to("bob").await.len(), 1);
    assert!(sweep.sent_to("alice").await.is_empty());
}

#[tokio::test]
async fn a_dispatch_error_on_one_row_does_not_abort_the_sweep() {
    let rows = vec![
        row("r-bad", "col-1", "alice", json!({"due": DUE})),
        row("r-good", "col-1", "bob", json!({"due": DUE})),
    ];
    let sweep = Sweep::new(
        vec![collection("col-1", "acme", vec![due(0)])],
        rows,
        "alice",
    )
    .await;
    assert_eq!(sweep.run().await, 1);
    assert!(sweep.reminded("r-good", DUE).await);
    assert!(!sweep.reminded("r-bad", DUE).await);
}

#[tokio::test]
async fn a_broken_collection_does_not_abort_the_sweep() {
    let collections = ["col-broken", "col-good"]
        .map(|id| collection(id, "acme", vec![due(0)]))
        .to_vec();
    let mut sweep = Sweep::new(collections, Vec::new(), "").await;
    let documents = BrokenDocuments {
        stored: MemoryDocuments::default(),
        broken: "col-broken".into(),
    };
    documents
        .add(&row("r1", "col-good", "alice", json!({"due": DUE})))
        .await
        .unwrap();
    sweep.cases.documents = Arc::new(documents);
    assert_eq!(sweep.run().await, 1);
    assert_eq!(sweep.sent_to("alice").await.len(), 1);
}
