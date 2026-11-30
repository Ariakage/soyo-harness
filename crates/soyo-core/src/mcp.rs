//! Bounded MCP client connections. Authorization and process creation remain host duties.
//!
//! A tool call is sent once. A lost connection, cancellation, or server request for
//! additional input never causes this adapter to replay an operation.

mod adapter;
pub mod config;
mod http;
mod projection;
mod resources;
mod tasks;
mod wire;
pub use adapter::McpToolAdapter;
pub use http::McpHttpClient;
pub use resources::{
    McpElicitationDecision, McpElicitationHandler, McpElicitationRequest, McpPrompt,
    McpPromptArgument, McpPromptCatalog, McpPromptMessage, McpPromptResult, McpResource,
    McpResourceCatalog, McpResourceContent, McpResourceReadResult, McpResourceTemplate,
    McpServerCapabilities,
};
pub use tasks::{McpTaskInfo, McpTaskProjection, McpToolTaskHandle};

use crate::boundary::Cancellation;
use crate::contract::{BoundaryError, ErrorInfo};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, ClientCapabilities, ClientConfig, CustomRequest,
    Implementation, PaginatedRequestParams, ProtocolVersion, ServerNotification, ServerResult,
    SubscriptionFilterBuilder,
};
use rmcp::service::{
    ClientInitializeError, NotificationContext, PeerRequestOptions, RunningService,
};
use rmcp::transport::async_rw::AsyncRwTransport;
use rmcp::transport::streamable_http_client::{
    StreamableHttpClient, StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
};
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::RwLock;
use tokio::task::JoinHandle;

/// Limits apply to discovery as a whole, individual wire messages, and projected results.
#[derive(Debug, Clone)]
pub struct McpLimits {
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub max_wire_bytes: usize,
    pub max_pages: usize,
    pub max_tools: usize,
    pub max_catalog_bytes: usize,
    pub max_result_bytes: usize,
    pub max_content_blocks: usize,
}

impl Default for McpLimits {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(20),
            request_timeout: Duration::from_secs(120),
            max_wire_bytes: 1024 * 1024,
            max_pages: 32,
            max_tools: 256,
            max_catalog_bytes: 1024 * 1024,
            max_result_bytes: 256 * 1024,
            max_content_blocks: 128,
        }
    }
}

impl McpLimits {
    fn validate(&self) -> Result<(), BoundaryError> {
        if self.connect_timeout.is_zero()
            || self.request_timeout.is_zero()
            || self.max_wire_bytes == 0
            || self.max_pages == 0
            || self.max_tools == 0
            || self.max_catalog_bytes == 0
            || self.max_result_bytes < 256
            || self.max_content_blocks == 0
        {
            return Err(error("invalid_config", "MCP limits must be positive"));
        }
        Ok(())
    }
}

/// Transient HTTP settings. Tokens and headers are never included in Debug output.
pub struct McpHttpConfig {
    pub endpoint: String,
    pub bearer_token: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub allow_insecure_http: bool,
}

impl fmt::Debug for McpHttpConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("McpHttpConfig")
            .field("authentication", &self.bearer_token.is_some())
            .field("header_count", &self.headers.len())
            .field("allow_insecure_http", &self.allow_insecure_http)
            .finish()
    }
}

impl McpHttpConfig {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            bearer_token: None,
            headers: BTreeMap::new(),
            allow_insecure_http: false,
        }
    }
}

/// Server-provided descriptions and annotations are data, never permission grants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct McpTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Option<Value>,
    pub annotations: Option<Value>,
    /// Host-configured real call examples; never taken from the server.
    #[serde(default)]
    pub examples: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpCatalog {
    pub generation: u64,
    pub tools: Vec<McpTool>,
}

/// Safe, text-first projection. Binary payloads are described without passing base64 to models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum McpContent {
    Text {
        text: String,
    },
    Resource {
        uri: String,
        mime_type: Option<String>,
        text: String,
    },
    ResourceLink {
        uri: String,
        name: String,
        mime_type: Option<String>,
    },
    Omitted {
        kind: String,
        mime_type: Option<String>,
        encoded_bytes: usize,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpToolResult {
    pub content: Vec<McpContent>,
    pub structured_content: Option<Value>,
    pub is_error: bool,
    pub truncated: bool,
}

/// Internal `tools/call` outcome. `Complete` is the common path; `Task`
/// carries a SEP-2663 handle when the server materialized long-running work
/// and both the client opt-in and the server capability are present.
#[derive(Debug)]
pub(crate) enum CallOutcome {
    Complete(McpToolResult),
    Task(McpToolTaskHandle),
}

struct Handler {
    server_id: String,
    generation: Arc<AtomicU64>,
    resource_generation: Arc<AtomicU64>,
    prompt_generation: Arc<AtomicU64>,
    updated_resources: Arc<std::sync::Mutex<Vec<String>>>,
    elicitation: Option<Arc<dyn McpElicitationHandler>>,
    tasks_enabled: bool,
}

struct ValidatedCatalog {
    snapshot: McpCatalog,
    schemas: BTreeMap<
        String,
        (
            Arc<jsonschema::Validator>,
            Option<Arc<jsonschema::Validator>>,
        ),
    >,
}

impl ClientHandler for Handler {
    fn get_info(&self) -> ClientConfig {
        let mut capabilities = ClientCapabilities::default();
        if self.elicitation.is_some() {
            capabilities.elicitation = Some(rmcp::model::ElicitationCapability::default());
        }
        if self.tasks_enabled {
            capabilities
                .extensions
                .get_or_insert_with(rmcp::model::ExtensionCapabilities::new)
                .insert(
                    rmcp::model::TASKS_EXTENSION_ID.to_string(),
                    rmcp::model::JsonObject::new(),
                );
        }
        ClientConfig::new(
            capabilities,
            Implementation::new("saya-harness", env!("CARGO_PKG_VERSION")),
        )
    }

    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    async fn on_resource_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.resource_generation.fetch_add(1, Ordering::AcqRel);
    }

    async fn on_resource_updated(
        &self,
        params: rmcp::model::ResourceUpdatedNotificationParam,
        _context: NotificationContext<RoleClient>,
    ) {
        resources::push_updated_uri(&self.updated_resources, &params.uri);
        self.resource_generation.fetch_add(1, Ordering::AcqRel);
    }

    async fn on_prompt_list_changed(&self, _context: NotificationContext<RoleClient>) {
        self.prompt_generation.fetch_add(1, Ordering::AcqRel);
    }

    async fn create_elicitation(
        &self,
        request: rmcp::model::ElicitRequestParams,
        _context: rmcp::service::RequestContext<RoleClient>,
    ) -> Result<rmcp::model::ElicitResult, rmcp::ErrorData> {
        Ok(
            resources::handle_elicitation(&self.server_id, self.elicitation.as_ref(), request)
                .await,
        )
    }
}

