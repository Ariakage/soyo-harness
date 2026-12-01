//! Shared application assembly and durable session lifecycle for Soyo interfaces.
//! Runtime policy and execution remain in soyo-core. Callers supply UI adapters.
pub mod checkpoint_admin;
pub mod context;
pub mod events;
pub mod export;
mod extensions;
pub mod goal;
pub mod interaction;
pub mod mcp;
pub mod memory_admin;
pub mod observe;
pub mod remote_worker;
pub mod session;
pub mod subagent_jobs;
pub mod task_queue;
pub mod thinking;
use soyo_core::{
    approvals::Preauthorizations,
    boundary::{Cancellation, Model, Store},
    browser::{
        BrowserSettings,
        vm::assemble_vm_browser_provider,
        worker::{NativeBrowserEnvironmentFactory, PlaywrightMcpProvider, browser_install_roots},
    },
    config::{Auth, Config, Output, Profile, Protocol},
    contract::{
        BoundaryError, ErrorInfo, ModelProtocol, PermissionMode, Run, RunId, Session, SessionId,
    },
    input::InputHandler,
    modules::{ModuleOverrides, resolve_browser_settings},
    permissions::Policy,
    project_context::ProjectContext,
    provider::{
        ModelSettings,
        anthropic::{AnthropicModel, AnthropicVersion},
        chat::{ChatCompatibility, ChatModel},
        responses::{ResponsesCompatibility, ResponsesModel},
        router::ProfileRouter,
        transport::{Authentication, HttpConfig, HttpTransport},
    },
    review::ReviewConfig,
    runtime::{AgentRuntime, ApprovalHandler, PersonalContext, RuntimeLimits, RuntimeSetup},
    tools::{
        exec::ExecConfig,
        read::{ReadLimits, ReadTools},
    },
};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

/// Shared boxed error that can cross a blocking-thread boundary.
pub type SharedError = Box<dyn std::error::Error + Send + Sync>;

/// Convert an arbitrary boxed CLI error into a thread-safe form, preserving a
/// carried [`BoundaryError`] (and its stable code) when present.
fn send_sync_error(error: Box<dyn std::error::Error>) -> SharedError {
    match error.downcast::<BoundaryError>() {
        Ok(error) => error,
        Err(error) => error.to_string().into(),
    }
}

/// Run bounded blocking work (SQLite opens, file-lock polling, store scans,
/// identity hashing) on a blocking thread so `current_thread` runtimes keep
/// handling cancellation and UI refresh. The closure runs to completion once
/// dispatched; cooperative cancellation must live inside the work itself.
pub async fn offload<T>(
    work: impl FnOnce() -> Result<T, Box<dyn std::error::Error>> + Send + 'static,
) -> Result<T, Box<dyn std::error::Error>>
where
    T: Send + 'static,
{
    tokio::task::spawn_blocking(move || work().map_err(send_sync_error))
        .await
        .map_err(|_| "blocking worker failed")?
        .map_err(|error| -> Box<dyn std::error::Error> { error })
}

/// [`offload`] variant for work that already returns a [`BoundaryError`]; the
/// structured error (and its stable code) survives the blocking-thread hop.
pub async fn offload_boundary<T>(
    work: impl FnOnce() -> Result<T, BoundaryError> + Send + 'static,
) -> Result<T, BoundaryError>
where
    T: Send + 'static,
{
    offload(move || work().map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) }))
        .await
        .map_err(|error| match error.downcast::<BoundaryError>() {
            Ok(error) => *error,
            Err(error) => BoundaryError::new("storage_error", error.to_string()),
        })
}

/// [`build_runtime`] opens several stores, polls file locks and may hash the
/// browser worker installation tree. Async callers should dispatch through
/// this offload wrapper instead of invoking the synchronous builder inline.
pub async fn spawn_build_runtime(
    config: Config,
    session: Session,
    summary: String,
    launch: Launch,
    decorate: impl FnOnce(Arc<dyn Model>, bool) -> Arc<dyn Model> + Send + 'static,
) -> Result<(AgentRuntime, bool), SharedError> {
    spawn_build_runtime_with_health(config, session, summary, launch, None, decorate).await
}

/// [`spawn_build_runtime`] variant accepting a process- or service-shared
/// [`ProfileHealthTracker`] so cooldown circuit breakers persist across runs (`F-16`).
pub async fn spawn_build_runtime_with_health(
    config: Config,
    session: Session,
    summary: String,
    launch: Launch,
    health: Option<Arc<soyo_core::provider::routing::ProfileHealthTracker>>,
    decorate: impl FnOnce(Arc<dyn Model>, bool) -> Arc<dyn Model> + Send + 'static,
) -> Result<(AgentRuntime, bool), SharedError> {
    tokio::task::spawn_blocking(move || {
        build_runtime_with_health(&config, &session, &summary, launch, health, decorate)
    })
    .await
    .map_err(|_| "runtime build worker failed")?
}

