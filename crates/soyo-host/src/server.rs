//! NDJSON socket server: accepts verified local-socket clients, multiplexes
//! requests onto `HostService` with connection/request ownership tracking, and
//! streams `DesktopStreamEnvelope` events back per request id.

use serde::Serialize;
use serde_json::Value;
use soyo_ipc::{RemoteScheme, RemoteServer, remote::RemoteAccept};
use soyo_ipc::{
    framing::{FrameWriter, read_client_frame, split, write_frame},
    protocol::{ClientFrame, PROTOCOL_VERSION, ServerFrame},
    socket::{
        HelperPidRecord, HelperTarget, ListenEndpoint, ListenSpec, process_exe_path,
        process_started_id, verify_peer_euid,
    },
    types::{DesktopError, DesktopStreamEnvelope, GoalBudgetDto},
};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, UnixListener, UnixStream},
    sync::{Mutex, mpsc},
};

use crate::{
    attachment, prefs,
    service::{ClientOwner, HostService, StreamSink},
};

static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

pub struct ServerConfig {
    /// Whether to write/remove the pid file alongside the socket.
    pub manage_pid_file: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            manage_pid_file: true,
        }
    }
}

pub struct HelperServer {
    service: Arc<HostService>,
    shutdown: Arc<AtomicBool>,
    /// Explicit `--listen` endpoint string overriding env/config resolution.
    listen_override: Option<String>,
}

impl HelperServer {
    pub fn new(service: HostService) -> Self {
        Self {
            service: Arc::new(service),
            shutdown: Arc::new(AtomicBool::new(false)),
            listen_override: None,
        }
    }

    /// Bind the endpoint given on the command line instead of resolving
    /// `SOYO_HELPER_LISTEN` / `[helper] listen` / the default Unix socket.
    pub fn with_listen_override(mut self, listen: Option<String>) -> Self {
        self.listen_override = listen;
        self
    }

    pub fn service(&self) -> Arc<HostService> {
        Arc::clone(&self.service)
    }

    /// Serve until `ClientFrame::Shutdown`, `service.shutdown()`, or listener error.
    ///
    /// Endpoint resolution: `--listen` flag > `SOYO_HELPER_LISTEN` env >
    /// `[helper] listen` in config > the fingerprint Unix socket. A `tcp:`
    /// endpoint binds loopback only (D-113: remote access arrives via
    /// `ssh -L`, so no TLS/auth layer exists on this transport yet).
    ///
    /// Independently, `[remote] enabled = true` also binds the authenticated
    /// HTTP(S) listener; the local endpoint keeps serving alongside it.
    pub async fn run(&self) -> Result<(), DesktopError> {
        let target = self.service.helper_target().await;
        let endpoint = self.resolve_endpoint(&target)?;
        crate::envfile::migrate_legacy_env(&target.state_dir);

        if !HelperTarget::uses_env_helper_dir() {
            soyo_fs::ensure_root_dir(&target.state_dir, "helper_bind", "state")
                .map_err(|err| DesktopError::new("helper_bind", err.message().to_owned()))?;
        }
        let helper_dir = target.helper_dir();
        soyo_fs::ensure_private_dir(&helper_dir, "helper_bind", "helper")
            .map_err(|err| DesktopError::new("helper_bind", err.message().to_owned()))?;

        // Coordinate bind/reclaim across racing helper launches via an exclusive flock.
        let lock_path = target.lock_path();
        let _lock = soyo_fs::acquire_flock(
            &lock_path,
            Duration::from_secs(2),
            "helper_already_running",
            "helper_bind",
            "helper",
        )
        .map_err(|err| DesktopError::new(err.code(), err.message().to_owned()))?;

        let remote_task = self.start_remote().await?;
        let outcome = match endpoint {
            ListenEndpoint::Unix(socket_path) => self.run_unix(&target, &socket_path).await,
            ListenEndpoint::Tcp(addr) => self.run_tcp(&target, addr).await,
            ListenEndpoint::Remote(_) => Err(DesktopError::new(
                "invalid_config",
                "HTTP(S) endpoints are bound through [remote], not --listen",
            )),
        };
        // Stop the remote accept loop before returning, including early local
        // bind failures.
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(task) = remote_task {
            let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        }
        outcome
    }