/// One controlled connection, with no persistent credentials and no subprocess ownership.
pub struct McpClient {
    server_id: String,
    connection_id: uuid::Uuid,
    service: RunningService<RoleClient, Handler>,
    generation: Arc<AtomicU64>,
    resource_generation: Arc<AtomicU64>,
    prompt_generation: Arc<AtomicU64>,
    updated_resources: Arc<std::sync::Mutex<Vec<String>>>,
    subscribed_uris: tokio::sync::Mutex<BTreeSet<String>>,
    subscription_tasks: std::sync::Mutex<Vec<NotificationTask>>,
    catalog: RwLock<Option<ValidatedCatalog>>,
    notifications_alive: Arc<AtomicBool>,
    limits: McpLimits,
    notifications: Option<NotificationTask>,
    /// SEP-2663 tasks extension opt-in. Only when `true` does the client
    /// advertise the extension and accept task-shaped responses.
    tasks_enabled: bool,
    /// Serializes `respond_task` validate-then-update exchanges so the
    /// outstanding-keys check and the update observe one consistent snapshot.
    task_update_lock: tokio::sync::Mutex<()>,
}

struct NotificationTask(JoinHandle<()>);

// Dropping an SDK request future does not cancel its remote request.
struct InFlightBrowserQuery<'a>(Option<&'a McpClient>);

impl Drop for InFlightBrowserQuery<'_> {
    fn drop(&mut self) {
        if let Some(client) = self.0.take() {
            client.cancel_connection();
        }
    }
}

impl Drop for NotificationTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl fmt::Debug for McpClient {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("McpClient")
            .field("server_id", &self.server_id)
            .field("generation", &self.generation())
            .finish()
    }
}

const MAX_CUSTOM_SCREENSHOT_BYTES: usize = 12 * 1024 * 1024 + 4096;

struct CustomBrowserRequest<'a> {
    method: &'a str,
    params: Value,
    cancel_message: &'static str,
    limit_message: &'static str,
    max_bytes: usize,
    classify_screenshot_error: bool,
}