/// Construct the workspace's [`RoutingCoordinator`] from configured profiles and
/// `[routing]` settings (`F-16`).
pub fn routing_coordinator(
    config: &Config,
    health: Option<Arc<soyo_core::provider::routing::ProfileHealthTracker>>,
) -> Arc<soyo_core::provider::routing::RoutingCoordinator> {
    let candidates = config
        .profiles
        .iter()
        .map(|(name, profile)| {
            (
                name.clone(),
                soyo_core::provider::routing::ProfileCandidateMeta::from_profile(name, profile),
            )
        })
        .collect();
    Arc::new(soyo_core::provider::routing::RoutingCoordinator::new(
        config.routing.clone(),
        candidates,
        health.unwrap_or_default(),
    ))
}
pub(crate) fn model(
    config: &Config,
    name: &str,
    p: &Profile,
    anthropic_prompt_cache: bool,
    workspace_id: Option<String>,
) -> Result<Arc<dyn Model>, BoundaryError> {
    let auth = match p.auth {
        Auth::None => Authentication::None,
        Auth::Bearer => {
            Authentication::Bearer(profile_api_key(config, name, p, workspace_id.as_deref())?)
        }
        Auth::ApiKey => {
            Authentication::ApiKey(profile_api_key(config, name, p, workspace_id.as_deref())?)
        }
    };
    let t = Arc::new(HttpTransport::new_with_environment(
        HttpConfig {
            base_url: p.base_url.clone(),
            allow_remote_http: p.allow_remote_http,
            authentication: auth,
            headers_env: p.headers_env.clone(),
            connect_timeout: Duration::from_secs(config.limits.model_connect_timeout_seconds),
            idle_timeout: Duration::from_secs(config.limits.model_idle_timeout_seconds),
            total_timeout: Duration::from_secs(config.limits.model_timeout_seconds),
        },
        config.environment(),
    )?);
    /// Resolve a profile's API key: `api_key_env` reads the captured
    /// environment; `api_key_ref` resolves through the credential store. The
    /// scope server id is `profile-<name>` (`valid_server_id` admits no `.`),
    /// bound to the exact `base_url`, and resolution goes through the scoped
    /// grant gate (`GrantRunKind::Profile` + `server_id` + workspace identity)
    /// so a revoked, rotated or un-granted reference fails the *next* resolve
    /// immediately.
    fn profile_api_key(
        config: &Config,
        name: &str,
        p: &Profile,
        workspace_id: Option<&str>,
    ) -> Result<String, BoundaryError> {
        if let Some(reference) = &p.api_key_ref {
            let reference = reference
                .parse::<soyo_core::credentials::CredentialRef>()
                .map_err(|_| {
                    BoundaryError::new(
                        "invalid_credential_ref",
                        "Profile api_key_ref is not a valid credential reference",
                    )
                })?;
            let server_id = format!("profile-{name}");
            if server_id.len() > 32 {
                return Err(BoundaryError::new(
                    "invalid_config",
                    "Profile names used with api_key_ref must be at most 24 characters",
                ));
            }
            let scope = soyo_core::credentials::CredentialScope::for_mcp(
                server_id.clone(),
                &p.base_url,
                Default::default(),
            )?;
            let registry = Arc::new(soyo_core::credentials::SecretRegistry::default());
            registry.register(
                &config
                    .secret_env_names()
                    .iter()
                    .map(|n| config.secret(n).map(str::to_owned))
                    .collect::<Result<Vec<_>, _>>()?,
            )?;
            let store = soyo_core::credentials::CredentialStore::open_backend(
                config.credentials.backend,
                &config.state_dir,
                registry,
            )?;
            let grants = soyo_core::credentials::GrantStore::open(store.protected_path())?;
            let resolved = store.resolve_granted_sync_with_config(
                reference,
                &scope,
                &grants,
                &config.credentials.grants,
                soyo_core::credentials::GrantRunKind::Profile,
                None,
                workspace_id,
            )?;
            return match resolved.value {
                soyo_core::credentials::CredentialValue::Secret(value) => {
                    Ok(value.expose().to_owned())
                }
                _ => Err(BoundaryError::new(
                    "credential_kind",
                    "Profile api_key_ref must reference a secret credential",
                )),
            };
        }
        Ok(config
            .secret(p.api_key_env.as_deref().unwrap_or_default())?
            .to_owned())
    }
    let settings = ModelSettings {
        profile: name.into(),
        model: p.model.clone(),
        context_window_tokens: p.context_window_tokens,
        max_output_tokens: p.max_output_tokens,
        multimodal: p.multimodal,
        upstream_max_output_tokens: Arc::new(std::sync::atomic::AtomicU32::new(0)),
        extra_safety_tokens: config.context.extra_safety_tokens,
        thinking_effort: p.thinking_effort,
        strict_tools: p.strict_tools,
        stream: p.stream,
    };
    // Provider-native search is declared only when web access is enabled and
    // the selected mode resolves to the native source for this profile's
    // protocol: `auto` only under `[web] open = true`, or an explicit
    // `mode = "native"`. Closed-mode `auto` keeps the host endpoint fallback.
    // Manual Approval is excluded per request via `allow_server_tools`.
    let native_web_search = matches!(
        config
            .web
            .search_source(soyo_core::web::native_search_supported(
                p.protocol,
                p.anthropic_official_provider,
                p.openai_official_provider,
                &p.base_url,
            )),
        Some(soyo_core::web::WebSearchSource::Native)
    );
    let native_search_max_uses = config
        .web
        .search
        .as_ref()
        .map_or(soyo_core::web::DEFAULT_NATIVE_MAX_USES, |search| {
            search.native_max_uses
        });
    Ok(match p.protocol {
        Protocol::ChatCompletions => Arc::new(ChatModel::new(
            t,
            settings,
            ChatCompatibility {
                legacy_max_tokens: p.legacy_max_tokens,
                omit_stream_usage: p.omit_stream_usage,
            },
        )),
        Protocol::Responses => Arc::new(
            ResponsesModel::new(
                t,
                settings,
                ResponsesCompatibility {
                    omit_reasoning_include: p.omit_reasoning_include,
                },
            )
            .with_native_web_search(native_web_search),
        ),
        Protocol::AnthropicMessages => Arc::new(
            AnthropicModel::new(
                t,
                settings,
                if p.api_version == "2023-06-01" {
                    AnthropicVersion::V20230601
                } else {
                    AnthropicVersion::V20261021
                },
            )
            .with_prompt_cache(anthropic_prompt_cache || p.anthropic_official_provider)
            .with_official_provider(p.anthropic_official_provider)
            .with_native_web_search(native_web_search)
            .with_native_search_max_uses(native_search_max_uses),
        ),
    })
}
/// Per-run application services. The caller owns confirmation and input adapters.
/// Cancellation, approvals and store lifetime apply to the complete run.
pub struct Launch {
    pub permissions: PermissionMode,
    pub store: Arc<dyn Store>,
    pub cancellation: Arc<dyn Cancellation>,
    pub confirmation: Option<Arc<dyn ApprovalHandler>>,
    pub input: Option<Arc<dyn InputHandler>>,
    pub approvals: Preauthorizations,
    pub personal_context: PersonalContext,
    pub anthropic_prompt_cache: bool,
    pub run_id: Option<RunId>,
    pub secret_registry: Option<Arc<soyo_core::credentials::SecretRegistry>>,
}
/// Build empty session metadata from the selected profile and canonical workspace.
/// Returns an error for missing configuration or an unavailable workspace.
pub fn new_session(config: &Config) -> Result<Session, Box<dyn std::error::Error>> {
    let profile = config.profile.as_ref().ok_or("no profile selected")?;
    let selected = config.profiles.get(profile).ok_or("profile not found")?;
    let protocol = match selected.protocol {
        Protocol::ChatCompletions => ModelProtocol::ChatCompletions,
        Protocol::Responses => ModelProtocol::Responses,
        Protocol::AnthropicMessages => ModelProtocol::AnthropicMessages,
    };
    Ok(Session {
        id: SessionId::new(),
        workspace: std::fs::canonicalize(&config.cwd)?,
        work_mode: config.mode,
        profile: profile.clone(),
        protocol,
        model: selected.model.clone(),
        history: vec![],
    })
}
/// Assemble the production browser provider from explicit host inputs.
///
/// `browser.enabled` requires exactly one worker backend. Selecting
/// `browser.vm.enabled` builds the dedicated-VM backend and never falls back to
/// the native/Seatbelt/Host path. Otherwise `browser.worker.enabled` builds the
/// native provider after verifying its identity and preflighting the native
/// browser environment. Host execution and macOS Seatbelt fail with
/// `browser_sandbox_unavailable`. Browser network policy remains
/// `NetworkPolicy::Deny` for the native provider. The VM host channel allows
/// only the SSH port and the Run broker's loopback port; page traffic reaches
/// the broker through a reverse streamlocal forward and a namespace-confined
/// `socat`. `worker.proxy` remains reserved and is not injected.
/// Apply any persisted module overrides (`browser`, `vm`) onto `config`
/// without creating missing state files on disk, validating the resulting
/// browser configuration fail-closed.
pub fn apply_module_overrides(config: &mut Config) -> Result<ModuleOverrides, BoundaryError> {
    let (effective, overrides) = resolve_browser_settings(&config.data_dir, &config.browser)?;
    config.browser = effective;
    Ok(overrides)
}

