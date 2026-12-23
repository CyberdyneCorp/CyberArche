use crate::agent::{question, says, uses};
use crate::world::*;
use cyberarche_application::AppResult;
use cyberarche_application::ports::llm::ToolSpec;
use cyberarche_application::ports::mcp::ConnectorRepository;
use cyberarche_application::use_cases::agent::ToolKind;
use cyberarche_application::use_cases::connectors::{ConnectorSession, NewConnector};
use cyberarche_domain::connectors::Connector;
use cyberarche_domain::documents::Document;
use cyberarche_domain::memberships::Role;
use cyberarche_domain::workspaces::Workspace;
use serde_json::{Map, json};
use std::collections::HashSet;

pub const A: &str = "https://a.example/mcp";
pub const B: &str = "https://b.example/mcp";

pub fn serve(world: &World) {
    let search = ToolSpec {
        name: "search".to_owned(),
        description: "Search things".to_owned(),
        parameters: json!({"type": "object", "properties": {"q": {"type": "string"}}}),
    };
    for endpoint in [A, B] {
        world.mcp.serve(endpoint, vec![search.clone()]);
    }
}

async fn try_register(
    world: &World,
    workspace: &Workspace,
    name: &str,
    endpoint: &str,
) -> AppResult<Connector> {
    let new = NewConnector {
        name: name.to_owned(),
        endpoint: endpoint.to_owned(),
        credentials: "super-secret".to_owned(),
        document_id: None,
    };
    world
        .connectors
        .register(&alice(), &workspace.id, new)
        .await
}

pub async fn register(
    world: &World,
    workspace: &Workspace,
    name: &str,
    endpoint: &str,
) -> Connector {
    try_register(world, workspace, name, endpoint)
        .await
        .unwrap()
}

async fn tools(world: &World, workspace: &Workspace, session: ConnectorSession<'_>) -> Vec<String> {
    let tools = world
        .connectors
        .tools(&alice(), &workspace.id, session)
        .await
        .unwrap();
    tools.into_iter().map(|tool| tool.name).collect()
}

async fn setup() -> (World, Workspace) {
    let world = World::default();
    serve(&world);
    let workspace = world.workspace("WS").await;
    (world, workspace)
}

fn on(document: &Document) -> ConnectorSession<'_> {
    ConnectorSession {
        document: Some(&document.id),
        allowed: None,
    }
}

#[tokio::test]
async fn unreachable_endpoint_error_does_not_leak_raw_detail() {
    let (world, workspace) = setup().await;
    let error = try_register(&world, &workspace, "probe", "http://redis:6379/")
        .await
        .unwrap_err();
    let message = error.to_string();
    assert!(!message.contains("redis"), "{message}");
    assert!(message.contains("endpoint is unreachable"), "{message}");
}

#[tokio::test]
async fn register_connector_exposes_its_tools() {
    let (world, workspace) = setup().await;
    let connector = register(&world, &workspace, "Example Tools", A).await;
    assert_eq!(connector.slug, "example-tools");
    let session = ConnectorSession::default();
    let tools = world
        .connectors
        .tools(&alice(), &workspace.id, session)
        .await
        .unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "example-tools__search");
    assert_eq!(
        tools[0].description,
        "[external: Example Tools] Search things"
    );
}