impl McpClient {
    /// Connect to pipes supplied by a host that has authorized and isolated the server.
    /// This method never spawns a process or inherits environment variables.
    pub async fn connect_stdio<R, W>(
        server_id: impl Into<String>,
        reader: R,
        writer: W,
        limits: McpLimits,
        cancel: &dyn Cancellation,
    ) -> Result<Self, BoundaryError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::connect_stdio_with_elicitation(server_id, reader, writer, limits, None, cancel).await
    }

    /// Connect to pipes with an optional bounded host elicitation callback.
    pub async fn connect_stdio_with_elicitation<R, W>(
        server_id: impl Into<String>,
        reader: R,
        writer: W,
        limits: McpLimits,
        elicitation: Option<Arc<dyn McpElicitationHandler>>,
        cancel: &dyn Cancellation,
    ) -> Result<Self, BoundaryError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::connect_stdio_with_options(
            server_id,
            reader,
            writer,
            limits,
            elicitation,
            false,
            cancel,
        )
        .await
    }

    /// Connect to pipes with the SEP-2663 tasks extension opt-in bound.
    /// `tasks_enabled` advertises `io.modelcontextprotocol/tasks` and accepts
    /// task-shaped tool responses; `false` keeps the existing fail-closed path.
    pub async fn connect_stdio_with_options<R, W>(
        server_id: impl Into<String>,
        reader: R,
        writer: W,
        limits: McpLimits,
        elicitation: Option<Arc<dyn McpElicitationHandler>>,
        tasks_enabled: bool,
        cancel: &dyn Cancellation,
    ) -> Result<Self, BoundaryError>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let writer = wire::WireWriter::new(writer, limits.max_wire_bytes);
        let transport = AsyncRwTransport::<RoleClient, _, _>::new(reader, writer)
            .with_max_line_length(limits.max_wire_bytes);
        Self::connect(
            server_id.into(),
            transport,
            limits,
            elicitation,
            tasks_enabled,
            cancel,
        )
        .await
    }

    /// Connect to a configured endpoint with an isolated HTTP client and disabled redirects.
    /// HTTP is accepted only through an explicit transport opt-in.
    pub async fn connect_http(
        server_id: impl Into<String>,
        config: McpHttpConfig,
        limits: McpLimits,
        cancel: &dyn Cancellation,
    ) -> Result<Self, BoundaryError> {
        let client = McpHttpClient::new(&limits)?;
        Self::connect_http_with_client(server_id, client, config, limits, cancel).await
    }

    /// Accept a host transport preserving single-send, TLS, redirect, and early byte limits.
    /// Use `McpHttpClient::with_auth_manager` for OAuth without tool-call replay.
    pub async fn connect_http_with_client<C>(
        server_id: impl Into<String>,
        client: C,
        config: McpHttpConfig,
        limits: McpLimits,
        cancel: &dyn Cancellation,
    ) -> Result<Self, BoundaryError>
    where
        C: StreamableHttpClient,
    {
        Self::connect_http_with_client_and_elicitation(
            server_id, client, config, limits, None, cancel,
        )
        .await
    }

    /// Accept a host transport with an optional bounded host elicitation callback.
    pub async fn connect_http_with_client_and_elicitation<C>(
        server_id: impl Into<String>,
        client: C,
        config: McpHttpConfig,
        limits: McpLimits,
        elicitation: Option<Arc<dyn McpElicitationHandler>>,
        cancel: &dyn Cancellation,
    ) -> Result<Self, BoundaryError>
    where
        C: StreamableHttpClient,
    {
        Self::connect_http_with_options(
            server_id,
            client,
            config,
            limits,
            elicitation,
            false,
            cancel,
        )
        .await
    }

    /// Accept a host transport with the SEP-2663 tasks extension opt-in bound.
    pub async fn connect_http_with_options<C>(
        server_id: impl Into<String>,
        client: C,
        config: McpHttpConfig,
        limits: McpLimits,
        elicitation: Option<Arc<dyn McpElicitationHandler>>,
        tasks_enabled: bool,
        cancel: &dyn Cancellation,
    ) -> Result<Self, BoundaryError>
    where
        C: StreamableHttpClient,
    {
        let transport_config = http_transport_config(config, &limits)?;
        let transport = StreamableHttpClientTransport::with_client(client, transport_config);
        Self::connect(
            server_id.into(),
            transport,
            limits,
            elicitation,
            tasks_enabled,
            cancel,
        )
        .await
    }

    async fn connect<T, E, A>(
        server_id: String,
        transport: T,
        limits: McpLimits,
        elicitation: Option<Arc<dyn McpElicitationHandler>>,
        tasks_enabled: bool,
        cancel: &dyn Cancellation,
    ) -> Result<Self, BoundaryError>
    where
        T: rmcp::transport::IntoTransport<RoleClient, E, A>,
        E: std::error::Error + Send + Sync + 'static,
    {
        limits.validate()?;
        if !crate::registry::valid_server_id(&server_id) {
            return Err(error("invalid_config", "MCP server identifier is invalid"));
        }
        let generation = Arc::new(AtomicU64::new(1));
        let resource_generation = Arc::new(AtomicU64::new(1));
        let prompt_generation = Arc::new(AtomicU64::new(1));
        let updated_resources = Arc::new(std::sync::Mutex::new(Vec::new()));
        let handler = Handler {
            server_id: server_id.clone(),
            generation: generation.clone(),
            resource_generation: resource_generation.clone(),
            prompt_generation: prompt_generation.clone(),
            updated_resources: updated_resources.clone(),
            elicitation,
            tasks_enabled,
        };
        let service = bounded(
            handler.serve_with_lifecycle(
                transport,
                ClientLifecycleMode::Auto {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                    legacy_version: Some(ProtocolVersion::V_2025_11_25),
                },
            ),
            limits.connect_timeout,
            cancel,
        )
        .await?
        .map_err(connect_error)?;
        let mut client = Self {
            server_id,
            connection_id: uuid::Uuid::now_v7(),
            service,
            generation,
            resource_generation,
            prompt_generation,
            updated_resources,
            subscribed_uris: tokio::sync::Mutex::new(BTreeSet::new()),
            subscription_tasks: std::sync::Mutex::new(Vec::new()),
            catalog: RwLock::new(None),
            notifications_alive: Arc::new(AtomicBool::new(true)),
            limits,
            notifications: None,
            tasks_enabled,
            task_update_lock: tokio::sync::Mutex::new(()),
        };
        client.start_notifications(cancel).await?;
        Ok(client)
    }

    async fn start_notifications(
        &mut self,
        cancel: &dyn Cancellation,
    ) -> Result<(), BoundaryError> {
        let Some(info) = self.service.peer_info() else {
            return Err(error("mcp_protocol", "MCP peer metadata is missing"));
        };
        let caps = self.server_capabilities();
        if info.protocol_version != ProtocolVersion::V_2026_07_28
            || (!caps.tools_list_changed
                && !caps.resources_list_changed
                && !caps.prompts_list_changed)
        {
            return Ok(());
        }
        let mut filter = SubscriptionFilterBuilder::default();
        if caps.tools_list_changed {
            filter = filter.tools_list_changed();
        }
        if caps.resources_list_changed {
            filter = filter.resources_list_changed();
        }
        if caps.prompts_list_changed {
            filter = filter.prompts_list_changed();
        }
        let mut subscription = bounded(
            self.service.listen(filter.build()),
            self.limits.connect_timeout,
            cancel,
        )
        .await?
        .map_err(service_error)?;
        let generation = self.generation.clone();
        let resource_generation = self.resource_generation.clone();
        let prompt_generation = self.prompt_generation.clone();
        let updated_resources = self.updated_resources.clone();
        let alive = self.notifications_alive.clone();
        self.notifications = Some(NotificationTask(tokio::spawn(async move {
            while let Ok(Some(notification)) = subscription.next().await {
                match notification {
                    ServerNotification::ToolListChangedNotification(_) => {
                        generation.fetch_add(1, Ordering::AcqRel);
                    }
                    ServerNotification::ResourceListChangedNotification(_) => {
                        resource_generation.fetch_add(1, Ordering::AcqRel);
                    }
                    ServerNotification::ResourceUpdatedNotification(note) => {
                        resources::push_updated_uri(&updated_resources, &note.params.uri);
                        resource_generation.fetch_add(1, Ordering::AcqRel);
                    }
                    ServerNotification::PromptListChangedNotification(_) => {
                        prompt_generation.fetch_add(1, Ordering::AcqRel);
                    }
                    _ => {}
                }
            }
            // A lost change stream makes every previously approved catalogue stale.
            alive.store(false, Ordering::Release);
            generation.fetch_add(1, Ordering::AcqRel);
        })));
        Ok(())
    }

    pub fn server_id(&self) -> &str {
        &self.server_id
    }

    /// Opaque registry revision unique across reconnects as well as catalogue changes.
    pub fn revision(&self) -> String {
        format!("{}:{}", self.connection_id, self.generation())
    }

    /// Changes when a server changes its catalogue or the change stream is lost.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Protocol version selected for this connection, if initialization completed.
    pub fn protocol_version(&self) -> Option<String> {
        self.service
            .peer_info()
            .map(|info| info.protocol_version.as_str().to_owned())
    }

    /// A lost notification stream requires a new connection before approvals can be issued.
    pub fn is_connected(&self) -> bool {
        !self.service.is_closed() && self.notifications_alive.load(Ordering::Acquire)
    }

    /// Invalidate and cancel a shared connection immediately, for host revocation/disconnect.
    /// The host must still reap its process and may use `shutdown` to await protocol cleanup.
    pub fn cancel_connection(&self) {
        self.notifications_alive.store(false, Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.service.cancellation_token().cancel();
    }

    fn ensure_connected(&self) -> Result<(), BoundaryError> {
        if !self.is_connected() {
            return Err(error(
                "mcp_transport",
                "MCP connection or change stream has closed",
            ));
        }
        Ok(())
    }

    /// Read a bounded, duplicate-free catalogue. Server pagination cannot bypass the total limit.
    pub async fn list_tools(&self, cancel: &dyn Cancellation) -> Result<McpCatalog, BoundaryError> {
        bounded(
            self.list_tools_inner(cancel),
            self.limits.request_timeout,
            cancel,
        )
        .await?
    }

    async fn list_tools_inner(
        &self,
        cancel: &dyn Cancellation,
    ) -> Result<McpCatalog, BoundaryError> {
        self.ensure_connected()?;
        let generation = self.generation();
        let mut tools = Vec::new();
        let mut schemas = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut cursors = BTreeSet::new();
        let mut cursor = None;
        let mut total_bytes = 0usize;
        for _ in 0..self.limits.max_pages {
            if cancel.is_cancelled() {
                return Err(error("cancelled", "MCP request cancelled"));
            }
            let mut params = PaginatedRequestParams::default();
            params.cursor = cursor;
            let page = self
                .service
                .list_tools(Some(params))
                .await
                .map_err(service_error)?;
            for tool in page.tools {
                let size = serde_json::to_vec(&tool)
                    .map_err(|_| error("mcp_protocol", "MCP schema encoding failed"))?
                    .len();
                total_bytes = total_bytes.saturating_add(size);
                if tools.len() >= self.limits.max_tools
                    || total_bytes > self.limits.max_catalog_bytes
                {
                    return Err(error(
                        "mcp_limit",
                        "MCP catalogue exceeds configured limits",
                    ));
                }
                if tool.name.is_empty()
                    || tool.name.len() > 128
                    || !tool
                        .name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
                    || !names.insert(tool.name.to_string())
                {
                    return Err(error(
                        "mcp_protocol",
                        "MCP catalogue has invalid or duplicate tool names",
                    ));
                }
                let input_schema = Value::Object((*tool.input_schema).clone());
                if input_schema.get("type").and_then(Value::as_str) != Some("object") {
                    return Err(error(
                        "mcp_schema",
                        "MCP input schema must declare an object",
                    ));
                }
                let input_validator = crate::registry::compile_external_schema(&input_schema)
                    .map_err(|_| {
                        error("mcp_schema", "MCP input schema is invalid or unsupported")
                    })?;
                let output_schema = tool
                    .output_schema
                    .as_ref()
                    .map(|schema| Value::Object((**schema).clone()));
                let output_validator = output_schema
                    .as_ref()
                    .map(|schema| {
                        crate::registry::compile_external_schema(schema).map_err(|_| {
                            error("mcp_schema", "MCP output schema is invalid or unsupported")
                        })
                    })
                    .transpose()?;
                schemas.insert(tool.name.to_string(), (input_validator, output_validator));
                tools.push(McpTool {
                    name: tool.name.to_string(),
                    description: tool
                        .description
                        .map(|text| text.to_string())
                        .unwrap_or_default(),
                    input_schema,
                    output_schema,
                    annotations: tool
                        .annotations
                        .and_then(|annotations| serde_json::to_value(annotations).ok()),
                    examples: Vec::new(),
                });
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                if generation != self.generation() {
                    return Err(error(
                        "mcp_stale_catalog",
                        "MCP catalogue changed during discovery",
                    ));
                }
                tools.sort_by(|left, right| left.name.cmp(&right.name));
                let mut previous = self.catalog.write().await;
                let generation = if previous
                    .as_ref()
                    .is_some_and(|catalog| catalog.snapshot.tools != tools)
                {
                    let next = generation.checked_add(1).ok_or_else(|| {
                        error("mcp_limit", "MCP catalogue generation limit reached")
                    })?;
                    self.generation
                        .compare_exchange(generation, next, Ordering::AcqRel, Ordering::Acquire)
                        .map_err(|_| {
                            error(
                                "mcp_stale_catalog",
                                "MCP catalogue changed while discovery waited for publication",
                            )
                        })?;
                    next
                } else {
                    if generation != self.generation() {
                        return Err(error(
                            "mcp_stale_catalog",
                            "MCP catalogue changed while discovery waited for publication",
                        ));
                    }
                    generation
                };
                let catalog = McpCatalog { generation, tools };
                *previous = Some(ValidatedCatalog {
                    snapshot: catalog.clone(),
                    schemas,
                });
                return Ok(catalog);
            }
            if !cursors.insert(cursor.clone()) {
                return Err(error("mcp_protocol", "MCP pagination cursor repeated"));
            }
        }
        Err(error(
            "mcp_limit",
            "MCP catalogue pagination exceeds configured limit",
        ))
    }

    async fn send_custom_browser_request(
        &self,
        spec: CustomBrowserRequest<'_>,
        cancel: &dyn Cancellation,
    ) -> Result<Value, BoundaryError> {
        let CustomBrowserRequest {
            method,
            params,
            cancel_message,
            limit_message,
            max_bytes,
            classify_screenshot_error,
        } = spec;
        self.ensure_connected()?;
        if cancel.is_cancelled() {
            return Err(error("cancelled", cancel_message));
        }
        let mut pending = InFlightBrowserQuery(Some(self));
        let deadline = tokio::time::Instant::now() + self.limits.request_timeout;
        let request = CustomRequest::new(method, Some(params));
        let mut handle = bounded(
            self.service
                .send_cancellable_request(request.into(), PeerRequestOptions::no_options()),
            self.limits.request_timeout,
            cancel,
        )
        .await?
        .map_err(|err| map_custom_service_error(err, classify_screenshot_error))?;
        let response = bounded(
            &mut handle.rx,
            deadline.saturating_duration_since(tokio::time::Instant::now()),
            cancel,
        )
        .await;
        let response = match response {
            Ok(response) => {
                pending.0 = None;
                response
                    .map_err(|_| {
                        map_custom_service_error(
                            ServiceError::TransportClosed,
                            classify_screenshot_error,
                        )
                    })?
                    .map_err(|err| map_custom_service_error(err, classify_screenshot_error))?
            }
            Err(failure) => {
                if !matches!(
                    tokio::time::timeout(
                        Duration::from_secs(5),
                        handle.cancel(Some(failure.0.code.clone())),
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    self.cancel_connection();
                }
                pending.0 = None;
                return Err(failure);
            }
        };
        let ServerResult::CustomResult(result) = response else {
            return Err(error("mcp_protocol", "Browser worker reply is invalid"));
        };
        let bytes = serde_json::to_vec(&result.0)
            .map_err(|_| error("mcp_protocol", "Browser worker reply cannot be encoded"))?;
        if bytes.len() > max_bytes {
            return Err(error("mcp_limit", limit_message));
        }
        Ok(result.0)
    }

    pub(crate) async fn browser_process_info(
        &self,
        cancel: &dyn Cancellation,
    ) -> Result<Value, BoundaryError> {
        self.send_custom_browser_request(
            CustomBrowserRequest {
                method: "soyo/browser/processInfo",
                params: serde_json::json!({}),
                cancel_message: "Browser process query cancelled",
                limit_message: "Browser process reply exceeds its byte limit",
                max_bytes: self.limits.max_result_bytes,
                classify_screenshot_error: false,
            },
            cancel,
        )
        .await
    }

    pub(crate) async fn browser_capture_screenshot(
        &self,
        cancel: &dyn Cancellation,
    ) -> Result<Value, BoundaryError> {
        let cap = self.limits.max_wire_bytes.min(MAX_CUSTOM_SCREENSHOT_BYTES);
        self.send_custom_browser_request(
            CustomBrowserRequest {
                method: "soyo/browser/captureScreenshot",
                params: serde_json::json!({}),
                cancel_message: "Browser screenshot capture cancelled",
                limit_message: "Browser screenshot reply exceeds its byte limit",
                max_bytes: cap,
                classify_screenshot_error: true,
            },
            cancel,
        )
        .await
    }

    /// Validate against the approved catalogue generation, then send exactly one request.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Value,
        expected_generation: u64,
        cancel: &dyn Cancellation,
    ) -> Result<McpToolResult, BoundaryError> {
        self.call_tool_captured(name, arguments, expected_generation, cancel, None)
            .await
            .and_then(|value| match value.0 {
                CallOutcome::Complete(result) => Ok(result),
                CallOutcome::Task(handle) => {
                    let handle = serde_json::to_value(&handle).map_err(|_| {
                        error("mcp_protocol", "MCP task handle cannot be encoded")
                    })?;
                    Ok(McpToolResult {
                        content: Vec::new(),
                        structured_content: Some(serde_json::json!({
                            "mcp_task": handle,
                            "note": "The server materialized a long-running task. Poll mcp_get_task for status/result; send mcp_cancel_task to request cancellation; mcp_respond_task answers input_required requests."
                        })),
                        is_error: false,
                        truncated: false,
                    })
                }
            })
    }

    /// Result of `call_tool_captured`: either a completed tool result or, when
    /// the server opted into SEP-2663 and returned `CreateTaskResult`, a task
    /// handle the caller can drive via `get_task`/`cancel_task`.
    pub(crate) async fn call_tool_captured(
        &self,
        name: &str,
        arguments: Value,
        expected_generation: u64,
        cancel: &dyn Cancellation,
        capture: Option<(
            &crate::output_store::OutputStore,
            crate::output_store::OutputScope,
        )>,
    ) -> Result<
        (
            CallOutcome,
            Vec<crate::output_store::SealedOutput>,
            Vec<crate::contract::ErrorInfo>,
        ),
        BoundaryError,
    > {
        self.ensure_connected()?;
        let catalog = self.catalog.read().await;
        let catalog = catalog.as_ref().ok_or_else(|| {
            error(
                "mcp_stale_catalog",
                "MCP catalogue must be discovered before tool execution",
            )
        })?;
        if expected_generation != self.generation()
            || catalog.snapshot.generation != expected_generation
        {
            return Err(error(
                "mcp_stale_catalog",
                "MCP tool approval references a stale catalogue",
            ));
        }
        let (validator, output_validator) = catalog.schemas.get(name).ok_or_else(|| {
            error(
                "mcp_unknown_tool",
                "MCP tool is absent from the approved catalogue",
            )
        })?;
        if !validator.is_valid(&arguments) {
            return Err(error(
                "invalid_args",
                "MCP tool arguments do not match the approved schema",
            ));
        }
        let arguments = arguments
            .as_object()
            .cloned()
            .ok_or_else(|| error("invalid_args", "MCP tool arguments must be an object"))?;
        let output_validator = output_validator.clone();
        let request = CallToolRequestParams::new(name.to_owned()).with_arguments(arguments);
        if serde_json::to_vec(&request)
            .map_err(|_| error("invalid_args", "MCP arguments cannot be encoded"))?
            .len()
            > self.limits.max_wire_bytes
        {
            return Err(error(
                "mcp_limit",
                "MCP tool arguments exceed the wire-message limit",
            ));
        }
        if expected_generation != self.generation() {
            return Err(error(
                "mcp_stale_catalog",
                "MCP catalogue changed before tool dispatch",
            ));
        }
        let attempted = AtomicBool::new(false);
        let request = async {
            attempted.store(true, Ordering::Release);
            self.service.call_tool_once(request).await
        };
        let response = bounded(request, self.limits.request_timeout, cancel)
            .await
            .map_err(|failure| tool_failure(failure, attempted.load(Ordering::Acquire)))?
            .map_err(|failure| tool_failure(service_error(failure), true))?;
        match response {
            CallToolResponse::Task(created)
                if self.tasks_enabled && self.server_capabilities().tasks =>
            {
                // SEP-2663: server materialized a task instead of a final
                // result. Surface a bounded handle; completion is observed
                // via tasks/get, not by replaying the tool call.
                let task = created.task;
                Ok((
                    CallOutcome::Task(McpToolTaskHandle {
                        task_id: task.task_id,
                        status: match task.status {
                            rmcp::model::TaskStatus::Working => "working",
                            rmcp::model::TaskStatus::InputRequired => "input_required",
                            rmcp::model::TaskStatus::Completed => "completed",
                            rmcp::model::TaskStatus::Failed => "failed",
                            rmcp::model::TaskStatus::Cancelled => "cancelled",
                            _ => "unknown",
                        }
                        .to_owned(),
                        poll_interval_ms: task.poll_interval_ms,
                    }),
                    Vec::new(),
                    Vec::new(),
                ))
            }
            CallToolResponse::Task(_) => Err(error(
                "outcome_unknown",
                "MCP server started an unadvertised task. Its completion is unknown",
            )),
            CallToolResponse::Complete(result) => {
                let accepted = (|| {
                    if !result.is_error.unwrap_or(false)
                        && let Some(validator) = output_validator
                    {
                        let structured = result.structured_content.as_ref().ok_or_else(|| {
                            error(
                                "mcp_schema",
                                "MCP tool omitted its declared structured output",
                            )
                        })?;
                        if !validator.is_valid(structured) {
                            return Err(error(
                                "mcp_schema",
                                "MCP structured output does not match its schema",
                            ));
                        }
                    }
                    let (outputs, capture_errors) = match capture {
                        Some((store, scope)) => projection::capture_text_result(
                            &result,
                            store,
                            scope,
                            self.limits.max_wire_bytes,
                        ),
                        None => (Vec::new(), Vec::new()),
                    };
                    projection::project_result(result, &self.limits)
                        .map(|result| (CallOutcome::Complete(result), outputs, capture_errors))
                })();
                accepted.map_err(|failure|error("outcome_unknown",match failure.0.code.as_str(){
                    "mcp_schema"=>"MCP tool returned an invalid output schema. Its result cannot be accepted and the call was not replayed",
                    "mcp_limit"=>"MCP tool returned output above its limit. Its result cannot be accepted and the call was not replayed",
                    _=>"MCP tool output cannot be accepted. The call was not replayed",
                }))
            }
            CallToolResponse::InputRequired(_) => Err(error(
                "needs_input",
                "MCP tool requires additional user input",
            )),
            _ => Err(error(
                "outcome_unknown",
                "MCP server returned an unsupported result. Tool completion is unknown",
            )),
        }
    }

    /// Close protocol transport. The host separately reaps or terminates its server process.
    pub async fn shutdown(mut self) -> Result<(), BoundaryError> {
        self.notifications.take();
        tokio::time::timeout(Duration::from_secs(5), self.service.cancel())
            .await
            .map_err(|_| error("mcp_timeout", "MCP shutdown timed out"))?
            .map_err(|_| error("mcp_transport", "MCP connection shutdown failed"))?;
        Ok(())
    }
}

