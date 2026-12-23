//! The MCP client against a real MCP server.

use crate::support::serve;
use axum::Router;
use axum::extract::Request;
use axum::middleware::{Next, from_fn};
use cyberarche_application::ports::llm::ToolSpec;
use cyberarche_application::ports::mcp::McpClient;
use cyberarche_providers::HttpMcpClient;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};

struct ExternalServer;

fn echo_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"text": {"type": "string"}},
        "required": ["text"],
    })
}

fn tools() -> Vec<Tool> {
    let echo = echo_schema().as_object().unwrap().clone();
    let bare: Tool = serde_json::from_value(json!({"name": "bare", "inputSchema": {}})).unwrap();
    vec![Tool::new("echo", "Echo the text back.", echo), bare]
}

fn answer(call: &CallToolRequestParams) -> Result<CallToolResult, ErrorData> {
    let image = || ContentBlock::image("aGk=", "image/png");
    let content = match &*call.name {
        "echo" => {
            let text = call.arguments.as_ref().unwrap()["text"].as_str().unwrap();
            vec![ContentBlock::text(format!("echo: {text}"))]
        }
        "mixed" => vec![
            ContentBlock::text("first"),
            image(),
            ContentBlock::text(""),
            ContentBlock::text("second"),
        ],
        "image" => vec![image()],
        "empty" => Vec::new(),
        "boom" => return Ok(CallToolResult::error(vec![ContentBlock::text("kaput")])),
        _ => return Err(ErrorData::invalid_params("unknown tool", None)),
    };
    Ok(CallToolResult::success(content))
}

impl ServerHandler for ExternalServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    /// One tool per page.
    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let cursor = request.and_then(|request| request.cursor);
        let page: usize = cursor.map_or(0, |cursor| cursor.parse().unwrap());
        let tools = tools();
        let mut result = ListToolsResult::with_all_items(vec![tools[page].clone()]);
        result.next_cursor = (page + 1 < tools.len()).then(|| (page + 1).to_string());
        Ok(result)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        answer(&request).map(Into::into)
    }
}

struct External {
    endpoint: String,
    /// The `Authorization` header of every request.
    authorizations: Arc<Mutex<Vec<Option<String>>>>,
}

impl External {
    async fn start() -> Self {
        let authorizations = Arc::new(Mutex::new(Vec::new()));
        let seen = authorizations.clone();
        let record = from_fn(move |request: Request, next: Next| {
            let header = request.headers().get("authorization");
            let header = header.map(|value| value.to_str().unwrap().to_owned());
            seen.lock().unwrap().push(header);
            next.run(request)
        });
        let sessions = Arc::new(LocalSessionManager::default());
        let config = StreamableHttpServerConfig::default();
        let service = StreamableHttpService::new(|| Ok(ExternalServer), sessions, config);
        let app = Router::new().nest_service("/mcp", service).layer(record);
        let endpoint = format!("{}/mcp", serve(app).await);
        Self {
            endpoint,
            authorizations,
        }
    }

    async fn list(&self, credentials: &str) -> Vec<ToolSpec> {
        let client = HttpMcpClient::new(true).unwrap();
        client
            .list_tools(&self.endpoint, credentials)
            .await
            .unwrap()
    }

    async fn call(&self, tool: &str, arguments: Value) -> Result<String, String> {
        let client = HttpMcpClient::new(true).unwrap();
        let arguments: Map<_, _> = arguments.as_object().unwrap().clone();
        let result = client
            .call_tool(&self.endpoint, "token", tool, &arguments)
            .await;
        result.map_err(|error| error.to_string())
    }

    fn assert_authorization(&self, expected: Option<&str>) {
        let seen = self.authorizations.lock().unwrap();
        assert!(!seen.is_empty());
        assert!(
            seen.iter().all(|header| header.as_deref() == expected),
            "{seen:?}"
        );
    }
}

async fn text_of(tool: &str) -> String {
    External::start().await.call(tool, json!({})).await.unwrap()
}

#[tokio::test]
async fn transport_sets_bearer_header_from_credentials() {
    let server = External::start().await;
    server.list("s3cret").await;
    server.assert_authorization(Some("Bearer s3cret"));
}

#[tokio::test]
async fn transport_omits_authorization_when_credentials_empty() {
    let server = External::start().await;
    server.list("").await;
    server.assert_authorization(None);
}

/// All pages of the list are read.
#[tokio::test]
async fn list_tools_maps_name_description_and_schema() {
    let tools = External::start().await.list("token").await;
    assert_eq!(tools.len(), 2);
    let expected = ToolSpec {
        name: "echo".into(),
        description: "Echo the text back.".into(),
        parameters: echo_schema(),
    };
    assert_eq!(tools[0], expected);
}

#[tokio::test]
async fn list_tools_defaults_missing_description_to_empty() {
    let tools = External::start().await.list("token").await;
    assert_eq!((&*tools[1].name, &*tools[1].description), ("bare", ""));
}

/// The protocol requires a schema, but it can be empty.
#[tokio::test]
async fn list_tools_defaults_missing_input_schema() {
    let tools = External::start().await.list("token").await;
    assert_eq!(
        tools[1].parameters,
        json!({"type": "object", "properties": {}})
    );
}

#[tokio::test]
async fn call_tool_forwards_arguments_and_returns_text() {
    let server = External::start().await;
    let result = server.call("echo", json!({"text": "hi"})).await;
    assert_eq!(result.unwrap(), "echo: hi");
    server.assert_authorization(Some("Bearer token"));
}

#[tokio::test]
async fn call_tool_joins_text_blocks_and_skips_non_text() {
    assert_eq!(text_of("mixed").await, "first\nsecond");
}

#[tokio::test]
async fn call_tool_returns_empty_string_when_no_text_content() {
    assert_eq!(text_of("image").await, "");
}

#[tokio::test]
async fn call_tool_empty_content_returns_empty_string() {
    assert_eq!(text_of("empty").await, "");
}

#[tokio::test]
async fn call_tool_propagates_remote_tool_errors() {
    let failed = External::start().await.call("boom", json!({})).await;
    assert_eq!(failed.unwrap_err(), "kaput");
}

#[tokio::test]
async fn call_tool_unknown_tool_raises() {
    assert!(
        External::start()
            .await
            .call("nope", json!({}))
            .await
            .is_err()
    );
}
