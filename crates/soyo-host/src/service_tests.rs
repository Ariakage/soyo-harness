//! HostService integration tests — moved from the Tauri crate; they exercise
//! the runtime service directly, no socket involved.

#[cfg(test)]
mod tests {
    use crate::service::{ClientOwner, HostService, MAX_CONCURRENT_RUNS, StreamSink};
    use soyo_core::{
        boundary::{Cancellation, Model, ModelRequest, ModelStream, ModelUpdate, Operation},
        config::{self, Environment, Overrides},
        contract::{BoundaryError, HistoryItem, ModelPurpose, ToolCall, Usage},
    };
    use soyo_ipc::types::{
        DesktopStreamEnvelope, ForkSessionAtDto, ResumeSessionDto, SubmitPromptParams, WorkModeDto,
    };
    use std::{
        collections::VecDeque,
        sync::{Arc, Mutex},
    };
    use tokio::sync::mpsc;

    fn submit_params(prompt: &str) -> SubmitPromptParams {
        SubmitPromptParams {
            prompt: prompt.into(),
            ..SubmitPromptParams::default()
        }
    }

    struct ScriptedModel {
        chunks: Vec<String>,
        thinking: Option<String>,
        delay_ms: u64,
    }

    struct ScriptedStream {
        chunks: Vec<String>,
        thinking: Option<String>,
        step: usize,
        sent_thinking: bool,
        delay_ms: u64,
    }