    /// Start the `[remote]` HTTP(S) listener when enabled. Binding errors fail
    /// helper startup explicitly instead of silently serving locally only.
    async fn start_remote(&self) -> Result<Option<tokio::task::JoinHandle<()>>, DesktopError> {
        let Some(config) = self.service.resolved_config().await else {
            return Ok(None);
        };
        if !config.remote.enabled {
            return Ok(None);
        }
        let bind = config
            .remote
            .bind_addr()
            .map_err(|err| DesktopError::new(err.0.code, err.0.message))?
            .ok_or_else(|| {
                DesktopError::new("invalid_config", "remote bind is required when enabled")
            })?;
        let tls = config
            .remote
            .tls
            .as_ref()
            .map(|tls| (tls.cert_path.clone(), tls.key_path.clone()));
        let server = RemoteServer::bind(bind, tls).await?;
        let scheme = match server.scheme() {
            RemoteScheme::Http => "http",
            RemoteScheme::Https => "https",
        };
        eprintln!(
            "soyo helper: remote {scheme} listener on {} (bearer token required)",
            server.address()
        );
        let store = self
            .service
            .open_credential_store()
            .await
            .map_err(|err| DesktopError::new(err.0.code, err.0.message))?;
        let service = Arc::clone(&self.service);
        let shutdown = Arc::clone(&self.shutdown);
        Ok(Some(tokio::spawn(async move {
            loop {
                if shutdown.load(Ordering::Relaxed) {
                    break;
                }
                // Accept (including the TLS handshake and head read) must not
                // race a short poll timer: cancelling it mid-handshake resets
                // the client. Only the shutdown notification may cancel it.
                let accepted = tokio::select! {
                    result = server.accept(&store) => result,
                    _ = wait_for_shutdown(&shutdown) => break,
                };
                match accepted {
                    Ok(RemoteAccept {
                        peer: _,
                        stream: Some(stream),
                    }) => {
                        spawn_client_stream(Arc::clone(&service), Arc::clone(&shutdown), stream);
                    }
                    Ok(RemoteAccept { peer, stream: None }) => {
                        eprintln!("soyo helper: rejected remote client {peer}");
                    }
                    Err(err) => {
                        if shutdown.load(Ordering::Relaxed) {
                            break;
                        }
                        eprintln!("soyo helper: remote accept failed: {err}");
                        // Do not spin on a persistent accept error (EMFILE etc.).
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        })))
    }

    /// Resolve the endpoint this server binds: explicit `--listen` flag first,
    /// then the target's env/config/default resolution.
    fn resolve_endpoint(&self, target: &HelperTarget) -> Result<ListenEndpoint, DesktopError> {
        if let Some(raw) = self
            .listen_override
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            return match ListenSpec::parse(raw)? {
                ListenSpec::Unix(None) => Ok(ListenEndpoint::Unix(target.socket_path())),
                ListenSpec::Unix(Some(path)) => Ok(ListenEndpoint::Unix(path)),
                ListenSpec::Tcp(addr) => Ok(ListenEndpoint::Tcp(addr)),
                ListenSpec::Remote(_) => Err(DesktopError::new(
                    "invalid_config",
                    "HTTP(S) endpoints are bound through [remote], not --listen",
                )),
            };
        }
        target.listen_endpoint()
    }

    async fn run_unix(
        &self,
        target: &HelperTarget,
        socket_path: &Path,
    ) -> Result<(), DesktopError> {
        match fs::symlink_metadata(socket_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(DesktopError::new(
                        "helper_bind",
                        "Refusing symlink at helper socket path",
                    ));
                }
                // Check whether a live helper is already serving on this socket before unlinking.
                if let Ok(Ok(stream)) = tokio::time::timeout(
                    Duration::from_millis(200),
                    UnixStream::connect(socket_path),
                )
                .await
                    && verify_peer_euid(&stream).is_ok()
                {
                    return Err(DesktopError::new(
                        "helper_already_running",
                        "Another helper for this configuration is already running",
                    ));
                }
                let _ = fs::remove_file(socket_path);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(DesktopError::new(
                    "helper_bind",
                    format!("Cannot inspect helper socket path: {err}"),
                ));
            }
        }

        let listener = UnixListener::bind(socket_path).map_err(|err| {
            DesktopError::new("helper_bind", format!("Cannot bind helper socket: {err}"))
        })?;
        fs::set_permissions(socket_path, fs::Permissions::from_mode(0o600)).map_err(|err| {
            let _ = fs::remove_file(socket_path);
            DesktopError::new(
                "helper_bind",
                format!("Cannot set 0600 permissions on helper socket: {err}"),
            )
        })?;

        // Only a helper that owns the bound endpoint writes the pid record:
        // a rival rejected with `helper_already_running` must not clobber it.
        let pid_record = if self.manage_pid() {
            write_pid_file(target)
        } else {
            None
        };

        // Watchdog: the bound socket lives at a filesystem path; if that path
        // is unlinked (tempdir cleanup, `soyo kill` racing a stale bind) or
        // rebound by another helper, this instance can never be reached again
        // and must exit instead of leaking as an orphan.
        let bound_identity = socket_file_identity(socket_path);
        if let Some(bound) = bound_identity {
            let watch_path = socket_path.to_path_buf();
            let shutdown = Arc::clone(&self.shutdown);
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(SOCKET_WATCHDOG_INTERVAL).await;
                    if socket_file_identity(&watch_path) != Some(bound) {
                        shutdown.store(true, Ordering::Relaxed);
                        return;
                    }
                }
            });
        }

        while !self.shutdown.load(Ordering::Relaxed) {
            let accept = tokio::select! {
                accept = listener.accept() => accept,
                _ = tokio::time::sleep(Duration::from_millis(200)) => continue,
            };
            match accept {
                Ok((stream, _addr)) => {
                    if let Err(err) = verify_peer_euid(&stream) {
                        eprintln!("soyo helper: rejected client: {}", err.message);
                        continue;
                    }
                    self.spawn_client(stream);
                }
                Err(err) => {
                    if self.shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    eprintln!("soyo helper: accept failed: {err}");
                }
            }
        }

        self.service.shutdown().await;
        if let Some(record) = pid_record {
            remove_pid_file_if_owned(&target.pid_path(), &record);
        }
        if bound_identity.is_some() && socket_file_identity(socket_path) == bound_identity {
            let _ = fs::remove_file(socket_path);
        }
        Ok(())
    }

    /// Bind a loopback TCP listener for SSH-forwarded remote access (D-113).
    /// No socket-file watchdog exists here — reachability is the address, not
    /// a filesystem path — and no peer-uid check is possible, so access control
    /// rests entirely on the loopback bind plus SSH's own authentication.
    async fn run_tcp(
        &self,
        target: &HelperTarget,
        addr: std::net::SocketAddr,
    ) -> Result<(), DesktopError> {
        let listener = TcpListener::bind(addr).await.map_err(|err| {
            DesktopError::new(
                "helper_bind",
                format!("Cannot bind helper TCP listener at {addr}: {err}"),
            )
        })?;
        let bound = listener
            .local_addr()
            .map_err(|err| DesktopError::new("helper_bind", format!("TCP local addr: {err}")))?;
        eprintln!(
            "soyo helper: listening on tcp://{bound} (loopback only; remote clients reach this via `ssh -L`)"
        );
        // Only a helper that owns the bound endpoint writes the pid record.
        let pid_record = if self.manage_pid() {
            write_pid_file(target)
        } else {
            None
        };

        while !self.shutdown.load(Ordering::Relaxed) {
            let accept = tokio::select! {
                accept = listener.accept() => accept,
                _ = tokio::time::sleep(Duration::from_millis(200)) => continue,
            };
            match accept {
                Ok((stream, peer)) => {
                    if !peer.ip().is_loopback() {
                        eprintln!("soyo helper: rejected non-loopback TCP peer {peer}");
                        continue;
                    }
                    self.spawn_client(stream);
                }
                Err(err) => {
                    if self.shutdown.load(Ordering::Relaxed) {
                        break;
                    }
                    eprintln!("soyo helper: TCP accept failed: {err}");
                }
            }
        }

        self.service.shutdown().await;
        if let Some(record) = pid_record {
            remove_pid_file_if_owned(&target.pid_path(), &record);
        }
        Ok(())
    }

    fn spawn_client<S>(&self, stream: S)
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        spawn_client_stream(
            Arc::clone(&self.service),
            Arc::clone(&self.shutdown),
            stream,
        );
    }

    fn manage_pid(&self) -> bool {
        true
    }
}