#[tokio::test]
async fn unreachable_endpoint_is_rejected() {
    let (world, workspace) = setup().await;
    let result = try_register(&world, &workspace, "Ghost", "https://nowhere.example").await;
    assert_fails!(result, ValidationFailed);
    assert!(
        world
            .connectors
            .list(&alice(), &workspace.id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn credentials_are_encrypted_at_rest_and_never_returned() {
    let (world, workspace) = setup().await;
    let connector = register(&world, &workspace, "Tools", A).await;
    let stored = world
        .connector_rows
        .credentials(&connector.id)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains("super-secret"));
    let listed = world
        .connectors
        .list(&alice(), &workspace.id)
        .await
        .unwrap();
    assert!(!format!("{listed:?}").contains("super-secret"));

    let (session, arguments) = (ConnectorSession::default(), Map::new());
    let name = "tools__search";
    let result = world
        .connectors
        .call(&alice(), &workspace.id, name, &arguments, session)
        .await;
    assert_eq!(result.unwrap(), "search ok");
    assert_eq!(world.mcp.calls()[0].credentials, "super-secret");
}

#[tokio::test]
async fn same_tool_name_from_two_connectors_is_namespaced() {
    let (world, workspace) = setup().await;
    register(&world, &workspace, "Alpha", A).await;
    register(&world, &workspace, "Beta", B).await;
    let tools = tools(&world, &workspace, ConnectorSession::default()).await;
    assert_eq!(tools, ["alpha__search", "beta__search"]);
}

#[tokio::test]
async fn duplicate_connector_name_conflicts() {
    let (world, workspace) = setup().await;
    register(&world, &workspace, "Alpha", A).await;
    assert_fails!(try_register(&world, &workspace, "alpha", A).await, Conflict);
}

#[tokio::test]
async fn disabled_connector_tools_are_not_offered_or_callable() {
    let (world, workspace) = setup().await;
    let connector = register(&world, &workspace, "Alpha", A).await;
    world
        .connectors
        .set_enabled(&alice(), &connector.id, false)
        .await
        .unwrap();
    let session = ConnectorSession::default();
    assert!(tools(&world, &workspace, session).await.is_empty());
    let (name, arguments) = ("alpha__search", Map::new());
    let result = world
        .connectors
        .call(&alice(), &workspace.id, name, &arguments, session)
        .await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn removed_connector_is_gone() {
    let (world, workspace) = setup().await;
    let connector = register(&world, &workspace, "Alpha", A).await;
    world
        .connectors
        .remove(&alice(), &connector.id)
        .await
        .unwrap();
    assert!(
        world
            .connectors
            .list(&alice(), &workspace.id)
            .await
            .unwrap()
            .is_empty()
    );
    assert_fails!(
        world.connectors.remove(&alice(), &connector.id).await,
        NotFound
    );
}

#[tokio::test]
async fn non_owner_cannot_register_connector() {
    let (world, workspace) = setup().await;
    world.join(&workspace, &bob(), Role::Editor).await;
    let new = NewConnector {
        name: "Alpha".to_owned(),
        endpoint: A.to_owned(),
        ..NewConnector::default()
    };
    let result = world.connectors.register(&bob(), &workspace.id, new).await;
    assert_fails!(result, NotAuthorized);
}

#[tokio::test]
async fn document_scoped_connector_is_active_only_on_its_document() {
    let (world, workspace) = setup().await;
    let a = world.document(&workspace, "A").await;
    let b = world.document(&workspace, "B").await;
    let new = NewConnector {
        name: "Scoped".to_owned(),
        endpoint: A.to_owned(),
        document_id: Some(a.id.clone()),
        ..NewConnector::default()
    };
    world
        .connectors
        .register(&alice(), &workspace.id, new)
        .await
        .unwrap();
    assert_eq!(tools(&world, &workspace, on(&a)).await, ["scoped__search"]);
    assert!(tools(&world, &workspace, on(&b)).await.is_empty());
    assert!(
        tools(&world, &workspace, ConnectorSession::default())
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn workspace_scoped_connector_is_active_on_every_document() {
    let (world, workspace) = setup().await;
    let document = world.document(&workspace, "A").await;
    register(&world, &workspace, "WideOpen", A).await;
    assert_eq!(
        tools(&world, &workspace, on(&document)).await,
        ["wideopen__search"]
    );
}

#[tokio::test]
async fn session_opt_in_restricts_to_chosen_connectors() {
    let (world, workspace) = setup().await;
    let alpha = register(&world, &workspace, "Alpha", A).await;
    register(&world, &workspace, "Bravo", B).await;
    let everything = tools(&world, &workspace, ConnectorSession::default()).await;
    assert_eq!(everything, ["alpha__search", "bravo__search"]);

    let allowed = HashSet::from([alpha.id]);
    let session = ConnectorSession {
        document: None,
        allowed: Some(&allowed),
    };
    assert_eq!(tools(&world, &workspace, session).await, ["alpha__search"]);
    let (name, arguments) = ("bravo__search", Map::new());
    let result = world
        .connectors
        .call(&alice(), &workspace.id, name, &arguments, session)
        .await;
    assert_fails!(result, NotFound);
}

#[tokio::test]
async fn agent_calls_external_tool_through_connector() {
    let (world, workspace) = setup().await;
    let document = world.document(&workspace, "Doc").await;
    world.mcp.answer("search", "external says: 42");
    register(&world, &workspace, "Alpha", A).await;
    let arguments = json!({"q": "meaning"});
    world.llm.script([
        uses("alpha__search", arguments.clone()),
        says("The answer is 42"),
    ]);
    let answer = world
        .agent
        .ask(&alice(), &document.id, &question("?"))
        .await
        .unwrap();
    assert_eq!(answer.text, "The answer is 42");
    assert_eq!(answer.tool_calls[0].kind, ToolKind::Mcp("alpha".to_owned()));
    assert_eq!(answer.tool_calls[0].result, "external says: 42");
    let calls = world.mcp.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].endpoint.as_str(), calls[0].tool.as_str()),
        (A, "search")
    );
    assert_eq!(json!(calls[0].arguments), arguments);
    let runs = world
        .agent
        .run_history(&alice(), &document.id)
        .await
        .unwrap();
    assert_eq!(runs[0].tools_used, ["alpha__search"]);
}

#[tokio::test]
async fn agent_session_restricts_external_tools() {
    let (world, workspace) = setup().await;
    let document = world.document(&workspace, "Doc").await;
    let alpha = register(&world, &workspace, "Alpha", A).await;
    register(&world, &workspace, "Bravo", B).await;
    let mut question = question("?");
    question.options.connectors = Some(HashSet::from([alpha.id]));
    world
        .agent
        .ask(&alice(), &document.id, &question)
        .await
        .unwrap();
    let request = &world.llm.requests()[0];
    let external = request.tools.iter().filter(|tool| tool.name.contains("__"));
    let names: Vec<_> = external.map(|tool| tool.name.as_str()).collect();
    assert_eq!(names, ["alpha__search"]);
}