    impl Model for ScriptedModel {
        fn start<'a>(
            &'a self,
            _request: &'a ModelRequest,
            _cancel: &'a dyn Cancellation,
        ) -> Operation<'a, Box<dyn ModelStream>> {
            let chunks = self.chunks.clone();
            let thinking = self.thinking.clone();
            let delay_ms = self.delay_ms;
            Box::pin(async move {
                Ok(Box::new(ScriptedStream {
                    chunks,
                    thinking,
                    step: 0,
                    sent_thinking: false,
                    delay_ms,
                }) as Box<dyn ModelStream>)
            })
        }
    }

    impl ModelStream for ScriptedStream {
        fn next<'a>(
            &'a mut self,
            cancel: &'a dyn Cancellation,
        ) -> Operation<'a, Option<ModelUpdate>> {
            Box::pin(async move {
                if self.delay_ms > 0 {
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => {
                            return Err(BoundaryError::new("cancelled", "model stream cancelled"));
                        }
                        () = tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)) => {}
                    }
                }
                if cancel.is_cancelled() {
                    return Err(BoundaryError::new("cancelled", "model stream cancelled"));
                }
                if let Some(thought) = self.thinking.clone()
                    && !self.sent_thinking
                {
                    self.sent_thinking = true;
                    return Ok(Some(ModelUpdate::ThinkingDelta { text: thought }));
                }
                if self.step < self.chunks.len() {
                    let text = self.chunks[self.step].clone();
                    self.step += 1;
                    return Ok(Some(ModelUpdate::TextDelta(text)));
                }
                let full: String = self.chunks.concat();
                Ok(Some(ModelUpdate::Finished {
                    items: vec![HistoryItem::AssistantText(full)],
                    usage: Some(Usage {
                        input_tokens: Some(42),
                        output_tokens: Some(12),
                        cached_input_tokens: None,
                        estimated: false,
                    }),
                }))
            })
        }
    }

    fn test_config_with_workspace(
        home: &std::path::Path,
        workspace: &std::path::Path,
        permissions: &str,
    ) -> config::Config {
        std::fs::create_dir_all(home).unwrap();
        std::fs::create_dir_all(workspace).unwrap();
        let cfg_path = home.join("config.toml");
        std::fs::write(
            &cfg_path,
            format!(
                r#"
schema_version = 1

[defaults]
profile = "fixture"
mode = "work"
permissions = "{permissions}"

[profiles.fixture]
protocol = "openai-chat-completions"
base_url = "http://127.0.0.1:9/v1"
model = "fixture-model"
auth = "none"
context_window_tokens = 400000
max_output_tokens = 4096

[sandbox]
backend = "host"
"#
            ),
        )
        .unwrap();
        config::load(
            Overrides {
                config: Some(cfg_path),
                cwd: Some(workspace.to_path_buf()),
                ..Default::default()
            },
            Environment::from_pairs([("HOME".into(), home.as_os_str().to_owned())]),
            workspace,
        )
        .unwrap()
    }

    fn test_config(root: &std::path::Path) -> config::Config {
        test_config_with_workspace(root, root, "auto")
    }

    struct QueueModel {
        turns: Mutex<VecDeque<Vec<ModelUpdate>>>,
    }

    impl QueueModel {
        fn new(turns: Vec<Vec<ModelUpdate>>) -> Self {
            Self {
                turns: Mutex::new(VecDeque::from(turns)),
            }
        }
    }

    struct VecStream {
        updates: VecDeque<ModelUpdate>,
    }

    impl Model for QueueModel {
        fn start<'a>(
            &'a self,
            request: &'a ModelRequest,
            _cancel: &'a dyn Cancellation,
        ) -> Operation<'a, Box<dyn ModelStream>> {
            let updates = if request.purpose == ModelPurpose::Review {
                VecDeque::from([
                    ModelUpdate::TextDelta(r#"{"decision":"allow","reason":"test"}"#.into()),
                    ModelUpdate::Finished {
                        items: vec![HistoryItem::AssistantText(
                            r#"{"decision":"allow","reason":"test"}"#.into(),
                        )],
                        usage: None,
                    },
                ])
            } else {
                self.turns
                    .lock()
                    .unwrap()
                    .pop_front()
                    .map(VecDeque::from)
                    .unwrap_or_else(|| {
                        VecDeque::from([
                            ModelUpdate::TextDelta("Done".into()),
                            ModelUpdate::Finished {
                                items: vec![HistoryItem::AssistantText("Done".into())],
                                usage: None,
                            },
                        ])
                    })
            };
            Box::pin(async move { Ok(Box::new(VecStream { updates }) as Box<dyn ModelStream>) })
        }
    }

    impl ModelStream for VecStream {
        fn next<'a>(
            &'a mut self,
            cancel: &'a dyn Cancellation,
        ) -> Operation<'a, Option<ModelUpdate>> {
            Box::pin(async move {
                if cancel.is_cancelled() {
                    return Err(BoundaryError::new("cancelled", "stream cancelled"));
                }
                Ok(self.updates.pop_front())
            })
        }
    }

    #[tokio::test]
    async fn list_sessions_returns_redacted_empty_page_for_fresh_store() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg);
        let page = state.list_sessions_page(Some(1), false).await.unwrap();
        assert_eq!(page.page, 1);
        assert!(page.items.is_empty());
    }

    #[tokio::test]
    async fn submit_prompt_streams_events_and_finishes_via_channel() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["Hello ".into(), "desktop!".into()],
                thinking: Some("Analyzing prompt".into()),
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let res = state
            .submit_prompt(submit_params("Say hello"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        assert_eq!(res.action, "started");

        let mut deltas = String::new();
        let mut saw_run_started = false;
        let mut saw_completed = false;
        while let Some(env) = rx.recv().await {
            match env {
                DesktopStreamEnvelope::SchemaEvent(ev) => match ev.payload {
                    soyo_ipc::types::SchemaEventDto::RunStarted { .. } => saw_run_started = true,
                    soyo_ipc::types::SchemaEventDto::ModelTextDelta { text, .. } => {
                        deltas.push_str(&text);
                    }
                    _ => {}
                },
                DesktopStreamEnvelope::RunCompleted { status, .. } => {
                    assert_eq!(status, "completed");
                    saw_completed = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(saw_run_started);
        assert!(saw_completed);
        assert_eq!(deltas, "Hello desktop!");

        let bootstrap = state.get_bootstrap_state().await;
        assert!(!bootstrap.run_active);
        assert!(bootstrap.session.is_some());
        let session = bootstrap.session.unwrap();
        assert!(session.messages.iter().any(|m| m.text == "Hello desktop!"));
    }

    #[tokio::test]
    async fn cancel_run_interrupts_streaming_and_cleans_up() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["chunk1".into(), "chunk2".into(), "chunk3".into()],
                thinking: None,
                delay_ms: 250,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .submit_prompt(submit_params("Slow task"), StreamSink::Mpsc(tx))
            .await
            .unwrap();

        // Wait until first event arrives, then cancel.
        let _ = rx.recv().await;
        assert!(state.cancel_run());

        let mut completed_status = None;
        while let Some(env) = rx.recv().await {
            if let DesktopStreamEnvelope::RunCompleted { status, .. } = env {
                completed_status = Some(status);
                break;
            }
        }
        assert_eq!(completed_status.as_deref(), Some("cancelled"));
        assert!(!state.get_bootstrap_state().await.run_active);
    }

    #[tokio::test]
    async fn manual_approval_round_trip_and_mode_switch_invalidation() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        std::fs::write(workspace.join("notes.txt"), "hello desktop").ok();
        let cfg = test_config_with_workspace(&home, &workspace, "manual");
        std::fs::write(workspace.join("notes.txt"), "hello desktop").unwrap();

        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
        Arc::new(QueueModel::new(vec![
            vec![ModelUpdate::Finished {
                items: vec![HistoryItem::ToolCall(ToolCall {
                    call_id: "call_todo_1".into(),
                    name: "todo_write".into(),
                    arguments: r#"{"todos":[{"id":"1","content":"Verify approval","status":"in_progress"}]}"#.into(),
                })],
                usage: None,
            }],
            vec![ModelUpdate::Finished {
                items: vec![HistoryItem::ToolCall(ToolCall {
                    call_id: "call_todo_2".into(),
                    name: "todo_write".into(),
                    arguments: r#"{"todos":[{"id":"1","content":"Verify approval","status":"completed"}]}"#.into(),
                })],
                usage: None,
            }],
            vec![
                ModelUpdate::TextDelta("Completed after mode switch".into()),
                ModelUpdate::Finished {
                    items: vec![HistoryItem::AssistantText(
                        "Completed after mode switch".into(),
                    )],
                    usage: None,
                },
            ],
        ]))
    }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .submit_prompt(submit_params("Read notes"), StreamSink::Mpsc(tx))
            .await
            .unwrap();

        // 1. First approval arrives -> approve via reply_approval.
        let first_approval = loop {
            match rx.recv().await.expect("channel should remain open") {
                DesktopStreamEnvelope::ApprovalNeeded(req) => break req,
                DesktopStreamEnvelope::RunCompleted { error, status, .. } => {
                    panic!("unexpected early run completion ({status}): {error:?}");
                }
                _ => {}
            }
        };
        assert_eq!(first_approval.call_id, "call_todo_1");
        state
            .reply_approval(&first_approval.approval_id, &first_approval.call_id, true)
            .unwrap();

        // 2. Second approval arrives -> switch mode to Plan while pending;
        // pending approval must be invalidated as stale_approval.
        let second_approval = loop {
            match rx.recv().await.expect("channel should remain open") {
                DesktopStreamEnvelope::ApprovalNeeded(req) => break req,
                DesktopStreamEnvelope::RunCompleted { error, status, .. } => {
                    panic!("unexpected early run completion ({status}): {error:?}");
                }
                _ => {}
            }
        };
        let mode_state = state.set_work_mode(WorkModeDto::Plan).await.unwrap();
        assert!(mode_state.active_run);
        assert!(
            mode_state.current == WorkModeDto::Plan
                || mode_state.pending == Some(WorkModeDto::Plan),
            "expected Plan to be current or pending, got {mode_state:?}"
        );
        let stale_err = state
            .reply_approval(&second_approval.approval_id, &second_approval.call_id, true)
            .expect_err("replying to mode-invalidated approval must fail");
        assert_eq!(stale_err.code, "stale_approval");

        let mut completed = None;
        while let Some(env) = rx.recv().await {
            if let DesktopStreamEnvelope::RunCompleted { status, .. } = env {
                completed = Some(status);
                break;
            }
        }
        assert_eq!(completed.as_deref(), Some("completed"));
        assert_eq!(
            state.get_bootstrap_state().await.work_mode,
            WorkModeDto::Plan
        );
    }

    #[tokio::test]
    async fn ask_user_input_round_trip_delivers_answer() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");

        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(QueueModel::new(vec![
                vec![ModelUpdate::Finished {
                    items: vec![HistoryItem::ToolCall(ToolCall {
                        call_id: "call_ask".into(),
                        name: "ask_user".into(),
                        arguments:
                            r#"{"question":"Which crate?","options":["crate-alpha","crate-beta"]}"#
                                .into(),
                    })],
                    usage: None,
                }],
                vec![
                    ModelUpdate::TextDelta("Chose crate-alpha.".into()),
                    ModelUpdate::Finished {
                        items: vec![HistoryItem::AssistantText("Chose crate-alpha.".into())],
                        usage: None,
                    },
                ],
            ]))
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .submit_prompt(submit_params("Clarify target"), StreamSink::Mpsc(tx))
            .await
            .unwrap();

        let input_req = loop {
            match rx.recv().await.expect("channel should remain open") {
                DesktopStreamEnvelope::InputNeeded(req) => break req,
                DesktopStreamEnvelope::RunCompleted { error, status, .. } => {
                    panic!("unexpected early completion ({status}): {error:?}");
                }
                _ => {}
            }
        };
        assert_eq!(input_req.question, "Which crate?");
        state
            .reply_input(&input_req.input_id, Some("crate-alpha".into()))
            .unwrap();

        let mut saw_tool_ok = false;
        let mut completed_status = None;
        let mut completed_error = None;
        while let Some(env) = rx.recv().await {
            match env {
                DesktopStreamEnvelope::SchemaEvent(ev) => {
                    if let soyo_ipc::types::SchemaEventDto::ToolFinished { result, .. } = ev.payload
                    {
                        saw_tool_ok = result.ok && result.formatted.contains("crate-alpha");
                    }
                }
                DesktopStreamEnvelope::RunCompleted { status, error, .. } => {
                    completed_status = Some(status);
                    completed_error = error;
                    break;
                }
                _ => {}
            }
        }
        assert!(saw_tool_ok);
        assert_eq!(
            completed_status.as_deref(),
            Some("completed"),
            "unexpected completion error: {completed_error:?}"
        );
    }

    #[tokio::test]
    async fn set_permission_mode_and_resume_session_work_when_idle() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");

        let state = HostService::with_config(cfg.clone()).with_test_model(Arc::new(|| {
            Arc::new(QueueModel::new(vec![vec![
                ModelUpdate::TextDelta("Saved answer".into()),
                ModelUpdate::Finished {
                    items: vec![HistoryItem::AssistantText("Saved answer".into())],
                    usage: None,
                },
            ]]))
        }));

        let perm = state
            .set_permission_mode(soyo_ipc::types::PermissionModeDto::Manual)
            .await
            .unwrap();
        assert_eq!(perm, soyo_ipc::types::PermissionModeDto::Manual);

        let (tx, mut rx) = mpsc::unbounded_channel();
        let submit_res = state
            .submit_prompt(submit_params("Persist me"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }
        drop(state);

        // Fresh state resumes the persisted session from SQLite.
        let fresh_state = HostService::with_config(cfg);
        let resumed = fresh_state
            .resume_session(&ResumeSessionDto {
                session_id: submit_res.session_id.clone(),
                accept_config_change: false,
                cwd_explicit: false,
                profile_explicit: false,
                mode_override: None,
                migrate_history: false,
            })
            .await
            .unwrap();
        let session = resumed.bootstrap.session.expect("session should resume");
        assert_eq!(session.id, submit_res.session_id);
        assert!(session.messages.iter().any(|m| m.text == "Saved answer"));
    }

    #[tokio::test]
    async fn attachment_protocol_enforces_scope_symlinks_and_safe_mime() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let state = HostService::with_config(cfg);

        // Stage a valid PNG-like file.
        let img_path = workspace.join("sample.png");
        std::fs::write(&img_path, b"\x89PNG\r\n\x1a\n").unwrap();
        let staged = state
            .stage_attachments(vec![img_path.to_string_lossy().into_owned()])
            .await
            .unwrap();
        assert_eq!(staged.len(), 1);
        assert_eq!(staged[0].mime, "image/png");

        // Protocol serves the staged draft cleanly with strict nosniff headers.
        let ok_resp = crate::attachment::resolve_attachment_request(
            state.attachment_scope.as_ref(),
            state.staged_drafts.as_ref(),
            "GET",
            &staged[0].preview_url,
        );
        assert_eq!(ok_resp.status, 200);
        assert_eq!(ok_resp.content_type, "image/png");

        // Legacy saya-attachment scheme alias resolves staged draft too.
        let legacy_uri = staged[0]
            .preview_url
            .replace("soyo-attachment://", "saya-attachment://");
        let legacy_resp = crate::attachment::resolve_attachment_request(
            state.attachment_scope.as_ref(),
            state.staged_drafts.as_ref(),
            "GET",
            &legacy_uri,
        );
        assert_eq!(legacy_resp.status, 200);

        // Reject path traversal & un-scoped session media requests.
        let traversal = crate::attachment::resolve_attachment_request(
            state.attachment_scope.as_ref(),
            state.staged_drafts.as_ref(),
            "GET",
            "soyo-attachment://localhost/draft/../../etc/passwd",
        );
        assert_eq!(traversal.status, 400);

        let no_session_media = crate::attachment::resolve_attachment_request(
            state.attachment_scope.as_ref(),
            state.staged_drafts.as_ref(),
            "GET",
            "soyo-attachment://localhost/media/01930000-0000-7000-8000-000000000001?ref=soyo-media://obj",
        );
        assert_eq!(no_session_media.status, 403);

        // Reject symlinks during staging.
        #[cfg(unix)]
        {
            let link_path = workspace.join("link.png");
            std::os::unix::fs::symlink(&img_path, &link_path).unwrap();
            let err = state
                .stage_attachments(vec![link_path.to_string_lossy().into_owned()])
                .await
                .unwrap_err();
            assert_eq!(err.code, "attachment_denied");
        }
    }

    #[tokio::test]
    async fn module_toggles_and_settings_update_bootstrap() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let alt_ws = root.path().join("alt_workspace");
        std::fs::create_dir_all(&alt_ws).unwrap();
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let state = HostService::with_config(cfg);

        let modules = state.set_module_enabled("browser", false).await.unwrap();
        let browser = modules.iter().find(|m| m.module == "browser").unwrap();
        assert!(!browser.enabled);
        assert_eq!(browser.source, "module_store");

        let boot = state
            .set_thinking_effort(Some("high".into()))
            .await
            .unwrap();
        assert_eq!(boot.thinking_effort.as_deref(), Some("high"));

        let boot = state
            .set_sandbox_backend(soyo_ipc::types::SandboxBackendDto::Host)
            .await
            .unwrap();
        assert_eq!(boot.sandbox_backend, "host");

        let boot = state.set_autocompact(true, Some(260_000)).await.unwrap();
        assert_eq!(boot.auto_compact_trigger_tokens, Some(260_000));

        let boot = state
            .set_workspace(&alt_ws.to_string_lossy())
            .await
            .unwrap();
        assert_eq!(
            std::path::Path::new(&boot.workspace),
            alt_ws.canonicalize().unwrap()
        );
    }

    #[tokio::test]
    async fn credentials_import_and_revoke_never_expose_secret_values() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&workspace).unwrap();
        let secret_plaintext = "sk-test-secret-token-never-leak-98765";
        let cfg_path = home.join("config.toml");
        std::fs::write(
            &cfg_path,
            r#"
schema_version = 1

[defaults]
profile = "fixture"

[profiles.fixture]
protocol = "openai-chat-completions"
base_url = "http://127.0.0.1:9/v1"
model = "fixture-model"
auth = "none"
context_window_tokens = 400000
max_output_tokens = 4096

[mcp.servers.docs]
enabled = true

[mcp.servers.docs.transport]
type = "http"
endpoint = "https://mcp.example.com/sse"
bearer_env = "MCP_SECRET_TOKEN"
scopes = ["docs:read"]
"#,
        )
        .unwrap();
        let cfg = config::load(
            Overrides {
                config: Some(cfg_path),
                cwd: Some(workspace.clone()),
                ..Default::default()
            },
            Environment::from_pairs([
                ("HOME".into(), home.as_os_str().to_owned()),
                ("MCP_SECRET_TOKEN".into(), secret_plaintext.into()),
            ]),
            &workspace,
        )
        .unwrap();

        let state = HostService::with_config(cfg);
        let imported = state
            .import_credential("docs", "MCP_SECRET_TOKEN", vec!["docs:read".into()], true)
            .await
            .unwrap();
        assert_eq!(imported.server, "docs");
        assert!(!imported.revoked);

        let listed = state.list_credentials().await.unwrap();
        let encoded = serde_json::to_string(&listed).unwrap();
        assert!(!encoded.contains(secret_plaintext));
        assert!(listed.iter().any(|c| c.reference == imported.reference));

        assert!(state.revoke_credential(&imported.reference).await.unwrap());
        let listed_after = state.list_credentials().await.unwrap();
        let revoked_item = listed_after
            .iter()
            .find(|c| c.reference == imported.reference)
            .unwrap();
        assert!(revoked_item.revoked);
    }

    #[tokio::test]
    async fn memory_admin_two_phase_and_session_export_work_end_to_end() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");

        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(QueueModel::new(vec![vec![
                ModelUpdate::TextDelta("Exportable reply".into()),
                ModelUpdate::Finished {
                    items: vec![HistoryItem::AssistantText("Exportable reply".into())],
                    usage: None,
                },
            ]]))
        }));

        // Memory query + two-phase backup export prepare -> confirm.
        let query = state.query_memory("list").await.unwrap();
        assert!(query.data.get("entries").is_some());

        let mem_backup_path = root.path().join("memory-backup.json");
        let prepared = state
            .prepare_memory_action(&format!("export {}", mem_backup_path.display()))
            .await
            .unwrap();
        let confirmed = state
            .confirm_memory_action(&prepared.action_id)
            .await
            .unwrap();
        assert!(confirmed.result.is_object());
        assert!(mem_backup_path.exists());

        // Create and run a session, then export as Markdown and JSON.
        let (tx, mut rx) = mpsc::unbounded_channel();
        let submit = state
            .submit_prompt(submit_params("Run before export"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }

        let md_path = workspace.join("session-export.md");
        let md_res = state
            .export_session(
                Some(submit.session_id.clone()),
                &md_path.to_string_lossy(),
                soyo_ipc::types::ExportFormatDto::Markdown,
                soyo_ipc::types::ExportScopeDto::Transcript,
                true,
            )
            .await
            .unwrap();
        assert!(md_res.bytes > 0);
        let md_text = std::fs::read_to_string(&md_path).unwrap();
        assert!(md_text.contains("Exportable reply"));
    }

    /// `run_prompt` (`soyo run` over socket): raw schema-v1 envelopes instead
    /// of desktop DTOs, synthetic `session.created` first, `run.finished`
    /// carrying a full `RunResult`, and recovery counts on the response.
    #[tokio::test]
    async fn run_prompt_streams_raw_schema_events_and_finished_result() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["Hello ".into(), "socket!".into()],
                thinking: Some("pondering".into()),
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let res = state
            .run_prompt(
                soyo_ipc::types::RunPromptParams {
                    prompt: "Say hello".into(),
                    ..Default::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .unwrap();
        assert_eq!(res.action, "started");
        assert_eq!(res.recovered_runs, Some(0));
        assert_eq!(res.recovered_tools, Some(0));

        let mut saw_session_created = false;
        let mut deltas = String::new();
        let mut finished: Option<serde_json::Value> = None;
        let mut completed_status = None;
        let mut event_count = 0usize;
        while let Some(env) = rx.recv().await {
            match env {
                DesktopStreamEnvelope::RawSchemaEvent { event } => {
                    event_count += 1;
                    let parsed: soyo_core::contract::Event =
                        serde_json::from_value(event).expect("valid schema-v1 event");
                    assert_eq!(parsed.schema_version, 1);
                    match parsed.payload {
                        soyo_core::contract::EventPayload::SessionCreated { .. } => {
                            saw_session_created = true;
                        }
                        soyo_core::contract::EventPayload::ModelTextDelta { text, .. } => {
                            deltas.push_str(&text);
                        }
                        soyo_core::contract::EventPayload::RunFinished(result) => {
                            finished = Some(serde_json::to_value(result).unwrap());
                        }
                        _ => {}
                    }
                }
                DesktopStreamEnvelope::RunCompleted { status, .. } => {
                    completed_status = Some(status);
                    break;
                }
                // Raw runs must not leak the desktop event projection.
                // Thinking/Context still flow — interactive clients need the
                // aux channels; headless consumers ignore them.
                DesktopStreamEnvelope::SchemaEvent(_) => {
                    panic!("raw run_prompt must not emit SchemaEvent frames");
                }
                _ => {}
            }
        }
        assert!(saw_session_created, "first event must be session.created");
        assert!(event_count > 2);
        assert_eq!(deltas, "Hello socket!");
        assert_eq!(completed_status.as_deref(), Some("completed"));
        let result = finished.expect("run.finished must arrive as a raw event");
        assert_eq!(result["status"], "completed");
        assert_eq!(result["text"], "Hello socket!");
    }

    /// Sequential `soyo run --session` against a session the helper already
    /// holds prepared must not deadlock on the helper's own session lock —
    /// the held `Prepared` is released before re-resuming the same id.
    #[tokio::test]
    async fn run_prompt_reuses_held_session_lock_for_same_session_id() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["ok".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let first = state
            .run_prompt(
                soyo_ipc::types::RunPromptParams {
                    prompt: "one".into(),
                    ..Default::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .unwrap();
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }

        let (tx, mut rx) = mpsc::unbounded_channel();
        let second = state
            .run_prompt(
                soyo_ipc::types::RunPromptParams {
                    prompt: "two".into(),
                    session_id: Some(first.session_id.clone()),
                    ..Default::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .expect("same-session run must not hit the helper-held lock");
        assert_eq!(second.action, "started");
        assert_eq!(second.session_id, first.session_id);
        let mut completed = None;
        while let Some(env) = rx.recv().await {
            if let DesktopStreamEnvelope::RunCompleted { status, .. } = env {
                completed = Some(status);
                break;
            }
        }
        assert_eq!(completed.as_deref(), Some("completed"));
    }

    /// Headless `run_prompt` (`interactive: false`): approval requests never
    /// reach the wire — the runtime ends `needs_confirmation` like the
    /// in-process CLI without a terminal.
    #[tokio::test]
    async fn run_prompt_headless_ends_needs_confirmation() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "manual");
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(QueueModel::new(vec![vec![ModelUpdate::Finished {
                items: vec![HistoryItem::ToolCall(ToolCall {
                    call_id: "call_todo_1".into(),
                    name: "todo_write".into(),
                    arguments: r#"{"todos":[{"id":"1","content":"Check","status":"in_progress"}]}"#
                        .into(),
                })],
                usage: None,
            }]]))
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .run_prompt(
                soyo_ipc::types::RunPromptParams {
                    prompt: "Update todos".into(),
                    interactive: false,
                    ..Default::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .unwrap();

        let mut completed_status = None;
        let mut finished_status = None;
        while let Some(env) = rx.recv().await {
            match env {
                DesktopStreamEnvelope::RawSchemaEvent { event } => {
                    let parsed: soyo_core::contract::Event = serde_json::from_value(event).unwrap();
                    if let soyo_core::contract::EventPayload::RunFinished(result) = parsed.payload {
                        finished_status =
                            Some(serde_json::to_value(result.status).unwrap().to_string());
                    }
                }
                DesktopStreamEnvelope::ApprovalNeeded(_)
                | DesktopStreamEnvelope::InputNeeded(_) => {
                    panic!("headless run must not emit interaction requests");
                }
                DesktopStreamEnvelope::RunCompleted { status, .. } => {
                    completed_status = Some(status);
                    break;
                }
                _ => {}
            }
        }
        // RunCompleted.status keeps the existing debug-lowercase convention
        // desktop consumers already parse; the raw run.finished event carries
        // the snake_case RunStatus the CLI maps to exit codes.
        assert_eq!(completed_status.as_deref(), Some("needsconfirmation"));
        assert_eq!(finished_status.as_deref(), Some("\"needs_confirmation\""));
    }

    /// Interactive `run_prompt`: approval requests cross the socket and
    /// `reply_approval` unblocks the run, matching the desktop interaction
    /// contract on the same transport.
    #[tokio::test]
    async fn run_prompt_interactive_approval_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "manual");
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(QueueModel::new(vec![
                vec![ModelUpdate::Finished {
                    items: vec![HistoryItem::ToolCall(ToolCall {
                        call_id: "call_todo_1".into(),
                        name: "todo_write".into(),
                        arguments:
                            r#"{"todos":[{"id":"1","content":"Check","status":"completed"}]}"#
                                .into(),
                    })],
                    usage: None,
                }],
                vec![
                    ModelUpdate::TextDelta("Approved and done".into()),
                    ModelUpdate::Finished {
                        items: vec![HistoryItem::AssistantText("Approved and done".into())],
                        usage: None,
                    },
                ],
            ]))
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .run_prompt(
                soyo_ipc::types::RunPromptParams {
                    prompt: "Update todos".into(),
                    interactive: true,
                    ..Default::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .unwrap();

        let mut completed_status = None;
        while let Some(env) = rx.recv().await {
            match env {
                DesktopStreamEnvelope::ApprovalNeeded(req) => {
                    state
                        .reply_approval(&req.approval_id, &req.call_id, true)
                        .unwrap();
                }
                DesktopStreamEnvelope::RunCompleted { status, .. } => {
                    completed_status = Some(status);
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(completed_status.as_deref(), Some("completed"));
    }

    struct GateModel {
        entered: mpsc::UnboundedSender<tokio::sync::oneshot::Sender<()>>,
    }

    struct GateStream {
        release: Option<tokio::sync::oneshot::Receiver<()>>,
        done: bool,
    }

    impl Model for GateModel {
        fn start<'a>(
            &'a self,
            _request: &'a ModelRequest,
            _cancel: &'a dyn Cancellation,
        ) -> Operation<'a, Box<dyn ModelStream>> {
            let entered = self.entered.clone();
            Box::pin(async move {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let _ = entered.send(tx);
                Ok(Box::new(GateStream {
                    release: Some(rx),
                    done: false,
                }) as Box<dyn ModelStream>)
            })
        }
    }

    impl ModelStream for GateStream {
        fn next<'a>(
            &'a mut self,
            cancel: &'a dyn Cancellation,
        ) -> Operation<'a, Option<ModelUpdate>> {
            Box::pin(async move {
                if self.done {
                    return Ok(None);
                }
                if let Some(rx) = self.release.take() {
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => {
                            return Err(BoundaryError::new("cancelled", "model stream cancelled"));
                        }
                        _ = rx => {}
                    }
                }
                self.done = true;
                Ok(Some(ModelUpdate::Finished {
                    items: vec![HistoryItem::AssistantText("unblocked".into())],
                    usage: None,
                }))
            })
        }
    }

    /// QueueModel whose first request blocks until the test releases it, so a
    /// run can be parked mid-flight (before it raises any approval) while the
    /// test manipulates connection state.
    struct GatedQueueModel {
        turns: Mutex<VecDeque<Vec<ModelUpdate>>>,
        entered: mpsc::UnboundedSender<tokio::sync::oneshot::Sender<()>>,
        gated: std::sync::atomic::AtomicBool,
    }

    impl GatedQueueModel {
        fn new(
            turns: Vec<Vec<ModelUpdate>>,
            entered: mpsc::UnboundedSender<tokio::sync::oneshot::Sender<()>>,
        ) -> Self {
            Self {
                turns: Mutex::new(VecDeque::from(turns)),
                entered,
                gated: std::sync::atomic::AtomicBool::new(true),
            }
        }
    }

    struct GatedQueueStream {
        release: Option<tokio::sync::oneshot::Receiver<()>>,
        updates: VecDeque<ModelUpdate>,
    }

    impl Model for GatedQueueModel {
        fn start<'a>(
            &'a self,
            _request: &'a ModelRequest,
            _cancel: &'a dyn Cancellation,
        ) -> Operation<'a, Box<dyn ModelStream>> {
            let entered = self.entered.clone();
            let gated = self.gated.swap(false, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                let release = if gated {
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    let _ = entered.send(tx);
                    Some(rx)
                } else {
                    None
                };
                let updates = self.turns.lock().unwrap().pop_front().unwrap_or_default();
                Ok(Box::new(GatedQueueStream {
                    release,
                    updates: VecDeque::from(updates),
                }) as Box<dyn ModelStream>)
            })
        }
    }

    impl ModelStream for GatedQueueStream {
        fn next<'a>(
            &'a mut self,
            cancel: &'a dyn Cancellation,
        ) -> Operation<'a, Option<ModelUpdate>> {
            Box::pin(async move {
                if let Some(rx) = self.release.take() {
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => {
                            return Err(BoundaryError::new("cancelled", "model stream cancelled"));
                        }
                        _ = rx => {}
                    }
                }
                Ok(self.updates.pop_front())
            })
        }
    }

    async fn wait_completed(rx: &mut mpsc::UnboundedReceiver<DesktopStreamEnvelope>) -> String {
        while let Some(env) = rx.recv().await {
            if let DesktopStreamEnvelope::RunCompleted { status, .. } = env {
                return status;
            }
        }
        panic!("stream ended without RunCompleted");
    }

    #[tokio::test]
    async fn multi_client_runs_isolate_ownership_and_enforce_cap() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
        let state = HostService::with_config(cfg).with_test_model(Arc::new(move || {
            Arc::new(GateModel {
                entered: entered_tx.clone(),
            })
        }));

        // Creating a session on conn 2 must not disturb conn 1's active binding (R-15).
        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let _s2_unused = state.new_session_for(2, None, None).await.unwrap();
        let s1_state = state.get_run_state_for(1, None).await.unwrap();
        assert!(!s1_state.active_run);

        let mut sessions = vec![s1.id.clone()];
        for conn in 2..=MAX_CONCURRENT_RUNS + 1 {
            let s = state
                .new_session_for(conn as u64, None, None)
                .await
                .unwrap();
            sessions.push(s.id);
        }

        let mut streams = Vec::new();
        let mut releases = Vec::new();
        for (idx, sid) in sessions.iter().take(MAX_CONCURRENT_RUNS).enumerate() {
            let conn_id = (idx + 1) as u64;
            let (tx, rx) = mpsc::unbounded_channel();
            state
                .submit_prompt_for(
                    ClientOwner {
                        conn_id,
                        request_id: (idx + 10) as u64,
                    },
                    SubmitPromptParams {
                        prompt: format!("run {conn_id}"),
                        session_id: Some(sid.clone()),
                        ..SubmitPromptParams::default()
                    },
                    StreamSink::Mpsc(tx),
                )
                .await
                .unwrap();
            streams.push(rx);
            releases.push(entered_rx.recv().await.unwrap());
        }

        // Cross-connection steer and compaction against conn 1's active session are denied.
        let steer_err = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 2,
                    request_id: 99,
                },
                SubmitPromptParams {
                    prompt: "hijack".into(),
                    session_id: Some(sessions[0].clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(mpsc::unbounded_channel().0),
            )
            .await
            .unwrap_err();
        assert_eq!(steer_err.code, "session_changed");

        let compact_err = state
            .compact_session_for(
                ClientOwner {
                    conn_id: 2,
                    request_id: 100,
                },
                Some(&sessions[0]),
                false,
                StreamSink::Mpsc(mpsc::unbounded_channel().0),
            )
            .await
            .unwrap_err();
        assert_eq!(compact_err.code, "run_active");

        // 5th concurrent run exceeds MAX_CONCURRENT_RUNS (4).
        let cap_err = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: (MAX_CONCURRENT_RUNS + 1) as u64,
                    request_id: 101,
                },
                SubmitPromptParams {
                    prompt: "fifth".into(),
                    session_id: Some(sessions[MAX_CONCURRENT_RUNS].clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(mpsc::unbounded_channel().0),
            )
            .await
            .unwrap_err();
        assert_eq!(cap_err.code, "run_active");

        for rel in releases {
            let _ = rel.send(());
        }
        for mut rx in streams {
            assert_eq!(wait_completed(&mut rx).await, "completed");
        }
    }

    #[tokio::test]
    async fn cross_connection_cannot_reply_to_other_clients_approval_or_input() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "manual");
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(QueueModel::new(vec![
                vec![ModelUpdate::Finished {
                    items: vec![HistoryItem::ToolCall(ToolCall {
                        call_id: "call_todo".into(),
                        name: "todo_write".into(),
                        arguments:
                            r#"{"todos":[{"id":"1","content":"Check","status":"completed"}]}"#
                                .into(),
                    })],
                    usage: None,
                }],
                vec![ModelUpdate::Finished {
                    items: vec![HistoryItem::ToolCall(ToolCall {
                        call_id: "call_ask".into(),
                        name: "ask_user".into(),
                        arguments: r#"{"question":"Pick one"}"#.into(),
                    })],
                    usage: None,
                }],
                vec![
                    ModelUpdate::TextDelta("Done".into()),
                    ModelUpdate::Finished {
                        items: vec![HistoryItem::AssistantText("Done".into())],
                        usage: None,
                    },
                ],
            ]))
        }));

        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 1,
                },
                SubmitPromptParams {
                    prompt: "run".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .unwrap();

        let approval = loop {
            match rx.recv().await.unwrap() {
                DesktopStreamEnvelope::ApprovalNeeded(req) => break req,
                DesktopStreamEnvelope::RunCompleted { status, error, .. } => {
                    panic!("unexpected early completion {status}: {error:?}");
                }
                _ => {}
            }
        };
        let err = state
            .reply_approval_for(2, &approval.approval_id, &approval.call_id, true)
            .unwrap_err();
        assert_eq!(err.code, "unauthorized_client");
        state
            .reply_approval_for(1, &approval.approval_id, &approval.call_id, true)
            .unwrap();

        let input = loop {
            match rx.recv().await.unwrap() {
                DesktopStreamEnvelope::ApprovalNeeded(req) => {
                    state
                        .reply_approval_for(1, &req.approval_id, &req.call_id, true)
                        .unwrap();
                }
                DesktopStreamEnvelope::InputNeeded(req) => break req,
                DesktopStreamEnvelope::RunCompleted { status, error, .. } => {
                    panic!("unexpected early completion {status}: {error:?}");
                }
                _ => {}
            }
        };
        let err = state
            .reply_input_for(2, &input.input_id, Some("answer".into()))
            .unwrap_err();
        assert_eq!(err.code, "unauthorized_client");
        state
            .reply_input_for(1, &input.input_id, Some("answer".into()))
            .unwrap();
        assert_eq!(wait_completed(&mut rx).await, "completed");
    }

    #[tokio::test]
    async fn scoped_cancel_and_disconnect_only_affect_owned_runs() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
        let state = HostService::with_config(cfg).with_test_model(Arc::new(move || {
            Arc::new(GateModel {
                entered: entered_tx.clone(),
            })
        }));

        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let s2 = state.new_session_for(2, None, None).await.unwrap();

        let (tx1, mut rx1) = mpsc::unbounded_channel();
        let r1 = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 11,
                },
                SubmitPromptParams {
                    prompt: "first".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx1),
            )
            .await
            .unwrap();
        let _rel1 = entered_rx.recv().await.unwrap();

        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let _r2 = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 2,
                    request_id: 22,
                },
                SubmitPromptParams {
                    prompt: "second".into(),
                    session_id: Some(s2.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx2),
            )
            .await
            .unwrap();
        let rel2 = entered_rx.recv().await.unwrap();

        assert!(!state.cancel_request(2, 11));
        assert!(state.cancel_request(1, 11));
        let status1 = wait_completed(&mut rx1).await;
        assert_ne!(status1, "completed");

        let _ = rel2.send(());
        assert_eq!(wait_completed(&mut rx2).await, "completed");

        // Now test cancel_run_for(conn, Some(run_id)) and disconnect isolation.
        let (tx1b, mut rx1b) = mpsc::unbounded_channel();
        let r1b = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 12,
                },
                SubmitPromptParams {
                    prompt: "first again".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx1b),
            )
            .await
            .unwrap();
        let _rel1b = entered_rx.recv().await.unwrap();

        let (tx2b, mut rx2b) = mpsc::unbounded_channel();
        let _r2b = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 2,
                    request_id: 23,
                },
                SubmitPromptParams {
                    prompt: "second again".into(),
                    session_id: Some(s2.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx2b),
            )
            .await
            .unwrap();
        let rel2b = entered_rx.recv().await.unwrap();

        assert!(state.cancel_run_for(1, Some(&r1b.run_id)));
        assert_ne!(wait_completed(&mut rx1b).await, "completed");

        // Disconnect conn 1 while conn 2's run is still active: conn 2 completes cleanly.
        state.on_client_disconnected(1).await;
        let _ = rel2b.send(());
        assert_eq!(wait_completed(&mut rx2b).await, "completed");
        let _ = r1.run_id;
    }

    /// D-107 core assertion the pre-fix matrix dodged: a run owned by a
    /// connection that drops must itself survive to completion. The model is
    /// gated, so the run is guaranteed mid-flight when the disconnect lands;
    /// only after the disconnect do we release the gate and require a clean
    /// `completed` terminal — proof the run was not cancelled.
    #[tokio::test]
    async fn disconnected_connections_own_run_continues_to_completion() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
        let state = HostService::with_config(cfg).with_test_model(Arc::new(move || {
            Arc::new(GateModel {
                entered: entered_tx.clone(),
            })
        }));

        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let (tx1, mut rx1) = mpsc::unbounded_channel();
        let result = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 11,
                },
                SubmitPromptParams {
                    prompt: "survive disconnect".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx1),
            )
            .await
            .unwrap();
        // The model is inside its gate: the run is genuinely in flight.
        let release = entered_rx.recv().await.unwrap();

        // Drop the owning connection mid-run. D-107: this must not cancel.
        state.on_client_disconnected(1).await;

        // Only now open the gate. If the disconnect had cancelled, the model
        // stream would already have been torn down and the terminal status
        // would be `cancelled`/`failed`, not `completed`.
        let _ = release.send(());
        assert_eq!(wait_completed(&mut rx1).await, "completed");

        // The session no longer reports an active run, and its final state is
        // the persisted completion — the run outlived its connection.
        let run_state = state.get_run_state_for(2, Some(&s1.id)).await.unwrap();
        assert!(!run_state.active_run);
        let _ = result.run_id;
    }

    /// A pending approval raised before the disconnect is settled by refusal
    /// (not left dangling), while the run still is not cancelled outright.
    #[tokio::test]
    async fn disconnect_settles_pending_approval_by_refusal() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "manual");
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(QueueModel::new(vec![
                vec![ModelUpdate::Finished {
                    items: vec![HistoryItem::ToolCall(ToolCall {
                        call_id: "call_todo".into(),
                        name: "todo_write".into(),
                        arguments:
                            r#"{"todos":[{"id":"1","content":"Check","status":"completed"}]}"#
                                .into(),
                    })],
                    usage: None,
                }],
                vec![
                    ModelUpdate::TextDelta("Done".into()),
                    ModelUpdate::Finished {
                        items: vec![HistoryItem::AssistantText("Done".into())],
                        usage: None,
                    },
                ],
            ]))
        }));

        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let (tx1, mut rx1) = mpsc::unbounded_channel();
        state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 11,
                },
                SubmitPromptParams {
                    prompt: "approval then disconnect".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx1),
            )
            .await
            .unwrap();

        // Wait for the approval prompt, then drop the connection instead of
        // answering. The refusal lets the runtime continue past the gate.
        loop {
            match rx1.recv().await.unwrap() {
                DesktopStreamEnvelope::ApprovalNeeded(_) => break,
                DesktopStreamEnvelope::RunCompleted { status, error, .. } => {
                    panic!("unexpected early completion {status}: {error:?}");
                }
                _ => {}
            }
        }
        state.on_client_disconnected(1).await;

        // The run settles the pending approval by refusal and continues; it is
        // not cancelled. Whatever the policy does with a denied approval, the
        // terminal status must not be the cancellation marker.
        let status = wait_completed(&mut rx1).await;
        assert_ne!(status, "cancelled");
    }

    /// Review A-01: an approval raised AFTER the owner disconnected must be
    /// parked on the detached control, not under the dead conn_id — a new
    /// connection that adopts the session via `resume_session_for` then owns
    /// the run and can answer it. The pending approval is also replayed on
    /// the adopting bootstrap.
    #[tokio::test]
    async fn approval_after_disconnect_is_answerable_by_adopting_client() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "manual");
        let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
        let state = HostService::with_config(cfg).with_test_model(Arc::new(move || {
            Arc::new(GatedQueueModel::new(
                vec![
                    vec![ModelUpdate::Finished {
                        items: vec![HistoryItem::ToolCall(ToolCall {
                            call_id: "call_todo".into(),
                            name: "todo_write".into(),
                            arguments:
                                r#"{"todos":[{"id":"1","content":"Check","status":"completed"}]}"#
                                    .into(),
                        })],
                        usage: None,
                    }],
                    vec![
                        ModelUpdate::TextDelta("Done".into()),
                        ModelUpdate::Finished {
                            items: vec![HistoryItem::AssistantText("Done".into())],
                            usage: None,
                        },
                    ],
                ],
                entered_tx.clone(),
            ))
        }));

        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let (tx1, mut rx1) = mpsc::unbounded_channel();
        let submit = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 11,
                },
                SubmitPromptParams {
                    prompt: "approval then disconnect".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx1),
            )
            .await
            .unwrap();
        let run_id = submit.run_id.clone();
        // The model is gated inside its first stream: the run is mid-flight
        // but has not produced the tool call yet.
        let release = entered_rx.recv().await.unwrap();

        // Disconnect the owner BEFORE the run raises any approval: the run
        // keeps executing and parks the eventual approval on the detached
        // control, with no live connection it could be answered from.
        state.on_client_disconnected(1).await;
        let _ = release.send(());

        // Drain the orphan stream until the run parks an approval. The
        // detached control owns the pending entry, ownerless.
        let parked = loop {
            match rx1.recv().await.unwrap() {
                DesktopStreamEnvelope::ApprovalNeeded(req) => break req,
                DesktopStreamEnvelope::RunCompleted { status, error, .. } => {
                    panic!("unexpected early completion {status}: {error:?}");
                }
                _ => {}
            }
        };

        // A different connection cannot answer without first adopting.
        let err = state
            .reply_approval_for(2, &parked.approval_id, &parked.call_id, true)
            .unwrap_err();
        assert_eq!(err.code, "unauthorized_client");

        // A new connection adopts the session: resume must succeed (the run
        // is detached, not owned by another live client), and the bootstrap
        // replays the pending approval so the adopter can answer it.
        let adopt = state
            .resume_session_for(
                2,
                &ResumeSessionDto {
                    session_id: s1.id.clone(),
                    accept_config_change: false,
                    cwd_explicit: false,
                    profile_explicit: false,
                    mode_override: None,
                    migrate_history: false,
                },
            )
            .await
            .unwrap();
        assert!(adopt.bootstrap.run_active);
        assert_eq!(
            adopt.bootstrap.active_run_id.as_deref(),
            Some(run_id.as_str())
        );
        let replayed = adopt
            .bootstrap
            .pending_approval
            .expect("bootstrap replays the parked approval for the adopter");
        assert_eq!(replayed.approval_id, parked.approval_id);
        assert_eq!(replayed.call_id, parked.call_id);

        // The adopting connection now owns the run and can answer.
        state
            .reply_approval_for(2, &parked.approval_id, &parked.call_id, true)
            .unwrap();
        let status = wait_completed(&mut rx1).await;
        assert_eq!(status, "completed");

        // The next bootstrap shows no active run and no pending approval.
        let final_boot = state.get_bootstrap_state_for(2, Some(&s1.id)).await;
        assert!(!final_boot.run_active);
        assert!(final_boot.pending_approval.is_none());
    }

    /// Review A-01: a run-active session that was detached by a disconnect
    /// must be adoptable (not rejected with `run_active`), and the adopter
    /// must be able to stop it via the Stop path (explicit run_id cancel).
    #[tokio::test]
    async fn run_active_session_is_adoptable_after_disconnect() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
        let state = HostService::with_config(cfg).with_test_model(Arc::new(move || {
            Arc::new(GateModel {
                entered: entered_tx.clone(),
            })
        }));

        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let (tx1, mut rx1) = mpsc::unbounded_channel();
        let submit = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 11,
                },
                SubmitPromptParams {
                    prompt: "long run".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx1),
            )
            .await
            .unwrap();
        let run_id = submit.run_id.clone();
        // The run is genuinely mid-flight.
        let _release = entered_rx.recv().await.unwrap();

        // Owner drops mid-run: the run is detached, still executing.
        state.on_client_disconnected(1).await;

        // Before the fix, `resume_session_for` rejected with `run_active`.
        // After: a new connection adopts the detached session.
        let adopt = state
            .resume_session_for(
                2,
                &ResumeSessionDto {
                    session_id: s1.id.clone(),
                    accept_config_change: false,
                    cwd_explicit: false,
                    profile_explicit: false,
                    mode_override: None,
                    migrate_history: false,
                },
            )
            .await
            .unwrap();
        assert!(adopt.bootstrap.run_active);
        assert_eq!(
            adopt.bootstrap.active_run_id.as_deref(),
            Some(run_id.as_str())
        );

        // The adopting connection stops the run by run_id (the desktop Stop
        // path now sends this). An unrelated third connection still cannot
        // cancel it: the run is owned again.
        assert!(!state.cancel_run_for(3, Some(&run_id)));
        assert!(state.cancel_run_for(2, Some(&run_id)));
        let status = wait_completed(&mut rx1).await;
        assert_ne!(status, "completed", "run was cancelled, not completed");
        assert_eq!(status, "cancelled");
    }

    /// Review A-01/A-13: while a run is detached, an explicit run_id cancel
    /// from ANY connection works (the escape hatch). Once adopted, only the
    /// new owner may cancel.
    #[tokio::test]
    async fn detached_run_explicit_cancel_is_connection_agnostic() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
        let state = HostService::with_config(cfg).with_test_model(Arc::new(move || {
            Arc::new(GateModel {
                entered: entered_tx.clone(),
            })
        }));

        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let (tx1, mut rx1) = mpsc::unbounded_channel();
        let submit = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 11,
                },
                SubmitPromptParams {
                    prompt: "orphan".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx1),
            )
            .await
            .unwrap();
        let run_id = submit.run_id.clone();
        let _release = entered_rx.recv().await.unwrap();

        // While still owned by conn 1, no other connection may cancel by id.
        assert!(!state.cancel_run_for(2, Some(&run_id)));
        // Owner still can.
        // (Don't actually cancel yet — let the disconnect detach it first.)

        state.on_client_disconnected(1).await;

        // Detached: any connection may cancel by run_id (D-107 escape hatch).
        assert!(state.cancel_run_for(2, Some(&run_id)));
        let status = wait_completed(&mut rx1).await;
        assert_eq!(status, "cancelled");
    }

    #[tokio::test]
    async fn usage_stats_buckets_runs_by_utc_offset_minutes() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["ok".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .submit_prompt(submit_params("count tokens"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        assert_eq!(wait_completed(&mut rx).await, "completed");

        let east = state.usage_stats(Some(30), Some(480)).await.unwrap();
        let west = state.usage_stats(Some(30), Some(-480)).await.unwrap();
        assert_eq!(east.days.len(), 1);
        assert_eq!(west.days.len(), 1);
        assert_eq!(east.days[0].day_start.rem_euclid(86_400), 57_600);
        assert_eq!(west.days[0].day_start.rem_euclid(86_400), 28_800);
    }

    #[tokio::test]
    async fn js_repl_toggle_persists_to_config_toml() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let cfg_path = cfg.config_path.clone();
        let state = HostService::with_config(cfg);

        let initial = state.get_experimental_settings().await.unwrap();
        assert!(!initial.js_repl_enabled);
        assert!(!initial.subagents_enabled);

        let updated = state.set_js_repl_enabled(true).await.unwrap();
        assert!(updated.js_repl_enabled);
        assert!(!updated.subagents_enabled);
        let text = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(text.contains("[js_repl]"), "{text}");
        assert!(text.contains("enabled = true"), "{text}");

        let again = state.set_js_repl_enabled(false).await.unwrap();
        assert!(!again.js_repl_enabled);
        let text = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(text.contains("enabled = false"), "{text}");
    }

    #[tokio::test]
    async fn subagents_toggle_persists_to_config_toml() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let cfg_path = cfg.config_path.clone();
        let state = HostService::with_config(cfg);

        let initial = state.get_experimental_settings().await.unwrap();
        assert!(!initial.subagents_enabled);

        let updated = state.set_subagents_enabled(true).await.unwrap();
        assert!(updated.subagents_enabled);
        let text = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(text.contains("[subagents]"), "{text}");
        assert!(text.contains("enabled = true"), "{text}");

        let again = state.set_subagents_enabled(false).await.unwrap();
        assert!(!again.subagents_enabled);
        let text = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(text.contains("enabled = false"), "{text}");
    }

    #[tokio::test]
    async fn goal_create_list_status_and_report_via_service() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg);

        let created = state
            .goal_create("ship it", vec!["it works".into()], None)
            .await
            .unwrap();
        assert_eq!(created.status, "draft");
        assert_eq!(created.objective, "ship it");
        assert_eq!(created.acceptance.len(), 1);

        let list = state.goal_list().await.unwrap();
        assert_eq!(list.len(), 1);

        let detail = state.goal_status(&created.goal_id).await.unwrap();
        assert_eq!(detail.goal_id, created.goal_id);
        assert!(state.goal_jobs().await.unwrap().is_empty());

        let report = state.goal_report(&created.goal_id, true).await.unwrap();
        assert!(report.content.contains(&created.goal_id));

        let err = state.goal_status("nope").await.unwrap_err();
        assert!(
            err.code == "invalid_args" || err.code == "not_found",
            "{}",
            err.code
        );
    }

    /// Archive/restore round-trip through the service: the session disappears
    /// from the default page, stays fully listed with `include_archived`, and
    /// restore brings it back — ordering fields are untouched.
    #[tokio::test]
    async fn archive_unarchive_roundtrip_via_service() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["archivable".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let res = state
            .submit_prompt(submit_params("make a session"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        let session_id = res.session_id.clone();
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }
        // Release the runtime's claim on the session before archiving.
        state
            .release_session_for(0, Some(session_id.as_str()))
            .await
            .unwrap();

        state.set_session_archived(&session_id, true).await.unwrap();
        let active_page = state.list_sessions_page(Some(1), false).await.unwrap();
        assert!(active_page.items.iter().all(|i| i.id != session_id));
        let full_page = state.list_sessions_page(Some(1), true).await.unwrap();
        let row = full_page
            .items
            .iter()
            .find(|i| i.id == session_id)
            .expect("archived session must still list with include_archived");
        assert!(row.archived_at.is_some());

        // Re-archiving keeps the first timestamp.
        let first_stamp = row.archived_at.unwrap();
        state.set_session_archived(&session_id, true).await.unwrap();
        let again = state.list_sessions_page(Some(1), true).await.unwrap();
        assert_eq!(
            again
                .items
                .iter()
                .find(|i| i.id == session_id)
                .unwrap()
                .archived_at,
            Some(first_stamp)
        );

        state
            .set_session_archived(&session_id, false)
            .await
            .unwrap();
        let restored = state.list_sessions_page(Some(1), false).await.unwrap();
        let row = restored
            .items
            .iter()
            .find(|i| i.id == session_id)
            .expect("restored session returns to the active page");
        assert!(row.archived_at.is_none());
    }

    /// Deleting a session removes it from every listing and fails closed when
    /// the id does not exist or is malformed.
    #[tokio::test]
    async fn delete_session_via_service_removes_rows_and_fails_closed() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["deletable".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let res = state
            .submit_prompt(submit_params("make a session"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        let session_id = res.session_id.clone();
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }
        state
            .release_session_for(0, Some(session_id.as_str()))
            .await
            .unwrap();

        state.delete_session(&session_id).await.unwrap();
        let page = state.list_sessions_page(Some(1), true).await.unwrap();
        assert!(page.items.iter().all(|i| i.id != session_id));
        // The durable record is gone as well.
        let record = state.get_session(&session_id).await.unwrap();
        assert!(record.is_null());

        // Deleting again reports a missing session rather than succeeding.
        let err = state.delete_session(&session_id).await.unwrap_err();
        assert_eq!(err.code, "session_not_found");
        // Malformed ids are rejected before touching storage.
        let err = state.delete_session("not-a-session-id").await.unwrap_err();
        assert_eq!(err.code, "invalid_session_id");
    }

    /// `X-01`: deleting a session removes the OutputStore objects it owned —
    /// published captures and media snapshots — while another session's
    /// objects survive untouched.
    #[tokio::test]
    async fn delete_session_cleans_up_owned_outputstore_objects() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let data_dir = cfg.data_dir.clone();
        let limits = cfg.output_capture.limits;
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["with artifacts".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let res = state
            .submit_prompt(submit_params("make a session"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        let session_id = res.session_id.clone();
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }
        state
            .release_session_for(0, Some(session_id.as_str()))
            .await
            .unwrap();

        // Plant owned artifacts the way tool capture would: one media
        // snapshot owned by the doomed session, one owned by a survivor.
        let registry = Arc::new(soyo_core::credentials::SecretRegistry::default());
        let outputs =
            soyo_core::output_store::OutputStore::open(data_dir.join("outputs"), limits, registry)
                .unwrap();
        let doomed_id: soyo_core::contract::SessionId =
            serde_json::from_value(serde_json::json!(session_id)).unwrap();
        let doomed = outputs
            .put_media(
                doomed_id,
                soyo_core::media::MediaKind::Image,
                "image/png",
                "doomed.png",
                b"doomed bytes",
            )
            .unwrap();
        let doomed_ref = doomed.reference.clone();
        drop(doomed);
        let survivor_id = soyo_core::contract::SessionId::new();
        let survivor = outputs
            .put_media(
                survivor_id,
                soyo_core::media::MediaKind::Image,
                "image/png",
                "survivor.png",
                b"survivor bytes",
            )
            .unwrap();
        let survivor_ref = survivor.reference.clone();
        drop(survivor);
        // Both objects load before the delete.
        assert!(outputs.load_media(doomed_id, &doomed_ref).is_ok());
        assert!(outputs.load_media(survivor_id, &survivor_ref).is_ok());

        state.delete_session(&session_id).await.unwrap();

        // The doomed session's object is gone; the survivor's is intact.
        let err = outputs.load_media(doomed_id, &doomed_ref).unwrap_err();
        assert_eq!(err.0.code, "media_unavailable", "{err:?}");
        assert!(
            outputs.load_media(survivor_id, &survivor_ref).is_ok(),
            "objects owned by other sessions must survive the delete"
        );
    }

    /// A session still tracked by a connection refuses both archive and
    /// delete with `session_busy`; release restores availability.
    #[tokio::test]
    async fn archive_and_delete_refuse_tracked_sessions() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["tracked".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let res = state
            .submit_prompt(submit_params("make a session"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        let session_id = res.session_id.clone();
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }
        // The slot is still tracked (no release) — both operations refuse.
        let err = state
            .set_session_archived(&session_id, true)
            .await
            .unwrap_err();
        assert_eq!(err.code, "session_busy");
        let err = state.delete_session(&session_id).await.unwrap_err();
        assert_eq!(err.code, "session_busy");

        state
            .release_session_for(0, Some(session_id.as_str()))
            .await
            .unwrap();
        state.set_session_archived(&session_id, true).await.unwrap();
    }

    /// X-02 regression: a draft first prompt (`session_id: None,
    /// create_new: true`) must never fall back to the connection's previously
    /// bound session and steer its active run — the helper has to create a
    /// brand-new session even while that older run is still live.
    #[tokio::test]
    async fn create_new_draft_prompt_never_steers_bound_session_run() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        let cfg = test_config_with_workspace(&home, &workspace, "auto");
        let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
        let state = HostService::with_config(cfg).with_test_model(Arc::new(move || {
            Arc::new(GateModel {
                entered: entered_tx.clone(),
            })
        }));

        // Connection 1 starts a long-running task in a session it owns.
        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let (tx1, mut rx1) = mpsc::unbounded_channel();
        state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 11,
                },
                SubmitPromptParams {
                    prompt: "long task".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx1),
            )
            .await
            .unwrap();
        let rel1 = entered_rx.recv().await.unwrap();

        // The same window enters draft state ("New session") and submits its
        // first prompt while the old run is still active. Without `create_new`
        // the helper falls back to the bound session and steers the run —
        // the user's new session would never exist. `create_new` must instead
        // bypass the binding and skip the steer fast-path entirely.
        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let res = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 12,
                },
                SubmitPromptParams {
                    prompt: "draft first prompt".into(),
                    session_id: None,
                    create_new: true,
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx2),
            )
            .await
            .unwrap();
        assert_eq!(res.action, "started");
        assert_ne!(
            res.session_id, s1.id,
            "draft first prompt must create a new session, not adopt the bound one"
        );
        let rel2 = entered_rx.recv().await.unwrap();

        // For contrast: the same submission without `create_new` keeps the
        // legacy behavior and steers the bound session's active run.
        let steered = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 13,
                },
                SubmitPromptParams {
                    prompt: "legacy steer".into(),
                    session_id: None,
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(mpsc::unbounded_channel().0),
            )
            .await
            .unwrap();
        // Connection 1 is now bound to the new session (start_run_ex rebinds),
        // so the legacy path steers that new session's active run.
        assert_eq!(steered.action, "steered");
        assert_eq!(steered.session_id, res.session_id);

        // The steered input becomes a continuation turn once the gated model
        // finishes: the runtime starts the model a third time and that gate
        // must be released for run2 to complete. run1 has no continuation —
        // its single turn ends with the first release.
        let _ = rel1.send(());
        let _ = rel2.send(());
        let rel3 = entered_rx.recv().await.unwrap();
        let _ = rel3.send(());
        assert_eq!(wait_completed(&mut rx1).await, "completed");
        assert_eq!(wait_completed(&mut rx2).await, "completed");
    }

    /// X-03 regression: deleting a session whose durable tasks are still
    /// non-terminal refuses with `session_busy` instead of stranding the rows
    /// in `tasks.sqlite3` (separate database, no cascade). Terminal-task
    /// sessions delete cleanly.
    #[tokio::test]
    async fn delete_session_refuses_when_live_tasks_reference_it() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let workspace = root.path().join("workspace");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&workspace).unwrap();
        let cfg_path = home.join("config.toml");
        std::fs::write(
            &cfg_path,
            r#"
schema_version = 1

[defaults]
profile = "fixture"
mode = "work"
permissions = "auto"

[profiles.fixture]
protocol = "openai-chat-completions"
base_url = "http://127.0.0.1:9/v1"
model = "fixture-model"
auth = "none"
context_window_tokens = 400000
max_output_tokens = 4096

[sandbox]
backend = "host"

[tasks]
enabled = true
"#,
        )
        .unwrap();
        let cfg = config::load(
            Overrides {
                config: Some(cfg_path),
                cwd: Some(workspace.clone()),
                ..Default::default()
            },
            Environment::from_pairs([("HOME".into(), home.as_os_str().to_owned())]),
            &workspace,
        )
        .unwrap();
        assert!(cfg.tasks.enabled);
        let state = HostService::with_config(cfg.clone()).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["task carrier".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        // Materialize a session through one prompt, then bind a queued task
        // row to it directly in the task store (submit_task creates its own
        // fresh session, which is not what this guard protects).
        let (tx, mut rx) = mpsc::unbounded_channel();
        let res = state
            .submit_prompt(submit_params("make a session"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        let session_id = res.session_id.clone();
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }
        state
            .release_session_for(0, Some(session_id.as_str()))
            .await
            .unwrap();

        let store = soyo_app::task_queue::open_task_store(&cfg).unwrap();
        let parsed = soyo_app::session::parse_id(&session_id).expect("session id parses");
        let task = soyo_core::task_queue::TaskRecord::new(soyo_core::task_queue::TaskSeed {
            session_id: parsed,
            workspace: workspace.clone(),
            profile: "fixture".into(),
            mode: soyo_core::contract::WorkMode::Work,
            permissions: soyo_core::contract::PermissionMode::Auto,
            input: "guard me".into(),
            now: "2026-11-30T00:00:00Z".into(),
        })
        .unwrap();
        let task_id = task.id;
        store.create(task).await.unwrap();

        // The live task refuses the delete.
        let err = state.delete_session(&session_id).await.unwrap_err();
        assert_eq!(err.code, "session_busy");
        assert!(
            err.message.contains("task"),
            "message should mention tasks: {}",
            err.message
        );

        // Cancelling the task (terminal) unblocks the delete.
        store
            .transition(
                task_id,
                soyo_core::task_queue::TaskStatus::Cancelled,
                "2026-11-30T00:01:00Z".into(),
            )
            .await
            .unwrap();
        state.delete_session(&session_id).await.unwrap();

        // After the delete, the terminal task row is untouched — only
        // non-terminal rows would have been orphaned.
        let remaining = store.load(task_id).await.unwrap();
        assert_eq!(
            remaining.status,
            soyo_core::task_queue::TaskStatus::Cancelled
        );
    }

    /// X-06 companion: releasing session A must never strip the connection's
    /// binding to session B it has since switched to — the desktop calls
    /// `release_session` for the session being left *after* the switch to the
    /// new session already rebound the connection.
    #[tokio::test]
    async fn release_of_previous_session_keeps_current_binding() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["switching".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        // s1 belongs to conn 1; s2 starts out on conn 2 so the binding game
        // below is exact: creating s2 on conn 1 would rebind the connection to
        // it immediately, and the explicit submit into s1 would then be
        // rejected as cross-binding (`session_changed`). conn 2 releases s2 at
        // once, making it resumable by conn 1 (a slot owned by another client
        // refuses resume with `session_busy`).
        let conn = ClientOwner {
            conn_id: 1,
            request_id: 1,
        };
        let s1 = state.new_session_for(1, None, None).await.unwrap();
        let s2 = state.new_session_for(2, None, None).await.unwrap();
        state.release_session_for(2, None).await.unwrap();

        // Bind conn 1 to s1, then switch it to s2 (resume rebinds).
        let (tx, mut rx) = mpsc::unbounded_channel();
        let res = state
            .submit_prompt_for(
                conn,
                SubmitPromptParams {
                    prompt: "work in s1".into(),
                    session_id: Some(s1.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .unwrap();
        assert_eq!(res.session_id, s1.id);
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }
        state
            .resume_session_for(
                1,
                &ResumeSessionDto {
                    session_id: s2.id.clone(),
                    accept_config_change: false,
                    cwd_explicit: false,
                    profile_explicit: false,
                    mode_override: None,
                    migrate_history: false,
                },
            )
            .await
            .unwrap();

        // Release the session being left — exactly what the desktop does
        // after a successful switch.
        state
            .release_session_for(1, Some(s1.id.as_str()))
            .await
            .unwrap();

        // The connection must still be bound to s2: a follow-up submit
        // without an explicit session id resolves to s2, not to nothing.
        let (tx2, mut rx2) = mpsc::unbounded_channel();
        let res2 = state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 2,
                },
                SubmitPromptParams {
                    prompt: "follow-up".into(),
                    session_id: None,
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx2),
            )
            .await
            .unwrap();
        assert_eq!(
            res2.session_id, s2.id,
            "the binding to the switched-to session must survive releasing the previous one"
        );
        while let Some(env) = rx2.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }

        // s1 is fully released: archive no longer refuses it as tracked.
        state.set_session_archived(&s1.id, true).await.unwrap();
    }

    /// X-04 regression: the exact three-state filter returns only the
    /// requested row class — an archived-only page never mixes active rows
    /// into the count the client paginates by.
    #[tokio::test]
    async fn list_sessions_page_filtered_returns_exact_row_classes() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["pagination".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        // Create two sessions through prompt submission.
        let mut ids = Vec::new();
        for prompt in ["first session", "second session"] {
            let (tx, mut rx) = mpsc::unbounded_channel();
            let res = state
                .submit_prompt(
                    SubmitPromptParams {
                        prompt: prompt.into(),
                        session_id: None,
                        create_new: true,
                        ..SubmitPromptParams::default()
                    },
                    StreamSink::Mpsc(tx),
                )
                .await
                .unwrap();
            ids.push(res.session_id.clone());
            while let Some(env) = rx.recv().await {
                if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                    break;
                }
            }
        }
        for id in &ids {
            state
                .release_session_for(0, Some(id.as_str()))
                .await
                .unwrap();
        }
        // Archive exactly one of them.
        state.set_session_archived(&ids[0], true).await.unwrap();

        // `Some(true)`: archived rows only — the active session never leaks in.
        let archived_page = state
            .list_sessions_page_filtered(Some(1), Some(true))
            .await
            .unwrap();
        assert_eq!(archived_page.items.len(), 1);
        assert_eq!(archived_page.items[0].id, ids[0]);
        assert!(archived_page.items[0].archived_at.is_some());

        // `Some(false)`: active rows only — the archived row is excluded
        // server-side, so a sparse archive population cannot produce the
        // near-empty pages client-side narrowing used to yield.
        let active_page = state
            .list_sessions_page_filtered(Some(1), Some(false))
            .await
            .unwrap();
        assert_eq!(active_page.items.len(), 1);
        assert_eq!(active_page.items[0].id, ids[1]);

        // `None`: both classes, matching the legacy widening semantics.
        let all_page = state
            .list_sessions_page_filtered(Some(1), None)
            .await
            .unwrap();
        assert_eq!(all_page.items.len(), 2);
    }

    async fn drain_completed(rx: &mut mpsc::UnboundedReceiver<DesktopStreamEnvelope>) {
        while let Some(env) = rx.recv().await {
            if matches!(env, DesktopStreamEnvelope::RunCompleted { .. }) {
                break;
            }
        }
    }

    #[tokio::test]
    async fn fork_session_at_rewinds_history_and_keeps_the_source_usable() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["answer".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let first = state
            .submit_prompt(submit_params("first prompt"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        drain_completed(&mut rx).await;
        let session_id = first.session_id.clone();

        // Second turn: history becomes [user1, assistant1, user2, assistant2].
        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .submit_prompt(
                SubmitPromptParams {
                    prompt: "second prompt".into(),
                    session_id: Some(session_id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .unwrap();
        drain_completed(&mut rx).await;

        // Rewind to just before the second user message (ordinal 2).
        let forked = state
            .fork_session_at(&ForkSessionAtDto {
                session_id: session_id.clone(),
                ordinal: 2,
            })
            .await
            .unwrap();
        let forked_session = forked.bootstrap.session.expect("fork opens as a session");
        assert_ne!(forked_session.id, session_id);
        let texts: Vec<&str> = forked_session
            .messages
            .iter()
            .map(|m| m.text.as_str())
            .collect();
        assert!(texts.contains(&"first prompt"));
        assert!(texts.contains(&"answer"));
        assert!(!texts.iter().any(|text| text.contains("second prompt")));
        let user_ordinal = forked_session
            .messages
            .iter()
            .find(|m| m.role == soyo_ipc::types::MessageRoleDto::User)
            .and_then(|m| m.ordinal);
        assert_eq!(user_ordinal, Some(0));

        // The source kept both turns and remains resumable once released.
        let source_record = state.get_session(&session_id).await.unwrap();
        let source_history = source_record["history"]
            .as_array()
            .expect("source history is readable");
        assert_eq!(source_history.len(), 4);
        let forked_id = forked_session.id;
        state
            .release_session_for(0, Some(forked_id.as_str()))
            .await
            .unwrap();
        let resumed = state
            .resume_session(&ResumeSessionDto {
                session_id: session_id.clone(),
                accept_config_change: false,
                cwd_explicit: false,
                profile_explicit: false,
                mode_override: None,
                migrate_history: false,
            })
            .await
            .unwrap();
        let resumed_session = resumed.bootstrap.session.expect("source resumes");
        assert_eq!(resumed_session.id, session_id);
        assert!(
            resumed_session
                .messages
                .iter()
                .any(|m| m.text.contains("second prompt"))
        );

        // A non-user boundary is refused and leaves the open source intact.
        let err = state
            .fork_session_at(&ForkSessionAtDto {
                session_id: session_id.clone(),
                ordinal: 1,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, "invalid_ordinal");
        let bootstrap = state.get_bootstrap_state().await;
        assert_eq!(
            bootstrap.session.map(|s| s.id),
            Some(session_id),
            "failed fork must restore the source slot"
        );
    }

    #[tokio::test]
    async fn fork_session_at_refuses_while_a_run_is_active() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["slow answer".into()],
                thinking: None,
                delay_ms: 150,
            })
        }));

        let (tx, mut rx) = mpsc::unbounded_channel();
        let submitted = state
            .submit_prompt(submit_params("hold the run"), StreamSink::Mpsc(tx))
            .await
            .unwrap();
        let session_id = submitted.session_id.clone();
        let err = state
            .fork_session_at(&ForkSessionAtDto {
                session_id: session_id.clone(),
                ordinal: 0,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, "run_active");

        drain_completed(&mut rx).await;
        let forked = state
            .fork_session_at(&ForkSessionAtDto {
                session_id,
                ordinal: 0,
            })
            .await
            .unwrap();
        assert!(
            forked
                .bootstrap
                .session
                .expect("fork opens")
                .messages
                .is_empty()
        );
    }

    #[tokio::test]
    async fn fork_session_at_inherits_the_source_permission_mode() {
        let root = tempfile::tempdir().unwrap();
        let cfg = test_config(root.path());
        let state = HostService::with_config(cfg).with_test_model(Arc::new(|| {
            Arc::new(ScriptedModel {
                chunks: vec!["answer".into()],
                thinking: None,
                delay_ms: 0,
            })
        }));

        // Owned by a second connection so raising the session's permission
        // mode does not also rewrite the helper-wide default.
        let source = state.new_session_for(1, None, None).await.unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        state
            .submit_prompt_for(
                ClientOwner {
                    conn_id: 1,
                    request_id: 1,
                },
                SubmitPromptParams {
                    prompt: "first prompt".into(),
                    session_id: Some(source.id.clone()),
                    ..SubmitPromptParams::default()
                },
                StreamSink::Mpsc(tx),
            )
            .await
            .unwrap();
        drain_completed(&mut rx).await;

        state
            .set_permission_mode_for(
                1,
                Some(source.id.as_str()),
                soyo_ipc::types::PermissionModeDto::Manual,
            )
            .await
            .unwrap();

        let forked = state
            .fork_session_at_for(
                1,
                &ForkSessionAtDto {
                    session_id: source.id.clone(),
                    ordinal: 0,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            forked.bootstrap.permission_mode,
            soyo_ipc::types::PermissionModeDto::Manual,
            "the fork must not fall back to the helper default"
        );
    }
}