/// Resolve once the daemon-wide shutdown flag is observed. Used as the
/// cancellation branch for the remote accept loop so an in-flight TLS
/// handshake is only abandoned when the helper is actually stopping.
async fn wait_for_shutdown(shutdown: &Arc<AtomicBool>) {
    while !shutdown.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn spawn_client_stream<S>(service: Arc<HostService>, shutdown: Arc<AtomicBool>, stream: S)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let conn_id = NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed);
    service.active_clients.fetch_add(1, Ordering::AcqRel);
    tokio::spawn(async move {
        handle_client(conn_id, stream, service, shutdown).await;
    });
}

fn current_pid_record(target: &HelperTarget) -> HelperPidRecord {
    let pid = std::process::id();
    let started_at_id = process_started_id(pid).unwrap_or(0);
    let exe_path = process_exe_path(pid)
        .or_else(|| std::env::current_exe().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    HelperPidRecord {
        pid,
        started_at_id,
        exe_path,
        fingerprint: target.fingerprint.clone(),
    }
}

fn write_pid_file(target: &HelperTarget) -> Option<HelperPidRecord> {
    let path = target.pid_path();
    let record = current_pid_record(target);
    let encoded = serde_json::to_vec(&record).ok()?;
    let tmp = path.with_file_name(format!("{}.{}.pid.tmp", target.fingerprint, record.pid));
    let _ = fs::remove_file(&tmp);
    let mut options = OpenOptions::new();
    options
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let mut file = options.open(&tmp).ok()?;
    file.write_all(&encoded).ok()?;
    drop(file);
    fs::rename(&tmp, &path).ok()?;
    Some(record)
}

fn remove_pid_file_if_owned(pid_path: &Path, expected: &HelperPidRecord) {
    let Ok(Some((file, _))) =
        soyo_fs::open_existing_private_file_read(pid_path, "helper_pid", "helper pid")
    else {
        return;
    };
    let mut raw = String::new();
    if file.take(16 * 1024).read_to_string(&mut raw).is_err() {
        return;
    }
    if let Ok(found) = serde_json::from_str::<HelperPidRecord>(&raw)
        && found.pid == expected.pid
        && found.started_at_id == expected.started_at_id
        && found.fingerprint == expected.fingerprint
    {
        let _ = fs::remove_file(pid_path);
    }
}

const SOCKET_WATCHDOG_INTERVAL: Duration = Duration::from_secs(1);

fn socket_file_identity(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return None;
    }
    Some((meta.dev(), meta.ino()))
}

async fn handle_client<S>(
    conn_id: u64,
    stream: S,
    service: Arc<HostService>,
    shutdown: Arc<AtomicBool>,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut reader, writer) = split(stream);
    let writer = Arc::new(Mutex::new(writer));
    let hello = ServerFrame::Hello {
        version: PROTOCOL_VERSION,
        pid: std::process::id(),
    };
    {
        let mut w = writer.lock().await;
        if write_frame(&mut w, &hello).await.is_err() {
            service.active_clients.fetch_sub(1, Ordering::AcqRel);
            return;
        }
    }
    loop {
        if shutdown.load(Ordering::Relaxed) {
            let mut w = writer.lock().await;
            let _ = write_frame(&mut w, &ServerFrame::Bye).await;
            // Terminate the byte stream cleanly (also closes the chunked body
            // on the HTTP(S) transport) before the connection is dropped.
            let _ = tokio::io::AsyncWriteExt::shutdown(&mut *w).await;
            break;
        }
        match read_client_frame(&mut reader).await {
            Ok(Some(frame)) => match frame {
                ClientFrame::Request { id, method, params } => {
                    let svc = Arc::clone(&service);
                    let w = Arc::clone(&writer);
                    let sd = Arc::clone(&shutdown);
                    tokio::spawn(async move {
                        dispatch(conn_id, id, method, params, svc, w, sd).await;
                    });
                }
                ClientFrame::CancelRequest { id } => {
                    service.cancel_request(conn_id, id);
                }
                ClientFrame::Shutdown => {
                    shutdown.store(true, Ordering::Relaxed);
                    service.shutdown().await;
                    let mut w = writer.lock().await;
                    let _ = write_frame(&mut w, &ServerFrame::Bye).await;
                    let _ = tokio::io::AsyncWriteExt::shutdown(&mut *w).await;
                    break;
                }
            },
            Ok(None) | Err(_) => break,
        }
    }
    service.active_clients.fetch_sub(1, Ordering::AcqRel);
    service.on_client_disconnected(conn_id).await;
}

fn err_frame(id: u64, err: DesktopError) -> ServerFrame {
    ServerFrame::Error {
        id,
        code: err.code,
        message: err.message,
    }
}

async fn send_frame(writer: &Mutex<FrameWriter>, frame: &ServerFrame) {
    let mut w = writer.lock().await;
    let _ = write_frame(&mut w, frame).await;
}

fn param<'a>(params: &'a Value, key: &str) -> Result<&'a Value, DesktopError> {
    params
        .get(key)
        .ok_or_else(|| DesktopError::new("invalid_params", format!("Missing param '{key}'")))
}

fn param_opt<'a>(params: &'a Value, key: &str) -> Option<&'a Value> {
    params.get(key).filter(|v| !v.is_null())
}

fn param_opt_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    param_opt(params, key).and_then(Value::as_str)
}

fn param_string<'a>(params: &'a Value, key: &str) -> Result<&'a str, DesktopError> {
    param(params, key)?.as_str().ok_or_else(|| {
        DesktopError::new("invalid_params", format!("Param '{key}' must be a string"))
    })
}

fn param_u64(params: &Value, key: &str) -> Result<u64, DesktopError> {
    param(params, key)?
        .as_u64()
        .ok_or_else(|| DesktopError::new("invalid_params", format!("Param '{key}' must be a u64")))
}

fn param_attempt(params: &Value) -> Result<u32, DesktopError> {
    u32::try_from(param_u64(params, "attempt")?)
        .map_err(|_| DesktopError::new("invalid_params", "Param 'attempt' is out of range"))
}

fn param_bool(params: &Value, key: &str) -> Result<bool, DesktopError> {
    param(params, key)?
        .as_bool()
        .ok_or_else(|| DesktopError::new("invalid_params", format!("Param '{key}' must be a bool")))
}

fn param_deser<T: serde::de::DeserializeOwned>(
    params: &Value,
    key: &str,
) -> Result<T, DesktopError> {
    serde_json::from_value(param(params, key)?.clone())
        .map_err(|err| DesktopError::new("invalid_params", format!("Param '{key}': {err}")))
}

fn ok(value: impl Serialize) -> Result<Value, DesktopError> {
    serde_json::to_value(value)
        .map_err(|err| DesktopError::new("internal_error", format!("encode result: {err}")))
}

