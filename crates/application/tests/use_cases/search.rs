use crate::world::*;
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::use_cases::search::SearchHit;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::workspaces::Workspace;
use serde_json::json;

async fn search(
    world: &World,
    caller: &CallerContext,
    workspace: &Workspace,
    query: &str,
) -> Vec<SearchHit> {
    world
        .search
        .search(caller, &workspace.id, query, 20)
        .await
        .unwrap()
}

#[tokio::test]
async fn title_match_is_flagged_as_a_title_hit() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Roadmap 2026").await;
    let hits = search(&world, &alice(), &workspace, "roadmap").await;
    assert_eq!(
        hits,
        [SearchHit {
            document,
            field: "title",
            snippet: String::new()
        }]
    );
}

#[tokio::test]
async fn content_match_returns_a_snippet_with_the_term() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Untitled").await;
    let text = "The quarterly launch is scheduled for the third of March next year.";
    world.add_blocks(&document, &[paragraph("b1", text)]).await;
    let hits = search(&world, &alice(), &workspace, "LAUNCH").await;
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (&hits[0].document.id, hits[0].field),
        (&document.id, "content")
    );
    assert_eq!(hits[0].snippet, text);
}

#[tokio::test]
async fn documents_the_caller_cannot_view_are_excluded() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Secret plan").await;
    let mallory = caller("mallory", "acme");
    world.join(&workspace, &mallory, Role::Editor).await;
    let mine = search(&world, &alice(), &workspace, "secret").await;
    assert_eq!(mine[0].document.id, document.id);
    assert!(
        search(&world, &mallory, &workspace, "secret")
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn matches_code_source_and_table_cells() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Untitled").await;
    let blocks = [
        json!({"id": "c1", "type": "code", "data": {"source": "print('widget')"}}),
        json!({"id": "t1", "type": "table", "data": {"header": ["Metric"], "rows": [["gadget count"]]}}),
    ];
    world.add_blocks(&document, &blocks).await;
    for query in ["widget", "metric", "gadget"] {
        let hits = search(&world, &alice(), &workspace, query).await;
        assert_eq!(
            hits.iter().map(|hit| hit.field).collect::<Vec<_>>(),
            ["content"],
            "{query}"
        );
    }
}

#[tokio::test]
async fn non_matching_documents_are_omitted() {
    let world = World::default();
    let (workspace, matching) = world.shared_document("Roadmap").await;
    let other = world.document(&workspace, "Unrelated").await;
    world
        .add_blocks(&other, &[paragraph("b1", "nothing to see here")])
        .await;
    let hits = search(&world, &alice(), &workspace, "roadmap").await;
    assert_eq!(
        hits.iter().map(|hit| &hit.document.id).collect::<Vec<_>>(),
        [&matching.id]
    );
}

#[tokio::test]
async fn limit_caps_the_number_of_hits() {
    let world = World::default();
    let (workspace, _) = world.shared_document("Report alpha").await;
    world.document(&workspace, "Report beta").await;
    let hits = world
        .search
        .search(&alice(), &workspace.id, "report", 1)
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
}

#[tokio::test]
async fn snippet_is_ellipsised_when_truncated() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Untitled").await;
    let filler = "x ".repeat(200);
    let text = format!("{filler}needle{filler}");
    world.add_blocks(&document, &[paragraph("b1", &text)]).await;
    let snippet = &search(&world, &alice(), &workspace, "needle").await[0].snippet;
    assert!(
        snippet.starts_with('…') && snippet.ends_with('…'),
        "{snippet}"
    );
    assert!(snippet.contains("needle"), "{snippet}");
}

#[tokio::test]
async fn snippet_survives_text_that_grows_when_lowercased() {
    let world = World::default();
    let (workspace, document) = world.shared_document("Untitled").await;
    let text = format!("{}needle", "İ".repeat(100));
    world.add_blocks(&document, &[paragraph("b1", &text)]).await;
    assert_eq!(
        search(&world, &alice(), &workspace, "needle").await.len(),
        1
    );
}

#[tokio::test]
async fn empty_query_returns_nothing() {
    let world = World::default();
    let (workspace, _) = world.shared_document("Anything").await;
    assert!(search(&world, &alice(), &workspace, "").await.is_empty());
    assert!(search(&world, &alice(), &workspace, "   ").await.is_empty());
}

#[tokio::test]
async fn search_requires_workspace_membership() {
    let world = World::default();
    let (workspace, _) = world.shared_document("Roadmap").await;
    let result = world
        .search
        .search(&bob_other_tenant(), &workspace.id, "roadmap", 20)
        .await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn hidden_matches_do_not_leave_the_page_short() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let teamspace = world.teamspace(&workspace, "Team").await;
    world.invite(&workspace, &bob(), Role::Viewer).await;
    for n in 0..50 {
        world.document(&workspace, &format!("Plan A{n}")).await;
    }
    for title in ["Plan B1", "Plan B2"] {
        world.team_document(&teamspace, title).await;
    }
    let hits = search(&world, &bob(), &workspace, "plan").await;
    let found: Vec<_> = hits.iter().map(|hit| hit.document.title.as_str()).collect();
    assert_eq!(found, ["Plan B1", "Plan B2"]);
}
