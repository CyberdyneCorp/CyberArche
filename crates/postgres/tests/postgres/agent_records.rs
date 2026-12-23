//! Agent runs, scheduled tasks, skills, templates and Google connections.

use crate::support::*;
use cyberarche_application::ports::agent::{AgentRun, AgentRunRepository};
use cyberarche_application::ports::google_workspace::{
    ConnectionOwner, EncryptedTokens, GoogleConnectionRepository,
};
use cyberarche_application::ports::scheduled_agents::ScheduledAgentRepository;
use cyberarche_application::ports::skills::AgentSkillRepository;
use cyberarche_application::ports::templates::TemplateRepository;
use cyberarche_domain::google_workspace::GoogleConnection;
use cyberarche_domain::scheduled_agents::{AgentTaskRun, ScheduledAgentTask};
use cyberarche_domain::skills::AgentSkill;
use cyberarche_domain::templates::Template;
use cyberarche_postgres::*;
use serde_json::json;

#[tokio::test]
async fn agent_runs_round_trip_newest_first() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresAgentRuns(db.clone());
    let run = |id: &str, minutes| AgentRun {
        id: id.into(),
        tenant_id: acme(),
        user_id: alice(),
        document_id: Some("d-1".into()),
        model: "a-model".into(),
        prompt: "Summarize".into(),
        tools_used: vec!["read_document".into(), "append_blocks".into()],
        outcome: Some("ok".into()),
        started_at: minutes_later(minutes),
        finished_at: Some(minutes_later(minutes + 1)),
    };
    let elsewhere = AgentRun {
        document_id: None,
        outcome: None,
        finished_at: None,
        ..run("r-3", 0)
    };
    for run in [&run("r-1", 0), &run("r-2", 5), &elsewhere] {
        repository.add(run).await.unwrap();
    }
    let listed = repository
        .list_for_document(&acme(), &"d-1".into())
        .await
        .unwrap();
    assert_eq!(listed, [run("r-2", 5), run("r-1", 0)]);
    assert!(
        repository
            .list_for_document(&globex(), &"d-1".into())
            .await
            .unwrap()
            .is_empty()
    );
}

fn task(id: &str, due: Option<i64>) -> ScheduledAgentTask {
    ScheduledAgentTask {
        id: id.into(),
        tenant_id: acme(),
        owner_id: alice(),
        name: "Digest".into(),
        instruction: "Summarize the week".into(),
        workspace_id: ws_1(),
        schedule_cron: "0 9 * * 1".into(),
        created_at: now(),
        updated_at: now(),
        document_id: Some("d-1".into()),
        enabled: true,
        next_run_at: due.map(minutes_later),
        running: false,
        lease_until: None,
        max_tool_rounds: 5,
        max_wall_seconds: 60,
        max_actions: 7,
    }
}

async fn scheduled(
    tasks: &[ScheduledAgentTask],
) -> Option<(TestDatabase, PostgresScheduledAgents)> {
    let db = TestDatabase::seeded().await?;
    let repository = PostgresScheduledAgents(db.clone());
    for task in tasks {
        repository.add(task).await.unwrap();
    }
    Some((db, repository))
}

#[tokio::test]
async fn scheduled_tasks_round_trip() {
    let mut newer = task("t-2", None);
    newer.document_id = None;
    newer.created_at = minutes_later(1);
    let first = task("t-1", Some(0));
    let Some((_db, repository)) = scheduled(&[first.clone(), newer.clone()]).await else {
        return;
    };
    let id = "t-1".into();
    assert_eq!(
        repository.get(&acme(), &id).await.unwrap(),
        Some(first.clone())
    );
    assert_eq!(repository.get(&globex(), &id).await.unwrap(), None);
    let listed = repository
        .list_for_workspace(&acme(), &ws_1())
        .await
        .unwrap();
    assert_eq!(listed, [newer.clone(), first]);

    let changed = ScheduledAgentTask {
        name: "Renamed".into(),
        instruction: "Other".into(),
        schedule_cron: "* * * * *".into(),
        document_id: None,
        enabled: false,
        running: true,
        lease_until: Some(minutes_later(9)),
        max_tool_rounds: 1,
        max_wall_seconds: 2,
        max_actions: 3,
        updated_at: minutes_later(3),
        ..task("t-1", Some(8))
    };
    repository.update(&changed).await.unwrap();
    assert_eq!(repository.get(&acme(), &id).await.unwrap(), Some(changed));
    repository.delete(&globex(), &id).await.unwrap();
    assert!(repository.get(&acme(), &id).await.unwrap().is_some());
    repository.delete(&acme(), &id).await.unwrap();
    assert_eq!(
        repository
            .list_for_workspace(&acme(), &ws_1())
            .await
            .unwrap(),
        [newer]
    );
}

