#![recursion_limit = "256"]
//! Planio's MCP server and the OAuth 2.1 authorization server MCP clients use.
//!
//! - [`router`] serves `/mcp` (Streamable HTTP, rmcp) behind bearer
//!   authentication, plus the OAuth endpoints in [`oauth`]. The server crate
//!   merges it into its router.
//! - Tools run GraphQL in-process through the app's schema as the token's
//!   teammate (with the token's scopes), so the same membership checks apply
//!   and changes reach open browser tabs through the usual subscriptions.
//! - `planio-mcp-stdio` (in `src/bin`) bridges stdio clients to a running
//!   Planio over HTTP.

pub mod fetch;
pub mod markdown;
pub mod oauth;
mod prompts;
mod resources;
mod tools;

use std::sync::Arc;

use axum::{Router, http::HeaderMap, middleware};
use planio_api::{PlanioSchema, Viewer};
use planio_core::{
    auth::AuthKeys,
    db::Db,
    events::EventBus,
    repo::{
        access::{self, TokenIdentity},
        media::Media,
    },
};
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    handler::server::{
        router::{prompt::PromptRouter, tool::ToolRouter},
        tool::ToolCallContext,
    },
    model::{
        CallToolRequestParams, CallToolResponse, GetPromptRequestParams, GetPromptResponse,
        Implementation, ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult,
        ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
        ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};

/// Resolves the signed-in teammate of a browser request from its headers.
pub type SessionViewer = Arc<dyn Fn(&HeaderMap) -> Option<String> + Send + Sync>;

/// Shared state of the MCP and OAuth endpoints.
#[derive(Clone)]
pub struct McpState {
    pub schema: PlanioSchema,
    pub db: Db,
    pub bus: EventBus,
    pub uploads: Arc<Media>,
    pub keys: Arc<AuthKeys>,
    /// The signed-in teammate of a browser request (session cookie), for the
    /// OAuth consent decision.
    pub session_viewer: SessionViewer,
    /// Let `upload_attachment` fetch private/loopback addresses (tests only).
    pub fetch_allow_private: bool,
}

/// Who an `/mcp` request acts as (set by [`oauth::mcp_auth`]).
#[derive(Clone, Debug)]
pub struct Principal {
    pub teammate_id: String,
    /// `None` for a session JWT (full access).
    pub token: Option<TokenIdentity>,
}

impl Principal {
    pub fn can_write(&self) -> bool {
        self.token.as_ref().is_none_or(TokenIdentity::can_write)
    }

    pub fn viewer(&self) -> Viewer {
        Viewer {
            teammate_id: Some(self.teammate_id.clone()),
        }
    }
}

/// Resolve `Authorization: Bearer` to a principal: an API token (personal or
/// OAuth) or a session JWT. Cookies are ignored.
pub async fn authenticate_bearer(state: &McpState, headers: &HeaderMap) -> Option<Principal> {
    let token = headers
        .get(http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })?
        .trim();
    if access::is_api_token(token) {
        return match access::authenticate_token(&state.db, token).await {
            Ok(Some(identity)) => Some(Principal {
                teammate_id: identity.teammate_id.clone(),
                token: Some(identity),
            }),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(error = %e, "API token lookup failed");
                None
            }
        };
    }
    state
        .keys
        .verify_access_token(token)
        .ok()
        .map(|claims| Principal {
            teammate_id: claims.sub,
            token: None,
        })
}

/// Allowed `Host` values for `/mcp` (DNS-rebinding protection): the host of
/// `PUBLIC_URL` plus loopback names, or any host when `PUBLIC_URL` is unset
/// (every request needs a bearer token either way).
fn mcp_http_config() -> StreamableHttpServerConfig {
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true);
    match std::env::var("PUBLIC_URL")
        .ok()
        .and_then(|u| u.split_once("://").map(|(_, rest)| rest.to_owned()))
        .map(|rest| rest.split('/').next().unwrap_or_default().to_owned())
        .filter(|h| !h.is_empty())
    {
        Some(authority) => {
            let host = authority
                .rsplit_once(':')
                .map(|(h, _)| h.to_owned())
                .unwrap_or_else(|| authority.clone());
            let mut hosts = vec![
                authority,
                host,
                "localhost".into(),
                "127.0.0.1".into(),
                "::1".into(),
            ];
            if let Ok(extra) = std::env::var("MCP_ALLOWED_HOSTS") {
                hosts.extend(
                    extra
                        .split(',')
                        .map(|h| h.trim().to_owned())
                        .filter(|h| !h.is_empty()),
                );
            }
            config.with_allowed_hosts(hosts)
        }
        None => config.disable_allowed_hosts(),
    }
}

