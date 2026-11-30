//! Independent versioned SQLite storage for queued tasks and dispatch intents.
//!
//! A workspace may host several tasks, so there is no workspace lease table.
//! Dispatch intents are the crash-recovery record: an attempt whose worker
//! lease expires before the outcome is recorded is marked `unknown` and the
//! task waits for an explicit resolution instead of being replayed.

use super::{
    DispatchState, TaskDispatch, TaskId, TaskRecord, TaskRunKind, TaskRunSummary, TaskStatus,
    failure,
};
use crate::{
    contract::{BoundaryError, ErrorInfo, RunId, RunStatus},
    metrics::RunMetrics,
    redaction,
    remote::{RemoteSyncLimits, RemoteTaskResult, valid_worker_id},
    subagent::PersistentSubagentJob,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

const DATABASE_NAME: &str = "tasks.sqlite3";
/// v1: initial three-table layout. v2: `task_leases.ttl_ms` remembers the TTL
/// negotiated at acquire time so renewals honor it instead of the default.
const SCHEMA_VERSION: i64 = 2;
const APPLICATION_ID: i64 = 0x5354_5131;
const MAX_TASK_ROWS: usize = 1024;
const SCHEMA: &str = r#"
CREATE TABLE tasks (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    workspace TEXT NOT NULL,
    profile TEXT NOT NULL,
    status TEXT NOT NULL,
    revision INTEGER NOT NULL,
    record TEXT NOT NULL
);
CREATE INDEX tasks_status ON tasks(status, revision);
CREATE TABLE task_leases (
    task_id TEXT PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
    owner TEXT NOT NULL,
    expires_at_ms INTEGER NOT NULL,
    ttl_ms INTEGER
);
CREATE TABLE task_dispatches (
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL,
    run_id TEXT NOT NULL,
    state TEXT NOT NULL,
    PRIMARY KEY(task_id, attempt)
);
CREATE INDEX task_dispatches_state ON task_dispatches(state);
"#;

fn storage(code: &str, message: &str) -> BoundaryError {
    failure(code, message)
}

fn sql_error(_error: rusqlite::Error) -> BoundaryError {
    storage("task_storage", "Task database operation failed")
}

fn io_error() -> BoundaryError {
    storage("task_storage", "Task storage I/O failed")
}

#[derive(Debug, Clone)]
pub struct StoreSettings {
    pub busy_timeout: Duration,
    pub default_lease_ttl_ms: u64,
}

impl Default for StoreSettings {
    fn default() -> Self {
        Self {
            busy_timeout: Duration::from_secs(5),
            default_lease_ttl_ms: 60_000,
        }
    }
}

/// Extra durable payload attached to one finished attempt.
enum AttemptPayload {
    Plain,
    Subagent(Box<PersistentSubagentJob>),
    Remote(RemoteTaskResult),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskLease {
    pub task_id: TaskId,
    pub owner: String,
    pub expires_at_ms: u64,
    /// TTL negotiated when the lease was acquired. Renewals pass it back so a
    /// caller-supplied TTL (remote worker claims) survives heartbeats instead
    /// of silently falling back to the store default.
    pub ttl_ms: u64,
}

#[derive(Clone)]
pub struct TaskStore {
    connection: Arc<Mutex<Connection>>,
    path: PathBuf,
    secrets: Arc<Vec<String>>,
    settings: StoreSettings,
}

fn id(value: impl std::fmt::Display) -> String {
    value.to_string()
}

fn encode(record: &TaskRecord, secrets: &[String]) -> Result<String, BoundaryError> {
    record.validate()?;
    let mut value = serde_json::to_value(record)
        .map_err(|_| storage("task_storage", "Task record cannot be encoded"))?;
    let original = value.clone();
    redaction::redact(&mut value, secrets)
        .map_err(|_| storage("storage_sensitive_data", "Task contains protected data"))?;
    if value != original {
        return Err(storage(
            "storage_sensitive_data",
            "Task contains a configured credential",
        ));
    }
    let encoded = serde_json::to_string(&value)
        .map_err(|_| storage("task_storage", "Task record cannot be encoded"))?;
    if redaction::contains_secret(&encoded, secrets) {
        return Err(storage(
            "storage_sensitive_data",
            "Task contains a configured credential",
        ));
    }
    Ok(encoded)
}

fn decode(raw: &str) -> Result<TaskRecord, BoundaryError> {
    let record: TaskRecord =
        serde_json::from_str(raw).map_err(|_| storage("task_corrupt", "Task record is invalid"))?;
    record
        .validate()
        .map_err(|_| storage("task_corrupt", "Task record violates its invariants"))?;
    Ok(record)
}

fn load_connection(connection: &Connection, task_id: TaskId) -> Result<TaskRecord, BoundaryError> {
    let raw: String = connection
        .query_row(
            "SELECT record FROM tasks WHERE id=?1",
            [id(task_id.0)],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql_error)?
        .ok_or_else(|| storage("task_not_found", "Task was not found"))?;
    decode(&raw)
}

fn write_connection(
    connection: &Connection,
    record: &TaskRecord,
    secrets: &[String],
    expected_revision: Option<u64>,
) -> Result<(), BoundaryError> {
    let raw = encode(record, secrets)?;
    let status = serde_json::to_value(record.status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| storage("task_storage", "Task status cannot be encoded"))?;
    let changed = connection
        .execute(
            "UPDATE tasks SET status=?2,revision=?3,record=?4 WHERE id=?1 AND (?5 IS NULL OR revision=?5)",
            params![
                id(record.id.0),
                status,
                i64::try_from(record.revision).unwrap_or(i64::MAX),
                raw,
                expected_revision.map(|value| i64::try_from(value).unwrap_or(i64::MAX))
            ],
        )
        .map_err(sql_error)?;
    if changed != 1 {
        return Err(storage("task_not_found", "Task was not found"));
    }
    Ok(())
}

fn active_lease(
    connection: &Connection,
    task_id: TaskId,
    owner: &str,
    now_ms: u64,
) -> Result<(), BoundaryError> {
    let lease: Option<(String, u64)> = connection
        .query_row(
            "SELECT owner,expires_at_ms FROM task_leases WHERE task_id=?1",
            [id(task_id.0)],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(sql_error)?;
    match lease {
        Some((current, until)) if current == owner && until > now_ms => Ok(()),
        Some(_) => Err(storage("task_leased", "Task is owned by another worker")),
        None => Err(storage("task_lease_lost", "Task worker lease is missing")),
    }
}

fn dispatch_state_label(state: DispatchState) -> &'static str {
    match state {
        DispatchState::Intent => "intent",
        DispatchState::Running => "running",
        DispatchState::Completed => "completed",
        DispatchState::Failed => "failed",
        DispatchState::Unknown => "unknown",
        DispatchState::Expired => "expired",
    }
}

impl TaskStore {
    /// Open the private task queue database. This performs only local schema work.
    pub fn open(data_dir: &Path, secrets: Vec<String>) -> Result<Self, BoundaryError> {
        Self::open_with_settings(data_dir, secrets, StoreSettings::default())
    }

    pub fn open_with_settings(
        data_dir: &Path,
        secrets: Vec<String>,
        settings: StoreSettings,
    ) -> Result<Self, BoundaryError> {
        if settings.busy_timeout.is_zero() || settings.default_lease_ttl_ms == 0 {
            return Err(storage(
                "invalid_task_store",
                "Task storage timeouts must be positive",
            ));
        }
        let root = data_dir.join("tasks");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&root)
            .map_err(|_| io_error())?;
        let root = fs::canonicalize(&root).map_err(|_| io_error())?;
        let metadata = fs::symlink_metadata(&root).map_err(|_| io_error())?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            return Err(storage("task_storage", "Task directory is unsafe"));
        }
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(|_| io_error())?;
        let path = root.join(DATABASE_NAME);
        let created = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)
        {
            Ok(file) => {
                drop(file);
                true
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
            Err(_) => return Err(io_error()),
        };
        let metadata = fs::symlink_metadata(&path).map_err(|_| io_error())?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(storage("task_storage", "Task database is unsafe"));
        }
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(|_| io_error())?;
        let mut connection = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(sql_error)?;
        connection
            .busy_timeout(settings.busy_timeout)
            .map_err(sql_error)?;
        connection
            .pragma_update(None, "foreign_keys", true)
            .map_err(sql_error)?;
        connection
            .pragma_update(None, "synchronous", "FULL")
            .map_err(sql_error)?;
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(sql_error)?;
        let application: i64 = connection
            .pragma_query_value(None, "application_id", |row| row.get(0))
            .map_err(sql_error)?;
        if created {
            if version != 0 || application != 0 {
                return Err(storage("task_corrupt", "new Task database is not empty"));
            }
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            transaction.execute_batch(SCHEMA).map_err(sql_error)?;
            transaction
                .pragma_update(None, "application_id", APPLICATION_ID)
                .map_err(sql_error)?;
            transaction
                .pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(sql_error)?;
            transaction.commit().map_err(sql_error)?;
        } else if application != APPLICATION_ID {
            return Err(storage(
                "task_corrupt",
                "Task database application identity is unsupported",
            ));
        } else if version > SCHEMA_VERSION {
            return Err(storage(
                "task_storage_version",
                "Task database version is unsupported",
            ));
        } else if version < SCHEMA_VERSION {
            // Migrations apply stepwise so a future v3 builds on the same
            // chain instead of replaying earlier steps.
            if version < 2 {
                // v1 → v2: lease rows remember the TTL negotiated at acquire
                // time so a renewal does not silently fall back to the store
                // default.
                let transaction = connection
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(sql_error)?;
                transaction
                    .execute_batch("ALTER TABLE task_leases ADD COLUMN ttl_ms INTEGER")
                    .map_err(sql_error)?;
                transaction.commit().map_err(sql_error)?;
                connection
                    .pragma_update(None, "user_version", 2)
                    .map_err(sql_error)?;
            }
        }
        let journal: String = connection
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .map_err(sql_error)?;
        if !journal.eq_ignore_ascii_case("wal") {
            return Err(storage("task_storage", "Task storage WAL is unavailable"));
        }
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
            path,
            secrets: Arc::new(secrets),
            settings,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub async fn create(&self, record: TaskRecord) -> Result<TaskRecord, BoundaryError> {
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let raw = encode(&record, &secrets)?;
            let status = serde_json::to_value(record.status)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
                .ok_or_else(|| storage("task_storage", "Task status cannot be encoded"))?;
            connection
                .execute(
                    "INSERT INTO tasks(id,session_id,workspace,profile,status,revision,record) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                    params![
                        id(record.id.0),
                        id(record.session_id.0),
                        record.workspace.to_string_lossy(),
                        record.profile,
                        status,
                        i64::try_from(record.revision).unwrap_or(i64::MAX),
                        raw
                    ],
                )
                .map_err(|_| storage("task_exists", "Task already exists"))?;
            Ok(record)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    pub async fn load(&self, task_id: TaskId) -> Result<TaskRecord, BoundaryError> {
        let connection = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            load_connection(&connection, task_id)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    pub async fn list(&self) -> Result<Vec<TaskRecord>, BoundaryError> {
        let connection = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let mut statement = connection
                .prepare("SELECT record FROM tasks ORDER BY revision DESC,id LIMIT ?1")
                .map_err(sql_error)?;
            let rows = statement
                .query_map([i64::try_from(MAX_TASK_ROWS).unwrap_or(i64::MAX)], |row| {
                    row.get::<_, String>(0)
                })
                .map_err(sql_error)?;
            let mut tasks = Vec::new();
            for row in rows {
                tasks.push(decode(&row.map_err(sql_error)?)?);
            }
            Ok(tasks)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    pub async fn save(
        &self,
        mut record: TaskRecord,
        expected_revision: u64,
    ) -> Result<TaskRecord, BoundaryError> {
        record.revision = expected_revision.saturating_add(1);
        record.validate()?;
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            write_connection(&connection, &record, &secrets, Some(expected_revision))
                .map_err(|_| storage("task_conflict", "Task revision changed before save"))?;
            Ok(record)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    pub async fn acquire_lease(
        &self,
        task_id: TaskId,
        owner: String,
        now_ms: u64,
        ttl_ms: Option<u64>,
    ) -> Result<TaskLease, BoundaryError> {
        if owner.is_empty()
            || owner.len() > 128
            || owner.chars().any(crate::text::is_terminal_control)
        {
            return Err(storage("invalid_task_lease", "Task owner is invalid"));
        }
        let ttl = ttl_ms.unwrap_or(self.settings.default_lease_ttl_ms);
        if ttl == 0 {
            return Err(storage("invalid_task_lease", "Task lease must be positive"));
        }
        let expires = now_ms.saturating_add(ttl);
        let connection = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            load_connection(&transaction, task_id)?;
            let current: Option<(String, u64)> = transaction
                .query_row(
                    "SELECT owner,expires_at_ms FROM task_leases WHERE task_id=?1",
                    [id(task_id.0)],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(sql_error)?;
            if let Some((current, until)) = current
                && current != owner
                && until > now_ms
            {
                return Err(storage("task_leased", "Task is owned by another worker"));
            }
            transaction
                .execute(
                    "INSERT INTO task_leases(task_id,owner,expires_at_ms,ttl_ms) VALUES(?1,?2,?3,?4) ON CONFLICT(task_id) DO UPDATE SET owner=excluded.owner,expires_at_ms=excluded.expires_at_ms,ttl_ms=excluded.ttl_ms",
                    params![
                        id(task_id.0),
                        owner.clone(),
                        i64::try_from(expires).unwrap_or(i64::MAX),
                        i64::try_from(ttl).unwrap_or(i64::MAX)
                    ],
                )
                .map_err(sql_error)?;
            transaction.commit().map_err(sql_error)?;
            Ok(TaskLease {
                task_id,
                owner,
                expires_at_ms: expires,
                ttl_ms: ttl,
            })
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Current lease row for a task, if any. Remote claims renew and confirm
    /// a start through the stored lease rather than holding it in memory.
    pub async fn lease(&self, task_id: TaskId) -> Result<Option<TaskLease>, BoundaryError> {
        let connection = self.connection.clone();
        let default_ttl = self.settings.default_lease_ttl_ms;
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let lease: Option<(String, u64, Option<u64>)> = connection
                .query_row(
                    "SELECT owner,expires_at_ms,ttl_ms FROM task_leases WHERE task_id=?1",
                    [id(task_id.0)],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get::<_, i64>(1)? as u64,
                            row.get::<_, Option<i64>>(2)?.map(|ttl| ttl.max(0) as u64),
                        ))
                    },
                )
                .optional()
                .map_err(sql_error)?;
            Ok(lease.map(|(owner, expires_at_ms, ttl_ms)| TaskLease {
                task_id,
                owner,
                expires_at_ms,
                // Rows written before schema v2 carry no TTL; the pre-existing
                // behavior for them is exactly the store default.
                ttl_ms: ttl_ms.unwrap_or(default_ttl),
            }))
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    pub async fn release_lease(&self, lease: &TaskLease) -> Result<(), BoundaryError> {
        let connection = self.connection.clone();
        let task_id = lease.task_id;
        let owner = lease.owner.clone();
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            connection
                .execute(
                    "DELETE FROM task_leases WHERE task_id=?1 AND owner=?2",
                    params![id(task_id.0), owner],
                )
                .map_err(sql_error)?;
            Ok(())
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Renew a lease. An explicit `ttl_ms` wins; otherwise the TTL the lease
    /// was acquired with is honored, falling back to the store default only
    /// for leases that never carried one.
    pub async fn renew_lease(
        &self,
        lease: &mut TaskLease,
        now_ms: u64,
        ttl_ms: Option<u64>,
    ) -> Result<(), BoundaryError> {
        let ttl = ttl_ms.unwrap_or(lease.ttl_ms);
        if ttl == 0 {
            return Err(storage("invalid_task_lease", "Task lease must be positive"));
        }
        let expires = now_ms.saturating_add(ttl);
        let connection = self.connection.clone();
        let task_id = lease.task_id;
        let owner = lease.owner.clone();
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let changed = connection
                .execute(
                    "UPDATE task_leases SET expires_at_ms=?3 WHERE task_id=?1 AND owner=?2",
                    params![
                        id(task_id.0),
                        owner.clone(),
                        i64::try_from(expires).unwrap_or(i64::MAX)
                    ],
                )
                .map_err(sql_error)?;
            if changed != 1 {
                return Err(storage("task_lease_lost", "Task worker lease was lost"));
            }
            Ok(())
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))??;
        lease.expires_at_ms = expires;
        Ok(())
    }

    /// Atomically check the worker lease, require a queued task, mark it running
    /// and record the dispatch intent for the new attempt in one transaction.
    pub async fn begin_attempt(
        &self,
        lease: &TaskLease,
        run_id: RunId,
        now_ms: u64,
        now: String,
    ) -> Result<TaskDispatch, BoundaryError> {
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        let task_id = lease.task_id;
        let owner = lease.owner.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            active_lease(&transaction, task_id, &owner, now_ms)?;
            let mut record = load_connection(&transaction, task_id)?;
            if record.status != TaskStatus::Queued {
                return Err(storage(
                    "invalid_task_state",
                    "Task is not queued for another attempt",
                ));
            }
            let prior: i64 = transaction
                .query_row(
                    "SELECT COUNT(*) FROM task_dispatches WHERE task_id=?1",
                    [id(task_id.0)],
                    |row| row.get(0),
                )
                .map_err(sql_error)?;
            let attempt = u32::try_from(prior)
                .unwrap_or(u32::MAX)
                .saturating_add(1);
            record.status = TaskStatus::Running;
            record.last_run_id = Some(run_id);
            // A new attempt supersedes any previously held remote result, and
            // the workspace was packaged successfully — the consecutive
            // dispatch-preparation failure count restarts.
            record.remote_result = None;
            record.remote_dispatch_failures = 0;
            record.updated_at = now;
            record.revision = record.revision.saturating_add(1);
            record.validate()?;
            write_connection(&transaction, &record, &secrets, None)?;
            transaction
                .execute(
                    "INSERT INTO task_dispatches(task_id,attempt,run_id,state) VALUES(?1,?2,?3,'intent')",
                    params![id(task_id.0), i64::from(attempt), id(run_id.0)],
                )
                .map_err(sql_error)?;
            transaction.commit().map_err(sql_error)?;
            Ok(TaskDispatch {
                task_id,
                attempt,
                run_id,
            })
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Mark a recorded dispatch intent as actively running.
    pub async fn mark_running(
        &self,
        dispatch: &TaskDispatch,
        lease: &TaskLease,
        now_ms: u64,
    ) -> Result<(), BoundaryError> {
        let connection = self.connection.clone();
        let task_id = lease.task_id;
        let owner = lease.owner.clone();
        let attempt = dispatch.attempt;
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            active_lease(&transaction, task_id, &owner, now_ms)?;
            let changed = transaction
                .execute(
                    "UPDATE task_dispatches SET state='running' WHERE task_id=?1 AND attempt=?2 AND state='intent'",
                    params![id(task_id.0), i64::from(attempt)],
                )
                .map_err(sql_error)?;
            if changed != 1 {
                return Err(storage(
                    "task_dispatch_conflict",
                    "Task dispatch changed before start",
                ));
            }
            transaction.commit().map_err(sql_error)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Bind a queued task to a remote worker (or clear the binding).
    ///
    /// Only queued tasks can be (re)assigned: a running attempt already owns
    /// its worker through the lease and is never redirected mid-flight.
    pub async fn assign_worker(
        &self,
        task_id: TaskId,
        worker_id: Option<String>,
        now: String,
    ) -> Result<TaskRecord, BoundaryError> {
        if let Some(worker) = &worker_id
            && !valid_worker_id(worker)
        {
            return Err(storage(
                "invalid_task_lease",
                "Remote worker identifier is invalid",
            ));
        }
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let mut record = load_connection(&transaction, task_id)?;
            if record.run_kind != TaskRunKind::Task {
                return Err(storage(
                    "invalid_task_state",
                    "only ordinary Tasks can be dispatched to a remote worker",
                ));
            }
            if record.status != TaskStatus::Queued {
                return Err(storage(
                    "invalid_task_state",
                    "Task must be queued before it can be assigned to a worker",
                ));
            }
            record.remote_worker = worker_id;
            record.updated_at = now;
            record.revision = record.revision.saturating_add(1);
            record.validate()?;
            write_connection(&transaction, &record, &secrets, None)?;
            transaction.commit().map_err(sql_error)?;
            Ok(record)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Highest-attempt dispatch row for a task, for cross-checking the
    /// attempt number a worker reports against the recorded dispatch
    /// (SR-08). Returns `(attempt, run_id, state)` or `None` when the task
    /// was never dispatched.
    pub async fn current_dispatch(
        &self,
        task_id: TaskId,
    ) -> Result<Option<(u32, RunId, DispatchState)>, BoundaryError> {
        let connection = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let row: Option<(i64, String, String)> = connection
                .query_row(
                    "SELECT attempt,run_id,state FROM task_dispatches WHERE task_id=?1 ORDER BY attempt DESC LIMIT 1",
                    [id(task_id.0)],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(sql_error)?;
            row.map(|(attempt, run_id, state)| {
                let attempt = u32::try_from(attempt)
                    .map_err(|_| storage("task_corrupt", "Task dispatch attempt is invalid"))?;
                let run_id = run_id
                    .parse::<uuid::Uuid>()
                    .map(RunId)
                    .map_err(|_| storage("task_corrupt", "Task Run ID is invalid"))?;
                let state = match state.as_str() {
                    "intent" => DispatchState::Intent,
                    "running" => DispatchState::Running,
                    "completed" => DispatchState::Completed,
                    "failed" => DispatchState::Failed,
                    "unknown" => DispatchState::Unknown,
                    "expired" => DispatchState::Expired,
                    _ => return Err(storage("task_corrupt", "Task dispatch state is invalid")),
                };
                Ok((attempt, run_id, state))
            })
            .transpose()
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Record one remote dispatch-preparation failure (the owning side could
    /// not scan or package the workspace). After
    /// [`MAX_REMOTE_DISPATCH_FAILURES`] consecutive failures the task is
    /// blocked with the failure recorded, so a permanently unsyncable
    /// workspace stops poisoning every later claim. Any successful attempt
    /// start resets the counter (`begin_attempt`).
    pub async fn record_dispatch_failure(
        &self,
        task_id: TaskId,
        code: &str,
        message: &str,
        now: String,
    ) -> Result<TaskRecord, BoundaryError> {
        if code.is_empty() || code.len() > 128 {
            return Err(storage("invalid_task", "failure code is invalid"));
        }
        let mut detail = message.chars().take(512).collect::<String>();
        while !detail.is_char_boundary(detail.len()) {
            detail.pop();
        }
        let code = code.to_owned();
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let mut record = load_connection(&transaction, task_id)?;
            if record.status != TaskStatus::Queued {
                // The task moved on concurrently (cancelled, paused, claimed by
                // a recovered lease); the failure count is only meaningful
                // while it still waits for dispatch.
                return Ok(record);
            }
            record.remote_dispatch_failures = record.remote_dispatch_failures.saturating_add(1);
            if record.remote_dispatch_failures >= super::MAX_REMOTE_DISPATCH_FAILURES {
                record.status = TaskStatus::Blocked;
                record.failure = Some(ErrorInfo {
                    code: code.clone(),
                    message: format!(
                        "remote dispatch preparation failed {} times in a row; last error: {detail}",
                        record.remote_dispatch_failures
                    ),
                });
            }
            record.updated_at = now;
            record.revision = record.revision.saturating_add(1);
            record.validate()?;
            write_connection(&transaction, &record, &secrets, None)?;
            transaction.commit().map_err(sql_error)?;
            Ok(record)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Record the terminal outcome of an attempt inside one transaction.
    /// A run whose status is cancelled or whose persistence was not saved is
    /// treated as an unknown side effect: the task waits for resolution and
    /// the dispatch is marked `unknown` rather than replayed.
    pub async fn finish_attempt(
        &self,
        lease: &TaskLease,
        dispatch: &TaskDispatch,
        summary: TaskRunSummary,
        metrics: &RunMetrics,
        now: String,
    ) -> Result<TaskRecord, BoundaryError> {
        self.finish_attempt_inner(
            lease,
            dispatch,
            summary,
            metrics,
            AttemptPayload::Plain,
            now,
        )
        .await
    }

    /// Finish one remote-worker attempt, storing the unverified worker result
    /// (summary text plus changed-file manifest) in the same transaction as the
    /// terminal status. Files are only materialized later by an explicit
    /// three-way apply.
    pub async fn finish_remote_attempt(
        &self,
        lease: &TaskLease,
        dispatch: &TaskDispatch,
        summary: TaskRunSummary,
        metrics: &RunMetrics,
        remote: RemoteTaskResult,
        now: String,
    ) -> Result<TaskRecord, BoundaryError> {
        self.finish_attempt_inner(
            lease,
            dispatch,
            summary,
            metrics,
            AttemptPayload::Remote(remote),
            now,
        )
        .await
    }

    /// Finish one persistent subagent attempt, storing the child's updated job
    /// payload (summary, changed files, conflicts) in the same transaction as
    /// the terminal status.
    pub async fn finish_subagent_attempt(
        &self,
        lease: &TaskLease,
        dispatch: &TaskDispatch,
        summary: TaskRunSummary,
        metrics: &RunMetrics,
        job: PersistentSubagentJob,
        now: String,
    ) -> Result<TaskRecord, BoundaryError> {
        self.finish_attempt_inner(
            lease,
            dispatch,
            summary,
            metrics,
            AttemptPayload::Subagent(Box::new(job)),
            now,
        )
        .await
    }

    async fn finish_attempt_inner(
        &self,
        lease: &TaskLease,
        dispatch: &TaskDispatch,
        summary: TaskRunSummary,
        metrics: &RunMetrics,
        payload: AttemptPayload,
        now: String,
    ) -> Result<TaskRecord, BoundaryError> {
        summary.validate()?;
        if let AttemptPayload::Subagent(job) = &payload {
            job.validate()?;
        }
        if let AttemptPayload::Remote(remote) = &payload {
            remote.validate(&RemoteSyncLimits::default())?;
            if remote.run_id != summary.run_id {
                return Err(storage(
                    "invalid_task_state",
                    "Remote worker result does not match the finished Run",
                ));
            }
        }
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        let metrics = metrics.clone();
        let task_id = lease.task_id;
        let owner = lease.owner.clone();
        let attempt = dispatch.attempt;
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let current: Option<String> = transaction
                .query_row(
                    "SELECT owner FROM task_leases WHERE task_id=?1",
                    [id(task_id.0)],
                    |row| row.get(0),
                )
                .optional()
                .map_err(sql_error)?;
            if current.as_deref() != Some(owner.as_str()) {
                return Err(storage("task_lease_lost", "Task worker lease was lost"));
            }
            let mut record = load_connection(&transaction, task_id)?;
            if !matches!(
                record.status,
                TaskStatus::Running | TaskStatus::Paused | TaskStatus::Cancelled
            ) || record.last_run_id != Some(summary.run_id)
            {
                return Err(storage(
                    "task_dispatch_conflict",
                    "Task is not waiting for this Run result",
                ));
            }
            match payload {
                AttemptPayload::Plain => {}
                AttemptPayload::Subagent(job) => {
                    if record.run_kind != TaskRunKind::Subagent {
                        return Err(storage(
                            "invalid_task_state",
                            "Task is not a persistent subagent job",
                        ));
                    }
                    // The attempt payload is the job as it looked when the
                    // attempt started. Fold its outputs into the current record
                    // instead of overwriting, so an operator merge or discard
                    // that landed while the worker ran is not rolled back
                    // (`G-13`).
                    record.subagent = Some(match record.subagent.take() {
                        Some(stored) => PersistentSubagentJob::absorb_attempt(stored, *job),
                        None => *job,
                    });
                }
                AttemptPayload::Remote(remote) => {
                    if record.run_kind != TaskRunKind::Task {
                        return Err(storage(
                            "invalid_task_state",
                            "a remote result cannot be stored on a subagent job",
                        ));
                    }
                    if record.remote_worker.as_deref() != Some(remote.worker_id.as_str()) {
                        return Err(storage(
                            "invalid_task_state",
                            "remote result does not belong to the assigned worker",
                        ));
                    }
                    record.remote_result = Some(remote);
                }
            }
            let run_completed = summary.status == RunStatus::Completed && summary.persistence_saved;
            let requested_status = record.status;
            let mut dispatch_state = if run_completed {
                DispatchState::Completed
            } else {
                DispatchState::Failed
            };
            record.last_result = Some(summary.clone());
            record.updated_at = now;
            match summary.status {
                RunStatus::Completed if summary.persistence_saved => {
                    record.status = TaskStatus::Completed;
                    record.failure = None;
                }
                RunStatus::Completed => {
                    dispatch_state = DispatchState::Unknown;
                    record.status = TaskStatus::WaitingUnknown;
                    record.failure = Some(ErrorInfo {
                        code: "task_outcome_unknown".into(),
                        message: "the Run completed but its outcome was not persisted".into(),
                    });
                }
                RunStatus::Cancelled => {
                    dispatch_state = DispatchState::Unknown;
                    record.status = TaskStatus::WaitingUnknown;
                    record.failure = Some(ErrorInfo {
                        code: "task_outcome_unknown".into(),
                        message: "the Run was cancelled before its outcome was recorded".into(),
                    });
                }
                RunStatus::Failed | RunStatus::NeedsConfirmation | RunStatus::NeedsInput => {
                    record.status = TaskStatus::Failed;
                    record.failure = Some(ErrorInfo {
                        code: summary
                            .error_code
                            .clone()
                            .unwrap_or_else(|| "task_run_failed".into()),
                        message: summary
                            .stop_reason
                            .clone()
                            .unwrap_or_else(|| "the task Run failed".into()),
                    });
                }
                RunStatus::LimitReached => {
                    record.status = TaskStatus::Failed;
                    record.failure = Some(ErrorInfo {
                        code: "task_budget".into(),
                        message: summary
                            .stop_reason
                            .clone()
                            .unwrap_or_else(|| "the task Run reached its limits".into()),
                    });
                }
            }
            if let Some(error_code) = summary.error_code.as_deref()
                && error_code.contains("unknown")
                && record.status == TaskStatus::Failed
            {
                dispatch_state = DispatchState::Unknown;
                record.status = TaskStatus::WaitingUnknown;
                record.failure = Some(ErrorInfo {
                    code: "task_outcome_unknown".into(),
                    message: summary
                        .stop_reason
                        .clone()
                        .unwrap_or_else(|| "the Run outcome is unknown".into()),
                });
            }
            if requested_status == TaskStatus::Cancelled {
                record.status = TaskStatus::Cancelled;
                record.failure = None;
            } else if requested_status == TaskStatus::Paused {
                record.status = TaskStatus::Paused;
                if dispatch_state == DispatchState::Unknown {
                    // `G-07`: the operator interrupted this attempt, so the
                    // worker never recorded its outcome — the dispatch is
                    // unknown even though the task rows back to `Paused`. The
                    // interruption itself was explicit, but the attempt's side
                    // effects were never confirmed, so a plain resume must not
                    // requeue it as if nothing happened.
                    record.failure = Some(ErrorInfo {
                        code: "task_outcome_unknown".into(),
                        message: "the interrupted attempt's outcome was never recorded; resolve or discard it instead of resuming".into(),
                    });
                }
            }
            let _observed_requests = metrics
                .execution_requests
                .saturating_add(metrics.review_requests)
                .saturating_add(metrics.compaction_requests);
            record.revision = record.revision.saturating_add(1);
            record.validate()?;
            write_connection(&transaction, &record, &secrets, None)?;
            let changed = transaction
                .execute(
                    "UPDATE task_dispatches SET state=?3 WHERE task_id=?1 AND attempt=?2",
                    params![
                        id(task_id.0),
                        i64::from(attempt),
                        dispatch_state_label(dispatch_state),
                    ],
                )
                .map_err(sql_error)?;
            if changed != 1 {
                return Err(storage(
                    "task_dispatch_conflict",
                    "Task dispatch does not match the finished attempt",
                ));
            }
            transaction.commit().map_err(sql_error)?;
            Ok(record)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Operator-driven status transition. Pause is allowed from Queued, Running
    /// or Blocked; resume only requeues a Paused task whose interrupted attempt
    /// left no unconfirmed lineage; cancel is allowed from any non-terminal
    /// state. Unknown outcomes are never requeued here (`G-07`): a Paused task
    /// whose last dispatch was marked `unknown` can only advance to Cancelled —
    /// requeuing it would launder the explicit `resolve` gate through the
    /// pause/resume pair.
    pub async fn transition(
        &self,
        task_id: TaskId,
        target: TaskStatus,
        now: String,
    ) -> Result<TaskRecord, BoundaryError> {
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let mut record = load_connection(&transaction, task_id)?;
            let allowed = match target {
                TaskStatus::Paused => matches!(
                    record.status,
                    TaskStatus::Queued | TaskStatus::Running | TaskStatus::Blocked
                ),
                TaskStatus::Queued => {
                    record.status == TaskStatus::Paused
                        && !Self::paused_with_unknown_lineage(&transaction, task_id, &record)?
                }
                TaskStatus::Cancelled => !record.status.is_terminal(),
                _ => false,
            };
            if !allowed {
                return Err(storage(
                    "invalid_task_state",
                    "requested Task transition is not allowed from the current state",
                ));
            }
            record.status = target;
            if target == TaskStatus::Queued {
                record.failure = None;
                record.last_run_id = None;
                // `last_result` is bound to the cleared Run identity as a
                // pair; the attempt evidence lives in the dispatch history.
                record.last_result = None;
                record.remote_result = None;
            }
            record.updated_at = now;
            record.revision = record.revision.saturating_add(1);
            record.validate()?;
            write_connection(&transaction, &record, &secrets, None)?;
            transaction.commit().map_err(sql_error)?;
            Ok(record)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Whether the paused record's interrupted attempt ended with an
    /// unrecorded (unknown) outcome. Two independent signals are honored:
    /// the failure marker written by `finish_attempt_inner`, and the durable
    /// dispatch rows themselves — the latter also catches a worker that
    /// disappeared without ever finishing, where recovery later marked the
    /// dispatch `unknown` while the task was already paused.
    fn paused_with_unknown_lineage(
        transaction: &rusqlite::Transaction,
        task_id: TaskId,
        record: &TaskRecord,
    ) -> Result<bool, BoundaryError> {
        if record
            .failure
            .as_ref()
            .is_some_and(|failure| failure.code == "task_outcome_unknown")
        {
            return Ok(true);
        }
        let latest: Option<(i64, String)> = transaction
            .query_row(
                "SELECT attempt,state FROM task_dispatches WHERE task_id=?1 ORDER BY attempt DESC LIMIT 1",
                [id(task_id.0)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(sql_error)?;
        Ok(matches!(latest, Some((_, state)) if state == "unknown"))
    }

    /// Mark in-flight dispatches whose worker lease expired as `unknown` and
    /// move their tasks to `waiting_unknown`. Never replays a side effect:
    /// requeue requires an explicit `resolve_unknown` or `transition` call.
    pub async fn recover_unknown(
        &self,
        now_ms: u64,
        now: String,
    ) -> Result<Vec<TaskRecord>, BoundaryError> {
        self.recover_unknown_for(None, now_ms, now).await
    }

    /// Recovery restricted to one remote worker's assigned tasks. The worker
    /// claim calls this before scanning candidates so its own abandoned intent
    /// is requeued without touching any other task.
    pub async fn recover_unknown_for(
        &self,
        worker_id: Option<&str>,
        now_ms: u64,
        now: String,
    ) -> Result<Vec<TaskRecord>, BoundaryError> {
        let worker_id = worker_id.map(str::to_owned);
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let mut statement = transaction
                .prepare(
                    "SELECT d.task_id,d.attempt,d.run_id,d.state,l.owner FROM task_dispatches d LEFT JOIN task_leases l ON l.task_id=d.task_id WHERE d.state IN ('intent','running') AND (l.task_id IS NULL OR l.expires_at_ms<=?1) ORDER BY d.task_id",
                )
                .map_err(sql_error)?;
            let rows = statement
                .query_map([i64::try_from(now_ms).unwrap_or(i64::MAX)], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, Option<String>>(4)?,
                    ))
                })
                .map_err(sql_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            drop(statement);
            let mut recovered = Vec::new();
            for (task_id, attempt, run_id, dispatch_state, owner) in rows {
                let task_id = task_id
                    .parse::<uuid::Uuid>()
                    .map(TaskId)
                    .map_err(|_| storage("task_corrupt", "Task ID is invalid"))?;
                let run_id = run_id
                    .parse::<uuid::Uuid>()
                    .map(RunId)
                    .map_err(|_| storage("task_corrupt", "Task Run ID is invalid"))?;
                let mut record = load_connection(&transaction, task_id)?;
                if let Some(worker_id) = worker_id.as_deref()
                    && record.remote_worker.as_deref() != Some(worker_id)
                {
                    continue;
                }
                // A remote dispatch that never reached `remote_task_start` is
                // provably side-effect free: the worker confirms the start
                // before executing anything. Such an attempt returns to the
                // queue instead of waiting for manual resolution. A confirmed
                // start keeps the never-auto-replay rule (`waiting_unknown`).
                let unstarted_remote = dispatch_state == "intent"
                    && (record.remote_worker.is_some()
                        || owner
                            .as_deref()
                            .is_some_and(|owner| owner.starts_with("remote:")));
                let next_dispatch = if unstarted_remote {
                    DispatchState::Expired
                } else {
                    DispatchState::Unknown
                };
                transaction
                    .execute(
                        "UPDATE task_dispatches SET state=?3 WHERE task_id=?1 AND attempt=?2",
                        params![
                            id(task_id.0),
                            attempt,
                            dispatch_state_label(next_dispatch)
                        ],
                    )
                    .map_err(sql_error)?;
                if record.status.is_terminal() {
                    continue;
                }
                let requested_status = record.status;
                if unstarted_remote {
                    record.status = match requested_status {
                        TaskStatus::Cancelled => TaskStatus::Cancelled,
                        TaskStatus::Paused => TaskStatus::Paused,
                        _ => TaskStatus::Queued,
                    };
                    if record.status == TaskStatus::Queued {
                        record.failure = None;
                        record.last_run_id = None;
                        record.remote_result = None;
                    }
                } else {
                    record.last_run_id = Some(run_id);
                    record.status = match requested_status {
                        TaskStatus::Cancelled => TaskStatus::Cancelled,
                        TaskStatus::Paused => TaskStatus::Paused,
                        _ => TaskStatus::WaitingUnknown,
                    };
                    if record.status == TaskStatus::WaitingUnknown {
                        record.failure = Some(ErrorInfo {
                            code: "task_outcome_unknown".into(),
                            message: "worker stopped before the Run outcome was recorded".into(),
                        });
                    } else if record.status == TaskStatus::Paused {
                        // `G-07`: the dispatch is now durably unknown, so the
                        // paused row carries the lineage marker — a plain
                        // resume must never requeue this attempt's unconfirmed
                        // side effects, and the operator sees why.
                        record.failure = Some(ErrorInfo {
                            code: "task_outcome_unknown".into(),
                            message: "the interrupted attempt's outcome was never recorded; resolve or discard it instead of resuming".into(),
                        });
                    }
                }
                record.updated_at = now.clone();
                record.revision = record.revision.saturating_add(1);
                record.validate()?;
                write_connection(&transaction, &record, &secrets, None)?;
                recovered.push(record);
            }
            transaction.commit().map_err(sql_error)?;
            Ok(recovered)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Count non-terminal tasks whose execution context is `session_id`.
    /// Deleting a session while such rows exist strands them: queued rows
    /// redispatch against a missing session forever and `waiting_unknown`
    /// rows can never be resolved, so the caller refuses the delete.
    pub async fn count_live_tasks_for_session(
        &self,
        session_id: crate::contract::SessionId,
    ) -> Result<u64, BoundaryError> {
        let connection = self.connection.clone();
        let key = id(session_id.0);
        tokio::task::spawn_blocking(move || {
            let connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let count: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM tasks WHERE session_id=?1 AND status NOT IN ('completed','failed','cancelled')",
                    [&key],
                    |row| row.get(0),
                )
                .map_err(sql_error)?;
            u64::try_from(count).map_err(|_| storage("task_corrupt", "Task count is invalid"))
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Repair orphaned rows after their session was deleted (or otherwise
    /// became unrecoverable): every non-terminal task bound to `session_id`
    /// transitions to terminal `cancelled` with an explicit failure record so
    /// operators can still see what happened. Already terminal rows are left
    /// untouched. Returns the cancelled records in stable id order.
    pub async fn cancel_orphaned_for_session(
        &self,
        session_id: crate::contract::SessionId,
        now: String,
    ) -> Result<Vec<TaskRecord>, BoundaryError> {
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        let key = id(session_id.0);
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let mut statement = transaction
                .prepare(
                    "SELECT id FROM tasks WHERE session_id=?1 AND status NOT IN ('completed','failed','cancelled') ORDER BY id",
                )
                .map_err(sql_error)?;
            let ids = statement
                .query_map([&key], |row| row.get::<_, String>(0))
                .map_err(sql_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(sql_error)?;
            drop(statement);
            let mut cancelled = Vec::new();
            for raw_id in ids {
                let task_id = raw_id
                    .parse::<uuid::Uuid>()
                    .map(TaskId)
                    .map_err(|_| storage("task_corrupt", "Task ID is invalid"))?;
                let mut record = load_connection(&transaction, task_id)?;
                // Elide the transition for rows that reached a terminal state
                // between the scan and now (the scan and write share one
                // transaction, so this is belt-and-braces against row reuse).
                if record.status.is_terminal() {
                    continue;
                }
                record.status = TaskStatus::Cancelled;
                record.failure = Some(ErrorInfo {
                    code: "task_session_deleted".into(),
                    message: "the session this task belonged to was deleted".into(),
                });
                record.updated_at = now.clone();
                record.revision = record.revision.saturating_add(1);
                record.validate()?;
                write_connection(&transaction, &record, &secrets, None)?;
                cancelled.push(record);
            }
            transaction.commit().map_err(sql_error)?;
            Ok(cancelled)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }

    /// Resolve a task waiting on an unknown Run outcome. `retry` requeues the
    /// task for a fresh attempt; otherwise the task is blocked for external
    /// input. Only explicit resolution requeues — never automatic replay.
    /// A paused task whose interrupted attempt ended unknown (`G-07`) resolves
    /// through the same gate: it is the only way forward besides cancellation,
    /// because a plain resume is refused for that lineage.
    pub async fn resolve_unknown(
        &self,
        task_id: TaskId,
        retry: bool,
        now: String,
    ) -> Result<TaskRecord, BoundaryError> {
        let connection = self.connection.clone();
        let secrets = self.secrets.clone();
        tokio::task::spawn_blocking(move || {
            let mut connection = connection
                .lock()
                .map_err(|_| storage("task_storage", "Task database lock poisoned"))?;
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(sql_error)?;
            let mut record = load_connection(&transaction, task_id)?;
            let resolvable = record.status == TaskStatus::WaitingUnknown
                || (record.status == TaskStatus::Paused
                    && Self::paused_with_unknown_lineage(&transaction, task_id, &record)?);
            if !resolvable {
                return Err(storage(
                    "invalid_task_state",
                    "Task is not waiting for an unknown Run outcome",
                ));
            }
            if retry {
                record.status = TaskStatus::Queued;
                record.failure = None;
                record.last_run_id = None;
                // The interrupted attempt's recorded outcome must be dropped
                // as a pair with its Run identity: keeping `last_result`
                // while clearing `last_run_id` violates the record invariant,
                // and the attempt's evidence already lives in the dispatch
                // history (state `unknown`), never only here.
                record.last_result = None;
                record.remote_result = None;
                record.remote_dispatch_failures = 0;
            } else {
                record.status = TaskStatus::Blocked;
            }
            record.updated_at = now;
            record.revision = record.revision.saturating_add(1);
            record.validate()?;
            write_connection(&transaction, &record, &secrets, None)?;
            transaction.commit().map_err(sql_error)?;
            Ok(record)
        })
        .await
        .map_err(|_| storage("task_storage", "Task storage worker failed"))?
    }
}
