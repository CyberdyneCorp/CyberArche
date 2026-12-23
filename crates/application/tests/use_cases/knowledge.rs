use crate::world::*;
use cyberarche_application::AppResult;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::rag::{IngestionRecord, RagQueryMode, RagTask, RagTaskStatus};
use cyberarche_application::use_cases::knowledge::SourceFile;
use cyberarche_application::use_cases::workspaces::project_slug_for;
use cyberarche_domain::ids::WorkspaceId;
use cyberarche_domain::memberships::Role;

pub fn file(filename: &str, content: &str) -> SourceFile {
    SourceFile {
        filename: filename.to_owned(),
        content: content.as_bytes().to_vec(),
        content_type: "application/octet-stream".to_owned(),
    }
}

async fn ingest(
    world: &World,
    caller: &CallerContext,
    workspace: &WorkspaceId,
    filename: &str,
    content: &str,
) -> AppResult<IngestionRecord> {
    world
        .knowledge
        .ingest_file(caller, workspace, file(filename, content), false)
        .await
}

#[tokio::test]
async fn workspace_creation_provisions_isolated_rag_project() {
    let world = World::default();
    let workspace = world.workspace("Research").await;
    let slug = project_slug_for(&workspace);
    assert_eq!(workspace.rag_project_slug.as_deref(), Some(slug.as_str()));
    assert_eq!(world.rag.files(&slug), Some(Vec::new()));
}

#[tokio::test]
async fn first_use_provisions_a_deferred_project() {
    let world = World::default();
    world.rag.set_down(true);
    let workspace = world.workspace("Late").await;
    assert_eq!(workspace.rag_project_slug, None);
    let query = async || {
        let mode = RagQueryMode::Hybrid;
        world
            .knowledge
            .query(&alice(), &workspace.id, "x", mode)
            .await
    };
    assert_fails!(query().await, NotFound);
    world.rag.set_down(false);
    world
        .knowledge
        .provision_project(&alice(), &workspace.id)
        .await
        .unwrap();
    assert!(query().await.is_ok());
}

#[tokio::test]
async fn queries_are_scoped_to_the_workspace_project() {
    let world = World::default();
    let (a, b) = (world.workspace("A").await, world.workspace("B").await);
    ingest(&world, &alice(), &a.id, "a.txt", "alpha knowledge")
        .await
        .unwrap();
    let query = async |id: &WorkspaceId| {
        world
            .knowledge
            .query(&alice(), id, "alpha", RagQueryMode::Hybrid)
            .await
            .unwrap()
    };
    assert!(query(&a.id).await.contains("a.txt"));
    assert!(!query(&b.id).await.contains("a.txt"));
}

#[tokio::test]
async fn ingestion_tracks_task_to_completion() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let record = ingest(&world, &alice(), &workspace.id, "paper.pdf", "%PDF-1.7")
        .await
        .unwrap();
    assert_eq!(record.status, RagTaskStatus::Processing);
    let refreshed = world
        .knowledge
        .refresh_task(&alice(), &workspace.id, &record.task_id)
        .await;
    assert_eq!(refreshed.unwrap().status, RagTaskStatus::Completed);
    let listed = world
        .knowledge
        .list_sources(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(listed[0].status, RagTaskStatus::Completed);
}

#[tokio::test]
async fn webhook_updates_the_record_and_a_failed_file_can_be_retried() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let first = ingest(&world, &alice(), &workspace.id, "a.pdf", "same")
        .await
        .unwrap();
    let failed = |task_id: &str| RagTask {
        task_id: task_id.to_owned(),
        status: RagTaskStatus::Failed,
        error: Some("bad file".to_owned()),
    };
    assert_fails!(
        world.knowledge.complete_from_webhook(failed("ghost")).await,
        NotFound
    );
    world
        .knowledge
        .complete_from_webhook(failed(&first.task_id))
        .await
        .unwrap();
    let listed = world
        .knowledge
        .list_sources(&alice(), &workspace.id)
        .await
        .unwrap();
    assert_eq!(listed[0].error.as_deref(), Some("bad file"));
    let second = ingest(&world, &alice(), &workspace.id, "a.pdf", "same")
        .await
        .unwrap();
    assert_ne!(second.task_id, first.task_id);
}

#[tokio::test]
async fn duplicate_content_is_not_reingested() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let first = ingest(&world, &alice(), &workspace.id, "data.csv", "a,b\n1,2")
        .await
        .unwrap();
    let second = ingest(&world, &alice(), &workspace.id, "copy.csv", "a,b\n1,2")
        .await
        .unwrap();
    assert_eq!(second.task_id, first.task_id);
    assert_eq!(world.rag.task_count(&project_slug_for(&workspace)), 1);
}

#[tokio::test]
async fn force_reingestion_bypasses_dedupe() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let first = ingest(&world, &alice(), &workspace.id, "data.csv", "a,b")
        .await
        .unwrap();
    let again = file("data.csv", "a,b");
    let forced = world
        .knowledge
        .ingest_file(&alice(), &workspace.id, again, true)
        .await
        .unwrap();
    assert_ne!(forced.task_id, first.task_id);
}

#[tokio::test]
async fn delete_source_cascades_to_rag_datasource() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let slug = project_slug_for(&workspace);
    ingest(&world, &alice(), &workspace.id, "notes.md", "# notes")
        .await
        .unwrap();
    assert_eq!(world.rag.files(&slug).unwrap(), ["notes.md"]);
    world
        .knowledge
        .delete_source(&alice(), &workspace.id, "notes.md")
        .await
        .unwrap();
    assert!(world.rag.files(&slug).unwrap().is_empty());
    assert!(
        world
            .knowledge
            .list_sources(&alice(), &workspace.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn non_member_cannot_ingest() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    let result = ingest(&world, &bob_other_tenant(), &workspace.id, "x.txt", "x").await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn viewer_cannot_ingest_but_can_query() {
    let world = World::default();
    let workspace = world.workspace("Docs").await;
    world.join(&workspace, &carol(), Role::Viewer).await;
    assert_fails!(
        ingest(&world, &carol(), &workspace.id, "x.txt", "x").await,
        NotAuthorized
    );
    let mode = "mix".parse().unwrap();
    let answer = world
        .knowledge
        .query(&carol(), &workspace.id, "anything", mode)
        .await
        .unwrap();
    assert!(answer.contains("mix"), "{answer}");
    assert_fails!("nope".parse::<RagQueryMode>(), ValidationFailed);
}
