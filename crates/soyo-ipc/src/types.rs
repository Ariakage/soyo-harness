//! Specta-typed IPC data transfer objects shared by interactive clients.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use soyo_core::{
    contract::{
        ApprovalSource, BoundaryError, ErrorInfo, ModelProtocol, ModelPurpose, PermissionMode,
        ReviewSource, RunResult, RunStatus, ToolResult, Usage, WorkMode,
    },
    tools::todo::{TodoItem, TodoStatus},
};
use specta::Type;
use specta_typescript::{Number, Unknown};
use std::collections::BTreeMap;

use crate::redaction;

fn is_false(value: &bool) -> bool {
    !*value
}

/// Structured IPC error returned to the frontend; sensitive values are redacted.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct DesktopError {
    pub code: String,
    pub message: String,
    /// Marks runtime boundary errors (`Err(BoundaryError)`) distinct from
    /// non-zero `Ok(RunResult)` endings (such as `needs_confirmation` or
    /// `cancelled`) so CLI clients preserve exit codes and reporting semantics.
    #[serde(default, skip_serializing_if = "is_false")]
    #[specta(skip)]
    pub boundary_error: bool,
    /// Redacted observed tool result carried across persistence boundary errors
    /// for interactive CLI/TUI error reporting without expanding TS bindings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(skip)]
    pub observed_result: Option<Box<ToolResult>>,
}

