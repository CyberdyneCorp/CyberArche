use crate::agent::{insert_text, says, seed, uses};
use crate::world::*;
use chrono::{Duration, TimeZone, Utc};
use cyberarche_application::ports::scheduled_agents::ScheduledAgentRepository;
use cyberarche_application::ports::telemetry::Clock;
use cyberarche_application::use_cases::scheduled_agents::NewScheduledTask;
use cyberarche_domain::documents::Document;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::relationships::Permission;
use cyberarche_domain::scheduled_agents::{
    AgentTaskRun, ScheduledAgentTask, next_cron_time, validate_cron,
};
use cyberarche_domain::workspaces::Workspace;
use serde_json::json;

fn daily() -> NewScheduledTask {
    NewScheduledTask {
        name: "Digest".to_owned(),
        instruction: "Write a one-line status.".to_owned(),
        schedule_cron: "0 9 * * *".to_owned(),
        ..NewScheduledTask::default()
    }
}

struct Scheduled {
    world: World,
    workspace: Workspace,
    document: Document,
    task: ScheduledAgentTask,
}

impl Scheduled {
    async fn new(task: NewScheduledTask) -> Self {
        let world = World::default();
        let (workspace, document) = world.shared_document("Doc").await;
        let task = NewScheduledTask {
            document_id: Some(document.id.clone()),
            ..task
        };
        let task = world
            .scheduled_agents
            .create(&alice(), &workspace.id, task)
            .await
            .unwrap();
        Self {
            world,
            workspace,
            document,
            task,
        }
    }

    /// Changes the stored task, and makes it due.
    async fn make_due(&self, change: impl FnOnce(&mut ScheduledAgentTask)) {
        let mut task = self.task.clone();
        task.next_run_at = Some(self.world.clock.now() - Duration::minutes(1));
        change(&mut task);
        self.world.scheduled_rows.update(&task).await.unwrap();
    }

    async fn tick(&self) -> usize {
        self.world
            .scheduled_agents
            .run_due(self.world.clock.now())
            .await
            .unwrap()
    }

    async fn runs(&self) -> Vec<AgentTaskRun> {
        let (cases, workspace) = (&self.world.scheduled_agents, &self.workspace.id);
        cases
            .list_runs(&alice(), workspace, &self.task.id)
            .await
            .unwrap()
    }

    /// The outcome of the only run, after making the task due.
    async fn outcome(&self) -> String {
        self.make_due(|_| ()).await;
        self.tick().await;
        let mut runs = self.runs().await;
        assert_eq!(runs.len(), 1);
        runs.remove(0).outcome
    }
}

#[test]
fn cron_validation_and_next_time() {
    validate_cron("*/15 * * * *").unwrap();
    for invalid in ["bad", "99 * * * *"] {
        assert!(validate_cron(invalid).is_err());
    }
    let at = |day, hour, minute| Utc.with_ymd_and_hms(2026, 7, day, hour, minute, 0).unwrap();
    let next = |cron| next_cron_time(cron, at(12, 9, 7)).unwrap();
    assert_eq!(next("*/15 * * * *"), at(12, 9, 15));
    assert_eq!(next("0 0 * * *"), at(13, 0, 0));
}

#[tokio::test]
async fn create_stores_owner_tenant_and_next_run() {
    let scheduled = Scheduled::new(daily()).await;
    let task = &scheduled.task;
    assert_eq!(
        (&task.owner_id, &task.tenant_id),
        (&alice().user_id, &alice().tenant_id)
    );
    assert!(task.enabled && task.next_run_at.is_some());
    let cases = &scheduled.world.scheduled_agents;
    let listed = cases.list(&alice(), &scheduled.workspace.id).await.unwrap();
    assert_eq!(listed, std::slice::from_ref(task));
}

#[tokio::test]
async fn create_rejects_bad_cron() {
    let world = World::default();
    let id = world.workspace("WS").await.id;
    let bad_cron = NewScheduledTask {
        schedule_cron: "nope".to_owned(),
        ..daily()
    };
    let blank = NewScheduledTask {
        name: " ".to_owned(),
        ..daily()
    };
    for task in [bad_cron, blank] {
        let result = world.scheduled_agents.create(&alice(), &id, task).await;
        assert_fails!(result, ValidationFailed);
    }
}

