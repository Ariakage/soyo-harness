//! Unified `soyo credentials` administration. Independent of any configured or
//! enabled MCP server: `list`/`revoke`/`rotate`/`grant`/`grant-revoke` operate
//! on the credential store directly; `import`/`login` still bind a named HTTP
//! MCP server because they produce a scope-bound reference. Credential material
//! never appears in arguments or output.
use clap::{Args, Subcommand};
use soyo_core::{
    config::{Config, Output},
    contract::BoundaryError,
    credentials::{
        CredentialBackend, CredentialGrant, CredentialRef, CredentialScope, CredentialValue,
        GrantRunKind, GrantStore, SecretRegistry, SecretValue,
    },
    mcp::config::{HttpMcpSettings, McpTransportSettings},
};
use std::{
    collections::BTreeSet,
    io::{self, IsTerminal},
    sync::Arc,
    time::Duration,
};

#[derive(Subcommand)]
pub enum CredentialsAction {
    /// List credential metadata (reference, scope, kind, revision, revoked).
    List,
    /// Import a bearer token from a named environment variable for an HTTP MCP server.
    Import(ImportArgs),
    /// Permanently revoke a credential reference (also drops its grants).
    Revoke {
        /// Credential reference UUID.
        reference: String,
    },
    /// Rotate a secret credential in place: new value, same reference, revision bump.
    /// OAuth credentials rotate through token refresh or a fresh login instead.
    Rotate {
        /// Credential reference UUID.
        reference: String,
        /// Environment variable holding the new secret value.
        #[arg(long)]
        from_env: String,
    },
    /// Grant a credential reference to workspaces/run-kinds/tools with an optional expiry.
    Grant(GrantArgs),
    /// Drop one grant by id (from `credentials grant-list`).
    GrantRevoke {
        /// Grant UUID.
        grant_id: String,
    },
    /// List configured + persisted grants.
    GrantList,
    /// Issue an opaque bearer token for the helper's HTTP(S) transport.
    Token(TokenArgs),
    /// Interactive OAuth login for an HTTP MCP server (PKCE S256, loopback).
    Login(LoginArgs),
}

#[derive(Args)]
pub struct TokenArgs {
    #[command(subcommand)]
    action: TokenAction,
}

#[derive(Subcommand)]
pub enum TokenAction {
    /// Issue a remote token (stored as a hash + `run_kinds = ["remote"]` grant).
    Issue(TokenIssueArgs),
}

#[derive(Args)]
pub struct TokenIssueArgs {
    /// Remote helper endpoint the token is scoped to (defaults to `[remote] bind`).
    #[arg(long)]
    endpoint: Option<String>,
    /// Token lifetime in days (1..=365); defaults to `[remote] token_ttl_days`.
    #[arg(long)]
    ttl_days: Option<u32>,
}

#[derive(Args)]
pub struct ImportArgs {
    /// Enabled MCP server name the credential is scoped to (HTTP endpoint or
    /// the stdio `env_credential_refs` injection scope).
    pub(crate) server: String,
    /// Environment variable holding the secret value.
    #[arg(long)]
    pub(crate) from_env: String,
    /// Additional OAuth scope strings (merged with configured `scopes`).
    #[arg(long)]
    pub(crate) scope: Vec<String>,
    /// Explicitly approve this endpoint and scope set without a prompt.
    #[arg(long)]
    pub(crate) approve_scopes: bool,
}

