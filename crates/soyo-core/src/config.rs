//! Strict, explicitly selected TOML configuration and environment resolution.
//! Loading configuration does not create files, call providers or execute tools.
use crate::{
    contract::{BoundaryError, ErrorInfo, PermissionMode, WorkMode},
    mcp::config::{McpSettings, McpTransportSettings},
    permissions::{PermissionConfig, Policy},
};
use reqwest::{
    Url,
    header::{HeaderName, HeaderValue},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    net::IpAddr,
    path::{Component, Path, PathBuf},
};

pub const DEFAULT_OUTPUT_TOKENS: u32 = 65_536;
pub const MAX_OUTPUT_TOKENS: u32 = 1_000_000;

mod sandbox;
pub use sandbox::{SandboxNetworkSettings, SandboxSettings, ToolchainPreset};
mod plugins;
pub use plugins::PluginSettings;
mod file_text;
pub use file_text::{FileTextConverter, FileTextSettings};
mod hooks;
pub use hooks::{HookSettings, HostHookRule};
mod routing;
pub use routing::{
    DEFAULT_CIRCUIT_BREAKER_FAILURES, DEFAULT_COOLDOWN_SECONDS, OpaqueHistoryPolicy,
    ProfileCapabilities, RoleRoutingConfig, RoutingSettings,
};
mod code_intel;
pub use code_intel::{CodeIntelSettings, LspServerSettings, LspSettings};
mod remote;
pub use remote::{
    DEFAULT_TOKEN_TTL_DAYS, MAX_TOKEN_TTL_DAYS, RemoteClientSettings, RemoteSettings,
    RemoteTlsSettings, remote_client_override,
};

fn invalid(message: &'static str) -> BoundaryError {
    BoundaryError(
        ErrorInfo {
            code: "invalid_config".into(),
            message: message.into(),
        },
        None,
        None,
    )
}

/// Captured environment, injectable for deterministic tests. Values are never formatted.
#[derive(Default, Clone)]
pub struct Environment(BTreeMap<OsString, OsString>);
impl std::fmt::Debug for Environment {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Environment")
            .field("variable_count", &self.0.len())
            .finish_non_exhaustive()
    }
}
impl Environment {
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&OsString, &OsString)> {
        self.0.iter()
    }
    pub(crate) fn get_os(&self, name: &str) -> Option<&OsStr> {
        self.lookup(name)
    }
    pub fn capture() -> Self {
        Self(std::env::vars_os().collect())
    }
    /// Process environment overlaid with extra pairs — overlay values win on
    /// duplicate names. Used to fold the helper's private env file into the
    /// captured environment before configuration resolves `*_env` references.
    pub fn capture_with(overlay: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        let mut env = Self::capture();
        env.0.extend(overlay);
        env
    }
    pub fn from_pairs(pairs: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        Self(pairs.into_iter().collect())
    }
    /// Export UTF-8 key/value pairs for IPC run environment snapshots.
    pub fn export_pairs(&self) -> BTreeMap<String, String> {
        self.0
            .iter()
            .filter_map(|(k, v)| Some((k.to_str()?.to_owned(), v.to_str()?.to_owned())))
            .collect()
    }
    /// Insert variables from `defaults` only when missing (preserves caller overrides).
    pub fn merge_missing(&mut self, defaults: impl IntoIterator<Item = (OsString, OsString)>) {
        for (key, value) in defaults {
            self.0.entry(key).or_insert(value);
        }
    }
    /// `SOYO_*` lookups fall back to the pre-rename `SAYA_*` spelling so
    /// existing environments and wrapper scripts keep working.
    fn lookup(&self, name: &str) -> Option<&OsStr> {
        self.0
            .get(OsStr::new(name))
            .map(OsString::as_os_str)
            .or_else(|| {
                name.strip_prefix("SOYO_")
                    .and_then(|suffix| self.0.get(OsStr::new(&format!("SAYA_{suffix}"))))
                    .map(OsString::as_os_str)
            })
    }
    fn path(&self, name: &str) -> Option<PathBuf> {
        self.lookup(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    }
    fn value(&self, name: &str) -> Result<Option<&str>, BoundaryError> {
        self.lookup(name)
            .map(|v| {
                v.to_str()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| invalid("environment value is empty or not UTF-8"))
            })
            .transpose()
    }
    fn reference(&self, name: &str) -> Result<&str, BoundaryError> {
        if !valid_env_name(name) {
            return Err(invalid("invalid environment reference name"));
        }
        self.value(name)?
            .ok_or_else(|| invalid("required environment reference is missing"))
    }
}
pub fn valid_env_name(name: &str) -> bool {
    let mut chars = name.bytes();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn launch_path(path: PathBuf, process_cwd: &Path) -> Result<PathBuf, BoundaryError> {
    let path = std::path::absolute(process_cwd.join(path))
        .map_err(|_| invalid("launch path cannot be resolved"))?;
    let mut resolved = PathBuf::new();
    for component in path.components() {
        if component == Component::ParentDir {
            match std::fs::canonicalize(&resolved) {
                Ok(directory) if directory.is_dir() => resolved = directory,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if std::fs::symlink_metadata(&resolved).is_ok() {
                        return Err(invalid("launch path contains a dangling symlink"));
                    }
                }
                _ => return Err(invalid("launch path parent is unavailable")),
            }
            resolved.pop();
        } else {
            resolved.push(component);
        }
    }
    Ok(resolved)
}

