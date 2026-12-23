use crate::world::*;
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::llm::{Llm, LlmMessage, LlmResponse, ToolSpec};
use cyberarche_application::use_cases::links::{GraphScope, LinkGraph};
use cyberarche_domain::documents::Document;
use cyberarche_domain::ids::DocumentId;
use cyberarche_domain::teamspaces::Teamspace;
use std::collections::HashSet;
use std::sync::Arc;

async fn write(world: &World, document: &Document, text: &str) {
    world.add_blocks(document, &[paragraph("b1", text)]).await;
}

async fn team(world: &World) -> (Teamspace, GraphScope) {
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "Team").await;
    let scope = GraphScope::Teamspace(team.id.clone());
    (team, scope)
}

fn nodes(graph: &LinkGraph) -> HashSet<&DocumentId> {
    graph.nodes.iter().map(|node| &node.id).collect()
}

fn edges(graph: &LinkGraph) -> HashSet<(&DocumentId, &DocumentId)> {
    graph
        .edges
        .iter()
        .map(|edge| (&edge.source, &edge.target))
        .collect()
}

fn answer(text: &str) -> LlmResponse {
    LlmResponse {
        text: text.to_owned(),
        ..LlmResponse::default()
    }
}

#[tokio::test]
async fn search_in_workspace_filters_by_title_and_scope() {
    let world = World::default();
    let first = world.workspace("WS1").await;
    let second = world.workspace("WS2").await;
    world.document(&first, "Calculus Notes").await;
    world.document(&first, "Algebra").await;
    world.document(&second, "Calculus Elsewhere").await;
    let documents = &world.documents;
    let hits = documents
        .search_in_workspace(&alice(), &first.id, "calc", 50)
        .await
        .unwrap();
    assert_eq!(titles(&hits), ["Calculus Notes"]);
    let all = documents
        .search_in_workspace(&alice(), &first.id, "", 50)
        .await
        .unwrap();
    assert_eq!(titles(&all), ["Algebra", "Calculus Notes"]);
}

#[tokio::test]
async fn backlinks_finds_referencing_document() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let target = world.document(&workspace, "Target Doc").await;
    let linker = world.document(&workspace, "Linker").await;
    let other = world.document(&workspace, "Other").await;
    write(&world, &linker, "See [[Target Doc]] for details").await;
    write(&world, &other, "nothing linked here").await;
    let linking = world.links.backlinks(&alice(), &target.id).await.unwrap();
    assert_eq!(ids(&linking), [&linker.id]);
}

#[tokio::test]
async fn backlinks_are_case_insensitive_and_exclude_self() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let target = world.document(&workspace, "Target Doc").await;
    let linker = world.document(&workspace, "Linker").await;
    write(&world, &target, "I am [[Target Doc]]").await;
    write(&world, &linker, "ref [[target doc]]").await;
    let linking = world.links.backlinks(&alice(), &target.id).await.unwrap();
    assert_eq!(ids(&linking), [&linker.id]);
}

#[tokio::test]
async fn teamspace_graph_links_only_in_scope_documents() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let team = world.teamspace(&workspace, "Team").await;
    let other = world.teamspace(&workspace, "Other").await;
    let a = world.team_document(&team, "Alpha").await;
    let b = world.team_document(&team, "Beta").await;
    world.team_document(&other, "Gamma").await;
    write(&world, &a, "see [[beta]] and [[Gamma]], [[Beta]] again").await;
    write(&world, &b, "back to [[Alpha]]").await;
    let graph = world
        .links
        .graph(&alice(), &GraphScope::Teamspace(team.id))
        .await
        .unwrap();
    assert_eq!(nodes(&graph), HashSet::from([&a.id, &b.id]));
    assert_eq!(
        edges(&graph),
        HashSet::from([(&a.id, &b.id), (&b.id, &a.id)])
    );
    assert_eq!(graph.edges.len(), 2);
}