#[derive(Args)]
pub struct GrantArgs {
    /// Credential reference UUID.
    reference: String,
    /// Restrict to these workspace identity ids (`ws_<digest>`); empty = any.
    #[arg(long)]
    workspace: Vec<String>,
    /// Run kinds this grant covers; required, repeatable. One of
    /// tool|subagent|profile|remote.
    #[arg(long, required = true)]
    run_kind: Vec<GrantRunKindArg>,
    /// Restrict to these tool names; empty = any tool.
    #[arg(long)]
    tool: Vec<String>,
    /// RFC 3339 UTC expiry (e.g. 2030-01-01T00:00:00Z); omit = never.
    #[arg(long)]
    expires_at: Option<String>,
    /// Server id the grant binds to; defaults to the credential's own scope server.
    #[arg(long)]
    server_id: Option<String>,
}

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum GrantRunKindArg {
    Tool,
    Subagent,
    Profile,
    Remote,
}
impl From<GrantRunKindArg> for GrantRunKind {
    fn from(value: GrantRunKindArg) -> Self {
        match value {
            GrantRunKindArg::Tool => Self::Tool,
            GrantRunKindArg::Subagent => Self::Subagent,
            GrantRunKindArg::Profile => Self::Profile,
            GrantRunKindArg::Remote => Self::Remote,
        }
    }
}

#[derive(Args)]
pub struct LoginArgs {
    /// Enabled HTTP MCP server name.
    server: String,
    #[arg(long)]
    scope: Vec<String>,
    /// Explicitly approve this endpoint and the requested scope set.
    #[arg(long)]
    approve_scopes: bool,
    #[arg(long)]
    client_id: Option<String>,
    #[arg(long, default_value_t = 0)]
    callback_port: u16,
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u64).range(1..=600))]
    timeout_seconds: u64,
    /// Open the returned authorization URL using the system URL handler.
    #[arg(long)]
    open_browser: bool,
}