pub fn assemble_browser_provider(
    config: &Config,
    exec: ExecConfig,
    run_id: &str,
) -> Result<Option<Arc<PlaywrightMcpProvider>>, BoundaryError> {
    let (effective, _) = resolve_browser_settings(&config.data_dir, &config.browser)?;
    assemble_browser_provider_from_settings(config, &effective, exec, run_id)
}

fn assemble_browser_provider_from_settings(
    config: &Config,
    browser: &BrowserSettings,
    exec: ExecConfig,
    run_id: &str,
) -> Result<Option<Arc<PlaywrightMcpProvider>>, BoundaryError> {
    if !browser.enabled {
        return Ok(None);
    }
    if browser.vm.enabled {
        if browser.worker.enabled {
            return Err(BoundaryError(
                ErrorInfo {
                    code: "invalid_config".into(),
                    message: "browser must enable either the native worker or the VM backend"
                        .into(),
                },
                None,
                None,
            ));
        }
        let provider = assemble_vm_browser_provider(
            browser.vm.clone(),
            browser.network.clone(),
            run_id,
            exec,
            browser.attach_mode(),
            browser.dev_service.forwards.clone(),
        )?;
        return Ok(Some(Arc::new(provider)));
    }
    if !browser.worker.enabled {
        return Err(BoundaryError(
            ErrorInfo {
                code: "invalid_config".into(),
                message: "browser.enabled requires browser.worker.enabled or browser.vm.enabled"
                    .into(),
            },
            None,
            None,
        ));
    }
    let settings = browser.worker.clone();
    let install_roots = browser_install_roots(&settings)?;
    let factory = Arc::new(NativeBrowserEnvironmentFactory::new(
        install_roots,
        config.sandbox.backend,
    )?);
    let provider = PlaywrightMcpProvider::managed(settings, factory, exec)?;
    Ok(Some(Arc::new(provider)))
}