fn http_transport_config(
    config: McpHttpConfig,
    limits: &McpLimits,
) -> Result<StreamableHttpClientTransportConfig, BoundaryError> {
    let url = reqwest::Url::parse(&config.endpoint)
        .map_err(|_| error("invalid_config", "MCP endpoint URL is invalid"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.host_str().is_none()
        || !(url.scheme() == "https" || (url.scheme() == "http" && config.allow_insecure_http))
    {
        return Err(error(
            "invalid_config",
            "MCP endpoint requires HTTPS and no embedded credentials, query, or fragment",
        ));
    }
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in config.headers {
        let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| error("invalid_config", "MCP header name is invalid"))?;
        if matches!(
            name.as_str(),
            "authorization"
                | "proxy-authorization"
                | "host"
                | "content-length"
                | "content-type"
                | "accept"
                | "connection"
                | "transfer-encoding"
        ) || name.as_str().starts_with("mcp-")
        {
            return Err(error(
                "invalid_config",
                "MCP custom header conflicts with a transport-owned header",
            ));
        }
        let mut value = reqwest::header::HeaderValue::from_str(&value)
            .map_err(|_| error("invalid_config", "MCP header value is invalid"))?;
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    let mut transport = StreamableHttpClientTransportConfig::with_uri(config.endpoint)
        .max_concurrent_requests(1)
        .max_sse_event_size(limits.max_wire_bytes)
        .reinit_on_expired_session(false)
        .custom_headers(
            headers
                .into_iter()
                .filter_map(|(name, value)| name.map(|name| (name, value)))
                .collect(),
        );
    if let Some(token) = config.bearer_token {
        if reqwest::header::HeaderValue::from_str(&format!("Bearer {token}")).is_err() {
            return Err(error(
                "invalid_config",
                "MCP bearer credential contains invalid header bytes",
            ));
        }
        transport = transport.auth_header(token);
    }
    Ok(transport)
}

async fn bounded<T>(
    operation: impl Future<Output = T>,
    timeout: Duration,
    cancel: &dyn Cancellation,
) -> Result<T, BoundaryError> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(error("cancelled", "MCP request cancelled")),
        result = tokio::time::timeout(timeout, operation) => result.map_err(|_| error("mcp_timeout", "MCP request exceeded its time limit")),
    }
}

