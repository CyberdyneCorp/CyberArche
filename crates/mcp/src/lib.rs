//! The MCP server (mcp-server spec). Its tools call the same use cases as the
//! HTTP API, so permissions cannot differ between the two.
//!
//! It keeps no sessions: every request carries its caller's token, and any
//! replica can answer it.

mod tools;

use axum::Router;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::response::Redirect;
use axum::routing::{any, get};
use cyberarche_application::authn::{authenticate, bearer_token};
use cyberarche_application::kernel::CallerContext;
use cyberarche_application::ports::identity::TokenVerifier;
use cyberarche_application::ports::web_media::WebMedia;
use cyberarche_application::{AppError, AppResult, UseCases};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::never::NeverSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler};
use serde_json::Value;
use std::sync::Arc;
use tools::{Output, is_changing};

const INSTRUCTIONS: &str = "Tools over the caller's CyberArche documents and workspace \
    knowledge. All results are scoped to what the authenticated caller may access.";

const LOOPBACK: [&str; 2] = ["127.0.0.1", "localhost"];

/// Files arrive in base64. The use cases limit how large they may be.
const MAX_BODY_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone)]
pub struct McpServer {
    pub cases: Arc<UseCases>,
    pub tokens: Arc<dyn TokenVerifier>,
    /// Without it, the web tools are not offered.
    pub web_media: Option<Arc<dyn WebMedia>>,
}

/// Names the server may be addressed by. The container's health check and other
/// local clients always may.
///
/// Returns `None` for an empty list. The service is then only reachable through
/// a proxy, and any name is fine.
pub fn allowed_hosts(public: &str, port: u16) -> Option<Vec<String>> {
    let public = public.split(',').map(str::trim);
    let mut hosts: Vec<String> = public
        .filter(|host| !host.is_empty())
        .map(str::to_owned)
        .collect();
    if hosts.is_empty() {
        return None;
    }
    let with_port = LOOPBACK.map(|host| format!("{host}:{port}"));
    for host in LOOPBACK.map(str::to_owned).into_iter().chain(with_port) {
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    Some(hosts)
}

/// Pages of these origins may call the server from a browser.
fn origins_of(hosts: &[String]) -> Vec<String> {
    let origins = |host: &String| {
        let is_loopback = LOOPBACK.contains(&host.as_str());
        let has_port = host.contains(':');
        ["http", "https"].map(|scheme| match (scheme, has_port, is_loopback) {
            (_, false, true) => format!("{scheme}://{host}:*"),
            (_, true, _) => format!("{scheme}://{host}"),
            ("http", ..) => format!("http://{host}:80"),
            _ => format!("https://{host}:443"),
        })
    };
    hosts.iter().flat_map(origins).collect()
}

pub fn router(server: McpServer, allowed_hosts: Option<Vec<String>>) -> Router {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .with_max_request_body_bytes(MAX_BODY_BYTES);
    let config = match allowed_hosts {
        Some(hosts) => config
            .with_allowed_origins(origins_of(&hosts))
            .with_allowed_hosts(hosts),
        None => config.disable_allowed_hosts(),
    };
    let sessions = Arc::new(NeverSessionManager::default());
    let service = StreamableHttpService::new(move || Ok(server.clone()), sessions, config);
    Router::new()
        .route("/health", get(async || "ok"))
        // Relative, so it cannot change the scheme. Clients drop their token when
        // a redirect does, which a proxy that ends TLS would otherwise cause.
        .route("/mcp/", any(async || Redirect::temporary("/mcp")))
        .route_service("/mcp", service)
}

impl McpServer {
    /// The caller and their token.
    async fn caller(&self, parts: Option<&Parts>) -> AppResult<(CallerContext, String)> {
        let header = parts.and_then(|parts| parts.headers.get(AUTHORIZATION));
        let token = bearer_token(header.and_then(|header| header.to_str().ok()))?;
        let caller = authenticate(&*self.tokens, token).await?;
        Ok((caller, token.to_owned()))
    }

    async fn run(&self, request: CallToolRequestParams, parts: Option<&Parts>) -> CallToolResult {
        let name = request.name;
        if !self.offers(&name) {
            return failure(format!("Unknown tool: '{name}'"));
        }
        let arguments = Value::Object(request.arguments.unwrap_or_default());
        let result = async {
            let (caller, token) = self.caller(parts).await?;
            let caller = CallerContext {
                is_changing: is_changing(&name),
                ..caller
            };
            self.call(&caller, &token, &name, arguments).await
        };
        match result.await {
            Ok(output) => success(output),
            Err(error) => failure(format!("Error calling tool '{name}': {}", describe(&error))),
        }
    }
}

fn describe(error: &AppError) -> String {
    match error {
        AppError::Domain(error) => error.to_string(),
        AppError::Internal(error) => {
            tracing::error!(error = format!("{error:#}"), "tool call failed");
            "internal error".to_owned()
        }
    }
}

fn failure(text: String) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text)])
}

/// Structured, and as text for clients that do not read structured results.
fn success(output: Output) -> CallToolResult {
    let (structured, text) = match output {
        Output::Object(value) => (value.clone(), Some(value)),
        Output::List(items) => {
            let text = (!items.is_empty()).then(|| Value::from(items.clone()));
            (serde_json::json!({"result": items}), text)
        }
    };
    let text = text.map(|value| ContentBlock::text(value.to_string()));
    let mut result = CallToolResult::success(text.into_iter().collect());
    result.structured_content = Some(structured);
    result
}

impl ServerHandler for McpServer {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().build();
        ServerConfig::new(capabilities)
            .with_server_info(Implementation::new("cyberarche", env!("CARGO_PKG_VERSION")))
            .with_instructions(INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.offered_tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let parts = context.extensions.get::<Parts>();
        Ok(self.run(request, parts).await.into())
    }
}