/// Command-line values. Unset values are resolved from the environment, file, then defaults.
#[derive(Default)]
pub struct Overrides {
    pub config: Option<PathBuf>,
    pub profile: Option<String>,
    pub mode: Option<WorkMode>,
    pub permissions: Option<PermissionMode>,
    pub cwd: Option<PathBuf>,
    pub data_dir: Option<PathBuf>,
    pub output: Option<Output>,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    #[default]
    Text,
    Json,
    Jsonl,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Protocol {
    #[serde(rename = "openai-chat-completions")]
    ChatCompletions,
    #[serde(rename = "openai-responses")]
    Responses,
    #[serde(rename = "anthropic-messages")]
    AnthropicMessages,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Auth {
    #[serde(rename = "bearer")]
    Bearer,
    #[serde(rename = "x-api-key")]
    ApiKey,
    #[serde(rename = "none")]
    None,
}

/// An explicit provider effort request. Supported levels depend on the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ThinkingEffort {
    Low,
    Medium,
    High,
    XHigh,
    Max,
}
impl ThinkingEffort {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }
}
fn default_output_tokens() -> u32 {
    DEFAULT_OUTPUT_TOKENS
}
fn yes() -> bool {
    true
}
fn default_version() -> String {
    "2026-10-21".into()
}

/// Whether the profile points at the official OpenAI Responses API, which
/// implements the builtin `web_search` tool. Self-hosted gateways and
/// compatible third-party endpoints usually reject that tool with a 4xx, so
/// only the official origin is builtin-capable by default. Gateways that
/// truly implement the tool opt in with the `openai_official_provider`
/// profile flag instead.
pub fn openai_official_base_url(base_url: &str) -> bool {
    let Ok(url) = Url::parse(base_url) else {
        return false;
    };
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("api.openai.com"))
        && matches!(url.port_or_known_default(), Some(443))
        && url.path().trim_end_matches('/') == "/v1"
}

/// Provider settings contain reference names, never API key values.
#[derive(Clone, Deserialize, Serialize)]
#[serde(try_from = "RawProfile")]
pub struct Profile {
    pub protocol: Protocol,
    pub base_url: String,
    pub model: String,
    pub auth: Auth,
    pub api_key_env: Option<String>,
    /// Resolve the API key from the credential store instead of the
    /// environment. Mutually exclusive with `api_key_env`; value is a
    /// `CredentialRef` UUID bound to this profile's exact `base_url` scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_ref: Option<String>,
    pub context_window_tokens: u64,
    /// Resolved request target. Explicit configuration overrides the declared
    /// model default, which otherwise falls back to 65,536 tokens.
    pub max_output_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<ProfileLimits>,
    #[serde(default, skip_serializing_if = "MediaCapabilities::is_default")]
    pub multimodal: MediaCapabilities,
    /// Passed unchanged to the selected protocol. Omitted settings retain the
    /// legacy serialized profile and leave provider defaults unspecified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_effort: Option<ThinkingEffort>,
    #[serde(default)]
    pub allow_remote_http: bool,
    #[serde(default)]
    pub headers_env: BTreeMap<String, String>,
    #[serde(default)]
    pub strict_tools: bool,
    #[serde(default = "yes")]
    pub stream: bool,
    #[serde(default = "default_version")]
    pub api_version: String,
    #[serde(default)]
    pub legacy_max_tokens: bool,
    #[serde(default)]
    pub omit_stream_usage: bool,
    #[serde(default)]
    pub omit_reasoning_include: bool,
    /// Opt-in Anthropic prompt cache breakpoints for system, tools, and history.
    #[serde(default, skip_serializing_if = "is_false")]
    pub prompt_cache: bool,
    /// Enable full official Anthropic Messages features: prompt caching, adaptive
    /// thinking with summarized display, and bounded max_tokens text continuation.
    #[serde(default, skip_serializing_if = "is_false")]
    pub anthropic_official_provider: bool,
    /// Opt-in declaration that this `openai-responses` endpoint implements the
    /// builtin `web_search` tool. The official API base is recognized
    /// automatically; a custom base URL stays builtin-capable only with this
    /// flag, so gateways that reject the builtin tool never receive it by
    /// default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub openai_official_provider: bool,
    /// Optional explicit rates; excluded from the provider identity fingerprint.
    #[serde(default, skip_serializing)]
    pub pricing: Option<Pricing>,
    /// Optional explicit capability metadata (`tools`, `reasoning`, `task_types`);
    /// excluded when default so legacy profile fingerprints stay byte-identical.
    #[serde(default, skip_serializing_if = "ProfileCapabilities::is_default")]
    pub capabilities: ProfileCapabilities,
}

fn is_false(value: &bool) -> bool {
    !*value
}
/// Model-declared defaults. An explicit request target takes precedence.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileLimits {
    pub output: u32,
}
/// Explicit provider/model media support. Enabled modalities become request
/// content, never silently skipped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct MediaCapabilities {
    pub image: bool,
    pub audio: bool,
    pub video: bool,
}
impl MediaCapabilities {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    protocol: Protocol,
    base_url: String,
    model: String,
    auth: Auth,
    api_key_env: Option<String>,
    api_key_ref: Option<String>,
    context_window_tokens: u64,
    max_output_tokens: Option<u32>,
    limit: Option<ProfileLimits>,
    #[serde(default)]
    multimodal: MediaCapabilities,
    thinking_effort: Option<ThinkingEffort>,
    #[serde(default)]
    allow_remote_http: bool,
    #[serde(default)]
    headers_env: BTreeMap<String, String>,
    #[serde(default)]
    strict_tools: bool,
    #[serde(default = "yes")]
    stream: bool,
    #[serde(default = "default_version")]
    api_version: String,
    #[serde(default)]
    legacy_max_tokens: bool,
    #[serde(default)]
    omit_stream_usage: bool,
    #[serde(default)]
    omit_reasoning_include: bool,
    #[serde(default)]
    prompt_cache: bool,
    #[serde(default, alias = "anthropic_offical_provider")]
    anthropic_official_provider: bool,
    #[serde(default)]
    openai_official_provider: bool,
    pricing: Option<Pricing>,
    #[serde(default)]
    capabilities: ProfileCapabilities,
}
impl TryFrom<RawProfile> for Profile {
    type Error = &'static str;

