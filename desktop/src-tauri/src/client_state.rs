//! Thin adapter from the Tauri command layer to the `soyo helper` daemon.
//! Method names mirror the former in-process `DesktopState` so command
//! wrappers stay unchanged; every call is an NDJSON request over the local
//! socket. The helper is spawned on first use when it is not already running.

use crate::types::{
    ActiveSessionDto, AttachmentPayloadDto, AttachmentTokenDto, BackgroundJobDto,
    BootstrapStateDto, CheckpointConfirmResultDto, CheckpointDiffDto, CheckpointListDto,
    CheckpointRecoverDto, CredentialRecordDto, DesktopError, DesktopPrefsDto,
    DesktopStreamEnvelope, ExperimentalSettingsDto, ExportFormatDto, ExportResultDto,
    ExportScopeDto, ExtensionItemDto, GlobalPromptDto, GoalBudgetDto, GoalDto, GoalJobDto,
    GoalReportDto, HelperStatusDto, McpServerDto, MemoryConfirmResultDto, MemoryQueryResultDto,
    ModeStateDto, ModuleStatusDto, ObserveDiagnosisDto, ObserveReportDto, ObserveTimelineDto,
    ObserveUsageDto, PermissionModeDto, PreparedCheckpointReviewDto, PreparedMemoryReviewDto,
    ResumeSessionResultDto, RunStateDto, SandboxBackendDto, SessionPageDto, SetupEnvironmentParams,
    StagedAttachmentDto, SubmitPromptResultDto, TaskDto, TaskJobDto, UpdateDesktopPrefsParams,
    UsageStatsDto, WorkModeDto,
};
use serde::Deserialize;
use serde_json::json;
use soyo_ipc::HelperClient;
use std::sync::Arc;
use tauri::ipc::Channel;
use tokio::sync::{Mutex as AsyncMutex, mpsc};

/// Clipboard-provided attachment written to a temp file before staging, since
/// pasted files in a webview carry bytes but no real filesystem path.
#[derive(Debug, Clone, Deserialize, specta::Type)]
pub struct PastedAttachmentItem {
    /// Suggested filename; the extension drives mime/kind inference.
    pub name: String,
    /// Raw file bytes.
    pub data: Vec<u8>,
}

fn sanitize_paste_name(raw: &str, index: usize) -> String {
    let filtered: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .take(80)
        .collect();
    let trimmed = filtered.trim_matches('.');
    if trimmed.is_empty() {
        format!("pasted-{index}.bin")
    } else {
        trimmed.to_string()
    }
}

/// Event channel used by streaming commands (kept for command-signature parity).
pub enum StreamSink {
    Tauri(Channel<DesktopStreamEnvelope>),
    Mpsc(mpsc::UnboundedSender<DesktopStreamEnvelope>),
}

fn is_disconnect_error(err: &DesktopError) -> bool {
    matches!(
        err.code.as_str(),
        "helper_disconnected" | "helper_io" | "helper_shutdown" | "client_detached"
    )
}

pub struct DesktopState {
    client: AsyncMutex<Option<Arc<HelperClient>>>,
}

impl DesktopState {
    pub fn new() -> Self {
        Self {
            client: AsyncMutex::new(None),
        }
    }

    async fn client_with_flag(&self) -> Result<(Arc<HelperClient>, bool), DesktopError> {
        let mut guard = self.client.lock().await;
        if let Some(existing) = guard.as_ref()
            && !existing.is_closed()
        {
            return Ok((Arc::clone(existing), true));
        }
        *guard = None;
        let client = HelperClient::connect_or_spawn().await?;
        // Recycle a stale daemon built from another version/protocol —
        // but never kill one while a run or another client is active.
        let compat = client.helper_compat().await;
        let client = if compat.mismatch && !compat.busy {
            client.restart().await?
        } else {
            client
        };
        *guard = Some(Arc::clone(&client));
        Ok((client, false))
    }