#[tokio::test]
async fn only_editor_creates() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    let result = world
        .scheduled_agents
        .create(&carol(), &workspace.id, daily())
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn non_owner_editor_cannot_toggle_task() {
    let scheduled = Scheduled::new(daily()).await;
    let (cases, id) = (&scheduled.world.scheduled_agents, &scheduled.workspace.id);
    scheduled
        .world
        .join(&scheduled.workspace, &bob(), Role::Editor)
        .await;
    let task = &scheduled.task.id;
    assert_fails!(
        cases.set_enabled(&bob(), id, task, false).await,
        NotAuthorized
    );
    assert_fails!(cases.delete(&bob(), id, task).await, NotAuthorized);
}

#[tokio::test]
async fn non_owner_viewer_cannot_read_run_history() {
    let scheduled = Scheduled::new(daily()).await;
    let (cases, id) = (&scheduled.world.scheduled_agents, &scheduled.workspace.id);
    scheduled
        .world
        .join(&scheduled.workspace, &carol(), Role::Viewer)
        .await;
    assert_fails!(
        cases.list_runs(&carol(), id, &scheduled.task.id).await,
        NotAuthorized
    );
}

#[tokio::test]
async fn due_task_runs_writes_to_doc_and_notifies() {
    let scheduled = Scheduled::new(daily()).await;
    let world = &scheduled.world;
    scheduled.make_due(|_| ()).await;
    world.llm.script([says("All systems nominal.")]);
    assert_eq!(scheduled.tick().await, 1);

    let blocks = world.blocks(&scheduled.document).await;
    assert_eq!(block_texts(&blocks), ["All systems nominal."]);
    let notifications = world.notifications.list(&alice(), 10).await.unwrap();
    assert_eq!(notifications[0].kind, "agent_task");
    assert_eq!(notifications[0].snippet, "Agent task 'Digest' succeeded");
    let runs = scheduled.runs().await;
    assert_eq!(runs.len(), 1);
    assert_eq!(
        (runs[0].outcome.as_str(), runs[0].trigger.as_str()),
        ("succeeded", "schedule")
    );

    let tenant = &alice().tenant_id;
    let task = world
        .scheduled_rows
        .get(tenant, &scheduled.task.id)
        .await
        .unwrap()
        .unwrap();
    assert!(!task.running && task.lease_until.is_none());
    assert!(task.next_run_at.unwrap() > world.clock.now());
}

#[tokio::test]
async fn a_task_without_a_document_creates_one_per_run() {
    let scheduled = Scheduled::new(daily()).await;
    let world = &scheduled.world;
    scheduled.make_due(|task| task.document_id = None).await;
    world.llm.script([says("Report")]);
    scheduled.tick().await;
    let created = scheduled.runs().await.remove(0).document_id.unwrap();
    let document = world.documents.get(&alice(), &created).await.unwrap();
    assert_eq!(document.title, "Digest — agent output");
    assert_eq!(block_texts(&world.blocks(&document).await), ["Report"]);
}

#[tokio::test]
async fn disabled_task_does_not_run() {
    let scheduled = Scheduled::new(daily()).await;
    let (cases, id) = (&scheduled.world.scheduled_agents, &scheduled.workspace.id);
    let task = cases
        .set_enabled(&alice(), id, &scheduled.task.id, false)
        .await
        .unwrap();
    assert!(!task.enabled);
    scheduled
        .make_due(|stored| stored.enabled = task.enabled)
        .await;
    assert_eq!(scheduled.tick().await, 0);
    assert!(scheduled.runs().await.is_empty());
}

#[tokio::test]
async fn task_is_claimed_at_most_once_per_tick() {
    let scheduled = Scheduled::new(daily()).await;
    scheduled.make_due(|_| ()).await;
    let (rows, now) = (&scheduled.world.scheduled_rows, scheduled.world.clock.now());
    let lease = now + Duration::seconds(300);
    assert!(rows.claim_due(now, lease).await.unwrap().is_some());
    assert!(rows.claim_due(now, lease).await.unwrap().is_none());
    // An expired lease can be claimed again.
    let later = lease + Duration::seconds(1);
    let claimed = rows.claim_due(later, later + Duration::seconds(300)).await;
    assert!(claimed.unwrap().is_some());
}