impl DesktopError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            boundary_error: false,
            observed_result: None,
        }
    }

    pub fn from_boundary(error: &BoundaryError, secrets: &[String]) -> Self {
        let observed_result = error.2.as_ref().map(|result| {
            let cleaned = result.model_view();
            let serialized = serde_json::to_value(&cleaned).unwrap_or(Value::Null);
            let redacted = redaction::redact_value(&serialized, secrets);
            let safe_result =
                serde_json::from_value::<ToolResult>(redacted).unwrap_or_else(|_| ToolResult {
                    ok: cleaned.ok,
                    data: Some(Value::String("sensitive details withheld".into())),
                    error: None,
                    truncated: cleaned.truncated,
                    media_refs: Vec::new(),
                });
            Box::new(safe_result)
        });
        Self {
            code: error.code().to_owned(),
            message: redaction::redact_str(error.message(), secrets),
            boundary_error: true,
            observed_result,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum WorkModeDto {
    Plan,
    Build,
    Code,
    Work,
}

impl From<WorkMode> for WorkModeDto {
    fn from(value: WorkMode) -> Self {
        match value {
            WorkMode::Plan => Self::Plan,
            WorkMode::Build => Self::Build,
            WorkMode::Code => Self::Code,
            WorkMode::Work => Self::Work,
        }
    }
}

impl From<WorkModeDto> for WorkMode {
    fn from(value: WorkModeDto) -> Self {
        match value {
            WorkModeDto::Plan => Self::Plan,
            WorkModeDto::Build => Self::Build,
            WorkModeDto::Code => Self::Code,
            WorkModeDto::Work => Self::Work,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PermissionModeDto {
    Auto,
    Bypass,
    Manual,
}

impl From<PermissionMode> for PermissionModeDto {
    fn from(value: PermissionMode) -> Self {
        match value {
            PermissionMode::Auto => Self::Auto,
            PermissionMode::Bypass => Self::Bypass,
            PermissionMode::Manual => Self::Manual,
        }
    }
}

impl From<PermissionModeDto> for PermissionMode {
    fn from(value: PermissionModeDto) -> Self {
        match value {
            PermissionModeDto::Auto => Self::Auto,
            PermissionModeDto::Bypass => Self::Bypass,
            PermissionModeDto::Manual => Self::Manual,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ModelPurposeDto {
    Execution,
    Review,
    Compaction,
}

impl From<ModelPurpose> for ModelPurposeDto {
    fn from(value: ModelPurpose) -> Self {
        match value {
            ModelPurpose::Execution => Self::Execution,
            ModelPurpose::Review => Self::Review,
            ModelPurpose::Compaction => Self::Compaction,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ModelProtocolDto {
    ChatCompletions,
    Responses,
    AnthropicMessages,
}

impl From<ModelProtocol> for ModelProtocolDto {
    fn from(value: ModelProtocol) -> Self {
        match value {
            ModelProtocol::ChatCompletions => Self::ChatCompletions,
            ModelProtocol::Responses => Self::Responses,
            ModelProtocol::AnthropicMessages => Self::AnthropicMessages,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum RunStatusDto {
    Completed,
    Failed,
    NeedsConfirmation,
    NeedsInput,
    LimitReached,
    Cancelled,
}

impl From<RunStatus> for RunStatusDto {
    fn from(value: RunStatus) -> Self {
        match value {
            RunStatus::Completed => Self::Completed,
            RunStatus::Failed => Self::Failed,
            RunStatus::NeedsConfirmation => Self::NeedsConfirmation,
            RunStatus::NeedsInput => Self::NeedsInput,
            RunStatus::LimitReached => Self::LimitReached,
            RunStatus::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatusDto {
    Pending,
    InProgress,
    Completed,
}

impl From<TodoStatus> for TodoStatusDto {
    fn from(value: TodoStatus) -> Self {
        match value {
            TodoStatus::Pending => Self::Pending,
            TodoStatus::InProgress => Self::InProgress,
            TodoStatus::Completed => Self::Completed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TodoItemDto {
    pub id: String,
    pub content: String,
    pub status: TodoStatusDto,
}

impl TodoItemDto {
    pub fn from_redacted(item: TodoItem, secrets: &[String]) -> Self {
        Self {
            id: redaction::redact_str(&item.id, secrets),
            content: redaction::redact_str(&item.content, secrets),
            status: item.status.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ErrorInfoDto {
    pub code: String,
    pub message: String,
}

impl ErrorInfoDto {
    pub fn from_redacted(info: &ErrorInfo, secrets: &[String]) -> Self {
        Self {
            code: info.code.clone(),
            message: redaction::redact_str(&info.message, secrets),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct UsageDto {
    #[specta(type = Option<Number>)]
    pub input_tokens: Option<u64>,
    #[specta(type = Option<Number>)]
    pub output_tokens: Option<u64>,
    #[specta(type = Option<Number>)]
    pub cached_input_tokens: Option<u64>,
    pub estimated: bool,
}

impl From<Usage> for UsageDto {
    fn from(value: Usage) -> Self {
        Self {
            input_tokens: value.input_tokens,
            output_tokens: value.output_tokens,
            cached_input_tokens: value.cached_input_tokens,
            estimated: value.estimated,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ContextEntryDto {
    pub label: String,
    #[specta(type = Number)]
    pub tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ThinkingSnapshotDto {
    pub request_id: String,
    pub text: String,
    pub active: bool,
    pub truncated: bool,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ToolResultDto {
    pub ok: bool,
    #[specta(type = Option<Unknown>)]
    pub data: Option<Value>,
    pub error: Option<ErrorInfoDto>,
    pub truncated: bool,
    pub summary: Option<String>,
    pub formatted: String,
    pub media_refs: Vec<String>,
}

impl ToolResultDto {
    pub fn from_redacted(
        name: &str,
        args: Option<&Value>,
        result: &ToolResult,
        elapsed_ms: Option<u64>,
        secrets: &[String],
    ) -> Self {
        let elapsed = elapsed_ms.map(std::time::Duration::from_millis);
        let formatted_raw = match args {
            Some(args) => crate::tool_format::call_and_result(name, args, result, elapsed),
            None => crate::tool_format::result(result),
        };
        let summary_raw = crate::tool_format::summarize_call(name, args, Some(result), elapsed);
        Self {
            ok: result.ok,
            data: result
                .data
                .as_ref()
                .map(|val| redaction::redact_value(val, secrets)),
            error: result
                .error
                .as_ref()
                .map(|err| ErrorInfoDto::from_redacted(err, secrets)),
            truncated: result.truncated,
            summary: summary_raw.map(|text| redaction::redact_str(&text, secrets)),
            formatted: redaction::redact_str(&formatted_raw, secrets),
            media_refs: result
                .media_refs
                .iter()
                .map(|r| redaction::redact_str(r, secrets))
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct RunResultDto {
    pub schema_version: u8,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub status: RunStatusDto,
    pub stop_reason: Option<String>,
    pub text: Option<String>,
    pub error: Option<ErrorInfoDto>,
    pub usage: Option<UsageDto>,
}

impl RunResultDto {
    pub fn from_redacted(result: &RunResult, secrets: &[String]) -> Self {
        Self {
            schema_version: result.schema_version,
            session_id: result.session_id.map(|id| id.0.to_string()),
            run_id: result.run_id.map(|id| id.0.to_string()),
            status: result.status.into(),
            stop_reason: result
                .stop_reason
                .as_deref()
                .map(|s| redaction::redact_str(s, secrets)),
            text: result
                .text
                .as_deref()
                .map(|s| redaction::redact_str(s, secrets)),
            error: result
                .error
                .as_ref()
                .map(|err| ErrorInfoDto::from_redacted(err, secrets)),
            usage: result.usage.clone().map(Into::into),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ReviewSourceDto {
    Rule,
    Model,
}

impl From<ReviewSource> for ReviewSourceDto {
    fn from(value: ReviewSource) -> Self {
        match value {
            ReviewSource::Rule => Self::Rule,
            ReviewSource::Model => Self::Model,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalSourceDto {
    User,
    Preauthorization,
}

impl From<ApprovalSource> for ApprovalSourceDto {
    fn from(value: ApprovalSource) -> Self {
        match value {
            ApprovalSource::User => Self::User,
            ApprovalSource::Preauthorization => Self::Preauthorization,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "type", content = "data")]
pub enum SchemaEventDto {
    #[serde(rename = "session.created")]
    SessionCreated {
        work_mode: WorkModeDto,
        permissions: PermissionModeDto,
        workspace: String,
        profile: String,
    },
    #[serde(rename = "session.resumed")]
    SessionResumed {
        work_mode: WorkModeDto,
        permissions: PermissionModeDto,
        workspace: String,
        profile: String,
    },
    #[serde(rename = "run.started")]
    RunStarted {
        work_mode: WorkModeDto,
        permissions: PermissionModeDto,
        profile: String,
    },
    #[serde(rename = "mode.change_requested")]
    ModeChangeRequested { from: WorkModeDto, to: WorkModeDto },
    #[serde(rename = "mode.changed")]
    ModeChanged { from: WorkModeDto, to: WorkModeDto },
    #[serde(rename = "model.routed")]
    ModelRouted {
        request_id: String,
        purpose: ModelPurposeDto,
        role: String,
        profile: String,
        model: String,
        protocol: ModelProtocolDto,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fallback_from: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        excluded: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        migration: Option<String>,
    },
    #[serde(rename = "model.started")]
    ModelStarted {
        request_id: String,
        purpose: ModelPurposeDto,
        profile: String,
    },
    #[serde(rename = "model.text_delta")]
    ModelTextDelta { request_id: String, text: String },
    #[serde(rename = "model.finished")]
    ModelFinished {
        request_id: String,
        purpose: ModelPurposeDto,
        ok: bool,
        usage: Option<UsageDto>,
        error: Option<ErrorInfoDto>,
    },
    #[serde(rename = "tool.requested")]
    ToolRequested {
        call_id: String,
        name: String,
        #[specta(type = Unknown)]
        args: Value,
        summary: Option<String>,
        formatted: String,
    },
    #[serde(rename = "permission.reviewed")]
    PermissionReviewed {
        call_id: String,
        decision: String,
        source: ReviewSourceDto,
        reason: String,
    },
    #[serde(rename = "permission.requested")]
    PermissionRequested {
        approval_id: String,
        call_id: String,
        operation_summary: String,
        work_mode: WorkModeDto,
    },
    #[serde(rename = "permission.resolved")]
    PermissionResolved {
        approval_id: String,
        call_id: String,
        decision: String,
        source: ApprovalSourceDto,
    },
    #[serde(rename = "tool.started")]
    ToolStarted { call_id: String, name: String },
    #[serde(rename = "tool.finished")]
    ToolFinished {
        call_id: String,
        name: String,
        result: ToolResultDto,
    },
    #[serde(rename = "input.requested")]
    InputRequested {
        input_id: String,
        question: String,
        options: Vec<String>,
    },
    #[serde(rename = "input.received")]
    InputReceived { input_id: String, answer: String },
    #[serde(rename = "mcp.status")]
    McpStatus { servers: Vec<McpStatusBadgeDto> },
    #[serde(rename = "run.finished")]
    RunFinished(RunResultDto),
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpStatusBadgeDto {
    pub server: String,
    pub transport: String,
    pub state: String,
    pub tools: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SchemaEnvelopeDto {
    pub schema_version: u8,
    pub session_id: String,
    pub run_id: Option<String>,
    #[specta(type = Number)]
    pub seq: u64,
    pub timestamp: String,
    pub payload: SchemaEventDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ApprovalRequestDto {
    pub approval_id: String,
    pub call_id: String,
    pub run_id: String,
    pub tool: String,
    pub operation_summary: String,
    #[specta(type = Unknown)]
    pub arguments: Value,
    pub formatted_call: String,
    pub action: Option<String>,
    pub cwd: String,
    pub work_mode: WorkModeDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct InputRequestDto {
    pub input_id: String,
    pub question: String,
    pub options: Vec<String>,
}

/// Transport-neutral attachment payload returned by `fetch_attachment`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AttachmentPayloadDto {
    pub status: u16,
    pub content_type: String,
    /// Base64-encoded body (attachments can be 32 MiB of binary).
    pub body_b64: String,
}

/// Unified channel message pushed during an active run.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum DesktopStreamEnvelope {
    SchemaEvent(SchemaEnvelopeDto),
    /// Raw schema-v1 event passthrough produced only by `run_prompt`. CLI
    /// consumers print it verbatim for `--output jsonl` parity; desktop
    /// streams never carry it, so it stays out of the generated TS union.
    #[specta(skip)]
    RawSchemaEvent {
        #[specta(type = Unknown)]
        event: Value,
    },
    Thinking(Vec<ThinkingSnapshotDto>),
    Context {
        entries: Vec<ContextEntryDto>,
        skills_count: Option<u32>,
        estimated: bool,
    },
    ModeState {
        current: WorkModeDto,
        pending: Option<WorkModeDto>,
    },
    ApprovalNeeded(ApprovalRequestDto),
    InputNeeded(InputRequestDto),
    RunCompleted {
        status: String,
        summary_line: String,
        todos: Vec<TodoItemDto>,
        error: Option<DesktopError>,
        /// Clarification question carried when `status == "needs_input"`;
        /// mirrors the CLI's session-history lookup for text output.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        needs_input_question: Option<String>,
        /// Whether a compaction request was still pending when the run ended.
        /// Interactive clients (TUI) use it to queue a follow-up compact run.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compaction_pending: Option<bool>,
    },
}

/// Attachment reference sent from the desktop composer.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct AttachmentTokenDto {
    pub token: String,
    pub path: String,
}

/// Parameters for the interactive `submit_prompt` helper method. Extra fields
/// are optional so existing desktop `{prompt, attachments}` requests decode
/// unchanged.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct SubmitPromptParams {
    pub prompt: String,
    #[serde(default)]
    pub attachments: Vec<AttachmentTokenDto>,
    /// Emit `RawSchemaEvent` passthrough alongside the DTO envelopes — the CLI
    /// and TUI consume raw schema-v1 events for full-fidelity rendering.
    #[serde(default)]
    pub raw_events: bool,
    /// Run media capture on the prompt text before appending it (`soyo chat`
    /// parity for pasted media markers).
    #[serde(default)]
    pub capture_media: bool,
    /// Session the prompt must land on. When the helper's prepared session is
    /// empty the helper resumes this id; a different prepared id is rejected
    /// with `session_changed` instead of silently writing to the wrong session.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Require a brand-new session for this prompt. Interactive clients in a
    /// local draft state (no session yet) set this so the helper never falls
    /// back to the connection's previously bound session — without it a draft
    /// first prompt can be steered into a run the user no longer sees. The
    /// steer fast-path is skipped and the bind fallback in session resolution
    /// is bypassed. Internal helper surface; not part of the D-106 SDK freeze.
    #[serde(default)]
    pub create_new: bool,
    /// Personal context for this run only (`soyo chat` passes preferences and
    /// session memory on every prompt). Not persisted.
    #[serde(default)]
    pub personal_context: Option<PersonalContextDto>,
    #[serde(default)]
    pub anthropic_prompt_cache: bool,
    /// Caller environment snapshot for per-run isolation (CLI/TUI only; desktop leaves `None`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(skip)]
    pub env: Option<BTreeMap<String, String>>,
}

/// Live run/session control state for interactive clients (`/status`, mode
/// display, post-run compaction checks).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct RunStateDto {
    pub current: WorkModeDto,
    pub pending: Option<WorkModeDto>,
    pub active_run: bool,
    pub compaction_pending: bool,
    /// Monotonic revision of the helper's mode state; bumped on every
    /// `set_work_mode` so clients can detect changes like `ModeSnapshot::revision`.
    #[specta(type = Number)]
    pub revision: u64,
}

/// Aggregated token usage over a set of runs. Token fields sum only the
/// reported/estimated values — runs that never reported usage contribute
/// zero, and `estimated` is true when any contributor was an estimate.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct UsageTotalsDto {
    #[specta(type = Number)]
    pub input_tokens: u64,
    #[specta(type = Number)]
    pub output_tokens: u64,
    #[specta(type = Number)]
    pub cached_input_tokens: u64,
    #[specta(type = Number)]
    pub runs: u64,
    #[specta(type = Number)]
    pub requests: u64,
    pub estimated: bool,
}

/// Per-purpose totals (`execution`, `review`, `compaction`).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct UsagePurposeDto {
    pub purpose: String,
    pub totals: UsageTotalsDto,
}

/// One UTC day of aggregated usage; `day_start` is the unix timestamp at
/// 00:00 UTC so clients can format the label in the local timezone.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct UsageDayDto {
    #[specta(type = Number)]
    pub day_start: i64,
    #[specta(type = Number)]
    pub input_tokens: u64,
    #[specta(type = Number)]
    pub output_tokens: u64,
    #[specta(type = Number)]
    pub cached_input_tokens: u64,
    pub estimated: bool,
}

/// Cross-session usage report returned by `usage_stats`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct UsageStatsDto {
    pub range_days: u32,
    #[specta(type = Number)]
    pub generated_at: i64,
    pub totals: UsageTotalsDto,
    pub by_purpose: Vec<UsagePurposeDto>,
    pub days: Vec<UsageDayDto>,
}

/// Parameters for `resume_session`; the desktop path only sends
/// `session_id`/`accept_config_change`, the CLI resume command passes the
/// full `ResumeOptions` equivalents.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ResumeSessionDto {
    pub session_id: String,
    #[serde(default)]
    pub accept_config_change: bool,
    #[serde(default)]
    pub cwd_explicit: bool,
    #[serde(default)]
    pub profile_explicit: bool,
    #[serde(default)]
    pub mode_override: Option<WorkModeDto>,
    #[serde(default)]
    pub migrate_history: bool,
}

/// Parameters for `fork_session_at`: create a brand-new session whose
/// history is the exact prefix of `session_id` strictly before `ordinal`
/// (the durable history ordinal of the user message being edited). The
/// source session is never modified and keeps its id, rows and lock file.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ForkSessionAtDto {
    pub session_id: String,
    /// History ordinal of the user message to rewind to; the fork keeps
    /// every item strictly before it.
    pub ordinal: u32,
}

/// Paginated session metadata returned by `list_sessions`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SessionItemDto {
    pub id: String,
    pub workspace: String,
    pub work_mode: WorkModeDto,
    pub profile: String,
    pub title: Option<String>,
    #[specta(type = Number)]
    pub updated_at: i64,
    pub last_status: Option<String>,
    /// Unix timestamp of archiving; absent for active sessions. Archived
    /// sessions stay readable, resumable and restorable — archiving is
    /// reversible metadata, never deletion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(type = Option<Number>)]
    pub archived_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SessionPageDto {
    pub page: u32,
    pub page_size: u32,
    pub items: Vec<SessionItemDto>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum MessageRoleDto {
    User,
    Assistant,
    Thinking,
    Tool,
    System,
    RunSummary,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct RestoredMessageDto {
    pub id: String,
    pub role: MessageRoleDto,
    pub label: String,
    pub text: String,
    pub streaming: bool,
    pub truncated: bool,
    /// Durable history ordinal of this item. Present for restored user
    /// messages only: clients rewind/refork at exactly these turn
    /// boundaries, so other roles stay `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordinal: Option<u32>,
    pub tool_call_id: Option<String>,
    pub tool_name: Option<String>,
    pub tool_summary: Option<String>,
    pub tool_ok: Option<bool>,
    pub media_refs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ProfileOptionDto {
    pub name: String,
    pub model: String,
    pub protocol: String,
    #[specta(type = Number)]
    pub context_window_tokens: u64,
    pub thinking_effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ActiveSessionDto {
    pub id: String,
    pub title: String,
    pub workspace: String,
    pub work_mode: WorkModeDto,
    pub profile: String,
    pub model: String,
    pub messages: Vec<RestoredMessageDto>,
    pub todos: Vec<TodoItemDto>,
    pub history_omitted: bool,
    pub last_usage: Option<UsageDto>,
}

/// Identity of the running helper process, reported by `helper_info` for
/// client-side version/binary compatibility checks.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelperInfoDto {
    /// `CARGO_PKG_VERSION` of the running helper binary.
    pub version: String,
    /// Wire `PROTOCOL_VERSION` supported by this helper.
    #[serde(default)]
    pub protocol_version: u32,
    /// Executable path the helper was launched from.
    pub exe_path: String,
    /// OS process id.
    pub pid: u32,
    /// True if any session currently has a run in flight.
    pub run_active: bool,
    /// Total number of active concurrent runs across sessions.
    #[serde(default)]
    pub active_runs: u32,
    /// Total number of connected IPC clients.
    #[serde(default)]
    pub active_clients: u32,
    /// Configuration fingerprint served by this helper instance.
    #[serde(default)]
    pub fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct BootstrapStateDto {
    pub version: String,
    pub config_ready: bool,
    pub config_path: String,
    pub config_error: Option<String>,
    pub workspace: String,
    pub selected_profile: Option<String>,
    pub selected_model: Option<String>,
    #[specta(type = Option<Number>)]
    pub context_window_tokens: Option<u64>,
    pub thinking_effort: Option<String>,
    pub work_mode: WorkModeDto,
    pub pending_mode: Option<WorkModeDto>,
    pub permission_mode: PermissionModeDto,
    pub sandbox_backend: String,
    pub auto_compact: bool,
    #[specta(type = Option<Number>)]
    pub auto_compact_trigger_tokens: Option<u64>,
    pub auto_compact_trigger_percent: u16,
    pub profiles: Vec<ProfileOptionDto>,
    pub session: Option<ActiveSessionDto>,
    pub run_active: bool,
    pub active_run_id: Option<String>,
    /// Pending approval the resolved session's active run is waiting on,
    /// replayed to a client that adopts a detached run through
    /// `resume_session`/`attach` (D-107). `None` when no run is active or the
    /// run is not waiting on an approval.
    #[serde(default)]
    pub pending_approval: Option<ApprovalRequestDto>,
    /// Pending clarification (`ask_user`) the active run is waiting on — the
    /// input counterpart of `pending_approval` above. At most one of the two
    /// is ever set.
    #[serde(default)]
    pub pending_input: Option<InputRequestDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SubmitPromptResultDto {
    pub action: String,
    pub session_id: String,
    pub run_id: String,
    /// Interrupted runs recovered while preparing the session (`run_prompt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_runs: Option<u32>,
    /// Tool outcomes left unknown by recovery (`run_prompt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered_tools: Option<u32>,
}

/// Personal context supplied with a `run_prompt` request; mirrors the
/// runtime's `PersonalContext` (explicitly provided, never persisted).
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct PersonalContextDto {
    #[serde(default)]
    pub preferences: Option<String>,
    #[serde(default)]
    pub memory: Option<String>,
}

/// Parameters for the `run_prompt` helper method — the socket-backed form of
/// `soyo run`. `interactive` wires approval/input replies over the socket;
/// headless callers leave it off so runs end `needs_confirmation`/`needs_input`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct RunPromptParams {
    pub prompt: String,
    /// Resume an existing session instead of creating a new one.
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub accept_config_change: bool,
    /// Explicit workspace override (`--cwd`); also marks resume `cwd_explicit`.
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub mode: Option<WorkModeDto>,
    #[serde(default)]
    pub permissions: Option<PermissionModeDto>,
    #[serde(default)]
    pub approval_file: Option<String>,
    #[serde(default)]
    pub interactive: bool,
    #[serde(default)]
    pub anthropic_prompt_cache: bool,
    #[serde(default)]
    pub personal_context: Option<PersonalContextDto>,
    #[serde(default)]
    pub attachments: Vec<AttachmentTokenDto>,
    /// Caller environment snapshot captured in the CLI process for standalone parity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(skip)]
    pub env: Option<BTreeMap<String, String>>,
    /// Emit missing suffix / reordered completion `TextDelta`s before `Finished`
    /// (`PrintStream` parity for `--output text`). Desktop and JSON/JSONL leave off.
    #[serde(default, skip_serializing_if = "is_false")]
    #[specta(skip)]
    pub reconcile_stream_text: bool,
    #[serde(default)]
    pub migrate_history: bool,
    /// Per-invocation diagnostic log threshold resolved in the CLI (`--log-level` /
    /// `SOYO_LOG_LEVEL` / `"warn"`). Scopes helper tracing per invocation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[specta(skip)]
    pub log_level: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ModeStateDto {
    pub current: WorkModeDto,
    pub pending: Option<WorkModeDto>,
    pub active_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ResumeSessionResultDto {
    pub bootstrap: BootstrapStateDto,
    pub recovered_runs: u32,
    pub recovered_tools: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum SandboxBackendDto {
    Auto,
    Seatbelt,
    Bubblewrap,
    Host,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ExtensionItemDto {
    pub kind: String,
    pub id: String,
    pub name: String,
    pub description: String,
    pub scope: String,
    pub version: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct BackgroundJobDto {
    pub job_id: String,
    pub run_id: String,
    pub parent_call_id: String,
    pub tool: Option<String>,
    pub state: String,
    pub ok: Option<bool>,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ModuleStatusDto {
    pub module: String,
    pub description: String,
    pub enabled: bool,
    pub configured_enabled: bool,
    pub override_enabled: Option<bool>,
    pub source: String,
    pub active: bool,
    pub issue: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct McpServerDto {
    pub name: String,
    pub transport: String,
    pub enabled: bool,
    pub target: String,
    pub scopes: Vec<String>,
    pub credential_ref: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CredentialRecordDto {
    pub reference: String,
    pub server: String,
    pub audience: String,
    pub scopes: Vec<String>,
    pub kind: String,
    #[specta(type = Number)]
    pub revision: u64,
    pub revoked: bool,
    pub oauth_resource: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct MemoryQueryResultDto {
    #[specta(type = Unknown)]
    pub settings: Value,
    #[specta(type = Unknown)]
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct PreparedMemoryReviewDto {
    pub action_id: String,
    pub operation_id: String,
    pub expected_revision: String,
    #[specta(type = Unknown)]
    pub review: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct MemoryConfirmResultDto {
    #[specta(type = Unknown)]
    pub result: Value,
}

/// Bounded, redacted checkpoint list view (`checkpoint_admin.list` JSON).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CheckpointListDto {
    #[specta(type = Unknown)]
    pub data: Value,
}

/// Bounded, redacted unified-diff view (`checkpoint_admin.diff_view` JSON).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CheckpointDiffDto {
    #[specta(type = Unknown)]
    pub data: Value,
}

/// Observed interrupted restore journals (`checkpoint_admin.recover` JSON).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CheckpointRecoverDto {
    #[specta(type = Unknown)]
    pub data: Value,
}

/// Single-use prepared checkpoint action awaiting user confirmation.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct PreparedCheckpointReviewDto {
    pub action_id: String,
    pub operation_id: String,
    #[specta(type = Unknown)]
    pub review: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct CheckpointConfirmResultDto {
    #[specta(type = Unknown)]
    pub result: Value,
}

/// Read-only per-session usage aggregation (`observe_usage` JSON).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ObserveUsageDto {
    #[specta(type = Unknown)]
    pub data: Value,
}

/// Read-only ordered timeline projection (`observe_timeline` JSON).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ObserveTimelineDto {
    #[specta(type = Unknown)]
    pub data: Value,
}

/// Read-only first-failure pinpoint (`observe_diagnose` JSON).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ObserveDiagnosisDto {
    #[specta(type = Unknown)]
    pub data: Value,
}

/// Read-only run report (`observe_report` JSON plus rendered Markdown).
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ObserveReportDto {
    #[specta(type = Unknown)]
    pub data: Value,
    pub markdown: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormatDto {
    Json,
    Markdown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ExportScopeDto {
    Transcript,
    Full,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ExportResultDto {
    pub path: String,
    pub format: ExportFormatDto,
    pub scope: ExportScopeDto,
    #[specta(type = Number)]
    pub bytes: u64,
    #[specta(type = Unknown)]
    pub receipt: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct StagedAttachmentDto {
    pub id: String,
    pub token: String,
    pub path: String,
    pub filename: String,
    pub mime: String,
    #[specta(type = Number)]
    pub size_bytes: u64,
    pub kind: String,
    pub preview_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, Type)]
pub struct DesktopPrefsDto {
    pub nickname: Option<String>,
    /// Data URL (`data:image/...;base64,...`) for the configured avatar, if any.
    pub avatar_data: Option<String>,
    /// Preferred UI theme (`"system"` | `"light"` | `"dark"`).
    #[serde(default)]
    pub theme: Option<String>,
    /// Message body font size (`13` | `14` | `16`).
    #[serde(default)]
    pub font_size: Option<u16>,
    /// Conversation body font (`"default"` | `"serif"` | `"system"`).
    #[serde(default)]
    pub conversation_font: Option<String>,
    /// Whether motion effects (including shader canvas) are disabled.
    #[serde(default)]
    pub reduce_motion: Option<bool>,
    /// Docked inspector state on wide viewports (`>= 1280px`).
    #[serde(default)]
    pub inspector_open: Option<bool>,
    /// Recently used workspace directories, most recent first (absolute paths).
    #[serde(default)]
    pub recent_workspaces: Vec<String>,
    /// Preferred UI language (`"en-US"` | `"zh-CN"` | `"zh-TW"`).
    #[serde(default)]
    pub locale: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GlobalPromptDto {
    /// Editable content of the user-scope instructions file.
    pub content: String,
    /// Absolute path the editor writes to (`~/.soyo/AGENTS.md`).
    pub path: String,
    /// Path the content was read from, when a legacy file was used.
    pub source_path: Option<String>,
}

/// First-run setup parameters collected by the desktop wizard. `api_key` is a
/// secret value — it is only ever written to the helper-private env overlay
/// (`<helper_dir>/env`); `config.toml` stores `api_key_env` by name per the
/// credential baseline.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct SetupEnvironmentParams {
    /// TOML-safe profile key: `[A-Za-z0-9_-]+`.
    pub profile_name: String,
    /// `openai-responses`, `openai-chat-completions` or `anthropic-messages`.
    pub protocol: String,
    pub base_url: String,
    pub model: String,
    /// `bearer`, `x-api-key` or `none` (default `bearer`).
    pub auth: Option<String>,
    /// Environment variable name the profile references (`api_key_env`).
    /// Required unless `auth == "none"`.
    pub api_key_env: Option<String>,
    /// Secret key value written to the helper env overlay under `api_key_env`.
    /// Omit to reference an already-exported variable instead.
    pub api_key: Option<String>,
    #[specta(type = Option<Number>)]
    pub context_window_tokens: Option<u64>,
    #[specta(type = Option<Number>)]
    pub max_output_tokens: Option<u32>,
    /// Optional workspace directory applied via `set_workspace` semantics
    /// after the configuration reloads.
    pub workspace: Option<String>,
    /// Defaults persisted into `[defaults]` — `permissions` and `mode` are
    /// only written when provided.
    pub permission_mode: Option<PermissionModeDto>,
    pub work_mode: Option<WorkModeDto>,
}

/// One acceptance criterion as rendered by desktop clients. `verified` is
/// resolved against durable evidence by the helper.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalCriterionDto {
    pub id: String,
    pub text: String,
    pub verification: String,
    pub verified: bool,
}

/// Structured host verifier command attached to a Goal step.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalVerifierDto {
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    #[specta(type = Number)]
    pub timeout_seconds: u64,
    #[specta(type = Number)]
    pub max_output_bytes: usize,
}

/// Latest host verification outcome for a step.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalStepVerificationDto {
    pub status: String,
    pub attempt: u32,
    pub exit_code: Option<i32>,
    #[specta(type = Number)]
    pub duration_ms: u64,
    pub error: Option<String>,
    pub stdout_excerpt: String,
    pub stderr_excerpt: String,
}

/// One planned Goal step with its execution and verification evidence.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalStepDto {
    pub step_id: String,
    pub ordinal: u32,
    pub title: String,
    pub instruction: String,
    pub mode: String,
    pub status: String,
    pub depends_on: Vec<String>,
    pub attempts: u32,
    pub run_id: Option<String>,
    pub verifier: Option<GoalVerifierDto>,
    pub last_verification: Option<GoalStepVerificationDto>,
    pub last_status: Option<String>,
    pub last_error: Option<String>,
}

/// Bounded Goal budget; `None` fields fall back to `GoalBudget::default()`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalBudgetDto {
    #[specta(type = Number)]
    pub max_runs: u32,
    #[specta(type = Number)]
    pub max_model_requests: u64,
    #[specta(type = Number)]
    pub max_tool_calls: u64,
    #[specta(type = Number)]
    pub max_active_seconds: u64,
    #[specta(type = Number)]
    pub max_tokens: u64,
    #[specta(type = Number)]
    pub max_planning_attempts: u32,
    #[specta(type = Number)]
    pub max_verification_attempts: u32,
    #[specta(type = Number)]
    pub max_replans: u32,
}

/// Durable usage counters accumulated across planning, runs and reviews.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalUsageDto {
    pub runs: u32,
    #[specta(type = Number)]
    pub model_requests: u64,
    #[specta(type = Number)]
    pub tool_calls: u64,
    #[specta(type = Number)]
    pub active_seconds: u64,
    #[specta(type = Number)]
    pub input_tokens: u64,
    #[specta(type = Number)]
    pub output_tokens: u64,
    pub token_usage_unknown: bool,
    pub planning_attempts: u32,
    pub verification_attempts: u32,
    pub replans: u32,
}

/// Explicit finite-continuation authorization stamped at `goal_start`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalAuthorizationDto {
    pub auto: bool,
    pub mode: String,
    pub permissions: String,
    pub authorized_at: String,
}

/// Complete Goal projection for the desktop surface. `running_action` names
/// the in-flight helper job (`plan`/`continue`/`start`/`verify`), if any.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalDto {
    pub goal_id: String,
    pub session_id: String,
    pub objective: String,
    pub workspace: String,
    pub profile: String,
    pub mode: String,
    pub permissions: String,
    pub status: String,
    pub phase: String,
    pub wait_reason: Option<String>,
    pub current_step: Option<String>,
    pub acceptance: Vec<GoalCriterionDto>,
    pub steps: Vec<GoalStepDto>,
    pub budget: GoalBudgetDto,
    pub usage: GoalUsageDto,
    pub authorization: Option<GoalAuthorizationDto>,
    pub verifiers_confirmed: bool,
    pub failure: Option<String>,
    pub running_action: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// In-flight helper Goal job surfaced for badges and stop controls.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalJobDto {
    pub goal_id: String,
    pub action: String,
    pub state: String,
    pub error: Option<String>,
}

/// Rendered Goal report; `format` is `json` or `markdown`.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct GoalReportDto {
    pub goal_id: String,
    pub format: String,
    pub content: String,
}

/// Persisted summary of a Task's last finished Run attempt.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TaskRunSummaryDto {
    pub run_id: String,
    pub status: String,
    pub stop_reason: Option<String>,
    pub text: Option<String>,
    pub error_code: Option<String>,
    pub persistence_saved: bool,
    pub finished_at: String,
}

/// Complete Task projection for the desktop surface. `running_action` names
/// the in-flight helper job (`continue`), if any.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TaskDto {
    pub task_id: String,
    pub session_id: String,
    pub workspace: String,
    pub profile: String,
    pub mode: String,
    pub permissions: String,
    pub input: String,
    pub status: String,
    pub failure: Option<String>,
    pub last_run_id: Option<String>,
    pub last_result: Option<TaskRunSummaryDto>,
    pub running_action: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// In-flight helper Task job surfaced for badges and stop controls.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct TaskJobDto {
    pub task_id: String,
    pub action: String,
    pub state: String,
    pub error: Option<String>,
}

/// Experimental feature toggles surfaced in Settings. Each flag mutates the
/// helper's loaded configuration and applies to newly created sessions.
#[derive(Debug, Clone, Serialize, Deserialize, Type)]
pub struct ExperimentalSettingsDto {
    pub js_repl_enabled: bool,
    pub subagents_enabled: bool,
    pub routing_enabled: bool,
    pub code_intel_enabled: bool,
}
