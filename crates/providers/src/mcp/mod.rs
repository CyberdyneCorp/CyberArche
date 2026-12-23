//! A client of external MCP servers (external-mcp-connectors spec).

mod guard;

use anyhow::{Context, anyhow};
use async_trait::async_trait;
use cyberarche_application::AppResult;
use cyberarche_application::ports::llm::ToolSpec;
use cyberarche_application::ports::mcp::McpClient;
use reqwest::Client;
use rmcp::model::{CallToolRequestParams, CallToolResult, Tool};
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Map, Value, json};
use std::time::Duration;

pub use guard::{EndpointNotAllowed, check_endpoint};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a tool may work without sending anything.
const READ_TIMEOUT: Duration = Duration::from_secs(300);

/// Speaks MCP over Streamable HTTP, with a new connection for every use.
pub struct HttpMcpClient {
    http: Client,
    allow_private_networks: bool,
}

impl HttpMcpClient {
    /// Private networks are for development, where test servers run locally.
    pub fn new(allow_private_networks: bool) -> AppResult<Self> {
        let http = Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT);
        let http = guard::protect(http, allow_private_networks);
        Ok(Self {
            http: http.build().context("cannot create an HTTP client")?,
            allow_private_networks,
        })
    }

    async fn connect(
        &self,
        endpoint: &str,
        credentials: &str,
    ) -> anyhow::Result<RunningService<RoleClient, ()>> {
        check_endpoint(endpoint, self.allow_private_networks).await?;
        let mut config = StreamableHttpClientTransportConfig::with_uri(endpoint);
        if !credentials.is_empty() {
            config = config.auth_header(credentials);
        }
        let transport = StreamableHttpClientTransport::with_client(self.http.clone(), config);
        let connected = tokio::time::timeout(CONNECT_TIMEOUT, ().serve(transport)).await;
        let connected = connected.context("the MCP server did not answer in time")?;
        connected.context("cannot connect to the MCP server")
    }
}

/// Ends the session on the server, whose failure to do so does not matter.
async fn close(session: RunningService<RoleClient, ()>) {
    if let Err(error) = session.cancel().await {
        tracing::debug!(%error, "an MCP session did not end cleanly");
    }
}

#[async_trait]
impl McpClient for HttpMcpClient {
    async fn list_tools(&self, endpoint: &str, credentials: &str) -> AppResult<Vec<ToolSpec>> {
        let session = self.connect(endpoint, credentials).await?;
        let tools = session.list_all_tools().await;
        close(session).await;
        let tools = tools.context("cannot list the tools of the MCP server")?;
        Ok(tools.into_iter().map(read_tool).collect())
    }

    async fn call_tool(
        &self,
        endpoint: &str,
        credentials: &str,
        tool: &str,
        arguments: &Map<String, Value>,
    ) -> AppResult<String> {
        let session = self.connect(endpoint, credentials).await?;
        let call = CallToolRequestParams::new(tool.to_owned()).with_arguments(arguments.clone());
        let result = session.call_tool(call).await;
        close(session).await;
        let result = result.context("the MCP server refused the call")?;
        Ok(read_result(&result)?)
    }
}

fn read_tool(tool: Tool) -> ToolSpec {
    let parameters = match tool.input_schema.as_ref() {
        schema if schema.is_empty() => json!({"type": "object", "properties": {}}),
        schema => json!(schema),
    };
    ToolSpec {
        name: tool.name.into_owned(),
        description: tool.description.unwrap_or_default().into_owned(),
        parameters,
    }
}

/// The text of a result. Images and other content are skipped.
fn read_result(result: &CallToolResult) -> anyhow::Result<String> {
    let blocks = result.content.iter().filter_map(|block| block.as_text());
    let texts = blocks.map(|block| block.text.as_str());
    let texts: Vec<_> = texts.filter(|text| !text.is_empty()).collect();
    let text = texts.join("\n");
    if result.is_error == Some(true) {
        let message = if text.is_empty() {
            "the tool failed"
        } else {
            &text
        };
        return Err(anyhow!("{message}"));
    }
    Ok(text)
}