    fn try_from(raw: RawProfile) -> Result<Self, Self::Error> {
        if raw
            .max_output_tokens
            .is_some_and(|tokens| tokens == 0 || tokens > MAX_OUTPUT_TOKENS)
            || raw
                .limit
                .as_ref()
                .is_some_and(|limit| limit.output == 0 || limit.output > MAX_OUTPUT_TOKENS)
        {
            return Err("profile output limits must be positive");
        }
        let max_output_tokens = raw
            .max_output_tokens
            .or_else(|| raw.limit.as_ref().map(|limit| limit.output))
            .unwrap_or_else(default_output_tokens);
        Ok(Self {
            protocol: raw.protocol,
            base_url: raw.base_url,
            model: raw.model,
            auth: raw.auth,
            api_key_env: raw.api_key_env,
            api_key_ref: raw.api_key_ref,
            context_window_tokens: raw.context_window_tokens,
            max_output_tokens,
            limit: raw.limit,
            multimodal: raw.multimodal,
            thinking_effort: raw.thinking_effort,
            allow_remote_http: raw.allow_remote_http,
            headers_env: raw.headers_env,
            strict_tools: raw.strict_tools,
            stream: raw.stream,
            api_version: raw.api_version,
            legacy_max_tokens: raw.legacy_max_tokens,
            omit_stream_usage: raw.omit_stream_usage,
            omit_reasoning_include: raw.omit_reasoning_include,
            prompt_cache: raw.prompt_cache,
            anthropic_official_provider: raw.anthropic_official_provider,
            openai_official_provider: raw.openai_official_provider,
            pricing: raw.pricing,
            capabilities: raw.capabilities,
        })
    }
}
/// Rates in millionths of the named currency per one million tokens.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pricing {
    pub currency: String,
    pub input_microunits_per_million: u64,
    pub output_microunits_per_million: u64,
}
impl Profile {
    /// Fingerprint profile settings and credential reference names, never credential values.
    pub fn fingerprint(&self) -> Result<String, BoundaryError> {
        let encoded = serde_json::to_vec(self).map_err(|_| invalid("cannot serialize profile"))?;
        Ok(Sha256::digest(encoded)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }
}
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Defaults {
    profile: Option<String>,
    mode: WorkMode,
    permissions: PermissionMode,
    output: Output,
}
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Review {
    pub profile: Option<String>,
    /// Omission inherits the actually selected review profile's target.
    pub max_output_tokens: Option<u32>,
}
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Commands {
    pub inherit_env: BTreeSet<String>,
}

/// All B-15 limits; zero is rejected instead of disabling a limit.
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub max_model_requests: usize,
    pub max_tool_calls: usize,
    pub max_background_running: usize,
    pub max_background_jobs: usize,
    pub active_run_timeout_seconds: u64,
    pub model_connect_timeout_seconds: u64,
    pub model_idle_timeout_seconds: u64,
    pub model_timeout_seconds: u64,
    pub command_timeout_seconds: u64,
    pub max_command_timeout_seconds: u64,
    pub read_return_max_bytes: usize,
    pub read_file_max_bytes: usize,
    pub write_max_bytes: usize,
    pub command_stdout_max_bytes: usize,
    pub command_stderr_max_bytes: usize,
    pub search_max_results: usize,
    pub search_return_max_bytes: usize,
    pub list_max_entries: usize,
    pub list_return_max_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_model_requests: 64,
            max_tool_calls: 256,
            max_background_running: 4,
            max_background_jobs: 256,
            active_run_timeout_seconds: 1800,
            model_connect_timeout_seconds: 300,
            model_idle_timeout_seconds: 900,
            model_timeout_seconds: 0,
            command_timeout_seconds: 120,
            max_command_timeout_seconds: 600,
            read_return_max_bytes: 262144,
            read_file_max_bytes: 16777216,
            write_max_bytes: 1048576,
            command_stdout_max_bytes: 65536,
            command_stderr_max_bytes: 65536,
            search_max_results: 200,
            search_return_max_bytes: 131072,
            list_max_entries: 1000,
            list_return_max_bytes: 131072,
        }
    }
}
impl Limits {
    fn validate(&self) -> Result<(), BoundaryError> {
        if [
            self.max_model_requests,
            self.max_tool_calls,
            self.max_background_running,
            self.max_background_jobs,
            self.read_return_max_bytes,
            self.read_file_max_bytes,
            self.write_max_bytes,
            self.command_stdout_max_bytes,
            self.command_stderr_max_bytes,
            self.search_max_results,
            self.search_return_max_bytes,
            self.list_max_entries,
            self.list_return_max_bytes,
        ]
        .contains(&0)
            || [
                self.active_run_timeout_seconds,
                self.model_connect_timeout_seconds,
                self.model_idle_timeout_seconds,
                self.command_timeout_seconds,
                self.max_command_timeout_seconds,
            ]
            .contains(&0)
            || self.command_timeout_seconds > self.max_command_timeout_seconds
        {
            return Err(invalid(
                "limits and command timeouts must be positive, with the command timeout not exceeding its maximum; model_timeout_seconds may be zero",
            ));
        }
        Ok(())
    }
}
/// Private host-owned output retention. Existing command stream caps still apply.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OutputCaptureSettings {
    pub enabled: bool,
    pub limits: crate::output_store::OutputLimits,
}
impl Default for OutputCaptureSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            limits: crate::output_store::OutputLimits::default(),
        }
    }
}
/// Context policy is selected at launch and never restored as historical authority.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContextSettings {
    pub auto_compact: bool,
    pub trigger_percent: u16,
    /// Optional exact input-token trigger; `None` uses `trigger_percent`.
    pub trigger_tokens: Option<u64>,
    pub target_percent: u16,
    pub extra_safety_tokens: u64,
    /// Omission inherits the execution profile's resolved request target.
    pub summary_max_output_tokens: Option<u32>,
    pub max_compaction_calls: usize,
    pub compaction_timeout_seconds: u64,
}
impl Default for ContextSettings {
    fn default() -> Self {
        Self {
            auto_compact: true,
            trigger_percent: 80,
            trigger_tokens: None,
            target_percent: 55,
            extra_safety_tokens: 0,
            summary_max_output_tokens: None,
            max_compaction_calls: 32,
            compaction_timeout_seconds: 600,
        }
    }
}
impl ContextSettings {
    fn validate(&self) -> Result<(), BoundaryError> {
        if self.target_percent == 0
            || self.target_percent >= self.trigger_percent
            || self.trigger_percent > 100
            || self.trigger_tokens == Some(0)
            || self
                .summary_max_output_tokens
                .is_some_and(|tokens| tokens == 0 || tokens > MAX_OUTPUT_TOKENS)
            || self.max_compaction_calls == 0
            || self.max_compaction_calls > 64
            || self.compaction_timeout_seconds == 0
            || self.compaction_timeout_seconds > 3600
        {
            return Err(invalid(
                "Context thresholds or compaction limits are invalid",
            ));
        }
        Ok(())
    }
    pub fn budget(&self, profile: &Profile) -> crate::context_builder::ContextBudget {
        crate::context_builder::ContextBudget {
            window_tokens: profile.context_window_tokens,
            output_reserve: u64::from(profile.max_output_tokens),
            safety_margin: profile
                .context_window_tokens
                .div_ceil(10)
                .saturating_add(1)
                .saturating_add(self.extra_safety_tokens),
            trigger_per_mille: self.trigger_percent * 10,
            trigger_tokens: self.trigger_tokens,
            target_per_mille: self.target_percent * 10,
        }
    }
}
/// Managed global memory is independent from explicitly supplied context files.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MemorySettings {
    pub read: bool,
    pub inject: bool,
    pub write: bool,
    pub root: Option<PathBuf>,
    /// Default time-to-live for facts the model writes without an explicit
    /// `expires_in_seconds`. `None` keeps new facts permanent by default.
    pub default_fact_ttl_seconds: Option<u64>,
}
impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            read: true,
            inject: true,
            write: true,
            root: None,
            default_fact_ttl_seconds: None,
        }
    }
}
/// Persistent cross-run task queue (`F-08`). Disabled unless `enabled = true`:
/// submit/list/pause/cancel/explicit-resume for durable tasks that survive a
/// restart. Unknown side-effects are never auto-replayed.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct TaskQueueSettings {
    pub enabled: bool,
    /// Reserved for future throttling (D-093): parsed and retained but never
    /// read in this version, so setting it has no effect.
    pub max_tasks: Option<usize>,
    /// Reserved for future throttling (D-093): parsed and retained but never
    /// read in this version; a single worker drives one task at a time.
    pub max_running: Option<usize>,
}
/// Opt-in automatic checkpoint capture (`F-05`). Disabled unless
/// `auto_capture = true`: before a mutating file tool (`write_file`,
/// `edit_file`, `apply_patch`) runs, the exact paths it is about to touch are
/// captured into a checkpoint bound to the current session and run. Capture
/// failures never block the tool call and are surfaced as warnings only.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct CheckpointSettings {
    pub auto_capture: bool,
}
/// Opt-in Goal orchestration toggles (`F-20`, `D-111`). `auto_chain` stays
/// `false` unless explicitly enabled: when a Goal is started with `--auto` the
/// chain only auto-advances to the next pending step while every guard holds.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct GoalSettings {
    /// Persisted opt-in: after an explicitly authorized `start --auto`, keep
    /// scheduling the next pending step's Run + verifier when the step passes,
    /// `confirmed_verifiers_digest` is unchanged, budget remains and no
    /// `waiting_unknown` side-effect is pending. Conservative stops stay
    /// absolute — unknown, cancel, timeout or an unconfirmed verifier each stop
    /// the chain; nothing is auto-replayed.
    pub auto_chain: bool,
}
/// Helper daemon transport selection (`F-13` D-113). `listen` accepts
/// `unix[:<path>]` (default fingerprint socket) or `tcp:<host>:<port>`
/// restricted to loopback addresses for SSH-forwarded remote access;
/// endpoint syntax is enforced by `soyo-ipc` when the endpoint resolves.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct HelperSettings {
    pub listen: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema_version: u32,
    #[serde(default)]
    defaults: Defaults,
    #[serde(default)]
    profiles: BTreeMap<String, Profile>,
    #[serde(default)]
    review: Review,
    #[serde(default)]
    permissions: PermissionConfig,
    #[serde(default)]
    commands: Commands,
    #[serde(default)]
    limits: Limits,
    #[serde(default)]
    sandbox: SandboxSettings,
    #[serde(default)]
    mcp: McpSettings,
    #[serde(default)]
    output_capture: OutputCaptureSettings,
    #[serde(default)]
    context: ContextSettings,
    #[serde(default)]
    memory: MemorySettings,
    #[serde(default)]
    plugins: PluginSettings,
    #[serde(default)]
    hooks: HookSettings,
    #[serde(default)]
    web: crate::web::WebSettings,
    #[serde(default)]
    browser: crate::browser::BrowserSettings,
    #[serde(default)]
    js_repl: crate::js_repl::JsReplSettings,
    #[serde(default)]
    subagents: crate::subagent::SubagentSettings,
    #[serde(default)]
    routing: RoutingSettings,
    #[serde(default)]
    code_intel: CodeIntelSettings,
    #[serde(default)]
    tasks: TaskQueueSettings,
    #[serde(default)]
    file_text: FileTextSettings,
    #[serde(default)]
    checkpoint: CheckpointSettings,
    #[serde(default)]
    credentials: crate::credentials::settings::CredentialSettings,
    #[serde(default)]
    helper: HelperSettings,
    #[serde(default)]
    goal: GoalSettings,
    #[serde(default)]
    remote: RemoteSettings,
}
/// Effective settings; no model is implicitly selected. Secret values stay in Environment.
#[derive(Clone)]
pub struct Config {
    pub config_path: PathBuf,
    pub cwd: PathBuf,
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub profile: Option<String>,
    pub mode: WorkMode,
    pub permissions_mode: PermissionMode,
    pub output: Output,
    pub profiles: BTreeMap<String, Profile>,
    pub review: Review,
    pub permissions: PermissionConfig,
    pub commands: Commands,
    pub limits: Limits,
    pub sandbox: SandboxSettings,
    pub mcp: McpSettings,
    pub output_capture: OutputCaptureSettings,
    pub context: ContextSettings,
    pub memory: MemorySettings,
    pub plugins: PluginSettings,
    /// Opt-in host-configured lifecycle automation hooks (`F-04`); `enabled` defaults to `false`.
    pub hooks: HookSettings,
    pub web: crate::web::WebSettings,
    pub browser: crate::browser::BrowserSettings,
    /// Opt-in experimental JS REPL (`F-21`); `enabled` defaults to `false`.
    pub js_repl: crate::js_repl::JsReplSettings,
    /// Opt-in controlled parent-child subagents (`F-09`); `enabled` defaults to `false`.
    pub subagents: crate::subagent::SubagentSettings,
    /// Opt-in multi-profile model routing and bounded failover (`F-16`); `enabled` defaults to `false`.
    pub routing: RoutingSettings,
    /// Opt-in project indexing and sandboxed LSP code intelligence (`F-17`); `enabled` defaults to `false`.
    pub code_intel: CodeIntelSettings,
    /// Opt-in persistent cross-run task queue (`F-08`); `enabled` defaults to `false`.
    pub tasks: TaskQueueSettings,
    /// Opt-in File-artifact text extraction (`F-11`); `enabled` defaults to `false`.
    pub file_text: FileTextSettings,
    /// Opt-in automatic pre-write checkpoint capture (`F-05`); `auto_capture` defaults to `false`.
    pub checkpoint: CheckpointSettings,
    /// Credential backend selection + host-authored scoped grants (`F-18`).
    /// Defaults to the private `file` backend with no grants — zero drift.
    pub credentials: crate::credentials::settings::CredentialSettings,
    /// Helper daemon transport selection (`F-13` D-113); `listen` defaults to
    /// the fingerprint Unix socket.
    pub helper: HelperSettings,
    /// Goal orchestration toggles (`F-20`, `D-111`); `auto_chain` defaults to `false`.
    pub goal: GoalSettings,
    /// Opt-in authenticated HTTP(S) helper access (`F-13` D-113 path (b));
    /// disabled by default, plus the client-side dial settings.
    pub remote: RemoteSettings,
    env: Environment,
}
impl Config {
    /// Helper-private setup secrets overlay path (`<state_dir>/secrets/env`).
    pub fn secrets_env_path(&self) -> PathBuf {
        self.state_dir.join("secrets").join("env")
    }
    /// Captured HOME used for user-level discovery and default storage roots.
    pub fn home(&self) -> Option<PathBuf> {
        self.env.path("HOME")
    }
    pub fn memory_root(&self) -> Result<PathBuf, BoundaryError> {
        let root = match &self.memory.root {
            Some(root) => root.clone(),
            None => {
                let home = self
                    .home()
                    .ok_or_else(|| invalid("HOME is required for the default memory root"))?;
                let has_memory =
                    |dir: &Path| dir.join("MEMORY.md").exists() || dir.join("memory").is_dir();
                let new = home.join(".soyo");
                if has_memory(&new) {
                    new
                } else {
                    let legacy = home.join(".saya");
                    if has_memory(&legacy) { legacy } else { new }
                }
            }
        };
        if !root.is_absolute() {
            return Err(invalid("Memory root must be absolute"));
        }
        Ok(root)
    }
    /// Captured launch environment used by process and transport adapters.
    pub fn environment(&self) -> &Environment {
        &self.env
    }
    /// Access a validated credential or header environment reference; do not log its return value.
    pub fn secret(&self, name: &str) -> Result<&str, BoundaryError> {
        self.env.reference(name)
    }
    pub fn secret_env_names(&self) -> BTreeSet<String> {
        let mut names: BTreeSet<String> = self
            .profiles
            .values()
            .flat_map(|p| p.api_key_env.iter().chain(p.headers_env.values()))
            .cloned()
            .collect();
        for server in self.mcp.servers.values().filter(|server| server.enabled) {
            match &server.transport {
                McpTransportSettings::Stdio(settings) => {
                    names.extend(settings.env.values().cloned())
                }
                McpTransportSettings::Http(settings) => names.extend(
                    settings
                        .bearer_env
                        .iter()
                        .chain(settings.headers_env.values())
                        .cloned(),
                ),
            }
        }
        if self.plugins.enabled {
            for slot in self.plugins.bindings.slots.values() {
                use crate::plugin_runtime::CredentialSlotBinding;
                let reference = match slot {
                    CredentialSlotBinding::Environment { reference, .. }
                    | CredentialSlotBinding::HttpBearer { reference, .. }
                    | CredentialSlotBinding::HttpHeader { reference, .. } => Some(reference),
                    CredentialSlotBinding::HttpCredential { .. } => None,
                };
                if let Some(reference) = reference
                    && self.env.value(reference).ok().flatten().is_some()
                {
                    names.insert(reference.clone());
                }
            }
        }
        names
    }
}
fn default_dir(env: &Environment, xdg: &str, fallback: &str) -> Result<PathBuf, BoundaryError> {
    if let Some(base) = env.path(xdg).filter(|p| p.is_absolute()) {
        return Ok(legacy_dir_fallback(base.join("soyo"), base.join("soyo")));
    }
    let home = env
        .path("HOME")
        .filter(|p| p.is_absolute())
        .ok_or_else(|| invalid("HOME must be an absolute path when an XDG directory is not set"))?;
    Ok(legacy_dir_fallback(
        home.join(fallback).join("soyo"),
        home.join(fallback).join("soyo"),
    ))
}
/// Prefer the `soyo` data directory; fall back to the pre-rename `saya`
/// directory when only the legacy path exists.
fn legacy_dir_fallback(new: PathBuf, legacy: PathBuf) -> PathBuf {
    if new.is_dir() {
        new
    } else if legacy.is_dir() {
        legacy
    } else {
        new
    }
}
/// Resolved configuration and XDG runtime paths for helper identity and storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeDirs {
    pub config_path: PathBuf,
    pub data_dir: PathBuf,
    pub state_dir: PathBuf,
}