#[tokio::test]
async fn background_run_refuses_destructive_tools() {
    let scheduled = Scheduled::new(daily()).await;
    let world = &scheduled.world;
    seed(world, &scheduled.document, &["delete me"]).await;
    world.llm.script([
        uses("delete_block", json!({"block_id": "b1"})),
        says("done"),
    ]);
    scheduled.outcome().await;
    let blocks = world.blocks(&scheduled.document).await;
    assert_eq!(block_texts(&blocks)[0], "delete me");
}

#[tokio::test]
async fn run_denied_when_owner_lost_access() {
    let scheduled = Scheduled::new(daily()).await;
    scheduled
        .make_due(|task| task.owner_id = "nobody".into())
        .await;
    scheduled.tick().await;
    let runs = scheduled.runs().await;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].outcome, "denied");
}

#[tokio::test]
async fn a_failed_run_is_recorded_and_rescheduled() {
    let scheduled = Scheduled::new(daily()).await;
    let (world, document) = (&scheduled.world, &scheduled.document.id);
    world.documents.trash(&alice(), document).await.unwrap();
    assert_eq!(scheduled.outcome().await, "failed");
    assert_eq!(scheduled.runs().await[0].detail, "document not found");
    assert_eq!(scheduled.tick().await, 0);
}

#[tokio::test]
async fn run_stops_on_action_limit() {
    let scheduled = Scheduled::new(NewScheduledTask {
        max_actions: 1,
        ..daily()
    })
    .await;
    scheduled.world.llm.script(vec![insert_text("x"); 10]);
    assert_eq!(scheduled.outcome().await, "stopped_actions");
}

#[tokio::test]
async fn run_stops_on_round_limit() {
    let limits = NewScheduledTask {
        max_tool_rounds: 2,
        max_actions: 99,
        ..daily()
    };
    let scheduled = Scheduled::new(limits).await;
    scheduled.world.llm.script(vec![insert_text("x"); 10]);
    assert_eq!(scheduled.outcome().await, "stopped_rounds");
}

#[tokio::test]
async fn run_stops_on_wall_clock_limit() {
    let scheduled = Scheduled::new(NewScheduledTask {
        max_wall_seconds: 0,
        ..daily()
    })
    .await;
    scheduled.world.llm.script(vec![insert_text("x"); 10]);
    assert_eq!(scheduled.outcome().await, "stopped_timeout");
}

/// Regression: a missing answer about managing was taken for a denial.
#[tokio::test]
async fn a_workspace_owner_is_not_denied_without_an_answer() {
    let world = World::over_the_graph();
    let workspace = world.workspace("WS").await;
    world.join(&workspace, &bob(), Role::Editor).await;
    let (cases, id) = (&world.scheduled_agents, &workspace.id);
    let task = cases.create(&bob(), id, daily()).await.unwrap().id;
    world.stop_answering(&[Permission::Manage]);
    let read = cases.list_runs(&alice(), id, &task).await;
    assert_fails!(read, UpstreamUnavailable);
    cases.list_runs(&bob(), id, &task).await.unwrap();
    world.stop_answering(&[]);
    cases.list_runs(&alice(), id, &task).await.unwrap();
}

/// Regression: a run during an outage of the identity service was used up, and the next
/// one was a day later.
#[tokio::test]
async fn a_run_waits_for_answers_about_access() {
    let world = World::over_the_graph();
    let workspace = world.workspace("WS").await;
    let (cases, id) = (&world.scheduled_agents, &workspace.id);
    let mut task = cases.create(&alice(), id, daily()).await.unwrap();
    task.next_run_at = Some(world.clock.now());
    world.scheduled_rows.update(&task).await.unwrap();
    let tick = async || cases.run_due(world.clock.now()).await.unwrap();
    let runs = async || cases.list_runs(&alice(), id, &task.id).await.unwrap();

    world.stop_answering(&Permission::ALL);
    tick().await;
    assert_eq!(tick().await, 0);
    world.stop_answering(&[]);
    assert_eq!(runs().await, []);
    world.clock.tick(299);
    assert_eq!(tick().await, 0);
    world.clock.tick(1);
    world.llm.script([says("Fine.")]);
    assert_eq!(tick().await, 1);
    assert_eq!(runs().await[0].outcome, "succeeded");
}