fn failure(code: &str, message: &str) -> BoundaryError {
    super::cli_error(code, message)
}
fn known_credentials(config: &Config) -> Result<Vec<String>, BoundaryError> {
    config
        .secret_env_names()
        .iter()
        .map(|name| config.secret(name).map(str::to_owned))
        .collect()
}
fn ensure_clean_metadata(value: &str, secrets: &[String]) -> Result<(), BoundaryError> {
    if secrets.iter().all(String::is_empty) {
        return Ok(());
    }
    let sensitive = || {
        failure(
            "sensitive_data",
            "credential administration metadata contains a credential",
        )
    };
    let mut view = value.to_owned();
    for _ in 0..8 {
        if soyo_core::redaction::contains_secret(&view, secrets) {
            return Err(sensitive());
        }
        let mut decoded = Vec::with_capacity(view.len());
        let mut cursor = 0;
        let bytes = view.as_bytes();
        let mut changed = false;
        while cursor < bytes.len() {
            if let Some(encoded) = bytes.get(cursor..cursor.saturating_add(3))
                && encoded[0] == b'%'
                && let (Some(high), Some(low)) = (
                    char::from(encoded[1]).to_digit(16),
                    char::from(encoded[2]).to_digit(16),
                )
            {
                decoded.push((high * 16 + low) as u8);
                cursor += 3;
                changed = true;
            } else if bytes[cursor] == b'+' {
                decoded.push(b' ');
                cursor += 1;
                changed = true;
            } else {
                decoded.push(bytes[cursor]);
                cursor += 1;
            }
        }
        if !changed {
            return Ok(());
        }
        view = String::from_utf8_lossy(&decoded).into_owned();
    }
    Err(sensitive())
}
fn http_settings<'a>(
    config: &'a Config,
    server: &str,
) -> Result<&'a HttpMcpSettings, BoundaryError> {
    let configured = config
        .mcp
        .servers
        .get(server)
        .filter(|server| server.enabled)
        .ok_or_else(|| failure("invalid_config", "Enabled MCP server was not found"))?;
    match &configured.transport {
        McpTransportSettings::Http(http) => Ok(http),
        _ => Err(failure(
            "invalid_config",
            "Credential administration requires an HTTP MCP server",
        )),
    }
}
fn open_store(
    config: &Config,
) -> Result<(soyo_core::credentials::CredentialStore, Arc<SecretRegistry>), BoundaryError> {
    let registry = Arc::new(SecretRegistry::default());
    let values = known_credentials(config)?;
    registry.register(&values)?;
    std::fs::create_dir_all(&config.state_dir).map_err(|_| {
        failure(
            "credential_io",
            "Credential parent directory could not be created",
        )
    })?;
    let store = soyo_core::credentials::CredentialStore::open_backend(
        config.credentials.backend,
        &config.state_dir,
        registry.clone(),
    )?;
    Ok((store, registry))
}
fn open_grants(
    store: &soyo_core::credentials::CredentialStore,
) -> Result<GrantStore, BoundaryError> {
    GrantStore::open(store.protected_path())
}
/// Stored grants plus the host-authored `[[credentials.grants]]` view. This is
/// a pure read: config grants are evaluated directly at resolve time (they are
/// never materialized into the store), so listing cannot resurrect a revoked
/// grant and `grant-revoke` is exactly the persisted-record surface. Config
/// entries are shown with a nil `grant_id` to mark them as not revocable here.
fn list_grants_read_only(
    config: &Config,
    grants: &GrantStore,
) -> Result<Vec<CredentialGrant>, BoundaryError> {
    let mut result = grants.list()?;
    for entry in &config.credentials.grants {
        result.push(
            entry
                .to_grant(uuid::Uuid::nil())
                .map_err(|_| failure("invalid_config", "credential grant is invalid"))?,
        );
    }
    Ok(result)
}
async fn approve(
    scope: &CredentialScope,
    approved: bool,
    secrets: &[String],
    cancel: &dyn soyo_core::boundary::Cancellation,
) -> Result<(), BoundaryError> {
    if approved {
        return Ok(());
    }
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(failure(
            "needs_input",
            "Explicit approval of the endpoint and scopes is required",
        ));
    }
    let terminal = super::Terminal::open(secrets.to_vec())
        .map_err(|_| failure("needs_input", "A controlling terminal is required"))?;
    let scopes = scope.scopes.iter().cloned().collect::<Vec<_>>().join(" ");
    let prompt = format!(
        "\nMCP server {}\nResource {}\nRequested scopes [{}]\nApprove this authorization? [y/N] ",
        scope.server_id, scope.audience, scopes
    );
    if terminal
        .read_line(&prompt, cancel)
        .await?
        .is_some_and(|answer| matches!(answer.trim(), "y" | "Y" | "yes"))
    {
        Ok(())
    } else {
        Err(failure(
            "permission_denied",
            "Authorization was not approved",
        ))
    }
}
fn scope(
    config: &Config,
    server: &str,
    extra: &[String],
    secrets: &[String],
) -> Result<CredentialScope, BoundaryError> {
    let http = http_settings(config, server)?;
    let requested: BTreeSet<_> = http.scopes.iter().chain(extra).cloned().collect();
    let scope = CredentialScope::for_mcp(server, &http.endpoint, requested)?;
    ensure_clean_metadata(
        &serde_json::json!({"scope":scope,"endpoint":http.endpoint}).to_string(),
        secrets,
    )?;
    Ok(scope)
}

