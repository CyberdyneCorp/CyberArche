//! The MCP tools have the same permissions as the other surfaces (mcp-server
//! spec).

use crate::support::{Mcp, Service, id, ids, paragraph, with_tokens};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use cyberarche_application::memory::ScriptedWebMedia;
use cyberarche_application::ports::mcp::McpClient;
use cyberarche_domain::memberships::Role;
use cyberarche_providers::HttpMcpClient;
use cyberarche_server::Overrides;
use serde_json::{Map, Value, json};
use std::sync::Arc;

async fn start() -> (Service, Mcp) {
    let service = Service::start().await;
    let mcp = Mcp::new(&service.mcp().await);
    (service, mcp)
}

async fn blocks(mcp: &Mcp, document: &Value) -> Value {
    let arguments = json!({"document_id": id(document)});
    let read = mcp.call("read_document", arguments).await.unwrap();
    read["blocks"].clone()
}

#[tokio::test]
async fn unauthenticated_tool_call_is_denied() {
    let (_service, mcp) = start().await;
    let error = mcp.call("search_documents", json!({"query": "x"})).await;
    let expected = "Error calling tool 'search_documents': missing bearer token";
    assert_eq!(error.unwrap_err(), expected);
}

#[tokio::test]
async fn search_and_read_are_tenant_scoped() {
    let (service, mcp) = start().await;
    let alice = service.alice();
    let document = alice
        .document(&alice.workspace("WS").await, "Plan Alpha")
        .await;
    let query = || json!({"query": "plan", "limit": "5"});
    let found = mcp.as_user("alice").call("search_documents", query()).await;
    assert_eq!(ids(&found.unwrap()["result"]), [id(&document)]);

    let mallory = mcp.as_user("mallory");
    let found = mallory.call("search_documents", query()).await.unwrap();
    assert_eq!(found["result"], json!([]));
    let read = mallory.call("read_document", json!({"document_id": id(&document)}));
    let expected = "Error calling tool 'read_document': document not found";
    assert_eq!(read.await.unwrap_err(), expected);
}

#[tokio::test]
async fn insert_blocks_flows_through_crdt_and_read_returns_them() {
    let (service, mcp) = start().await;
    let workspace = service.alice().workspace("WS").await;
    let mcp = mcp.as_user("alice");
    let new = json!({"workspace_id": id(&workspace), "title": "Doc"});
    let document = mcp.call("create_document", new).await.unwrap();
    let insert = json!({
        "document_id": id(&document),
        "blocks": [paragraph("b1", "via MCP")],
    });
    let inserted = mcp.call("insert_blocks", insert).await.unwrap();
    assert_eq!(inserted, json!({"inserted": 1}));
    assert_eq!(blocks(&mcp, &document).await[0]["data"]["text"], "via MCP");

    let log = &service.container.repositories.update_log;
    let updates = log.list_for_document(&id(&document).into()).await.unwrap();
    assert_eq!(
        updates.last().unwrap().origin.as_deref(),
        Some("agent:alice")
    );
}

/// Regression: a model may put Markdown with several blocks into one paragraph.
#[tokio::test]
async fn insert_blocks_splits_a_markdown_blob_paragraph() {
    let (service, mcp) = start().await;
    let alice = service.alice();
    let document = alice.document(&alice.workspace("WS").await, "Doc").await;
    let mcp = mcp.as_user("alice");
    let text = "## Example (Python):\n```python\nprint(1)\n```";
    let insert = json!({
        "document_id": id(&document),
        "blocks": [{"type": "paragraph", "data": {"text": text}}],
    });
    mcp.call("insert_blocks", insert).await.unwrap();

    let blocks = blocks(&mcp, &document).await;
    assert_eq!(blocks.as_array().unwrap().len(), 2);
    assert_eq!(blocks[0]["type"], "heading");
    let heading = json!({"text": "Example (Python):", "level": 2});
    assert_eq!(blocks[0]["data"], heading);
    assert_eq!(blocks[1]["type"], "code");
    assert_eq!(blocks[1]["data"]["language"], "python");
}

#[tokio::test]
async fn web_tools_absent_when_dao_unconfigured() {
    let (_service, mcp) = start().await;
    let names = mcp.as_user("alice").tool_names().await;
    let expected = [
        "list_workspaces",
        "list_teamspaces",
        "search_documents",
        "read_document",
        "create_document",
        "insert_blocks",
        "replace_block",
        "rag_query",
        "ingest_file",
    ];
    assert_eq!(names, expected);
    let alice = mcp.as_user("alice");
    let called = alice.call("web_search", json!({"query": "x"})).await;
    assert_eq!(called.unwrap_err(), "Unknown tool: 'web_search'");
}

