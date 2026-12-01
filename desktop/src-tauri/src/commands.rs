//! Tauri command definitions exposed to the desktop frontend via Specta.

use crate::{
    client_state::{DesktopState, StreamSink},
    types::{
        ActiveSessionDto, AttachmentTokenDto, BootstrapStateDto, DesktopError,
        DesktopStreamEnvelope, HelperStatusDto, ModeStateDto, PermissionModeDto,
        ResumeSessionResultDto, RunStateDto, SessionPageDto, SetupEnvironmentParams,
        SubmitPromptResultDto, UsageStatsDto, WorkModeDto,
    },
};
use tauri::{State, ipc::Channel};

#[tauri::command]
#[specta::specta]
pub async fn list_sessions(
    state: State<'_, DesktopState>,
    page: Option<u32>,
    include_archived: Option<bool>,
    archived_filter: Option<bool>,
) -> Result<SessionPageDto, DesktopError> {
    state
        .list_sessions_page(page, include_archived.unwrap_or(false), archived_filter)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn archive_session(
    state: State<'_, DesktopState>,
    session_id: String,
) -> Result<(), DesktopError> {
    state.archive_session(&session_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn unarchive_session(
    state: State<'_, DesktopState>,
    session_id: String,
) -> Result<(), DesktopError> {
    state.unarchive_session(&session_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn delete_session(
    state: State<'_, DesktopState>,
    session_id: String,
) -> Result<(), DesktopError> {
    state.delete_session(&session_id).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_bootstrap_state(
    state: State<'_, DesktopState>,
) -> Result<BootstrapStateDto, DesktopError> {
    state.get_bootstrap_state().await
}

#[tauri::command]
#[specta::specta]
pub async fn new_session(state: State<'_, DesktopState>) -> Result<ActiveSessionDto, DesktopError> {
    state.new_session().await
}

#[tauri::command]
#[specta::specta]
pub async fn submit_prompt(
    state: State<'_, DesktopState>,
    prompt: String,
    attachments: Vec<AttachmentTokenDto>,
    session_id: Option<String>,
    create_new: Option<bool>,
    on_event: Channel<DesktopStreamEnvelope>,
) -> Result<SubmitPromptResultDto, DesktopError> {
    state
        .submit_prompt(
            prompt,
            attachments,
            session_id,
            create_new.unwrap_or(false),
            StreamSink::Tauri(on_event),
        )
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn cancel_run(
    state: State<'_, DesktopState>,
    run_id: Option<String>,
) -> Result<bool, DesktopError> {
    state.cancel_run(run_id.as_deref()).await
}

#[tauri::command]
#[specta::specta]
pub async fn compact_session(
    state: State<'_, DesktopState>,
    on_event: Channel<DesktopStreamEnvelope>,
) -> Result<SubmitPromptResultDto, DesktopError> {
    state.compact_session(StreamSink::Tauri(on_event)).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_run_state(state: State<'_, DesktopState>) -> Result<RunStateDto, DesktopError> {
    state.get_run_state().await
}

#[tauri::command]
#[specta::specta]
pub async fn get_usage_stats(
    state: State<'_, DesktopState>,
    days: u32,
    utc_offset_minutes: Option<i32>,
) -> Result<UsageStatsDto, DesktopError> {
    state.usage_stats(days, utc_offset_minutes).await
}

#[tauri::command]
#[specta::specta]
pub async fn get_helper_status(
    state: State<'_, DesktopState>,
) -> Result<HelperStatusDto, DesktopError> {
    Ok(state.get_helper_status().await)
}

#[tauri::command]
#[specta::specta]
pub async fn setup_environment(
    state: State<'_, DesktopState>,
    params: SetupEnvironmentParams,
) -> Result<BootstrapStateDto, DesktopError> {
    state.setup_environment(params).await
}

#[tauri::command]
#[specta::specta]
pub async fn reply_approval(
    state: State<'_, DesktopState>,
    approval_id: String,
    call_id: String,
    approved: bool,
) -> Result<(), DesktopError> {
    state.reply_approval(&approval_id, &call_id, approved).await
}

#[tauri::command]
#[specta::specta]
pub async fn reply_input(
    state: State<'_, DesktopState>,
    input_id: String,
    answer: String,
) -> Result<(), DesktopError> {
    state.reply_input(&input_id, answer).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_work_mode(
    state: State<'_, DesktopState>,
    mode: WorkModeDto,
) -> Result<ModeStateDto, DesktopError> {
    state.set_work_mode(mode).await
}

#[tauri::command]
#[specta::specta]
pub async fn set_permission_mode(
    state: State<'_, DesktopState>,
    permissions: PermissionModeDto,
) -> Result<PermissionModeDto, DesktopError> {
    state.set_permission_mode(permissions).await
}

#[tauri::command]
#[specta::specta]
pub async fn resume_session(
    state: State<'_, DesktopState>,
    session_id: String,
    accept_config_change: bool,
) -> Result<ResumeSessionResultDto, DesktopError> {
    state
        .resume_session(&session_id, accept_config_change)
        .await
}

#[tauri::command]
#[specta::specta]
pub async fn fork_session_at(
    state: State<'_, DesktopState>,
    session_id: String,
    ordinal: u32,
) -> Result<ResumeSessionResultDto, DesktopError> {
    state.fork_session_at(&session_id, ordinal).await
}

#[tauri::command]
#[specta::specta]
pub async fn release_session(
    state: State<'_, DesktopState>,
    session_id: Option<String>,
) -> Result<(), DesktopError> {
    state.release_session(session_id.as_deref()).await
}