fn tool_failure(failure: BoundaryError, attempted: bool) -> BoundaryError {
    if attempted
        && !matches!(
            failure.0.code.as_str(),
            "needs_auth"
                | "mcp_remote_error"
                | "mcp_session_expired"
                | "mcp_not_found"
                | "invalid_args"
                | "credential_scope"
        )
    {
        return error(
            "outcome_unknown",
            "MCP tool completion could not be confirmed. The call was not replayed",
        );
    }
    failure
}

fn map_custom_service_error(
    error_value: ServiceError,
    classify_screenshot_error: bool,
) -> BoundaryError {
    if classify_screenshot_error && let ServiceError::McpError(ref mcp_err) = error_value {
        if mcp_err.code == rmcp::model::ErrorCode::METHOD_NOT_FOUND {
            return error(
                "browser_capability_disabled",
                "Browser worker does not support pre-capture masking",
            );
        }
        if let Some(reason) = mcp_err
            .data
            .as_ref()
            .and_then(|value| value.get("reason"))
            .and_then(Value::as_str)
        {
            return match reason {
                "capture_unsupported" => error(
                    "browser_capability_disabled",
                    "Browser engine does not support pre-capture masking",
                ),
                "soyo_capture_timeout" | "saya_capture_timeout" => error(
                    "soyo_capture_timeout",
                    "Native masked capture exceeded its deadline",
                ),
                "soyo_capture_stale_context" | "saya_capture_stale_context" => error(
                    "soyo_capture_stale_context",
                    "Browser document changed during capture",
                ),
                "soyo_capture_incomplete" | "saya_capture_incomplete" => error(
                    "soyo_capture_incomplete",
                    "Browser page contains unreadable or incomplete paint content",
                ),
                "soyo_capture_busy" | "saya_capture_busy" => error(
                    "soyo_capture_busy",
                    "Browser capture is already in progress",
                ),
                "soyo_capture_disconnected"
                | "saya_capture_disconnected"
                | "soyo_capture_target_closed"
                | "saya_capture_target_closed"
                | "browser_disconnected"
                | "browser_not_started" => {
                    error("worker_closed", "Browser page disconnected during capture")
                }
                "browser_limit" => {
                    error("browser_limit", "Browser screenshot exceeds its byte limit")
                }
                "cancelled" => error("cancelled", "Browser screenshot capture cancelled"),
                _ => error(
                    "worker_screenshot_failed",
                    "Browser screenshot capture could not be completed cleanly",
                ),
            };
        }
    }
    service_error(error_value)
}