async fn dispatch(
    conn_id: u64,
    id: u64,
    method: String,
    params: Value,
    service: Arc<HostService>,
    writer: Arc<Mutex<FrameWriter>>,
    _shutdown: Arc<AtomicBool>,
) {
    let owner = ClientOwner {
        conn_id,
        request_id: id,
    };
    let result = match method.as_str() {
        "get_bootstrap_state" => {
            let sid = param_opt_str(&params, "session_id");
            ok(service.get_bootstrap_state_for(conn_id, sid).await)
        }
        "helper_info" => ok(service.helper_info().await),
        "list_sessions_page" => {
            let page = param_opt(&params, "page")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            // `archived_filter` selects one exact row class (`true` archived
            // only, `false` active only) and wins when present. Without it
            // the legacy `include_archived` boolean applies: `true` widens to
            // both classes, missing/`false` stays active-only — exactly the
            // pre-filter wire semantics, so older clients are unaffected.
            let filter: Option<Option<bool>> = match param_opt(&params, "archived_filter") {
                Some(Value::Bool(b)) => Some(Some(*b)),
                Some(_) => None,
                None => {
                    let include_archived = param_opt(&params, "include_archived")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if include_archived {
                        Some(None)
                    } else {
                        Some(Some(false))
                    }
                }
            };
            match filter {
                Some(f) => service
                    .list_sessions_page_filtered(page, f)
                    .await
                    .and_then(ok),
                None => Err(DesktopError::new(
                    "invalid_params",
                    "Param 'archived_filter' must be a boolean when present",
                )),
            }
        }
        "archive_session" => {
            let r = async {
                let session_id = param_string(&params, "session_id")?;
                service.set_session_archived(session_id, true).await
            };
            r.await.and_then(|_| ok(Value::Null))
        }
        "unarchive_session" => {
            let r = async {
                let session_id = param_string(&params, "session_id")?;
                service.set_session_archived(session_id, false).await
            };
            r.await.and_then(|_| ok(Value::Null))
        }
        "delete_session" => {
            let r = async {
                let session_id = param_string(&params, "session_id")?;
                service.delete_session(session_id).await
            };
            r.await.and_then(|_| ok(Value::Null))
        }
        "usage_stats" => {
            let days = param_opt(&params, "days")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            let utc_offset = param_opt(&params, "utc_offset_minutes")
                .and_then(Value::as_i64)
                .and_then(|v| i32::try_from(v).ok());
            service.usage_stats(days, utc_offset).await.and_then(ok)
        }
        "new_session" => {
            let r = async {
                let cwd = param_opt_str(&params, "cwd").map(str::to_owned);
                let profile = param_opt_str(&params, "profile").map(str::to_owned);
                service.new_session_for(conn_id, cwd, profile).await
            };
            r.await.and_then(ok)
        }
        "resume_session" => {
            let r = async {
                let resume: soyo_ipc::types::ResumeSessionDto = serde_json::from_value(params)
                    .map_err(|err| {
                        DesktopError::new("invalid_params", format!("resume_session params: {err}"))
                    })?;
                service.resume_session_for(conn_id, &resume).await
            };
            r.await.and_then(ok)
        }
        "fork_session_at" => {
            let r = async {
                let fork: soyo_ipc::types::ForkSessionAtDto = serde_json::from_value(params)
                    .map_err(|err| {
                        DesktopError::new(
                            "invalid_params",
                            format!("fork_session_at params: {err}"),
                        )
                    })?;
                service.fork_session_at_for(conn_id, &fork).await
            };
            r.await.and_then(ok)
        }
        "release_session" => {
            let sid = param_opt_str(&params, "session_id");
            service.release_session_for(conn_id, sid).await.and_then(ok)
        }
        "get_run_state" => {
            let sid = param_opt_str(&params, "session_id");
            service.get_run_state_for(conn_id, sid).await.and_then(ok)
        }
        "get_job" => {
            let r = async {
                let job_id = param_string(&params, "job_id")?;
                let sid = param_opt_str(&params, "session_id");
                service.get_job_for(conn_id, sid, job_id).await
            };
            r.await.and_then(ok)
        }
        "get_session" => {
            let r = async {
                let session_id = param_string(&params, "session_id")?;
                service.get_session(session_id).await
            };
            r.await.and_then(ok)
        }
        "read_session_snapshot" => {
            let r = async {
                let session_id = param_string(&params, "session_id")?;
                service.read_session_snapshot(session_id).await
            };
            r.await.and_then(ok)
        }
        "cancel_job" => {
            let r = async {
                let job_id = param_string(&params, "job_id")?;
                service.cancel_job_for(conn_id, job_id).await
            };
            r.await.and_then(ok)
        }
        "cancel_run" => {
            let run_id = param_opt_str(&params, "run_id");
            ok(service.cancel_run_for(conn_id, run_id))
        }
        "reply_approval" => {
            let r = (|| {
                service.reply_approval_for(
                    conn_id,
                    param_string(&params, "approval_id")?,
                    param_string(&params, "call_id")?,
                    param_bool(&params, "approved")?,
                )
            })();
            r.and_then(|_| ok(Value::Null))
        }
        "reply_input" => {
            let r = (|| {
                service.reply_input_for(
                    conn_id,
                    param_string(&params, "input_id")?,
                    param_opt_str(&params, "answer").map(str::to_owned),
                )
            })();
            r.and_then(|_| ok(Value::Null))
        }
        "set_work_mode" => {
            let r = async {
                let mode = param_deser(&params, "mode")?;
                let sid = param_opt_str(&params, "session_id");
                service.set_work_mode_for(conn_id, sid, mode).await
            };
            r.await.and_then(ok)
        }
        "set_permission_mode" => {
            let r = async {
                let permissions = param_deser(&params, "permissions")?;
                let sid = param_opt_str(&params, "session_id");
                service
                    .set_permission_mode_for(conn_id, sid, permissions)
                    .await
            };
            r.await.and_then(ok)
        }
        "set_workspace" => {
            let r = async {
                let path = param_string(&params, "path")?.to_owned();
                let sid = param_opt_str(&params, "session_id");
                service.set_workspace_for(conn_id, sid, &path).await
            };
            r.await.and_then(ok)
        }
        "setup_environment" => {
            let r = async {
                let setup: soyo_ipc::types::SetupEnvironmentParams = serde_json::from_value(params)
                    .map_err(|err| {
                        DesktopError::new(
                            "invalid_params",
                            format!("setup_environment params: {err}"),
                        )
                    })?;
                service.setup_environment_for(conn_id, setup).await
            };
            r.await.and_then(ok)
        }
        "select_profile" => {
            let r = async {
                let profile = param_string(&params, "profile")?.to_owned();
                let sid = param_opt_str(&params, "session_id");
                service.select_profile_for(conn_id, sid, &profile).await
            };
            r.await.and_then(ok)
        }
        "set_thinking_effort" => {
            let effort = param_opt_str(&params, "effort").map(str::to_owned);
            let sid = param_opt_str(&params, "session_id");
            service
                .set_thinking_effort_for(conn_id, sid, effort)
                .await
                .and_then(ok)
        }
        "set_sandbox_backend" => {
            let r = async {
                let backend = param_deser(&params, "backend")?;
                service.set_sandbox_backend(backend).await
            };
            r.await.and_then(ok)
        }
        "set_memory_setting" => {
            let r = async {
                let setting = param_string(&params, "setting")?.to_owned();
                let enabled = param_bool(&params, "enabled")?;
                service.set_memory_setting(&setting, enabled).await
            };
            r.await.and_then(ok)
        }
        "set_autocompact" => {
            let r = async {
                let enabled = param_bool(&params, "enabled")?;
                let trigger = param_opt(&params, "trigger_tokens").and_then(Value::as_u64);
                service.set_autocompact(enabled, trigger).await
            };
            r.await.and_then(ok)
        }
        "list_extensions" => service.list_extensions().await.and_then(ok),
        "list_jobs" => {
            let sid = param_opt_str(&params, "session_id");
            service.list_jobs_for(conn_id, sid).await.and_then(ok)
        }
        "cancel_background_job" => {
            let r =
                (|| service.cancel_background_job_for(conn_id, param_string(&params, "job_id")?))();
            r.and_then(ok)
        }
        "list_modules" => service.list_modules().await.and_then(ok),
        "set_module_enabled" => {
            let r = async {
                let module = param_string(&params, "module")?.to_owned();
                let enabled = param_bool(&params, "enabled")?;
                service.set_module_enabled(&module, enabled).await
            };
            r.await.and_then(ok)
        }
        "list_mcp_servers" => service.list_mcp_servers().await.and_then(ok),
        "toggle_mcp_server" => {
            let r = async {
                let name = param_string(&params, "name")?.to_owned();
                let enabled = param_bool(&params, "enabled")?;
                service.toggle_mcp_server(&name, enabled).await
            };
            r.await.and_then(ok)
        }
        "goal_list" => service.goal_list().await.and_then(ok),
        "goal_jobs" => service.goal_jobs().await.and_then(ok),
        "goal_status" => {
            let r = async { service.goal_status(param_string(&params, "goal_id")?).await };
            r.await.and_then(ok)
        }
        "goal_create" => {
            let r = async {
                let objective = param_string(&params, "objective")?.to_owned();
                let acceptance =
                    param_deser::<Vec<String>>(&params, "acceptance").unwrap_or_default();
                let budget = param_opt(&params, "budget")
                    .map(|_| param_deser::<GoalBudgetDto>(&params, "budget"))
                    .transpose()?;
                service.goal_create(&objective, acceptance, budget).await
            };
            r.await.and_then(ok)
        }
        "goal_plan" => {
            let r = async {
                let plan = param_opt_str(&params, "plan")
                    .map(|raw| {
                        soyo_core::goal::GoalPlan::parse(raw).map_err(|err| {
                            DesktopError::new("invalid_params", err.message().to_owned())
                        })
                    })
                    .transpose()?;
                service
                    .goal_plan(param_string(&params, "goal_id")?, plan)
                    .await
            };
            r.await.and_then(ok)
        }
        "goal_confirm" => {
            let r = async {
                service
                    .goal_confirm(param_string(&params, "goal_id")?)
                    .await
            };
            r.await.and_then(ok)
        }
        "goal_set_verifier" => {
            let r = async {
                let argv = param_opt(&params, "argv")
                    .map(|_| param_deser::<Vec<String>>(&params, "argv"))
                    .transpose()?
                    .unwrap_or_default();
                service
                    .goal_set_verifier(
                        param_string(&params, "goal_id")?,
                        param_string(&params, "step_id")?,
                        argv,
                        param_opt_str(&params, "cwd").map(str::to_owned),
                        param_opt(&params, "timeout_seconds").and_then(Value::as_u64),
                        param_opt(&params, "max_output_bytes").and_then(Value::as_u64),
                        param_bool(&params, "clear").unwrap_or(false),
                    )
                    .await
            };
            r.await.and_then(ok)
        }
        "goal_pause" => {
            let r = async { service.goal_pause(param_string(&params, "goal_id")?).await };
            r.await.and_then(ok)
        }
        "goal_resume" => {
            let r = async { service.goal_resume(param_string(&params, "goal_id")?).await };
            r.await.and_then(ok)
        }
        "goal_cancel" => {
            let r = async { service.goal_cancel(param_string(&params, "goal_id")?).await };
            r.await.and_then(ok)
        }
        "goal_verify" => {
            let r = async {
                service
                    .goal_verify(
                        param_string(&params, "goal_id")?,
                        param_string(&params, "criterion")?,
                        param_opt_str(&params, "summary").map(str::to_owned),
                    )
                    .await
            };
            r.await.and_then(ok)
        }
        "goal_resolve" => {
            let r = async {
                service
                    .goal_resolve(
                        param_string(&params, "goal_id")?,
                        param_string(&params, "step_id")?,
                        param_bool(&params, "retry")?,
                    )
                    .await
            };
            r.await.and_then(ok)
        }
        "goal_replan" => {
            let r = async { service.goal_replan(param_string(&params, "goal_id")?).await };
            r.await.and_then(ok)
        }
        "goal_report" => {
            let r = async {
                let markdown = param_opt_str(&params, "format") == Some("markdown");
                service
                    .goal_report(param_string(&params, "goal_id")?, markdown)
                    .await
            };
            r.await.and_then(ok)
        }
        "goal_continue" => {
            let r = async {
                service
                    .goal_continue(param_string(&params, "goal_id")?)
                    .await
            };
            r.await.and_then(ok)
        }
        "goal_start" => {
            let r = async { service.goal_start(param_string(&params, "goal_id")?).await };
            r.await.and_then(ok)
        }
        "task_list" => service.task_list().await.and_then(ok),
        "task_jobs" => service.task_jobs().await.and_then(ok),
        "task_status" => {
            let r = async { service.task_status(param_string(&params, "task_id")?).await };
            r.await.and_then(ok)
        }
        "task_submit" => {
            let r = async { service.task_submit(param_string(&params, "input")?).await };
            r.await.and_then(ok)
        }
        "task_pause" => {
            let r = async { service.task_pause(param_string(&params, "task_id")?).await };
            r.await.and_then(ok)
        }
        "task_resume" => {
            let r = async { service.task_resume(param_string(&params, "task_id")?).await };
            r.await.and_then(ok)
        }
        "task_cancel" => {
            let r = async { service.task_cancel(param_string(&params, "task_id")?).await };
            r.await.and_then(ok)
        }
        "task_resolve" => {
            let r = async {
                service
                    .task_resolve(
                        param_string(&params, "task_id")?,
                        param_bool(&params, "retry")?,
                    )
                    .await
            };
            r.await.and_then(ok)
        }
        "task_recover" => service.task_recover().await.and_then(ok),
        "task_continue" => {
            let r = async {
                service
                    .task_continue(param_string(&params, "task_id")?)
                    .await
            };
            r.await.and_then(ok)
        }
        // Internal remote-worker surface (D-117). These methods are not part
        // of the D-106 frozen SDK set; they sit behind the same authenticated
        // transport and task store as every other method.
        "remote_worker_register" => {
            let registration =
                serde_json::from_value::<soyo_core::remote::RemoteWorkerRegistration>(
                    params.clone(),
                )
                .map_err(|err| {
                    DesktopError::new(
                        "invalid_params",
                        format!("remote_worker_register params: {err}"),
                    )
                });
            match registration {
                Ok(registration) => service
                    .remote_worker_register(registration)
                    .await
                    .and_then(ok),
                Err(err) => Err(err),
            }
        }
        "remote_workers" => service.remote_workers().await.and_then(ok),
        "remote_task_assign" => {
            let r = async {
                let task_id = param_string(&params, "task_id")?;
                let worker_id = param_opt_str(&params, "worker_id");
                service.remote_task_assign(task_id, worker_id).await
            };
            r.await.and_then(ok)
        }
        "remote_task_claim" => {
            let r = async {
                let worker_id = param_string(&params, "worker_id")?;
                let ttl = param_opt(&params, "lease_ttl_ms").and_then(Value::as_u64);
                service.remote_task_claim(worker_id, ttl).await
            };
            r.await.and_then(ok)
        }
        "remote_task_start" => {
            let r = async {
                let worker_id = param_string(&params, "worker_id")?;
                let task_id = param_string(&params, "task_id")?;
                let attempt = param_attempt(&params)?;
                service.remote_task_start(worker_id, task_id, attempt).await
            };
            r.await.and_then(|_| ok(Value::Null))
        }
        "remote_task_heartbeat" => {
            let r = async {
                let worker_id = param_string(&params, "worker_id")?;
                let task_id = param_string(&params, "task_id")?;
                let attempt = param_attempt(&params)?;
                service
                    .remote_task_heartbeat(worker_id, task_id, attempt)
                    .await
            };
            r.await.and_then(ok)
        }
        "remote_task_progress" => {
            let r = async {
                let worker_id = param_string(&params, "worker_id")?;
                let task_id = param_string(&params, "task_id")?;
                let attempt = param_attempt(&params)?;
                let phase = param_string(&params, "phase")?;
                let detail = param_opt_str(&params, "detail").map(str::to_owned);
                service
                    .remote_task_progress(worker_id, task_id, attempt, phase, detail)
                    .await
            };
            r.await.and_then(|_| ok(Value::Null))
        }
        "remote_blob_get" => {
            let r = async {
                let sha256 = param_string(&params, "sha256")?;
                let offset = param_opt(&params, "offset")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                service.remote_blob_get(sha256, offset).await
            };
            r.await.and_then(ok)
        }
        "remote_blob_begin" => {
            let r = async {
                let sha256 = param_string(&params, "sha256")?;
                let total = param_u64(&params, "total_bytes")?;
                service.remote_blob_begin(sha256, total).await
            };
            r.await.and_then(|_| ok(Value::Null))
        }
        "remote_blob_put" => {
            let r = async {
                let sha256 = param_string(&params, "sha256")?;
                let offset = param_u64(&params, "offset")?;
                let data = param_string(&params, "data_b64")?;
                service.remote_blob_put(sha256, offset, data).await
            };
            r.await.and_then(ok)
        }
        "remote_blob_finish" => {
            let r = async {
                let sha256 = param_string(&params, "sha256")?;
                let total = param_u64(&params, "total_bytes")?;
                service.remote_blob_finish(sha256, total).await
            };
            r.await.and_then(|_| ok(Value::Null))
        }
        "remote_task_finish" => {
            let finish = serde_json::from_value::<soyo_core::remote::RemoteFinish>(params.clone())
                .map_err(|err| {
                    DesktopError::new(
                        "invalid_params",
                        format!("remote_task_finish params: {err}"),
                    )
                });
            match finish {
                Ok(finish) => service.remote_task_finish(finish).await.and_then(ok),
                Err(err) => Err(err),
            }
        }
        "remote_task_apply" => {
            let r = async {
                let task_id = param_string(&params, "task_id")?;
                let paths = param_opt(&params, "paths")
                    .map(|value| {
                        serde_json::from_value::<Vec<String>>(value.clone()).map_err(|err| {
                            DesktopError::new("invalid_params", format!("Param 'paths': {err}"))
                        })
                    })
                    .transpose()?;
                service.remote_task_apply(task_id, paths).await
            };
            r.await.and_then(ok)
        }
        "remote_task_show" => {
            let r = async {
                service
                    .remote_task_show(param_string(&params, "task_id")?)
                    .await
            };
            r.await.and_then(ok)
        }
        "get_experimental_settings" => service.get_experimental_settings().await.and_then(ok),
        "set_js_repl_enabled" => {
            let r = async {
                service
                    .set_js_repl_enabled(param_bool(&params, "enabled")?)
                    .await
            };
            r.await.and_then(ok)
        }
        "set_subagents_enabled" => {
            let r = async {
                service
                    .set_subagents_enabled(param_bool(&params, "enabled")?)
                    .await
            };
            r.await.and_then(ok)
        }
        "set_routing_enabled" => {
            let r = async {
                service
                    .set_routing_enabled(param_bool(&params, "enabled")?)
                    .await
            };
            r.await.and_then(ok)
        }
        "set_code_intel_enabled" => {
            let r = async {
                service
                    .set_code_intel_enabled(param_bool(&params, "enabled")?)
                    .await
            };
            r.await.and_then(ok)
        }
        "list_credentials" => service.list_credentials().await.and_then(ok),
        "import_credential" => {
            let r = async {
                let server = param_string(&params, "server")?.to_owned();
                let env_var = param_string(&params, "env_var")?.to_owned();
                let scopes = param_deser::<Vec<String>>(&params, "scopes")?;
                let approve = param_bool(&params, "approve_scopes")?;
                service
                    .import_credential(&server, &env_var, scopes, approve)
                    .await
            };
            r.await.and_then(ok)
        }
        "revoke_credential" => {
            let r = async {
                let reference = param_string(&params, "reference")?.to_owned();
                service.revoke_credential(&reference).await
            };
            r.await.and_then(ok)
        }
        "query_memory" => {
            let r = async {
                let command = param_string(&params, "command")?.to_owned();
                service.query_memory(&command).await
            };
            r.await.and_then(ok)
        }
        "prepare_memory_action" => {
            let r = async {
                let command = param_string(&params, "command")?.to_owned();
                service.prepare_memory_action(&command).await
            };
            r.await.and_then(ok)
        }
        "confirm_memory_action" => {
            let r = async {
                let action_id = param_string(&params, "action_id")?.to_owned();
                service.confirm_memory_action(&action_id).await
            };
            r.await.and_then(ok)
        }
        "checkpoint_list" => {
            let r = async {
                let sid = param_opt_str(&params, "session_id");
                let page = param_opt(&params, "page")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or(1);
                service.checkpoint_list(conn_id, sid, page).await
            };
            r.await.and_then(ok)
        }
        "checkpoint_diff" => {
            let r = async {
                let sid = param_opt_str(&params, "session_id");
                let id = param_string(&params, "id")?.to_owned();
                let sha256 = param_string(&params, "sha256")?.to_owned();
                service.checkpoint_diff(conn_id, sid, &id, &sha256).await
            };
            r.await.and_then(ok)
        }
        "checkpoint_recover" => {
            let r = async {
                let sid = param_opt_str(&params, "session_id");
                service.checkpoint_recover(conn_id, sid).await
            };
            r.await.and_then(ok)
        }
        "prepare_checkpoint_action" => {
            let r = async {
                let sid = param_opt_str(&params, "session_id").map(str::to_owned);
                let action = param_string(&params, "action")?.to_owned();
                let paths = param_deser::<Vec<String>>(&params, "paths")?;
                let checkpoint_id = param_opt_str(&params, "id").map(str::to_owned);
                let sha256 = param_opt_str(&params, "sha256").map(str::to_owned);
                let label = param_opt_str(&params, "label")
                    .map(str::to_owned)
                    .unwrap_or_else(|| "desktop".into());
                service
                    .prepare_checkpoint_action(
                        conn_id,
                        sid.as_deref(),
                        &action,
                        paths,
                        checkpoint_id.as_deref(),
                        sha256.as_deref(),
                        &label,
                    )
                    .await
            };
            r.await.and_then(ok)
        }
        "confirm_checkpoint_action" => {
            let r = async {
                let action_id = param_string(&params, "action_id")?.to_owned();
                let approved_paths = param_opt(&params, "approved_paths")
                    .cloned()
                    .map(serde_json::from_value::<Vec<String>>)
                    .transpose()
                    .map_err(|err| {
                        DesktopError::new(
                            "invalid_params",
                            format!("Param 'approved_paths': {err}"),
                        )
                    })?;
                service
                    .confirm_checkpoint_action(&action_id, approved_paths)
                    .await
            };
            r.await.and_then(ok)
        }
        "observe_usage" => {
            let r = async {
                let sid = param_opt_str(&params, "session_id");
                service.observe_usage(conn_id, sid).await
            };
            r.await.and_then(ok)
        }
        "observe_timeline" => {
            let r = async {
                let sid = param_opt_str(&params, "session_id");
                let run = param_opt_str(&params, "run").map(str::to_owned);
                service.observe_timeline(conn_id, sid, run.as_deref()).await
            };
            r.await.and_then(ok)
        }
        "observe_diagnose" => {
            let r = async {
                let sid = param_opt_str(&params, "session_id");
                let run = param_opt_str(&params, "run").map(str::to_owned);
                service.observe_diagnose(conn_id, sid, run.as_deref()).await
            };
            r.await.and_then(ok)
        }
        "observe_report" => {
            let r = async {
                let sid = param_opt_str(&params, "session_id");
                let run = param_opt_str(&params, "run").map(str::to_owned);
                service.observe_report(conn_id, sid, run.as_deref()).await
            };
            r.await.and_then(ok)
        }
        "export_session" => {
            let r = async {
                let session_id = param_opt_str(&params, "session_id").map(str::to_owned);
                let target_path = param_string(&params, "target_path")?.to_owned();
                let format = param_deser(&params, "format")?;
                let scope = param_deser(&params, "scope")?;
                let include_tools = param_bool(&params, "include_tools")?;
                service
                    .export_session_for(
                        conn_id,
                        session_id,
                        &target_path,
                        format,
                        scope,
                        include_tools,
                    )
                    .await
            };
            r.await.and_then(ok)
        }
        "stage_attachments" => {
            let r = async {
                let paths = param_deser::<Vec<String>>(&params, "paths")?;
                service.stage_attachments(paths).await
            };
            r.await.and_then(ok)
        }
        "get_desktop_prefs" => prefs::get_desktop_prefs().await.and_then(ok),
        "set_nickname" => {
            let nickname = param_opt_str(&params, "nickname").map(str::to_owned);
            prefs::set_nickname(nickname).await.and_then(ok)
        }
        "set_avatar" => {
            let source = param_opt_str(&params, "source_path").map(str::to_owned);
            prefs::set_avatar(source).await.and_then(ok)
        }
        "update_desktop_prefs" => {
            let theme = param_opt_str(&params, "theme").map(str::to_owned);
            let font_size = param_opt(&params, "font_size")
                .and_then(Value::as_u64)
                .and_then(|v| u16::try_from(v).ok());
            let conversation_font = param_opt_str(&params, "conversation_font").map(str::to_owned);
            let reduce_motion = param_opt(&params, "reduce_motion").and_then(Value::as_bool);
            let inspector_open = param_opt(&params, "inspector_open").and_then(Value::as_bool);
            let r = async {
                let recent_workspaces = params
                    .get("recent_workspaces")
                    .cloned()
                    .map(serde_json::from_value::<Vec<String>>)
                    .transpose()
                    .map_err(|err| {
                        DesktopError::new(
                            "invalid_params",
                            format!("update_desktop_prefs recent_workspaces: {err}"),
                        )
                    })?;
                prefs::update_desktop_prefs(
                    theme,
                    font_size,
                    conversation_font,
                    reduce_motion,
                    inspector_open,
                    recent_workspaces,
                    param_opt_str(&params, "locale").map(str::to_owned),
                )
                .await
            };
            r.await.and_then(ok)
        }
        "get_user_name" => prefs::get_user_name().await.and_then(ok),
        "get_global_prompt" => prefs::get_global_prompt().await.and_then(ok),
        "set_global_prompt" => {
            let r = async {
                let content = param_string(&params, "content")?.to_owned();
                prefs::set_global_prompt(content).await
            };
            r.await.and_then(ok)
        }
        "fetch_attachment" => {
            let r = async {
                let method_str = param_string(&params, "method")?.to_owned();
                let uri = param_string(&params, "uri")?.to_owned();
                let scope = Arc::clone(&service.attachment_scope);
                let drafts = Arc::clone(&service.staged_drafts);
                tokio::task::spawn_blocking(move || {
                    let payload = attachment::resolve_attachment_request(
                        scope.as_ref(),
                        &drafts,
                        &method_str,
                        &uri,
                    );
                    use base64::{Engine, engine::general_purpose::STANDARD};
                    soyo_ipc::types::AttachmentPayloadDto {
                        status: payload.status,
                        content_type: payload.content_type.to_owned(),
                        body_b64: STANDARD.encode(&payload.body),
                    }
                })
                .await
                .map_err(|_| DesktopError::new("io_error", "Attachment fetch worker failed"))
            };
            r.await.and_then(ok)
        }
        "submit_prompt" | "compact_session" | "run_prompt" => {
            dispatch_streaming(owner, &method, params, &service, &writer).await
        }
        "subscribe_run" => {
            // Internal D-107 re-subscription (not in the D-106 frozen surface):
            // replay the run's bounded backlog then stream its live tail.
            let run_id = match param_string(&params, "run_id") {
                Ok(raw) => raw.to_owned(),
                Err(err) => {
                    send_frame(&writer, &err_frame(id, err)).await;
                    return;
                }
            };
            match service.subscribe_run(&run_id) {
                Some((backlog, receiver)) => {
                    let writer_for_events = Arc::clone(&writer);
                    let request_id = owner.request_id;
                    let forwarder = tokio::spawn(async move {
                        // Replay the captured backlog first, then tail live.
                        // The pair is gapless and duplicate-free (see service).
                        for env in backlog {
                            let frame = ServerFrame::Event {
                                id: request_id,
                                data: serde_json::to_value(&env).unwrap_or(Value::Null),
                            };
                            let mut w = writer_for_events.lock().await;
                            if write_frame(&mut w, &frame).await.is_err() {
                                return;
                            }
                        }
                        let mut receiver = receiver;
                        loop {
                            match receiver.recv().await {
                                Ok(env) => {
                                    let frame = ServerFrame::Event {
                                        id: request_id,
                                        data: serde_json::to_value(&env).unwrap_or(Value::Null),
                                    };
                                    let mut w = writer_for_events.lock().await;
                                    if write_frame(&mut w, &frame).await.is_err() {
                                        break;
                                    }
                                }
                                // Lagged past the ring: the client must resync
                                // from `read_session_snapshot`; end this stream.
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                                // Run ended, sender dropped: the terminal state
                                // is persisted; end this stream cleanly.
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    });
                    let _ = forwarder.await;
                    ok(serde_json::json!({ "subscribed": true, "run_id": run_id }))
                }
                None => Err(DesktopError::new(
                    "run_not_active",
                    format!("No active run matches '{run_id}'; read its persisted state instead"),
                )),
            }
        }
        _ => Err(DesktopError::new(
            "unknown_method",
            format!("Unknown helper method '{method}'"),
        )),
    };

    let frame = match result {
        Ok(value) => ServerFrame::Response { id, result: value },
        Err(err) => err_frame(id, err),
    };
    send_frame(&writer, &frame).await;
}

async fn dispatch_streaming(
    owner: ClientOwner,
    method: &str,
    params: Value,
    service: &Arc<HostService>,
    writer: &Arc<Mutex<FrameWriter>>,
) -> Result<Value, DesktopError> {
    let (events_tx, mut events_rx) = mpsc::unbounded_channel::<DesktopStreamEnvelope>();
    let writer_for_events = Arc::clone(writer);
    let forwarder = tokio::spawn(async move {
        while let Some(env) = events_rx.recv().await {
            let frame = ServerFrame::Event {
                id: owner.request_id,
                data: serde_json::to_value(&env).unwrap_or(Value::Null),
            };
            send_frame(&writer_for_events, &frame).await;
        }
    });
    let sink = StreamSink::Mpsc(events_tx);
    let result = match method {
        "submit_prompt" => {
            let prompt_params: soyo_ipc::types::SubmitPromptParams = serde_json::from_value(params)
                .map_err(|err| {
                    DesktopError::new("invalid_params", format!("submit_prompt params: {err}"))
                })?;
            service.submit_prompt_for(owner, prompt_params, sink).await
        }
        "run_prompt" => {
            let run_params: soyo_ipc::types::RunPromptParams = serde_json::from_value(params)
                .map_err(|err| {
                    DesktopError::new("invalid_params", format!("run_prompt params: {err}"))
                })?;
            service.run_prompt_for(owner, run_params, sink).await
        }
        _ => {
            let raw_events = param_bool(&params, "raw_events").unwrap_or(false);
            let sid = param_opt_str(&params, "session_id");
            service
                .compact_session_for(owner, sid, raw_events, sink)
                .await
        }
    };
    let _ = forwarder.await;
    result.and_then(ok)
}

#[cfg(test)]
mod dispatch_tests {
    /// Every method the SDK freeze publishes (D-106) must have a dispatch arm
    /// in `dispatch`/`dispatch_streaming` — this guards against a rename that
    /// silently turns a frozen method into `unknown_method`.
    #[test]
    fn published_methods_all_dispatch() {
        let source = include_str!("server.rs");
        for method in soyo_ipc::protocol::PUBLISHED_METHODS {
            let arm = format!("\"{method}\" =>");
            let streaming_arm = format!("\"{method}\"");
            assert!(
                source.contains(&arm) || source.contains(&streaming_arm),
                "published method '{method}' has no dispatch arm in server.rs"
            );
        }
    }
}