/// `/mcp` plus the OAuth endpoints, for merging into the app's router.
pub fn router<S: Clone + Send + Sync + 'static>(state: McpState) -> Router<S> {
    let factory_state = state.clone();
    let service: StreamableHttpService<PlanioMcp, LocalSessionManager> = StreamableHttpService::new(
        move || Ok(PlanioMcp::new(factory_state.clone())),
        Default::default(),
        mcp_http_config(),
    );
    let mcp = Router::new()
        .route_service("/mcp", service)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            oauth::mcp_auth,
        ));
    Router::new()
        .merge(mcp)
        .merge(oauth::router())
        .with_state(state)
}

/// The MCP server handler.
#[derive(Clone)]
pub struct PlanioMcp {
    pub(crate) state: McpState,
    tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
}

impl PlanioMcp {
    pub fn new(state: McpState) -> Self {
        Self {
            state,
            tool_router: Self::read_tools()
                + Self::write_tools()
                + Self::field_tools()
                + Self::notify_tools()
                + Self::integration_tools()
                + Self::automation_tools(),
            prompt_router: Self::prompt_router(),
        }
    }

    /// Every tool definition (for docs and tests).
    pub fn all_tools(&self) -> Vec<Tool> {
        self.tool_router.list_all()
    }
}

/// Is a tool safe for read-only tokens?
fn is_read_only(tool: &Tool) -> bool {
    tool.annotations
        .as_ref()
        .and_then(|a| a.read_only_hint)
        .unwrap_or(false)
}

/// The principal set by the HTTP auth layer.
pub(crate) fn principal_of(ctx: &RequestContext<RoleServer>) -> Option<Principal> {
    if let Some(p) = ctx.extensions.get::<Principal>() {
        return Some(p.clone());
    }
    ctx.extensions
        .get::<http::request::Parts>()
        .and_then(|parts| parts.extensions.get::<Principal>().cloned())
}

/// The public base URL for links (from the HTTP request).
pub(crate) fn base_url_of(ctx: &RequestContext<RoleServer>) -> String {
    ctx.extensions
        .get::<http::request::Parts>()
        .map(|parts| oauth::base_url(&parts.headers))
        .unwrap_or_default()
}

const INSTRUCTIONS: &str = "Planio is a project-management app (workspaces, projects with sections, \
tasks with subtasks, comments, tags, attachments and an Inbox). Every call acts as the signed-in \
teammate. Start with `whoami` to learn your teammate id and workspaces; most tools take ids from \
the list/search tools. Descriptions and comments are Markdown; write `@Name` to mention a teammate. \
Dates are YYYY-MM-DD. Changes show up live in the Planio web app.";

impl ServerHandler for PlanioMcp {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_prompts()
                .enable_resources()
                .build(),
        );
        info.server_info = Implementation::new("planio", env!("CARGO_PKG_VERSION"));
        info.instructions = Some(INSTRUCTIONS.into());
        info
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let can_write = principal_of(&context).is_some_and(|p| p.can_write());
        let tools = self
            .tool_router
            .list_all()
            .into_iter()
            .filter(|t| can_write || is_read_only(t))
            .collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tool_router.get(name).cloned()
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        mut context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let Some(principal) = principal_of(&context) else {
            return Err(ErrorData::invalid_request("not authenticated", None));
        };
        let Some(tool) = self.tool_router.get(&request.name) else {
            return Err(ErrorData::invalid_params("tool not found", None));
        };
        if !is_read_only(tool) && !principal.can_write() {
            return Ok(tools::error(
                "This token is read-only: ask for a token with the `write` scope to change data.",
            )
            .into());
        }
        context.extensions.insert(principal);
        self.tool_router
            .call(ToolCallContext::new(self, request, context))
            .await
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult::with_all_items(
            self.prompt_router.list_all(),
        ))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        let ctx = rmcp::handler::server::prompt::PromptContext::new(
            self,
            request.name,
            request.arguments,
            context,
        );
        self.prompt_router.get_prompt(ctx).await
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        resources::list(self, &context).await
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(resources::templates())
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        resources::read(self, &context, &request.uri).await
    }
}