/// Canonicalize the deepest existing ancestor of `path` and append remaining
/// components so symlinked roots (e.g. `/tmp` vs `/private/tmp`) resolve
/// identically even before target files exist on disk.
pub fn canonicalize_deepest(path: &Path) -> PathBuf {
    let mut suffix = Vec::new();
    let mut cursor = path;
    loop {
        if cursor.exists()
            && let Ok(canon) = std::fs::canonicalize(cursor)
        {
            let mut out = canon;
            for part in suffix.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = cursor.file_name() else {
            return path.to_path_buf();
        };
        suffix.push(name.to_os_string());
        let Some(parent) = cursor.parent() else {
            return path.to_path_buf();
        };
        cursor = parent;
    }
}

/// Resolve `(config_path, data_dir, state_dir)` with the exact same precedence as
/// [`load`], without requiring `config.toml` or directories to exist on disk.
pub fn resolve_runtime_dirs(
    overrides: &Overrides,
    env: &Environment,
    process_cwd: &Path,
) -> Result<RuntimeDirs, BoundaryError> {
    let config = launch_path(config_path(overrides, env)?, process_cwd)?;
    let data_dir = launch_path(
        match overrides
            .data_dir
            .clone()
            .or_else(|| env.path("SOYO_DATA_DIR"))
        {
            Some(p) => p,
            None => default_dir(env, "XDG_DATA_HOME", ".local/share")?,
        },
        process_cwd,
    )?;
    let state_dir = launch_path(
        default_dir(env, "XDG_STATE_HOME", ".local/state")?,
        process_cwd,
    )?;
    Ok(RuntimeDirs {
        config_path: config,
        data_dir,
        state_dir,
    })
}

/// Select the sole configuration path without loading or creating it.
pub fn config_path(overrides: &Overrides, env: &Environment) -> Result<PathBuf, BoundaryError> {
    if let Some(path) = overrides.config.clone().or_else(|| env.path("SOYO_CONFIG")) {
        return Ok(path);
    }
    Ok(default_dir(env, "XDG_CONFIG_HOME", ".config")?.join("config.toml"))
}
fn parse_env<T: for<'de> Deserialize<'de>>(
    env: &Environment,
    name: &str,
) -> Result<Option<T>, BoundaryError> {
    env.value(name)?
        .map(|v| {
            T::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(v))
                .map_err(|_| invalid("invalid environment setting"))
        })
        .transpose()
}
fn validate_profile(p: &Profile, env: &Environment) -> Result<(), BoundaryError> {
    if p.model.trim().is_empty()
        || p.context_window_tokens == 0
        || p.max_output_tokens == 0
        || p.max_output_tokens > MAX_OUTPUT_TOKENS
    {
        return Err(invalid("profile model and token limits are required"));
    }
    if p.pricing.as_ref().is_some_and(|pricing| {
        pricing.currency.len() != 3
            || !pricing
                .currency
                .bytes()
                .all(|byte| byte.is_ascii_uppercase())
    }) {
        return Err(invalid(
            "pricing currency must be a three-letter uppercase code",
        ));
    }
    let url = Url::parse(&p.base_url).map_err(|_| invalid("invalid API base URL"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid(
            "API base URL cannot contain credentials, query or fragment",
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| invalid("API base URL requires a host"))?;
    let local = host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(['[', ']'])
            .parse::<IpAddr>()
            .is_ok_and(|v| v.is_loopback());
    if url.scheme() != "https" && !(url.scheme() == "http" && (local || p.allow_remote_http)) {
        return Err(invalid(
            "API base URL requires HTTPS or explicit remote HTTP opt-in",
        ));
    }
    if p.api_key_env.is_some() && p.api_key_ref.is_some() {
        return Err(invalid(
            "api_key_env and api_key_ref are mutually exclusive",
        ));
    }
    if let Some(reference) = &p.api_key_ref {
        reference
            .parse::<crate::credentials::CredentialRef>()
            .map_err(|_| invalid("api_key_ref is not a valid credential reference"))?;
    }
    match (p.auth, &p.api_key_env, &p.api_key_ref) {
        (Auth::None, None, None) => {}
        (Auth::None, _, _) | (_, None, None) => {
            return Err(invalid(
                "authentication and API key reference are inconsistent",
            ));
        }
        (_, Some(name), None) => {
            HeaderValue::from_str(env.reference(name)?)
                .map_err(|_| invalid("invalid authentication value"))?;
        }
        (_, None, Some(_)) => {
            // api_key_ref resolves through the credential store at runtime;
            // existence/scope/revocation are checked at resolve time, not here.
        }
        (_, Some(_), Some(_)) => unreachable!(),
    }
    if p.anthropic_official_provider && p.protocol != Protocol::AnthropicMessages {
        return Err(invalid(
            "anthropic_official_provider requires anthropic-messages protocol",
        ));
    }
    if p.openai_official_provider && p.protocol != Protocol::Responses {
        return Err(invalid(
            "openai_official_provider requires responses protocol",
        ));
    }
    if p.protocol == Protocol::AnthropicMessages
        && !matches!(p.api_version.as_str(), "2026-10-21" | "2023-06-01")
    {
        return Err(invalid("unsupported Anthropic API version"));
    }
    if p.anthropic_official_provider && p.api_version != "2026-10-21" {
        return Err(invalid(
            "anthropic_official_provider requires api_version 2026-10-21",
        ));
    }
    let mut names = BTreeSet::new();
    for (name, reference) in &p.headers_env {
        let header = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| invalid("invalid HTTP header name"))?;
        if matches!(
            header.as_str(),
            "authorization"
                | "x-api-key"
                | "anthropic-version"
                | "anthropic-beta"
                | "host"
                | "content-length"
                | "transfer-encoding"
                | "connection"
                | "proxy-authorization"
                | "content-type"
                | "accept"
                | "cookie"
                | "set-cookie"
        ) || !names.insert(header.as_str().to_owned())
        {
            return Err(invalid("reserved or duplicate HTTP header"));
        }
        HeaderValue::from_str(env.reference(reference)?)
            .map_err(|_| invalid("invalid HTTP header value"))?;
    }
    Ok(())
}

fn validate_mcp(settings: &McpSettings, env: &Environment) -> Result<(), BoundaryError> {
    settings
        .validate()
        .map_err(|_| invalid("MCP server configuration is invalid"))?;
    for server in settings.servers.values().filter(|server| server.enabled) {
        match &server.transport {
            McpTransportSettings::Stdio(settings) => {
                for reference in settings.env.values() {
                    if env.reference(reference)?.contains('\0') {
                        return Err(invalid(
                            "MCP environment reference contains an invalid value",
                        ));
                    }
                }
            }
            McpTransportSettings::Http(settings) => {
                for reference in settings
                    .bearer_env
                    .iter()
                    .chain(settings.headers_env.values())
                {
                    HeaderValue::from_str(env.reference(reference)?).map_err(|_| {
                        invalid("MCP authentication reference contains an invalid value")
                    })?;
                }
            }
        }
    }
    Ok(())
}
/// Load exactly one configuration file and validate every configured profile.
/// `process_cwd` anchors relative launch paths; the function has no side effects.
pub fn load(
    overrides: Overrides,
    env: Environment,
    process_cwd: &Path,
) -> Result<Config, BoundaryError> {
    let selected_path = process_cwd.join(config_path(&overrides, &env)?);
    let text = std::fs::read_to_string(&selected_path)
        .map_err(|_| invalid("cannot read selected configuration file"))?;
    let path = launch_path(selected_path, process_cwd)?;
    // Do not print parse errors: TOML diagnostics may contain credential-like source text.
    let doc: Document = toml::from_str(&text)
        .map_err(|_| invalid("invalid configuration syntax, type, enum or unknown key"))?;
    if doc.schema_version != 1 {
        return Err(invalid("unsupported configuration schema version"));
    }
    doc.limits.validate()?;
    doc.sandbox.validate()?;
    validate_mcp(&doc.mcp, &env)?;
    doc.output_capture.limits.validate()?;
    doc.context.validate()?;
    doc.plugins.validate()?;
    doc.hooks.validate(&env)?;
    doc.web
        .validate()
        .map_err(|_| invalid("web settings are invalid"))?;
    doc.browser
        .validate()
        .map_err(|_| invalid("browser settings are invalid"))?;
    doc.subagents.validate()?;
    doc.code_intel.validate(&env)?;
    doc.file_text.validate()?;
    doc.credentials.validate()?;
    doc.remote.validate()?;
    if doc
        .memory
        .default_fact_ttl_seconds
        .is_some_and(|seconds| seconds == 0 || seconds > 5 * 365 * 24 * 3600)
    {
        return Err(invalid("memory default_fact_ttl_seconds is out of range"));
    }
    if doc
        .review
        .max_output_tokens
        .is_some_and(|tokens| tokens == 0 || tokens > MAX_OUTPUT_TOKENS)
    {
        return Err(invalid("review output limit must be positive"));
    }
    for (name, p) in &doc.profiles {
        if name.trim().is_empty() {
            return Err(invalid("profile name cannot be empty"));
        }
        p.capabilities.validate()?;
        validate_profile(p, &env)?;
    }
    doc.routing.validate(&doc.profiles)?;
    if doc
        .review
        .profile
        .as_ref()
        .is_some_and(|p| !doc.profiles.contains_key(p))
    {
        return Err(invalid("review profile does not exist"));
    }
    if doc
        .defaults
        .profile
        .as_ref()
        .is_some_and(|p| !doc.profiles.contains_key(p))
    {
        return Err(invalid("default profile does not exist"));
    }
    if doc.commands.inherit_env.iter().any(|n| !valid_env_name(n)) {
        return Err(invalid("invalid inherited environment name"));
    }
    let profile = match overrides.profile {
        Some(p) => Some(p),
        None => env
            .value("SOYO_PROFILE")?
            .map(str::to_owned)
            .or(doc.defaults.profile),
    };
    if profile
        .as_ref()
        .is_some_and(|p| !doc.profiles.contains_key(p))
    {
        return Err(invalid("selected profile does not exist"));
    }
    let mode = match overrides.mode {
        Some(v) => v,
        None => parse_env(&env, "SOYO_MODE")?.unwrap_or(doc.defaults.mode),
    };
    let permissions_mode = match overrides.permissions {
        Some(v) => v,
        None => parse_env(&env, "SOYO_PERMISSIONS")?.unwrap_or(doc.defaults.permissions),
    };
    let cwd = overrides
        .cwd
        .or_else(|| env.path("SOYO_CWD"))
        .map(|path| process_cwd.join(path))
        .unwrap_or_else(|| process_cwd.to_path_buf());
    // Validate paths and rule semantics before execution, but do not expose
    // path, glob, or operating system diagnostics that might contain secrets.
    Policy::new(&cwd, doc.permissions.clone())
        .map_err(|_| invalid("invalid workspace, permission roots or permission rules"))?;
    let cwd = launch_path(cwd, process_cwd)?;
    let data_dir = launch_path(
        match overrides.data_dir.or_else(|| env.path("SOYO_DATA_DIR")) {
            Some(p) => p,
            None => default_dir(&env, "XDG_DATA_HOME", ".local/share")?,
        },
        process_cwd,
    )?;
    let state_dir = launch_path(
        default_dir(&env, "XDG_STATE_HOME", ".local/state")?,
        process_cwd,
    )?;
    let cache_dir = launch_path(default_dir(&env, "XDG_CACHE_HOME", ".cache")?, process_cwd)?;
    Ok(Config {
        config_path: path,
        cwd,
        data_dir,
        state_dir,
        cache_dir,
        profile,
        mode,
        permissions_mode,
        output: overrides.output.unwrap_or(doc.defaults.output),
        profiles: doc.profiles,
        review: doc.review,
        permissions: doc.permissions,
        commands: doc.commands,
        limits: doc.limits,
        sandbox: doc.sandbox,
        mcp: doc.mcp,
        output_capture: doc.output_capture,
        context: doc.context,
        memory: doc.memory,
        tasks: doc.tasks,
        plugins: doc.plugins,
        hooks: doc.hooks,
        web: doc.web,
        browser: doc.browser,
        js_repl: doc.js_repl,
        subagents: doc.subagents,
        routing: doc.routing,
        code_intel: doc.code_intel,
        file_text: doc.file_text,
        checkpoint: doc.checkpoint,
        credentials: doc.credentials,
        helper: doc.helper,
        goal: doc.goal,
        remote: doc.remote,
        env,
    })
}

/// Read `[helper].listen` from a configuration file without full validation.
/// Returns `None` when the file is missing, unreadable, unparseable, or the
/// key is absent — callers fall back to the default Unix socket, and a broken
/// configuration still surfaces through the normal load path elsewhere.
pub fn helper_listen_override(config_path: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct HelperOnly {
        helper: Option<HelperSection>,
    }
    #[derive(Deserialize)]
    struct HelperSection {
        listen: Option<String>,
    }
    let text = std::fs::read_to_string(config_path).ok()?;
    let doc: HelperOnly = toml::from_str(&text).ok()?;
    doc.helper.and_then(|section| section.listen)
}

#[cfg(test)]
mod helper_listen_tests {
    use super::helper_listen_override;

    #[test]
    fn reads_helper_listen_override_leniently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "schema_version = 1\n[helper]\nlisten = \"tcp:127.0.0.1:7100\"\n",
        )
        .unwrap();
        assert_eq!(
            helper_listen_override(&path).as_deref(),
            Some("tcp:127.0.0.1:7100")
        );
        // No `[helper]` key and a missing file both fall back to the default.
        std::fs::write(&path, "schema_version = 1\n").unwrap();
        assert_eq!(helper_listen_override(&path), None);
        assert_eq!(
            helper_listen_override(&dir.path().join("missing.toml")),
            None
        );
    }
}