/// Scope for `credentials import`: HTTP servers bind their endpoint; stdio
/// servers bind the fixed loopback marker that `env_credential_refs` injection
/// resolves against (a stdio server has no endpoint of its own). Extra
/// `--scope` values are only meaningful for HTTP; stdio injection requests an
/// empty scope set, so an import with `--scope` will not match it.
fn import_scope(
    config: &Config,
    server: &str,
    extra: &[String],
    secrets: &[String],
) -> Result<CredentialScope, BoundaryError> {
    match config.mcp.servers.get(server) {
        Some(configured) if !configured.enabled => {
            return Err(failure(
                "invalid_config",
                "Enabled MCP server was not found",
            ));
        }
        Some(configured) => {
            if let McpTransportSettings::Stdio(_) = &configured.transport {
                let requested: BTreeSet<_> = extra.iter().cloned().collect();
                let audience = soyo_core::credentials::STDIO_CREDENTIAL_AUDIENCE;
                let scope = CredentialScope::for_mcp(server, audience, requested)?;
                ensure_clean_metadata(
                    &serde_json::json!({"scope":scope,"endpoint":audience}).to_string(),
                    secrets,
                )?;
                return Ok(scope);
            }
            return scope(config, server, extra, secrets);
        }
        None => {}
    }
    // Model profile: bind `server_id = profile-<name>` and the profile's exact
    // `base_url`. This mirrors the resolution path used when a profile with
    // `api_key_ref` builds its model, so an imported key resolves once a
    // `profile` grant (or `[[credentials.grants]]` entry) names that server id.
    let profile = config.profiles.get(server).ok_or_else(|| {
        failure(
            "invalid_config",
            "Enabled MCP server or configured model profile was not found",
        )
    })?;
    let server_id = format!("profile-{server}");
    if !soyo_core::registry::valid_server_id(&server_id) {
        return Err(failure(
            "invalid_config",
            "Profile names used with credential references must be 1-24 characters of [A-Za-z0-9_-]",
        ));
    }
    let requested: BTreeSet<_> = extra.iter().cloned().collect();
    let scope = CredentialScope::for_mcp(server_id, &profile.base_url, requested)?;
    ensure_clean_metadata(
        &serde_json::json!({"scope":scope,"endpoint":profile.base_url}).to_string(),
        secrets,
    )?;
    Ok(scope)
}
pub(crate) async fn perform(
    config: &Config,
    action: &CredentialsAction,
) -> Result<serde_json::Value, BoundaryError> {
    let cancel = Arc::new(super::Cancel::default());
    let _listener = super::signals::CancellationListener::start(cancel.clone())
        .map_err(|_| failure("signal_error", "Signal handlers could not be installed"))?;
    match action {
        CredentialsAction::List => {
            let (store, _registry) = open_store(config)?;
            let metadata = store.list().await?;
            let grants = open_grants(&store)
                .and_then(|store| store.list())
                .unwrap_or_default();
            Ok(serde_json::json!({
                "backend": store.backend_name(),
                "system_backend_supported": CredentialBackend::system_supported(),
                "credentials": metadata,
                "grants": grants,
            }))
        }
        CredentialsAction::Revoke { reference } => {
            let reference: CredentialRef = reference.parse()?;
            let (store, _registry) = open_store(config)?;
            let metadata = store
                .list()
                .await?
                .into_iter()
                .find(|record| record.reference == reference)
                .ok_or_else(|| {
                    failure(
                        "invalid_credential_ref",
                        "Credential reference was not found",
                    )
                })?;
            let removed = store.revoke(reference, &metadata.scope).await?;
            store.audit(
                "revoke",
                Some(reference),
                &[("grants_removed", serde_json::json!(removed))],
            )?;
            Ok(serde_json::json!({
                "reference": reference,
                "revoked": true,
                "grants_removed": removed,
            }))
        }
        CredentialsAction::Rotate {
            reference,
            from_env,
        } => {
            let reference: CredentialRef = reference.parse()?;
            let value = SecretValue::new(config.secret(from_env)?.to_owned())?;
            let mut secrets = known_credentials(config)?;
            secrets.push(value.expose().to_owned());
            let (store, _registry) = open_store(config)?;
            store.secret_registry().register(&secrets)?;
            let metadata = store
                .list()
                .await?
                .into_iter()
                .find(|record| record.reference == reference)
                .ok_or_else(|| {
                    failure(
                        "invalid_credential_ref",
                        "Credential reference was not found",
                    )
                })?;
            let revision = store
                .rotate_secret(reference, &metadata.scope, value)
                .await?;
            store.audit(
                "rotate",
                Some(reference),
                &[("revision", serde_json::json!(revision))],
            )?;
            Ok(serde_json::json!({
                "reference": reference,
                "revision": revision,
            }))
        }
        CredentialsAction::Grant(args) => {
            let reference: CredentialRef = args.reference.parse()?;
            let (store, _registry) = open_store(config)?;
            let metadata = store
                .list()
                .await?
                .into_iter()
                .find(|record| record.reference == reference)
                .ok_or_else(|| {
                    failure(
                        "invalid_credential_ref",
                        "Credential reference was not found",
                    )
                })?;
            let grant = CredentialGrant {
                grant_id: uuid::Uuid::now_v7(),
                reference,
                workspaces: args.workspace.iter().cloned().collect(),
                run_kinds: args.run_kind.iter().map(|kind| (*kind).into()).collect(),
                tools: args.tool.iter().cloned().collect(),
                expires_at: args.expires_at.clone(),
                server_id: args
                    .server_id
                    .clone()
                    .unwrap_or_else(|| metadata.scope.server_id.clone()),
            };
            grant
                .validate()
                .map_err(|_| failure("invalid_config", "credential grant is invalid"))?;
            // `subagent` grants have no evaluation path (child agents do not
            // assemble MCP). Refuse them at creation rather than storing a
            // grant that can never authorize anything.
            if grant.run_kinds.contains(&GrantRunKind::Subagent) {
                return Err(failure(
                    "invalid_config",
                    "credential grant run kind `subagent` is not evaluated (child agents do not assemble MCP); use a `tool` grant",
                ));
            }
            let store_grants = open_grants(&store)?;
            store_grants.put(&grant)?;
            store.audit(
                "grant",
                Some(reference),
                &[
                    ("grant_id", serde_json::json!(grant.grant_id)),
                    ("server_id", serde_json::json!(grant.server_id)),
                ],
            )?;
            Ok(serde_json::json!({"grant_id": grant.grant_id, "reference": reference}))
        }
        CredentialsAction::GrantRevoke { grant_id } => {
            let grant_id: uuid::Uuid = grant_id
                .parse()
                .map_err(|_| failure("invalid_args", "grant id is not a UUID"))?;
            let (store, _registry) = open_store(config)?;
            let removed = open_grants(&store)?.remove(grant_id)?;
            if removed {
                store.audit(
                    "grant_revoke",
                    None,
                    &[("grant_id", serde_json::json!(grant_id))],
                )?;
            }
            Ok(serde_json::json!({"grant_id": grant_id, "removed": removed}))
        }
        CredentialsAction::GrantList => {
            let (store, _registry) = open_store(config)?;
            let grants = list_grants_read_only(config, &open_grants(&store)?)?;
            Ok(serde_json::to_value(grants)
                .map_err(|_| failure("output_error", "grants could not be encoded"))?)
        }
        CredentialsAction::Token(args) => match &args.action {
            TokenAction::Issue(args) => {
                let endpoint = match &args.endpoint {
                    Some(endpoint) => endpoint.clone(),
                    None => {
                        let bind = config
                            .remote
                            .bind
                            .as_deref()
                            .filter(|value| !value.trim().is_empty())
                            .ok_or_else(|| {
                                failure(
                                    "invalid_config",
                                    "Provide --endpoint or set [remote] bind in the configuration",
                                )
                            })?;
                        let scheme = if config.remote.tls.is_some() {
                            "https"
                        } else {
                            "http"
                        };
                        format!("{scheme}://{bind}")
                    }
                };
                let ttl_days = args.ttl_days.unwrap_or(config.remote.token_ttl_days);
                let (store, _registry) = open_store(config)?;
                let issued = store.issue_remote_token(&endpoint, ttl_days).await?;
                Ok(serde_json::json!({
                    "reference": issued.reference,
                    "grant_id": issued.grant_id,
                    "token": issued.token.expose(),
                    "expires_at": issued.expires_at,
                    "endpoint": endpoint,
                }))
            }
        },
        CredentialsAction::Import(args) => {
            let value = SecretValue::new(config.secret(&args.from_env)?.to_owned())?;
            let mut secrets = known_credentials(config)?;
            secrets.push(value.expose().to_owned());
            let scope = import_scope(config, &args.server, &args.scope, &secrets)?;
            approve(&scope, args.approve_scopes, &secrets, cancel.as_ref()).await?;
            // Only create the store (and its private state dir) once the value,
            // scope and approval all pass — a rejected import leaves no dirs.
            let (store, _registry) = open_store(config)?;
            let reference = store.create(scope, CredentialValue::Secret(value)).await?;
            store.audit(
                "import",
                Some(reference),
                &[("server", serde_json::json!(args.server))],
            )?;
            Ok(serde_json::json!({"reference": reference, "server": args.server}))
        }
        CredentialsAction::Login(args) => {
            let secrets = known_credentials(config)?;
            ensure_clean_metadata(
                &serde_json::json!({"client_id":args.client_id}).to_string(),
                &secrets,
            )?;
            let scope = scope(config, &args.server, &args.scope, &secrets)?;
            approve(&scope, args.approve_scopes, &secrets, cancel.as_ref()).await?;
            let (store, _registry) = open_store(config)?;
            let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
            let flow = soyo_core::credentials::McpOAuthLogin::begin(
                store.clone(),
                scope,
                soyo_core::credentials::OAuthLoginOptions {
                    interactive,
                    client_id: args.client_id.clone(),
                    timeout: Duration::from_secs(args.timeout_seconds),
                    callback_port: args.callback_port,
                },
                cancel.as_ref(),
            )
            .await?;
            ensure_clean_metadata(flow.authorization_url(), &secrets)?;
            eprintln!(
                "Open this URL to authorize MCP access\n{}",
                flow.authorization_url()
            );
            if args.open_browser {
                open_browser(flow.authorization_url(), cancel.as_ref()).await?;
            }
            let reference = flow.wait_for_callback(cancel.as_ref()).await?;
            store.audit(
                "login",
                Some(reference),
                &[("server", serde_json::json!(args.server))],
            )?;
            Ok(serde_json::json!({"reference": reference, "server": args.server}))
        }
    }
}
async fn open_browser(
    url: &str,
    cancel: &dyn soyo_core::boundary::Cancellation,
) -> Result<(), BoundaryError> {
    if cancel.is_cancelled() {
        return Err(failure("cancelled", "Authorization was cancelled"));
    }
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(target_os = "linux")]
    let program = "/usr/bin/xdg-open";
    let mut child = tokio::process::Command::new(program)
        .arg(url)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|_| failure("browser_error", "System URL handler could not be started"))?;
    let status = tokio::select! {
        biased;
        _ = cancel.cancelled() => None,
        result = tokio::time::timeout(Duration::from_secs(10), child.wait()) => result.ok().and_then(Result::ok),
    };
    let Some(status) = status else {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err(if cancel.is_cancelled() {
            failure("cancelled", "Authorization was cancelled")
        } else {
            failure("browser_error", "System URL handler did not complete")
        });
    };
    if status.success() {
        Ok(())
    } else {
        Err(failure("browser_error", "System URL handler failed"))
    }
}
pub(crate) fn error_exit_code(code: &str) -> u8 {
    match code {
        "cancelled" => 130,
        "needs_input" | "needs_auth" => 4,
        "needs_confirmation" => 3,
        "limit_reached" | "credential_limit" => 5,
        "invalid_config"
        | "invalid_args"
        | "invalid_credential"
        | "invalid_credential_ref"
        | "credential_scope"
        | "credential_grant" => 2,
        _ => 1,
    }
}
pub async fn run(config: &Config, action: &CredentialsAction) -> u8 {
    let result = perform(config, action).await;
    let (data, error, code) = match result {
        Ok(data) => (Some(data), None, 0),
        Err(error) => {
            let code = error_exit_code(&error.0.code);
            (None, Some(error.0), code)
        }
    };
    let mut value = serde_json::json!({"schema_version":1,"data":data,"error":error});
    let secrets = known_credentials(config);
    let safe = secrets.is_ok_and(|secrets| {
        soyo_core::redaction::redact(&mut value, &secrets).is_ok()
            && !soyo_core::redaction::contains_secret(&value.to_string(), &secrets)
    });
    if !safe {
        return super::query_error(
            super::cli_error(
                "runtime_error",
                "Sensitive credential administration details were withheld",
            ),
            Some(config.output),
        );
    }
    if config.output == Output::Jsonl {
        value["type"] = "credentials.result".into();
    }
    println!("{value}");
    code
}