#[tokio::test]
async fn folder_graph_scopes_to_the_folder() {
    let world = World::default();
    let (team, _) = team(&world).await;
    let team_id = Some(team.id.clone());
    let folder = world
        .folders
        .create(&alice(), &team.workspace_id, "Notes", team_id, None)
        .await;
    let folder = folder.unwrap();
    let a = world.team_document(&team, "One").await;
    let b = world.team_document(&team, "Two").await;
    world.team_document(&team, "Outside").await;
    for document in [&a, &b] {
        world
            .documents
            .place_in_folder(&alice(), &document.id, &folder.id)
            .await
            .unwrap();
    }
    write(&world, &a, "linking [[Two]] and [[Outside]]").await;
    let graph = world
        .links
        .graph(&alice(), &GraphScope::Folder(folder.id))
        .await
        .unwrap();
    assert_eq!(nodes(&graph), HashSet::from([&a.id, &b.id]));
    assert_eq!(edges(&graph), HashSet::from([(&a.id, &b.id)]));
}

#[tokio::test]
async fn inferred_graph_is_typed_and_cached() {
    let world = World::default();
    let (team, scope) = team(&world).await;
    let a = world.team_document(&team, "Derivatives").await;
    let b = world.team_document(&team, "Limits").await;
    write(
        &world,
        &a,
        "Understanding limits is required before a derivative.",
    )
    .await;
    write(&world, &b, "The limit of a function.").await;
    let relation = r#"Here: [{"target":"Limits","type":"depends_on","confidence":94,"evidence":"limits first"},
        {"target":"Limits","type":"cites","confidence":59},{"target":"Limits","type":"invented","confidence":99},
        {"target":"Unknown","type":"cites","confidence":99}]"#;
    world.llm.script([answer(relation), answer(relation)]);

    let graph = world.links.inferred_graph(&alice(), &scope).await.unwrap();

    assert_eq!(edges(&graph), HashSet::from([(&a.id, &b.id)]));
    let [edge] = graph.edges.as_slice() else {
        panic!("{graph:?}")
    };
    assert_eq!(
        (edge.kind.as_str(), edge.confidence, edge.inferred),
        ("depends_on", 94, true)
    );
    assert_eq!(edge.evidence, "limits first");
    assert_eq!(world.llm.requests().len(), 2);

    assert_eq!(
        world.links.inferred_graph(&alice(), &scope).await.unwrap(),
        graph
    );
    assert_eq!(world.llm.requests().len(), 2);
}

#[tokio::test]
async fn only_changed_documents_are_reinferred() {
    let world = World::default();
    let (team, scope) = team(&world).await;
    let a = world.team_document(&team, "One").await;
    let b = world.team_document(&team, "Two").await;
    write(&world, &a, "first").await;
    write(&world, &b, "second").await;
    world.llm.script([answer("[]"), answer("[]")]);
    world.links.inferred_graph(&alice(), &scope).await.unwrap();
    assert_eq!(world.llm.requests().len(), 2);
    write(&world, &a, "first, now expanded").await;
    world.links.inferred_graph(&alice(), &scope).await.unwrap();
    assert_eq!(world.llm.requests().len(), 3);
}

struct DownLlm;

#[async_trait]
impl Llm for DownLlm {
    async fn complete(
        &self,
        _messages: &[LlmMessage],
        _tools: &[ToolSpec],
        _reasoning_effort: Option<&str>,
    ) -> AppResult<LlmResponse> {
        Err(anyhow::anyhow!("provider down").into())
    }
}

#[tokio::test]
async fn a_failed_inference_is_tried_again_later() {
    let mut world = World::default();
    let (team, scope) = team(&world).await;
    let a = world.team_document(&team, "One").await;
    let b = world.team_document(&team, "Two").await;
    write(&world, &a, "builds on [[Two]]").await;
    let working = std::mem::replace(&mut world.links.llm, Arc::new(DownLlm));
    let graph = world.links.inferred_graph(&alice(), &scope).await.unwrap();
    assert_eq!(edges(&graph), HashSet::from([(&a.id, &b.id)]));

    world.links.llm = working;
    world.llm.script([answer(
        r#"[{"target":"Two","type":"similar","confidence":"80"}]"#,
    )]);
    let graph = world.links.inferred_graph(&alice(), &scope).await.unwrap();
    assert!(
        graph.edges.iter().any(|edge| edge.kind == "similar"),
        "{graph:?}"
    );
}

#[tokio::test]
async fn realtime_read_blocks_returns_document_content() {
    let world = World::default();
    let workspace = world.workspace("WS").await;
    let document = world.document(&workspace, "Notes").await;
    let blocks = [paragraph("b1", "Hello world"), paragraph("b2", "Second")];
    world.add_blocks(&document, &blocks).await;
    assert_eq!(
        block_texts(&world.blocks(&document).await),
        ["Hello world", "Second"]
    );
}