    async fn reset_client_if(&self, stale: &Arc<HelperClient>) {
        let mut guard = self.client.lock().await;
        if guard
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, stale))
        {
            *guard = None;
        }
    }

    async fn call_rpc<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<T, DesktopError> {
        let (client, reused) = self.client_with_flag().await?;
        match client.call_typed(method, params).await {
            Ok(value) => Ok(value),
            Err(err) if is_disconnect_error(&err) => {
                self.reset_client_if(&client).await;
                if reused {
                    let (fresh, _) = self.client_with_flag().await?;
                    fresh.call_typed(method, params).await
                } else {
                    Err(err)
                }
            }
            Err(err) => Err(err),
        }
    }

    fn forward_channel(
        sink: StreamSink,
    ) -> (
        mpsc::UnboundedSender<DesktopStreamEnvelope>,
        tokio::task::JoinHandle<()>,
    ) {
        let (tx, mut rx) = mpsc::unbounded_channel::<DesktopStreamEnvelope>();
        let forwarder = tokio::spawn(async move {
            match sink {
                StreamSink::Tauri(channel) => {
                    while let Some(env) = rx.recv().await {
                        if channel.send(env).is_err() {
                            break;
                        }
                    }
                }
                StreamSink::Mpsc(out) => {
                    while let Some(env) = rx.recv().await {
                        if out.send(env).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        (tx, forwarder)
    }

    pub async fn get_bootstrap_state(&self) -> Result<BootstrapStateDto, DesktopError> {
        self.call_rpc("get_bootstrap_state", &json!({})).await
    }

    pub async fn list_sessions_page(
        &self,
        page: Option<u32>,
        include_archived: bool,
        archived_filter: Option<bool>,
    ) -> Result<SessionPageDto, DesktopError> {
        // `archived_filter` selects one exact row class: `Some(true)` archived
        // only, `Some(false)` active only. When the caller wants both classes
        // it passes `None` here plus `include_archived: true`, which the
        // legacy widening path already expresses exactly — so the helper
        // never needs a third filter state over the wire.
        match archived_filter {
            Some(filter) => {
                self.call_rpc(
                    "list_sessions_page",
                    &json!({ "page": page, "archived_filter": filter }),
                )
                .await
            }
            None => {
                self.call_rpc(
                    "list_sessions_page",
                    &json!({ "page": page, "include_archived": include_archived }),
                )
                .await
            }
        }
    }

    pub async fn archive_session(&self, session_id: &str) -> Result<(), DesktopError> {
        self.call_rpc("archive_session", &json!({ "session_id": session_id }))
            .await
    }

    pub async fn unarchive_session(&self, session_id: &str) -> Result<(), DesktopError> {
        self.call_rpc("unarchive_session", &json!({ "session_id": session_id }))
            .await
    }

    pub async fn delete_session(&self, session_id: &str) -> Result<(), DesktopError> {
        self.call_rpc("delete_session", &json!({ "session_id": session_id }))
            .await
    }

    pub async fn new_session(&self) -> Result<ActiveSessionDto, DesktopError> {
        self.call_rpc("new_session", &json!({})).await
    }

    pub async fn submit_prompt(
        &self,
        prompt: String,
        attachments: Vec<AttachmentTokenDto>,
        session_id: Option<String>,
        create_new: bool,
        sink: StreamSink,
    ) -> Result<SubmitPromptResultDto, DesktopError> {
        let (tx, forwarder) = Self::forward_channel(sink);
        let (client, _) = self.client_with_flag().await?;
        let result = client
            .call_streaming(
                "submit_prompt",
                &json!({
                    "prompt": prompt,
                    "attachments": attachments,
                    "session_id": session_id,
                    "create_new": create_new,
                }),
                tx,
            )
            .await;
        let _ = forwarder.await;
        if let Err(err) = &result
            && is_disconnect_error(err)
        {
            self.reset_client_if(&client).await;
        }
        result
    }

    pub async fn release_session(&self, session_id: Option<&str>) -> Result<(), DesktopError> {
        self.call_rpc::<serde_json::Value>("release_session", &json!({ "session_id": session_id }))
            .await
            .map(|_| ())
    }

    pub async fn compact_session(
        &self,
        sink: StreamSink,
    ) -> Result<SubmitPromptResultDto, DesktopError> {
        let (tx, forwarder) = Self::forward_channel(sink);
        let (client, _) = self.client_with_flag().await?;
        let result = client
            .call_streaming("compact_session", &json!({}), tx)
            .await;
        let _ = forwarder.await;
        if let Err(err) = &result
            && is_disconnect_error(err)
        {
            self.reset_client_if(&client).await;
        }
        result
    }

    pub async fn cancel_run(&self) -> Result<bool, DesktopError> {
        self.call_rpc("cancel_run", &json!({})).await
    }

    pub async fn get_run_state(&self) -> Result<RunStateDto, DesktopError> {
        self.call_rpc("get_run_state", &json!({})).await
    }

    pub async fn usage_stats(
        &self,
        days: u32,
        utc_offset_minutes: Option<i32>,
    ) -> Result<UsageStatsDto, DesktopError> {
        self.call_rpc(
            "usage_stats",
            &json!({
                "days": days,
                "utc_offset_minutes": utc_offset_minutes,
            }),
        )
        .await
    }

    pub async fn get_helper_status(&self) -> HelperStatusDto {
        match self
            .call_rpc::<crate::types::HelperInfoDto>("helper_info", &json!({}))
            .await
        {
            Ok(info) => HelperStatusDto {
                connected: true,
                version: Some(info.version),
                pid: Some(info.pid),
                active_runs: info.active_runs,
                active_clients: info.active_clients,
                detail: None,
            },
            Err(err) => HelperStatusDto {
                connected: false,
                version: None,
                pid: None,
                active_runs: 0,
                active_clients: 0,
                detail: Some(err.message),
            },
        }
    }

    pub async fn setup_environment(
        &self,
        params: SetupEnvironmentParams,
    ) -> Result<BootstrapStateDto, DesktopError> {
        self.call_rpc("setup_environment", &json!(params)).await
    }

    pub async fn reply_approval(
        &self,
        approval_id: &str,
        call_id: &str,
        approved: bool,
    ) -> Result<(), DesktopError> {
        self.call_rpc::<serde_json::Value>(
            "reply_approval",
            &json!({
                "approval_id": approval_id,
                "call_id": call_id,
                "approved": approved,
            }),
        )
        .await
        .map(|_| ())
    }

    pub async fn reply_input(&self, input_id: &str, answer: String) -> Result<(), DesktopError> {
        self.call_rpc::<serde_json::Value>(
            "reply_input",
            &json!({ "input_id": input_id, "answer": answer }),
        )
        .await
        .map(|_| ())
    }

    pub async fn set_work_mode(&self, mode: WorkModeDto) -> Result<ModeStateDto, DesktopError> {
        self.call_rpc("set_work_mode", &json!({ "mode": mode }))
            .await
    }

    pub async fn set_permission_mode(
        &self,
        permissions: PermissionModeDto,
    ) -> Result<PermissionModeDto, DesktopError> {
        self.call_rpc(
            "set_permission_mode",
            &json!({ "permissions": permissions }),
        )
        .await
    }

    pub async fn resume_session(
        &self,
        session_id: &str,
        accept_config_change: bool,
    ) -> Result<ResumeSessionResultDto, DesktopError> {
        self.call_rpc(
            "resume_session",
            &json!({
                "session_id": session_id,
                "accept_config_change": accept_config_change,
            }),
        )
        .await
    }

    pub async fn fork_session_at(
        &self,
        session_id: &str,
        ordinal: u32,
    ) -> Result<ResumeSessionResultDto, DesktopError> {
        self.call_rpc(
            "fork_session_at",
            &json!({ "session_id": session_id, "ordinal": ordinal }),
        )
        .await
    }

    pub async fn set_workspace(&self, path: &str) -> Result<BootstrapStateDto, DesktopError> {
        self.call_rpc("set_workspace", &json!({ "path": path }))
            .await
    }

    pub async fn select_profile(&self, profile: &str) -> Result<BootstrapStateDto, DesktopError> {
        self.call_rpc("select_profile", &json!({ "profile": profile }))
            .await
    }

    pub async fn set_thinking_effort(
        &self,
        effort: Option<String>,
    ) -> Result<BootstrapStateDto, DesktopError> {
        self.call_rpc("set_thinking_effort", &json!({ "effort": effort }))
            .await
    }

    pub async fn set_sandbox_backend(
        &self,
        backend: SandboxBackendDto,
    ) -> Result<BootstrapStateDto, DesktopError> {
        self.call_rpc("set_sandbox_backend", &json!({ "backend": backend }))
            .await
    }

    pub async fn set_autocompact(
        &self,
        enabled: bool,
        trigger_tokens: Option<u64>,
    ) -> Result<BootstrapStateDto, DesktopError> {
        self.call_rpc(
            "set_autocompact",
            &json!({ "enabled": enabled, "trigger_tokens": trigger_tokens }),
        )
        .await
    }

    pub async fn list_extensions(&self) -> Result<Vec<ExtensionItemDto>, DesktopError> {
        self.call_rpc("list_extensions", &json!({})).await
    }

    pub async fn list_jobs(&self) -> Result<Vec<BackgroundJobDto>, DesktopError> {
        self.call_rpc("list_jobs", &json!({})).await
    }

    pub async fn cancel_background_job(&self, job_id: &str) -> Result<bool, DesktopError> {
        self.call_rpc("cancel_background_job", &json!({ "job_id": job_id }))
            .await
    }

    pub async fn list_modules(&self) -> Result<Vec<ModuleStatusDto>, DesktopError> {
        self.call_rpc("list_modules", &json!({})).await
    }

    pub async fn set_module_enabled(
        &self,
        module: &str,
        enabled: bool,
    ) -> Result<Vec<ModuleStatusDto>, DesktopError> {
        self.call_rpc(
            "set_module_enabled",
            &json!({ "module": module, "enabled": enabled }),
        )
        .await
    }

    pub async fn list_mcp_servers(&self) -> Result<Vec<McpServerDto>, DesktopError> {
        self.call_rpc("list_mcp_servers", &json!({})).await
    }

    pub async fn goal_list(&self) -> Result<Vec<GoalDto>, DesktopError> {
        self.call_rpc("goal_list", &json!({})).await
    }

    pub async fn goal_jobs(&self) -> Result<Vec<GoalJobDto>, DesktopError> {
        self.call_rpc("goal_jobs", &json!({})).await
    }

    pub async fn goal_status(&self, goal_id: &str) -> Result<GoalDto, DesktopError> {
        self.call_rpc("goal_status", &json!({ "goal_id": goal_id }))
            .await
    }

    pub async fn goal_create(
        &self,
        objective: &str,
        acceptance: Vec<String>,
        budget: Option<GoalBudgetDto>,
    ) -> Result<GoalDto, DesktopError> {
        self.call_rpc(
            "goal_create",
            &json!({ "objective": objective, "acceptance": acceptance, "budget": budget }),
        )
        .await
    }

    pub async fn goal_plan(
        &self,
        goal_id: &str,
        plan_json: Option<&str>,
    ) -> Result<GoalDto, DesktopError> {
        self.call_rpc(
            "goal_plan",
            &json!({ "goal_id": goal_id, "plan": plan_json }),
        )
        .await
    }

    pub async fn goal_confirm(&self, goal_id: &str) -> Result<GoalDto, DesktopError> {
        self.call_rpc("goal_confirm", &json!({ "goal_id": goal_id }))
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn goal_set_verifier(
        &self,
        goal_id: &str,
        step_id: &str,
        argv: Vec<String>,
        cwd: Option<String>,
        timeout_seconds: Option<f64>,
        max_output_bytes: Option<f64>,
        clear: bool,
    ) -> Result<GoalDto, DesktopError> {
        self.call_rpc(
            "goal_set_verifier",
            &json!({
                "goal_id": goal_id,
                "step_id": step_id,
                "argv": argv,
                "cwd": cwd,
                "timeout_seconds": timeout_seconds.map(|value| value as u64),
                "max_output_bytes": max_output_bytes.map(|value| value as u64),
                "clear": clear,
            }),
        )
        .await
    }

    pub async fn goal_pause(&self, goal_id: &str) -> Result<GoalDto, DesktopError> {
        self.call_rpc("goal_pause", &json!({ "goal_id": goal_id }))
            .await
    }

    pub async fn goal_resume(&self, goal_id: &str) -> Result<GoalDto, DesktopError> {
        self.call_rpc("goal_resume", &json!({ "goal_id": goal_id }))
            .await
    }

    pub async fn goal_cancel(&self, goal_id: &str) -> Result<GoalDto, DesktopError> {
        self.call_rpc("goal_cancel", &json!({ "goal_id": goal_id }))
            .await
    }

    pub async fn goal_verify(
        &self,
        goal_id: &str,
        criterion: &str,
        summary: Option<String>,
    ) -> Result<GoalDto, DesktopError> {
        self.call_rpc(
            "goal_verify",
            &json!({ "goal_id": goal_id, "criterion": criterion, "summary": summary }),
        )
        .await
    }

    pub async fn goal_resolve(
        &self,
        goal_id: &str,
        step_id: &str,
        retry: bool,
    ) -> Result<GoalDto, DesktopError> {
        self.call_rpc(
            "goal_resolve",
            &json!({ "goal_id": goal_id, "step_id": step_id, "retry": retry }),
        )
        .await
    }

    pub async fn goal_replan(&self, goal_id: &str) -> Result<GoalDto, DesktopError> {
        self.call_rpc("goal_replan", &json!({ "goal_id": goal_id }))
            .await
    }

    pub async fn goal_report(
        &self,
        goal_id: &str,
        format: &str,
    ) -> Result<GoalReportDto, DesktopError> {
        self.call_rpc(
            "goal_report",
            &json!({ "goal_id": goal_id, "format": format }),
        )
        .await
    }

    pub async fn goal_continue(&self, goal_id: &str) -> Result<GoalDto, DesktopError> {
        self.call_rpc("goal_continue", &json!({ "goal_id": goal_id }))
            .await
    }

    pub async fn goal_start(&self, goal_id: &str) -> Result<GoalDto, DesktopError> {
        self.call_rpc("goal_start", &json!({ "goal_id": goal_id }))
            .await
    }

    pub async fn task_list(&self) -> Result<Vec<TaskDto>, DesktopError> {
        self.call_rpc("task_list", &json!({})).await
    }

    pub async fn task_jobs(&self) -> Result<Vec<TaskJobDto>, DesktopError> {
        self.call_rpc("task_jobs", &json!({})).await
    }

    pub async fn task_status(&self, task_id: &str) -> Result<TaskDto, DesktopError> {
        self.call_rpc("task_status", &json!({ "task_id": task_id }))
            .await
    }

    pub async fn task_submit(&self, input: &str) -> Result<TaskDto, DesktopError> {
        self.call_rpc("task_submit", &json!({ "input": input }))
            .await
    }

    pub async fn task_pause(&self, task_id: &str) -> Result<TaskDto, DesktopError> {
        self.call_rpc("task_pause", &json!({ "task_id": task_id }))
            .await
    }

    pub async fn task_resume(&self, task_id: &str) -> Result<TaskDto, DesktopError> {
        self.call_rpc("task_resume", &json!({ "task_id": task_id }))
            .await
    }

    pub async fn task_cancel(&self, task_id: &str) -> Result<TaskDto, DesktopError> {
        self.call_rpc("task_cancel", &json!({ "task_id": task_id }))
            .await
    }

    pub async fn task_resolve(&self, task_id: &str, retry: bool) -> Result<TaskDto, DesktopError> {
        self.call_rpc(
            "task_resolve",
            &json!({ "task_id": task_id, "retry": retry }),
        )
        .await
    }

    pub async fn task_recover(&self) -> Result<Vec<TaskDto>, DesktopError> {
        self.call_rpc("task_recover", &json!({})).await
    }

    pub async fn task_continue(&self, task_id: &str) -> Result<TaskDto, DesktopError> {
        self.call_rpc("task_continue", &json!({ "task_id": task_id }))
            .await
    }

    pub async fn get_experimental_settings(&self) -> Result<ExperimentalSettingsDto, DesktopError> {
        self.call_rpc("get_experimental_settings", &json!({})).await
    }

    pub async fn set_js_repl_enabled(
        &self,
        enabled: bool,
    ) -> Result<ExperimentalSettingsDto, DesktopError> {
        self.call_rpc("set_js_repl_enabled", &json!({ "enabled": enabled }))
            .await
    }

    pub async fn set_subagents_enabled(
        &self,
        enabled: bool,
    ) -> Result<ExperimentalSettingsDto, DesktopError> {
        self.call_rpc("set_subagents_enabled", &json!({ "enabled": enabled }))
            .await
    }

    pub async fn set_routing_enabled(
        &self,
        enabled: bool,
    ) -> Result<ExperimentalSettingsDto, DesktopError> {
        self.call_rpc("set_routing_enabled", &json!({ "enabled": enabled }))
            .await
    }

    pub async fn set_code_intel_enabled(
        &self,
        enabled: bool,
    ) -> Result<ExperimentalSettingsDto, DesktopError> {
        self.call_rpc("set_code_intel_enabled", &json!({ "enabled": enabled }))
            .await
    }

    pub async fn toggle_mcp_server(
        &self,
        name: &str,
        enabled: bool,
    ) -> Result<Vec<McpServerDto>, DesktopError> {
        self.call_rpc(
            "toggle_mcp_server",
            &json!({ "name": name, "enabled": enabled }),
        )
        .await
    }

    pub async fn list_credentials(&self) -> Result<Vec<CredentialRecordDto>, DesktopError> {
        self.call_rpc("list_credentials", &json!({})).await
    }

    pub async fn import_credential(
        &self,
        server: &str,
        env_var: &str,
        scopes: Vec<String>,
        approve_scopes: bool,
    ) -> Result<CredentialRecordDto, DesktopError> {
        self.call_rpc(
            "import_credential",
            &json!({
                "server": server,
                "env_var": env_var,
                "scopes": scopes,
                "approve_scopes": approve_scopes,
            }),
        )
        .await
    }

    pub async fn revoke_credential(&self, reference: &str) -> Result<bool, DesktopError> {
        self.call_rpc("revoke_credential", &json!({ "reference": reference }))
            .await
    }

    pub async fn query_memory(&self, command: &str) -> Result<MemoryQueryResultDto, DesktopError> {
        self.call_rpc("query_memory", &json!({ "command": command }))
            .await
    }

    pub async fn prepare_memory_action(
        &self,
        command: &str,
    ) -> Result<PreparedMemoryReviewDto, DesktopError> {
        self.call_rpc("prepare_memory_action", &json!({ "command": command }))
            .await
    }

    pub async fn confirm_memory_action(
        &self,
        action_id: &str,
    ) -> Result<MemoryConfirmResultDto, DesktopError> {
        self.call_rpc("confirm_memory_action", &json!({ "action_id": action_id }))
            .await
    }

    pub async fn checkpoint_list(
        &self,
        session_id: Option<&str>,
        page: usize,
    ) -> Result<CheckpointListDto, DesktopError> {
        self.call_rpc(
            "checkpoint_list",
            &json!({ "session_id": session_id, "page": page }),
        )
        .await
    }

    pub async fn checkpoint_diff(
        &self,
        session_id: Option<&str>,
        checkpoint_id: &str,
        sha256: &str,
    ) -> Result<CheckpointDiffDto, DesktopError> {
        self.call_rpc(
            "checkpoint_diff",
            &json!({ "session_id": session_id, "id": checkpoint_id, "sha256": sha256 }),
        )
        .await
    }

    pub async fn checkpoint_recover(
        &self,
        session_id: Option<&str>,
    ) -> Result<CheckpointRecoverDto, DesktopError> {
        self.call_rpc("checkpoint_recover", &json!({ "session_id": session_id }))
            .await
    }

    pub async fn prepare_checkpoint_action(
        &self,
        session_id: Option<&str>,
        action: &str,
        paths: Vec<String>,
        checkpoint_id: Option<&str>,
        sha256: Option<&str>,
        label: &str,
    ) -> Result<PreparedCheckpointReviewDto, DesktopError> {
        self.call_rpc(
            "prepare_checkpoint_action",
            &json!({
                "session_id": session_id,
                "action": action,
                "paths": paths,
                "id": checkpoint_id,
                "sha256": sha256,
                "label": label,
            }),
        )
        .await
    }

    pub async fn confirm_checkpoint_action(
        &self,
        action_id: &str,
        approved_paths: Option<Vec<String>>,
    ) -> Result<CheckpointConfirmResultDto, DesktopError> {
        self.call_rpc(
            "confirm_checkpoint_action",
            &json!({ "action_id": action_id, "approved_paths": approved_paths }),
        )
        .await
    }

    pub async fn observe_usage(
        &self,
        session_id: Option<&str>,
    ) -> Result<ObserveUsageDto, DesktopError> {
        self.call_rpc("observe_usage", &json!({ "session_id": session_id }))
            .await
    }

    pub async fn observe_timeline(
        &self,
        session_id: Option<&str>,
        run: Option<&str>,
    ) -> Result<ObserveTimelineDto, DesktopError> {
        self.call_rpc(
            "observe_timeline",
            &json!({ "session_id": session_id, "run": run }),
        )
        .await
    }

    pub async fn observe_diagnose(
        &self,
        session_id: Option<&str>,
        run: Option<&str>,
    ) -> Result<ObserveDiagnosisDto, DesktopError> {
        self.call_rpc(
            "observe_diagnose",
            &json!({ "session_id": session_id, "run": run }),
        )
        .await
    }

    pub async fn observe_report(
        &self,
        session_id: Option<&str>,
        run: Option<&str>,
    ) -> Result<ObserveReportDto, DesktopError> {
        self.call_rpc(
            "observe_report",
            &json!({ "session_id": session_id, "run": run }),
        )
        .await
    }

    pub async fn export_session(
        &self,
        session_id: Option<String>,
        target_path: &str,
        format: ExportFormatDto,
        scope: ExportScopeDto,
        include_tools: bool,
    ) -> Result<ExportResultDto, DesktopError> {
        self.call_rpc(
            "export_session",
            &json!({
                "session_id": session_id,
                "target_path": target_path,
                "format": format,
                "scope": scope,
                "include_tools": include_tools,
            }),
        )
        .await
    }

    pub async fn stage_attachments(
        &self,
        paths: Vec<String>,
    ) -> Result<Vec<StagedAttachmentDto>, DesktopError> {
        self.call_rpc("stage_attachments", &json!({ "paths": paths }))
            .await
    }

    /// Materialize clipboard blobs to per-process temp files and stage them
    /// through the normal path-based attachment pipeline. Written files are
    /// removed when staging fails so rejected payloads do not linger.
    pub async fn stage_pasted_attachments(
        &self,
        items: Vec<PastedAttachmentItem>,
    ) -> Result<Vec<StagedAttachmentDto>, DesktopError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let dir = std::env::temp_dir().join(format!("soyo-paste-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|err| {
            DesktopError::new(
                "attachment_io",
                format!("Cannot prepare paste directory: {err}"),
            )
        })?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut paths = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let name = sanitize_paste_name(&item.name, index);
            let path = dir.join(format!("{stamp}-{index}-{name}"));
            std::fs::write(&path, &item.data).map_err(|err| {
                DesktopError::new("attachment_io", format!("Cannot write pasted file: {err}"))
            })?;
            paths.push(path.to_string_lossy().into_owned());
        }
        let result = self.stage_attachments(paths.clone()).await;
        if result.is_err() {
            for path in &paths {
                let _ = std::fs::remove_file(path);
            }
        }
        result
    }

    pub async fn fetch_attachment(
        &self,
        method: &str,
        uri: &str,
    ) -> Result<AttachmentPayloadDto, DesktopError> {
        self.call_rpc("fetch_attachment", &json!({ "method": method, "uri": uri }))
            .await
    }

    pub async fn get_desktop_prefs(&self) -> Result<DesktopPrefsDto, DesktopError> {
        self.call_rpc("get_desktop_prefs", &json!({})).await
    }

    pub async fn update_desktop_prefs(
        &self,
        params: UpdateDesktopPrefsParams,
    ) -> Result<DesktopPrefsDto, DesktopError> {
        self.call_rpc("update_desktop_prefs", &json!(params)).await
    }

    pub async fn set_nickname(
        &self,
        nickname: Option<String>,
    ) -> Result<DesktopPrefsDto, DesktopError> {
        self.call_rpc("set_nickname", &json!({ "nickname": nickname }))
            .await
    }

    pub async fn set_avatar(
        &self,
        source_path: Option<String>,
    ) -> Result<DesktopPrefsDto, DesktopError> {
        self.call_rpc("set_avatar", &json!({ "source_path": source_path }))
            .await
    }

    pub async fn get_user_name(&self) -> Result<Option<String>, DesktopError> {
        self.call_rpc("get_user_name", &json!({})).await
    }

    pub async fn get_global_prompt(&self) -> Result<GlobalPromptDto, DesktopError> {
        self.call_rpc("get_global_prompt", &json!({})).await
    }

    pub async fn set_global_prompt(
        &self,
        content: String,
    ) -> Result<GlobalPromptDto, DesktopError> {
        self.call_rpc("set_global_prompt", &json!({ "content": content }))
            .await
    }

    /// Detach from the helper on app exit — the daemon keeps running (it is
    /// shared with CLI/TUI). Runs in progress continue in the background.
    pub async fn shutdown(&self) {
        let client = self.client.lock().await.take();
        if let Some(client) = client {
            client.detach().await;
        }
    }
}

impl Default for DesktopState {
    fn default() -> Self {
        Self::new()
    }
}