#[tokio::test]
async fn claiming_takes_each_due_task_once() {
    let mut disabled = task("t-off", Some(-9));
    disabled.enabled = false;
    let tasks = [
        task("t-1", Some(-1)),
        task("t-2", Some(-5)),
        task("t-later", Some(5)),
        disabled,
    ];
    let Some((_db, repository)) = scheduled(&tasks).await else {
        return;
    };
    let claim = async |at| {
        let claimed = repository
            .claim_due(minutes_later(at), minutes_later(at + 10))
            .await;
        claimed.unwrap().map(|task| task.id.0)
    };
    let (first, second, third) = tokio::join!(claim(0), claim(0), claim(0));
    let mut claimed: Vec<String> = [first, second, third].into_iter().flatten().collect();
    // A scheduler may skip a row that another one holds, and get it next time.
    claimed.extend(claim(0).await);
    claimed.sort();
    assert_eq!(claimed, ["t-1", "t-2"]);

    let held = repository
        .get(&acme(), &"t-1".into())
        .await
        .unwrap()
        .unwrap();
    assert!(held.running);
    assert_eq!(held.lease_until, Some(minutes_later(10)));
    repository
        .release(&"t-1".into(), Some(minutes_later(60)))
        .await
        .unwrap();
    let released = repository.get(&acme(), &"t-1".into()).await.unwrap();
    assert_eq!(released, Some(task("t-1", Some(60))));
    // The lease of t-2 has run out, so another scheduler takes it over.
    assert_eq!(claim(11).await.as_deref(), Some("t-2"));
    repository.release(&"t-2".into(), None).await.unwrap();
    let finished = repository.get(&acme(), &"t-2".into()).await.unwrap();
    assert_eq!(finished, Some(task("t-2", None)));
    assert_eq!(claim(11).await.as_deref(), Some("t-later"));
    assert_eq!(claim(11).await, None);
}

#[tokio::test]
async fn task_runs_are_listed_newest_first_up_to_a_limit() {
    let Some((_db, repository)) = scheduled(&[task("t-1", None)]).await else {
        return;
    };
    let run = |id: &str, minutes| AgentTaskRun {
        id: id.into(),
        tenant_id: acme(),
        task_id: "t-1".into(),
        owner_id: alice(),
        trigger: "schedule".into(),
        outcome: "ok".into(),
        started_at: minutes_later(minutes),
        finished_at: Some(minutes_later(minutes + 1)),
        document_id: Some("d-1".into()),
        detail: "done".into(),
        tools_used: vec!["web_search".into()],
    };
    let bare = AgentTaskRun {
        document_id: None,
        tools_used: Vec::new(),
        finished_at: None,
        ..run("r-2", 2)
    };
    for run in [&run("r-1", 1), &run("r-3", 3), &bare] {
        repository.record_run(run).await.unwrap();
    }
    let listed = repository
        .list_runs(&acme(), &"t-1".into(), 2)
        .await
        .unwrap();
    assert_eq!(listed, [run("r-3", 3), bare]);
    let none = repository.list_runs(&acme(), &"t-1".into(), 0).await;
    assert!(none.unwrap().is_empty());
}