#[tokio::test]
async fn web_search_and_transcript_forward_the_caller_bearer() {
    let web = Arc::new(ScriptedWebMedia::default());
    let overrides = Overrides {
        web_media: Some(web.clone()),
        ..with_tokens()
    };
    let service = Service::with(&[], overrides).await;
    let mcp = Mcp::new(&service.mcp().await);
    let alice = mcp.as_user("alice");
    let names = alice.tool_names().await;
    assert!(names.contains(&"web_search".to_owned()));
    assert!(names.contains(&"youtube_transcript".to_owned()));

    let found = alice
        .call("web_search", json!({"query": "cyberdyne"}))
        .await;
    assert_eq!(found.unwrap()["result"][0]["url"], "https://a.test/1");
    let transcript = alice
        .call("youtube_transcript", json!({"video": "abc"}))
        .await;
    let text = transcript.unwrap()["text"].as_str().unwrap().to_owned();
    assert!(text.starts_with("Hello"), "{text}");
    let call = |argument: &str| ("alice-token".to_owned(), argument.to_owned());
    assert_eq!(web.calls(), [call("cyberdyne"), call("abc")]);

    let denied = mcp.call("web_search", json!({"query": "x"})).await;
    assert!(denied.is_err());
    assert_eq!(web.calls().len(), 2);
}

#[tokio::test]
async fn knowledge_tools_ingest_and_query() {
    let (service, mcp) = start().await;
    let workspace = service.alice().workspace("WS").await;
    let alice = mcp.as_user("alice");
    let file = json!({
        "workspace_id": id(&workspace),
        "filename": "notes.md",
        "content_base64": BASE64_STANDARD.encode(b"# notes"),
    });
    let ingested = alice.call("ingest_file", file).await.unwrap();
    let status = ingested["status"].as_str().unwrap();
    assert!(["processing", "completed"].contains(&status));

    let query = || json!({"workspace_id": id(&workspace), "query": "notes"});
    let answer = alice.call("rag_query", query()).await.unwrap();
    assert!(answer["result"].as_str().unwrap().contains("notes.md"));
    assert_eq!(answer["mode"], "hybrid");
    assert!(
        mcp.as_user("mallory")
            .call("rag_query", query())
            .await
            .is_err()
    );
}

/// HTTP, realtime and MCP refuse the same edit (permissions-sharing spec).
#[tokio::test]
async fn parity_all_surfaces_deny_the_same_edit() {
    let (service, mcp) = start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let team = alice.teamspace(&workspace).await;
    let document = alice.team_document(&team, "Locked").await;
    service.grant(&workspace, "carol", Role::Viewer).await;
    let sneak = json!([paragraph("x", "sneak")]);

    let path = format!("/documents/{}/agent/blocks", id(&document));
    let carol = service.user("carol");
    let over_http = carol.post(&path, json!({"blocks": sneak})).await;
    assert_eq!(over_http.status, 403);
    let mut socket = service.sync(&document, "carol").await;
    socket.update().await;
    socket
        .send_update(&crate::support::edit("x", "sneak"))
        .await;
    assert_eq!(socket.notice().await["error"], "NotAuthorized");
    let carol = mcp.as_user("carol");
    let insert = json!({"document_id": id(&document), "blocks": sneak});
    assert!(carol.call("insert_blocks", insert).await.is_err());

    let read = carol.call("read_document", json!({"document_id": id(&document)}));
    let read = read.await.unwrap();
    assert_eq!(read["title"], "Locked");
    assert_eq!(read["blocks"], json!([]));
}

#[tokio::test]
async fn insert_blocks_at_a_position_over_mcp() {
    let (service, mcp) = start().await;
    let alice = service.alice();
    let document = alice.document(&alice.workspace("WS").await, "D").await;
    let both = json!([paragraph("b1", "first"), paragraph("b2", "third")]);
    alice.write(&document, both).await;
    let mcp = mcp.as_user("alice");
    let insert = json!({
        "document_id": id(&document),
        "blocks": [paragraph("mid", "second")],
        "after_block_id": "b1",
    });
    let inserted = mcp.call("insert_blocks", insert).await.unwrap();
    assert_eq!(inserted, json!({"inserted": 1}));
    assert_eq!(ids(&blocks(&mcp, &document).await), ["b1", "mid", "b2"]);
}

fn replacement(document: &Value) -> Value {
    json!({
        "document_id": id(document),
        "block_id": "b1",
        "block": {"type": "heading", "data": {"text": "Title", "level": 2}},
    })
}

