//! `planio-mcp-stdio`: an MCP server on stdin/stdout for clients that prefer
//! stdio (e.g. Claude Desktop's local servers). It forwards every request to a
//! running Planio's `/mcp` endpoint over Streamable HTTP, so tools run on the
//! server exactly as they do for remote clients.
//!
//! ```text
//! PLANIO_URL=https://planio.example.com PLANIO_TOKEN=plnio_pat_… planio-mcp-stdio
//! ```
//!
//! Logs go to stderr (stdout carries the protocol).

use rmcp::{
    ErrorData, RoleClient, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, GetPromptRequestParams, GetPromptResponse,
        ListPromptsResult, ListResourceTemplatesResult, ListResourcesResult, ListToolsResult,
        PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse, ServerConfig,
    },
    service::{Peer, RequestContext, ServiceError},
    transport::{
        StreamableHttpClientTransport, stdio,
        streamable_http_client::StreamableHttpClientTransportConfig,
    },
};

#[derive(Clone)]
struct Bridge {
    remote: Peer<RoleClient>,
    info: ServerConfig,
}

fn upstream(e: ServiceError) -> ErrorData {
    match e {
        ServiceError::McpError(e) => e,
        other => ErrorData::internal_error(format!("Planio is unreachable: {other}"), None),
    }
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        self.info.clone()
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        self.remote.list_tools(request).await.map_err(upstream)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        self.remote.call_tool_once(request).await.map_err(upstream)
    }

    async fn list_prompts(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        self.remote.list_prompts(request).await.map_err(upstream)
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        self.remote.get_prompt_once(request).await.map_err(upstream)
    }

    async fn list_resources(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        self.remote.list_resources(request).await.map_err(upstream)
    }

    async fn list_resource_templates(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        self.remote
            .list_resource_templates(request)
            .await
            .map_err(upstream)
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        self.remote
            .read_resource_once(request)
            .await
            .map_err(upstream)
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let _ = rustls::crypto::ring::default_provider().install_default();

    let base = std::env::var("PLANIO_URL")
        .map_err(|_| anyhow::anyhow!("set PLANIO_URL (e.g. http://127.0.0.1:3000)"))?;
    let token = std::env::var("PLANIO_TOKEN")
        .map_err(|_| anyhow::anyhow!("set PLANIO_TOKEN to a Planio API token (plnio_pat_…)"))?;
    let url = format!("{}/mcp", base.trim_end_matches('/'));

    let transport = StreamableHttpClientTransport::with_client(
        reqwest::Client::builder().build()?,
        StreamableHttpClientTransportConfig::with_uri(url.clone()).auth_header(token.trim()),
    );
    let client = ().serve(transport).await.map_err(|e| {
        anyhow::anyhow!("could not connect to {url}: {e} (check PLANIO_URL and PLANIO_TOKEN)")
    })?;
    let peer = client
        .peer_info()
        .ok_or_else(|| anyhow::anyhow!("{url} did not complete the MCP handshake"))?;
    // Advertise what the remote server advertises (capabilities, name, instructions).
    let mut info = ServerConfig::new(peer.capabilities.clone());
    if let Some(implementation) = peer.server_info.clone() {
        info.server_info = implementation;
    }
    info.instructions = peer.instructions.clone();
    let bridge = Bridge {
        remote: client.peer().clone(),
        info,
    };
    let server = bridge.serve(stdio()).await?;
    server.waiting().await?;
    client.cancel().await?;
    Ok(())
}