/// Assemble a policy-checked runtime and decorate its model with interface events.
/// Preparation may read project instructions. Execution begins with runtime.run.
pub fn build_runtime(
    config: &Config,
    session: &Session,
    summary: &str,
    launch: Launch,
    decorate: impl FnOnce(Arc<dyn Model>, bool) -> Arc<dyn Model>,
) -> Result<(AgentRuntime, bool), SharedError> {
    build_runtime_with_health(config, session, summary, launch, None, decorate)
}

/// [`build_runtime`] variant accepting a shared [`ProfileHealthTracker`] (`F-16`).
pub fn build_runtime_with_health(
    config: &Config,
    session: &Session,
    summary: &str,
    launch: Launch,
    health: Option<Arc<soyo_core::provider::routing::ProfileHealthTracker>>,
    decorate: impl FnOnce(Arc<dyn Model>, bool) -> Arc<dyn Model>,
) -> Result<(AgentRuntime, bool), SharedError> {
    let profile = &session.profile;
    let selected = config.profiles.get(profile).ok_or("profile not found")?;
    let run = Run {
        id: launch.run_id.unwrap_or_default(),
        session_id: session.id,
        work_mode: session.work_mode,
        permissions: launch.permissions,
    };
    let run_id = run.id.0.to_string();
    let models = config
        .profiles
        .iter()
        .map(|(name, p)| {
            let workspace_id =
                soyo_core::global_memory::WorkspaceIdentity::from_path(&session.workspace)
                    .map(|identity| identity.id)
                    .ok();
            Ok((
                name.clone(),
                model(
                    config,
                    name,
                    p,
                    p.prompt_cache || (launch.anthropic_prompt_cache && name == profile),
                    workspace_id,
                )?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>, BoundaryError>>()?;
    let routing = routing_coordinator(config, health);
    let router =
        Arc::new(ProfileRouter::new(profile.clone(), models)?.with_routing(routing.clone()));
    let secrets = config.secret_env_names();
    let known_secrets = secrets
        .iter()
        .map(|name| config.secret(name).map(str::to_owned))
        .collect::<Result<Vec<_>, _>>()?;
    let subagent_secrets = known_secrets.clone();
    let registry = launch.secret_registry.unwrap_or_default();
    registry.register(&known_secrets)?;
    let plugin_store = extensions::selected_store(config, session, registry.clone())?;
    let dynamic_credentials =
        plugin_store.is_some() || config.mcp.servers.values().any(|server| server.enabled);
    let streamed = selected.stream
        && config.output == Output::Text
        && known_secrets.is_empty()
        && !dynamic_credentials;
    let model = decorate(router, streamed);
    let policy = Arc::new(Policy::new(&session.workspace, config.permissions.clone())?);
    let lim = &config.limits;
    let files = Arc::new(ReadTools::new(
        &session.workspace,
        &config.permissions.additional_roots,
        launch.permissions == PermissionMode::Bypass,
        ReadLimits {
            read_return_bytes: lim.read_return_max_bytes,
            file_bytes: lim.read_file_max_bytes,
            search_results: lim.search_max_results,
            search_bytes: lim.search_return_max_bytes,
            list_entries: lim.list_max_entries,
            list_bytes: lim.list_return_max_bytes,
        },
    )?);
    let timeout = |seconds| Duration::from_secs(seconds);
    let exec = ExecConfig {
        execution: None,
        environment: config.environment().clone(),
        default_timeout: timeout(lim.command_timeout_seconds),
        max_timeout: timeout(lim.max_command_timeout_seconds),
        stdout_max: lim.command_stdout_max_bytes,
        stderr_max: lim.command_stderr_max_bytes,
        inherit_extra: config.commands.inherit_env.clone(),
        secret_env_names: secrets,
    };
    let limits = RuntimeLimits {
        model_requests: lim.max_model_requests,
        tool_calls: lim.max_tool_calls,
        active_time: timeout(lim.active_run_timeout_seconds),
        model_connect: timeout(lim.model_connect_timeout_seconds),
        model_idle: timeout(lim.model_idle_timeout_seconds),
        model_total: timeout(lim.model_timeout_seconds),
        tool_timeout: timeout(lim.command_timeout_seconds),
        background_running: lim.max_background_running,
        background_jobs: lim.max_background_jobs,
        write_max_bytes: lim.write_max_bytes,
        ..Default::default()
    };
    let mut review = ReviewConfig::new(profile.clone());
    review.review_profile = config.review.profile.clone();
    review.max_output_tokens = config.review.max_output_tokens;
    review.connect_timeout = limits.model_connect;
    review.idle_timeout = limits.model_idle;
    review.total_timeout = limits.model_total;
    review.known_secrets = known_secrets.clone();
    let browser_exec = exec.clone();
    let mut runtime = AgentRuntime::new(RuntimeSetup {
        run,
        model,
        store: launch.store,
        policy,
        files,
        cancellation: launch.cancellation,
        review,
        exec,
        preauthorizations: launch.approvals,
        known_secrets,
        summary: summary.to_owned(),
        confirmation: launch.confirmation,
        limits: limits.clone(),
    })?;
    runtime = runtime.with_routing(routing);
    let compact = soyo_core::compaction::CompactionConfig {
        summary_output_tokens: config
            .context
            .summary_max_output_tokens
            .unwrap_or(selected.max_output_tokens),
        max_model_calls: config.context.max_compaction_calls,
        connect_timeout: limits.model_connect.min(Duration::from_secs(3600)),
        idle_timeout: limits.model_idle.min(Duration::from_secs(3600)),
        request_timeout: if limits.model_total.is_zero() {
            Duration::from_secs(3600)
        } else {
            limits.model_total.min(Duration::from_secs(3600))
        },
        operation_timeout: Duration::from_secs(config.context.compaction_timeout_seconds)
            .min(limits.active_time),
        retry_jitter_max: limits.retry_jitter_max,
        ..Default::default()
    };
    runtime = runtime.with_context_settings(
        config.context.budget(selected),
        config.context.auto_compact,
        compact,
    )?;
    let js_repl = config.js_repl.resolve()?;
    runtime = runtime.with_js_repl(js_repl.clone())?;
    let subagents = config.subagents.resolve()?;
    // Persistent subagents (`D-110`) need the durable task store. Without
    // `[tasks] enabled = true`, `persistent = true` spawns fail closed while
    // run-scoped subagents keep their zero-drift behaviour.
    let subagent_persistence = if subagents.is_some() && config.tasks.enabled {
        session::check_roots(config, &session.workspace, session.work_mode).map_err(|_| {
            BoundaryError::new(
                "plan_write_denied",
                "PLAN subagent storage must be outside the current workspace",
            )
        })?;
        Some(soyo_core::subagent::SubagentPersistence::open(
            &config.data_dir,
            subagent_secrets,
        )?)
    } else {
        None
    };
    runtime = runtime.with_subagents(subagents)?;
    runtime = runtime.with_subagent_persistence(subagent_persistence);
    let (mut sandbox, broker) = config
        .sandbox
        .resolve_with_environment(&session.workspace, config.environment())?;
    // A controlled external JS runtime must already be visible inside the
    // prepared sandbox before the environment is created: the pinned binary
    // and any extra install roots are read-only exposures, never writable.
    if let Some(js_repl) = &js_repl {
        sandbox
            .read_files
            .extend(js_repl.read_files.iter().cloned());
        sandbox
            .read_roots
            .extend(js_repl.read_roots.iter().cloned());
    }
    let mut private_paths = configure_host_sandbox(config, &session.workspace, &mut sandbox)?;
    let http_credential = |server: &soyo_core::mcp::config::McpServerSettings| {
        server.enabled
            && matches!(
                &server.transport,
                soyo_core::mcp::config::McpTransportSettings::Http(settings)
                    if settings.credential_ref.is_some()
            )
    };
    let stdio_credential = |server: &soyo_core::mcp::config::McpServerSettings| {
        server.enabled
            && matches!(
                &server.transport,
                soyo_core::mcp::config::McpTransportSettings::Stdio(settings)
                    if !settings.env_credential_refs.is_empty()
            )
    };
    let credential_backed = config.mcp.servers.values().any(http_credential);
    let any_credential = credential_backed || config.mcp.servers.values().any(stdio_credential);
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    // Open the store once for either credential-bearing transport. The backend
    // follows `[credentials] backend`; the file backend is the default and the
    // authorizer keeps using it for zero drift on existing configs.
    let credential_store: Option<soyo_core::credentials::CredentialStore> = if any_credential {
        std::fs::create_dir_all(&config.state_dir)?;
        let store = soyo_core::credentials::CredentialStore::open_backend(
            config.credentials.backend,
            &config.state_dir,
            registry.clone(),
        )?;
        let protected = store.protected_path().to_owned();
        sandbox.protected_paths.push(protected.clone());
        private_paths.push(protected);
        Some(store)
    } else {
        None
    };
    let authorizer: Option<Arc<dyn soyo_core::mcp::config::McpHttpAuthorizer>> = credential_store
        .clone()
        .filter(|_| credential_backed)
        .map(|store| Arc::new(mcp::StoredMcpAuthorizer::new(store)) as _);
    let outputs = Arc::new(soyo_core::output_store::OutputStore::open(
        config.data_dir.join("outputs"),
        config.output_capture.limits,
        registry.clone(),
    )?);
    private_paths.push(outputs.protected_path().to_owned());
    if sandbox.backend != soyo_core::execution::BackendKind::Host {
        sandbox
            .protected_paths
            .push(outputs.protected_path().to_owned());
    }
    runtime = runtime.with_media_store(outputs.clone(), selected.multimodal);
    let file_text = config
        .file_text
        .enabled
        .then(|| soyo_core::file_text::FileTextContext {
            settings: config.file_text.clone(),
            environment: config.environment().clone(),
            cache_dir: config.cache_dir.clone(),
        });
    runtime = runtime.with_file_text(file_text);
    if config.output_capture.enabled {
        runtime = runtime.with_output_store(outputs)?;
    }
    if config.web.enabled {
        // Manual Approval cannot approve a provider-executed search, so the
        // native source never resolves for such runs; the host endpoint stays
        // registered as the `auto` fallback instead.
        let native_supported = soyo_core::web::native_search_supported(
            selected.protocol,
            selected.anthropic_official_provider,
            selected.openai_official_provider,
            &selected.base_url,
        ) && launch.permissions != PermissionMode::Manual;
        runtime = runtime.with_web_native(config.web.clone(), native_supported)?;
    }
    let memory_root = config.memory_root()?;
    let memory = Arc::new(soyo_core::global_memory::GlobalMemoryStore::open(
        &memory_root,
        soyo_core::global_memory::WorkspaceIdentity::from_path(&session.workspace)?,
        soyo_core::global_memory::MemoryLimits::default(),
        registry.clone(),
    )?);
    runtime = runtime.with_global_memory(memory, config.memory.clone())?;
    runtime = runtime.with_private_paths(private_paths.clone())?;
    let checkpoints = Arc::new(soyo_core::checkpoint::CheckpointStore::open(
        config.data_dir.join("checkpoints"),
        registry.clone(),
        soyo_core::checkpoint::CheckpointLimits::default(),
    )?);
    private_paths.push(checkpoints.protected_path().to_owned());
    if sandbox.backend != soyo_core::execution::BackendKind::Host {
        sandbox
            .protected_paths
            .push(checkpoints.protected_path().to_owned());
    }
    runtime = runtime
        .with_checkpoints(checkpoints, private_paths, sandbox.write_roots.clone())?
        .with_checkpoint_auto_capture(config.checkpoint.auto_capture);
    let has_host_hooks = config.hooks.enabled && !config.hooks.rules.is_empty();
    let shared_journal = if plugin_store.is_some() || has_host_hooks {
        Some(extensions::hook_journal(
            &config.state_dir,
            session,
            registry.clone(),
        )?)
    } else {
        None
    };
    if let (Some(store), Some(journal)) = (plugin_store, shared_journal.clone()) {
        runtime = extensions::attach(runtime, config, session, &mut sandbox, store, journal)?;
    }
    if has_host_hooks {
        let journal = shared_journal.ok_or_else(|| {
            BoundaryError::new(
                "hook_journal_permissions",
                "Host hook journal could not be initialized",
            )
        })?;
        if sandbox.backend != soyo_core::execution::BackendKind::Host
            && !sandbox.protected_paths.contains(&config.state_dir)
        {
            sandbox.protected_paths.push(config.state_dir.clone());
        }
        runtime =
            runtime.with_host_hooks(config.hooks.clone(), config.environment().clone(), journal)?;
    }
    let code_intel_protected = sandbox.protected_paths.clone();
    runtime = runtime.with_execution_settings(sandbox, broker)?;
    if dynamic_credentials {
        runtime = runtime.with_mcp_settings_and_grants(
            config.mcp.clone(),
            config.environment().clone(),
            authorizer,
            registry.clone(),
            credential_store.clone(),
            config.credentials.grants.clone(),
        )?;
    } else {
        runtime = runtime.with_secret_registry(registry.clone())?;
    }
    let (effective_browser, _) = resolve_browser_settings(&config.data_dir, &config.browser)?;
    if let Some(provider) =
        assemble_browser_provider_from_settings(config, &effective_browser, browser_exec, &run_id)?
    {
        runtime = runtime.with_browser(effective_browser, provider)?;
    }
    let review_profile = config.review.profile.as_ref().unwrap_or(profile);
    runtime = runtime.with_pricing(
        selected.pricing.clone(),
        config
            .profiles
            .get(review_profile)
            .and_then(|profile| profile.pricing.clone()),
    );
    runtime =
        runtime.with_project_context(ProjectContext::new(&session.workspace, home.as_deref())?)?;
    runtime = runtime.with_skill_manager(soyo_core::skills::SkillManager::new(
        &session.workspace,
        home.as_deref(),
        registry,
        soyo_core::skills::SkillLimits::default(),
    )?)?;
    if config.code_intel.enabled {
        let mut protected_paths = code_intel_protected;
        if let Ok(canon_cache) = std::fs::canonicalize(&config.cache_dir) {
            protected_paths.retain(|p| p != &config.cache_dir && p != &canon_cache);
        } else {
            protected_paths.retain(|p| p != &config.cache_dir);
        }
        protected_paths.push(config.cache_dir.join("index"));
        runtime = runtime.with_code_intel(soyo_core::code_intel::CodeIntelConfig {
            workspace: session.workspace.clone(),
            cache_dir: config.cache_dir.clone(),
            sandbox_backend: config.sandbox.backend,
            settings: config.code_intel.clone(),
            protected_paths,
            host_env: config.environment().clone(),
        })?;
    }
    if let Some(input) = launch.input {
        runtime = runtime.with_input_handler(input);
    }
    runtime = runtime.with_personal_context(launch.personal_context);
    Ok((runtime, streamed))
}

/// Build an offline host-guarded [`CodeIntelState`] and [`ReadTools`] pair for CLI index
/// maintenance and inspection without starting a model session.
pub fn open_workspace_code_intel(
    config: &Config,
    workspace: &std::path::Path,
) -> Result<(soyo_core::code_intel::CodeIntelState, ReadTools), SharedError> {
    let mut sandbox = soyo_core::execution::SandboxPolicy::workspace(workspace.to_path_buf());
    sandbox.backend = config.sandbox.backend;
    let mut private_paths = configure_host_sandbox(config, workspace, &mut sandbox)?;
    private_paths.push(config.cache_dir.join("index"));
    let read_tools = ReadTools::new(
        workspace,
        &config.permissions.additional_roots,
        false,
        soyo_core::tools::read::ReadLimits::default(),
    )?;
    read_tools.protect_paths(private_paths)?;

    let mut protected_paths = sandbox.protected_paths;
    if let Ok(canon_cache) = std::fs::canonicalize(&config.cache_dir) {
        protected_paths.retain(|p| p != &config.cache_dir && p != &canon_cache);
    } else {
        protected_paths.retain(|p| p != &config.cache_dir);
    }
    protected_paths.push(config.cache_dir.join("index"));

    let mut settings = config.code_intel.clone();
    settings.enabled = true;
    let state =
        soyo_core::code_intel::CodeIntelState::new(soyo_core::code_intel::CodeIntelConfig {
            workspace: workspace.to_path_buf(),
            cache_dir: config.cache_dir.clone(),
            sandbox_backend: config.sandbox.backend,
            settings,
            protected_paths,
            host_env: config.environment().clone(),
        })?;
    Ok((state, read_tools))
}

pub(crate) fn configure_host_sandbox(
    config: &Config,
    workspace: &std::path::Path,
    sandbox: &mut soyo_core::execution::SandboxPolicy,
) -> Result<Vec<PathBuf>, SharedError> {
    sandbox
        .read_roots
        .extend(config.permissions.additional_roots.iter().cloned());
    sandbox
        .write_roots
        .extend(config.permissions.additional_roots.iter().cloned());
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    // Repository control data stays readable for ordinary Git inspection but
    // cannot be modified by payloads or host verifiers.
    let git_control =
        soyo_core::execution::enumerate_git_control_paths(&sandbox.write_roots, home.as_deref());
    if sandbox.backend != soyo_core::execution::BackendKind::Host {
        sandbox
            .write_denied_paths
            .extend(git_control.write_denied.iter().cloned());
    }
    let credential_path = config.state_dir.join("credentials");
    let secrets_dir = config.state_dir.join("secrets");
    let secrets_env_path = secrets_dir.join("env");
    let helper_runtime_dir = config.state_dir.join("helper");
    let legacy_secrets_env_path = home.as_ref().map(|h| h.join(".soyo/env"));
    let credential_backed = config.mcp.servers.values().any(|server| {
        server.enabled
            && match &server.transport {
                soyo_core::mcp::config::McpTransportSettings::Http(settings) => {
                    settings.credential_ref.is_some()
                }
                soyo_core::mcp::config::McpTransportSettings::Stdio(settings) => {
                    !settings.env_credential_refs.is_empty()
                }
            }
    });
    if sandbox.backend != soyo_core::execution::BackendKind::Host {
        for path in [
            config.config_path.clone(),
            config.data_dir.clone(),
            config.state_dir.clone(),
            secrets_dir.clone(),
            secrets_env_path.clone(),
            helper_runtime_dir.clone(),
            config.cache_dir.clone(),
        ] {
            if path.try_exists()? {
                sandbox.protected_paths.push(path);
            }
        }
        if let Some(legacy_env) = &legacy_secrets_env_path
            && legacy_env.try_exists()?
        {
            sandbox.protected_paths.push(legacy_env.clone());
        }
        for name in [".saya/local", ".soyo/local"] {
            let project_control = workspace.join(name);
            if project_control.try_exists()? {
                sandbox.protected_paths.push(project_control);
            }
        }
    } else if credential_backed || credential_path.exists() {
        return Err("host execution cannot protect the credential store".into());
    } else if secrets_env_path.exists()
        || legacy_secrets_env_path
            .as_ref()
            .is_some_and(|path| path.exists())
    {
        return Err("host execution cannot protect the stored secret environment overlay".into());
    }
    if config.browser.credentials.enabled
        && let Some(store) = config.browser.credentials.store.as_ref()
    {
        if sandbox.backend == soyo_core::execution::BackendKind::Host {
            return Err("host execution cannot protect the browser credential store".into());
        }
        sandbox.protected_paths.push(store.clone());
    }
    let memory_root = config.memory_root()?;
    let memory_paths = vec![
        memory_root.join("MEMORY.md"),
        memory_root.join("memory"),
        memory_root.join(".soyo-memory.lock"),
    ];
    if sandbox.backend != soyo_core::execution::BackendKind::Host {
        sandbox.protected_paths.extend(memory_paths.iter().cloned());
    }
    let mut private_paths = vec![
        config.config_path.clone(),
        config.data_dir.clone(),
        config.state_dir.clone(),
        secrets_dir,
        secrets_env_path,
        helper_runtime_dir,
        config.cache_dir.clone(),
        workspace.join(".saya/local"),
        workspace.join(".soyo/local"),
    ];
    if let Some(legacy_env) = legacy_secrets_env_path {
        private_paths.push(legacy_env);
    }
    private_paths.extend(memory_paths);
    private_paths.extend(sandbox.protected_paths.iter().cloned());
    private_paths.extend(git_control.private_paths);
    Ok(private_paths)
}

/// Recompute the host-protected path set for a workspace the way a live run
/// would assemble it, without opening any run-scoped stores.
///
/// Persistent-subagent operator/worker surfaces (`diff`, `merge`, finish-time
/// conflict scan) run outside a live parent runtime, so the protected set the
/// in-process path registers piecemeal — host sandbox paths, project-control
/// directories, memory/checkpoint/output/browser store roots — must be
/// recomputed here or those merges silently lose every protection (`G-05`).
/// The result also feeds the spawn-time policy snapshot as `extra_protected`,
/// keeping both surfaces on one source of truth.
pub fn host_protected_paths(
    config: &Config,
    workspace: &std::path::Path,
) -> Result<Vec<PathBuf>, SharedError> {
    let mut sandbox = soyo_core::execution::SandboxPolicy::workspace(workspace.to_path_buf());
    sandbox.backend = config.sandbox.backend;
    let mut protected = configure_host_sandbox(config, workspace, &mut sandbox)?;
    protected.extend(sandbox.protected_paths.iter().cloned());
    if config.browser.credentials.enabled
        && let Some(store) = config.browser.credentials.store.as_ref()
    {
        protected.push(store.clone());
    }
    protected.push(config.data_dir.join("outputs"));
    protected.push(config.data_dir.join("checkpoints"));
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(protected.len());
    for path in protected {
        let normalized = soyo_core::execution::normalize_path(&path)
            .map_err(|error| -> SharedError { Box::new(error) })?;
        if seen.insert(normalized.clone()) {
            out.push(normalized);
        }
    }
    out.sort();
    Ok(out)
}