fn service_error(error_value: ServiceError) -> BoundaryError {
    match error_value {
        ServiceError::Timeout { .. } => error("mcp_timeout", "MCP request exceeded its time limit"),
        ServiceError::Cancelled { .. } => error("cancelled", "MCP request cancelled"),
        ServiceError::McpError(_) => {
            error("mcp_remote_error", "MCP server returned a protocol error")
        }
        ServiceError::UnexpectedResponse => {
            error("mcp_protocol", "MCP server returned an unexpected response")
        }
        ServiceError::TransportSend(transport) => transport_error(&transport),
        _ => error(
            "mcp_transport",
            "MCP connection failed. Tool execution was not replayed",
        ),
    }
}

fn connect_error(error_value: ClientInitializeError) -> BoundaryError {
    match error_value {
        ClientInitializeError::TransportError {
            error: transport, ..
        } => transport_error(&transport),
        ClientInitializeError::NoCompatibleProtocolVersion { .. } => error(
            "mcp_protocol_version",
            "MCP server has no supported protocol version",
        ),
        _ => error("mcp_connect", "MCP discovery or initialization failed"),
    }
}

fn transport_error(transport: &rmcp::transport::DynamicTransportError) -> BoundaryError {
    use rmcp::transport::auth::AuthError;
    use rmcp::transport::streamable_http_client::{
        AuthRequiredError, HttpStatusError, InsufficientScopeError, StreamableHttpError,
    };
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(transport.error.as_ref());
    while let Some(source) = current {
        if let Some(io) = source.downcast_ref::<std::io::Error>()
            && let Some(inner) = io.get_ref()
        {
            if inner.is::<wire::OutgoingLimit>() {
                return error(
                    "invalid_args",
                    "MCP outgoing request exceeds its byte limit",
                );
            }
            if inner.is::<http::AudienceMismatch>() {
                return error(
                    "credential_scope",
                    "MCP request target differs from its authorized endpoint",
                );
            }
        }
        if source.is::<AuthRequiredError>() || source.is::<AuthError>() {
            return error("needs_auth", "MCP server requires authorization");
        }
        if source.is::<InsufficientScopeError>() {
            return error(
                "needs_auth",
                "MCP server requires additional authorization scope",
            );
        }
        if let Some(status) = source.downcast_ref::<HttpStatusError>() {
            match status.status {
                401 | 403 => return error("needs_auth", "MCP server rejected its authorization"),
                404 => {
                    return error(
                        "mcp_not_found",
                        "MCP endpoint or session was not found. Tool execution was not replayed",
                    );
                }
                _ => {}
            }
        }
        if matches!(
            source.downcast_ref::<StreamableHttpError<reqwest::Error>>(),
            Some(StreamableHttpError::SessionExpired)
        ) {
            return error(
                "mcp_session_expired",
                "MCP server session expired. Tool execution was not replayed",
            );
        }
        if let Some(request_error) = source.downcast_ref::<reqwest::Error>() {
            if matches!(
                request_error.status().map(|status| status.as_u16()),
                Some(401 | 403)
            ) {
                return error("needs_auth", "MCP server rejected its authorization");
            }
            if request_error
                .status()
                .is_some_and(|status| status.as_u16() == 404)
            {
                return error(
                    "mcp_not_found",
                    "MCP endpoint or session was not found. Tool execution was not replayed",
                );
            }
            if request_error.is_connect() {
                return error(
                    "mcp_connect",
                    "MCP HTTP connection could not be established",
                );
            }
            if request_error.is_body() || request_error.is_decode() {
                return error(
                    "mcp_decode",
                    "MCP HTTP response body could not be read or decoded",
                );
            }
        }
        if let Some(http_error) = source.downcast_ref::<StreamableHttpError<reqwest::Error>>() {
            match http_error {
                StreamableHttpError::UnexpectedServerResponse(_) => {
                    return error(
                        "mcp_http_response",
                        "MCP server returned an invalid HTTP response",
                    );
                }
                StreamableHttpError::UnexpectedContentType(_) => {
                    return error(
                        "mcp_content_type",
                        "MCP server returned an unsupported content type",
                    );
                }
                StreamableHttpError::Deserialize(_) => {
                    return error(
                        "mcp_decode",
                        "MCP response did not match the protocol schema",
                    );
                }
                StreamableHttpError::ResponseBodyTooLarge { .. } => {
                    return error("mcp_limit", "MCP HTTP response exceeds its size limit");
                }
                _ => {}
            }
        }
        current = source.source();
    }
    error(
        "mcp_transport",
        "MCP connection failed. Tool execution was not replayed",
    )
}

fn error(code: &str, message: &str) -> BoundaryError {
    BoundaryError(
        ErrorInfo {
            code: code.into(),
            message: message.into(),
        },
        None,
        None,
    )
}