#[tokio::test]
async fn replace_block_over_mcp() {
    let (service, mcp) = start().await;
    let alice = service.alice();
    let document = alice.document(&alice.workspace("WS").await, "D").await;
    alice
        .write(&document, json!([paragraph("b1", "plain")]))
        .await;
    let mcp = mcp.as_user("alice");
    let replaced = mcp.call("replace_block", replacement(&document)).await;
    assert_eq!(replaced.unwrap(), json!({"replaced": "b1"}));
    let blocks = blocks(&mcp, &document).await;
    assert_eq!(blocks[0]["id"], "b1");
    assert_eq!(blocks[0]["type"], "heading");
}

#[tokio::test]
async fn view_only_caller_cannot_replace_over_mcp() {
    let (service, mcp) = start().await;
    let alice = service.alice();
    let workspace = alice.workspace("WS").await;
    let team = alice.teamspace(&workspace).await;
    let document = alice.team_document(&team, "Locked").await;
    alice.write(&document, json!([paragraph("b1", "x")])).await;
    service.grant(&workspace, "dave", Role::Viewer).await;
    let dave = mcp.as_user("dave");
    let replaced = dave.call("replace_block", replacement(&document)).await;
    assert!(replaced.is_err());
    assert_eq!(
        blocks(&mcp.as_user("alice"), &document).await[0]["type"],
        "paragraph"
    );
}

#[tokio::test]
async fn real_resolver_verifies_a_bearer_token_through_the_token_port() {
    let (service, mcp) = start().await;
    service.alice().workspace("Hers").await;
    for scheme in ["Bearer", "bearer"] {
        let alice = mcp.authorization(&format!("{scheme} alice-token"));
        let workspaces = alice.call("list_workspaces", json!({})).await.unwrap();
        assert_eq!(workspaces["result"][0]["name"], "Hers");
    }
}

#[tokio::test]
async fn real_resolver_rejects_missing_and_malformed_headers() {
    let (_service, mcp) = start().await;
    for header in ["", "alice-token", "Basic alice-token", "Bearer   "] {
        let mcp = mcp.authorization(header);
        let error = mcp.call("list_workspaces", json!({})).await.unwrap_err();
        assert!(
            error.contains("missing bearer token"),
            "{header:?}: {error}"
        );
    }
}

#[tokio::test]
async fn real_resolver_rejects_an_unknown_token() {
    let (_service, mcp) = start().await;
    let mcp = mcp.authorization("Bearer not-a-real-token");
    assert!(mcp.call("list_workspaces", json!({})).await.is_err());
}

#[tokio::test]
async fn workspace_and_teamspace_discovery_over_mcp() {
    let (service, mcp) = start().await;
    let alice = service.alice();
    let workspace = alice.workspace("Acme").await;
    let team = alice.teamspace(&workspace).await;
    let mcp = mcp.as_user("alice");
    let workspaces = mcp.call("list_workspaces", json!({})).await.unwrap();
    let expected = json!([{"id": id(&workspace), "name": "Acme"}]);
    assert_eq!(workspaces["result"], expected);
    let within = json!({"workspace_id": id(&workspace)});
    let teamspaces = mcp.call("list_teamspaces", within).await.unwrap();
    let expected = json!([{"id": id(&team), "name": "Team"}]);
    assert_eq!(teamspaces["result"], expected);

    let new = json!({
        "workspace_id": id(&workspace),
        "title": "Roadmap",
        "teamspace_id": id(&team),
    });
    let created = mcp.call("create_document", new).await.unwrap();
    let document = alice.read(&format!("/documents/{}", id(&created))).await;
    assert_eq!(document["teamspace_id"], team["id"]);
}

#[tokio::test]
async fn invalid_arguments_are_reported_to_the_model() {
    let (_service, mcp) = start().await;
    let mcp = mcp.as_user("alice");
    let missing = mcp.call("search_documents", json!({})).await.unwrap_err();
    assert!(missing.contains("missing field `query`"), "{missing}");
    let extra = json!({"query": "x", "nope": 1});
    let extra = mcp.call("search_documents", extra).await.unwrap_err();
    assert!(extra.contains("unknown field `nope`"), "{extra}");
}

/// Our own client for external servers understands our server.
#[tokio::test]
async fn an_mcp_client_can_connect_and_call() {
    let (service, _) = start().await;
    service.alice().workspace("WS").await;
    let endpoint = format!("{}/mcp", service.mcp().await);
    let client = HttpMcpClient::new(true).unwrap();
    let tools = client.list_tools(&endpoint, "alice-token").await.unwrap();
    assert_eq!(tools.len(), 9);
    let result = client
        .call_tool(&endpoint, "alice-token", "list_workspaces", &Map::new())
        .await
        .unwrap();
    assert!(result.contains(r#""name":"WS""#), "{result}");
}