#[tokio::test]
async fn skills_round_trip() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresAgentSkills(db.clone());
    let id = "s-1".into();
    let mut skill = AgentSkill {
        id: "s-1".into(),
        tenant_id: acme(),
        workspace_id: ws_1(),
        name: "Brief".into(),
        instruction: "Write about {{topic}}".into(),
        created_by: alice(),
        created_at: now(),
        description: "A brief".into(),
        variables: vec!["topic".into()],
    };
    repository.add(&skill).await.unwrap();
    assert_eq!(
        repository.get(&acme(), &id).await.unwrap(),
        Some(skill.clone())
    );
    assert_eq!(repository.get(&globex(), &id).await.unwrap(), None);
    skill.name = "Long".into();
    skill.description = "A long one".into();
    skill.instruction = "Write".into();
    skill.variables = Vec::new();
    repository.update(&skill).await.unwrap();
    assert_eq!(
        repository
            .list_for_workspace(&acme(), &ws_1())
            .await
            .unwrap(),
        [skill]
    );
    repository.delete(&globex(), &id).await.unwrap();
    assert!(repository.get(&acme(), &id).await.unwrap().is_some());
    repository.delete(&acme(), &id).await.unwrap();
    assert_eq!(repository.get(&acme(), &id).await.unwrap(), None);
}

#[tokio::test]
async fn templates_round_trip() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresTemplates(db.clone());
    let id = "t-1".into();
    let template = Template {
        id: "t-1".into(),
        tenant_id: acme(),
        workspace_id: ws_1(),
        name: "Meeting".into(),
        created_by: alice(),
        created_at: now(),
        content: vec![json!({"type": "heading", "data": {"text": "Título \"x\""}})],
    };
    repository.add(&template).await.unwrap();
    assert_eq!(
        repository.get(&acme(), &id).await.unwrap(),
        Some(template.clone())
    );
    assert_eq!(
        repository
            .list_for_workspace(&acme(), &ws_1())
            .await
            .unwrap(),
        [template]
    );
    repository.delete(&globex(), &id).await.unwrap();
    assert!(repository.get(&acme(), &id).await.unwrap().is_some());
    repository.delete(&acme(), &id).await.unwrap();
    assert_eq!(repository.get(&acme(), &id).await.unwrap(), None);
}

#[tokio::test]
async fn a_new_google_connection_replaces_the_one_of_its_owner() {
    let Some(db) = TestDatabase::seeded().await else {
        return;
    };
    let repository = PostgresGoogleConnections(db.clone());
    let owner = ConnectionOwner {
        tenant_id: acme(),
        workspace_id: ws_1(),
        user_id: alice(),
    };
    let tokens = |access: &[u8]| EncryptedTokens {
        access: access.into(),
        refresh: vec![0, 255],
    };
    let mut connection = GoogleConnection {
        id: "g-1".into(),
        tenant_id: acme(),
        workspace_id: ws_1(),
        user_id: alice(),
        google_email: "a@example.com".into(),
        status: "active".into(),
        scopes: vec!["drive".into()],
        created_at: now(),
        updated_at: now(),
        token_expires_at: Some(minutes_later(60)),
    };
    repository
        .upsert(&connection, &tokens(b"one"))
        .await
        .unwrap();
    assert_eq!(
        repository.get(&owner).await.unwrap(),
        Some(connection.clone())
    );

    connection.google_email = "b@example.com".into();
    connection.scopes = vec!["drive".into(), "gmail".into()];
    connection.updated_at = minutes_later(1);
    let reconnected = GoogleConnection {
        id: "g-2".into(),
        ..connection.clone()
    };
    repository
        .upsert(&reconnected, &tokens(b"two"))
        .await
        .unwrap();
    assert_eq!(
        repository.get(&owner).await.unwrap(),
        Some(connection.clone())
    );
    assert_eq!(
        repository.read_tokens(&owner).await.unwrap(),
        Some(tokens(b"two"))
    );

    repository
        .set_status(&owner, "expired", minutes_later(2))
        .await
        .unwrap();
    let expired = repository.get(&owner).await.unwrap().unwrap();
    assert_eq!(
        (expired.status.as_str(), expired.updated_at),
        ("expired", minutes_later(2))
    );
    let other = ConnectionOwner {
        user_id: bob(),
        ..owner.clone()
    };
    assert_eq!(repository.get(&other).await.unwrap(), None);
    repository.delete(&owner).await.unwrap();
    assert_eq!(repository.get(&owner).await.unwrap(), None);
    assert_eq!(repository.read_tokens(&owner).await.unwrap(), None);
}
