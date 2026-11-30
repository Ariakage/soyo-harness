//! Background execution and operator commands for persistent subagents
//! (`F-09`, `D-110`).
//!
//! A persistent child is a `run_kind = "subagent"` task row. This module
//! assembles the same bounded child runtime the in-process supervisor builds,
//! drives exactly one attempt under a durable lease, and stores the child's
//! summary, changed-file manifest, and conflict checklist on the task record.
//! Unknown outcomes wait for explicit resolution and are never replayed.

use crate::{
    configure_host_sandbox, host_protected_paths, model,
    task_queue::{TaskRunContext, TaskRunOutcome},
};
use soyo_core::{
    contract::{BoundaryError, ErrorInfo, ModelProtocol, Run, RunId, Session, SessionId},
    credentials::SecretRegistry,
    permissions::Policy,
    provider::router::ProfileRouter,
    review::ReviewConfig,
    runtime::{AgentRuntime, RuntimeLimits, RuntimeSetup},
    subagent::{
        PersistentSubagentJob, SubagentConfig, SubagentIsolation, SubagentPersistence,
        SubagentSnapshot, supervisor::SubagentStore, workspace::MergeOutcome,
    },
    task_queue::{
        StoreSettings, TaskDispatch, TaskId, TaskLease, TaskRecord, TaskRunKind, TaskRunSummary,
        TaskStatus, TaskStore, timestamp,
    },
    tools::{
        exec::ExecConfig,
        read::{ReadLimits, ReadTools},
    },
};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};

fn failure(code: &str, message: &str) -> BoundaryError {
    BoundaryError(
        ErrorInfo {
            code: code.into(),
            message: message.into(),
        },
        None,
        None,
    )
}

/// Remaining Goal budget handed to one delegated persistent attempt (`G-09`).
/// The worker caps its RuntimeLimits by these so a delegated child cannot
/// outspend the Goal in real time and only be detected after it returns.
#[derive(Debug, Clone, Copy)]
pub struct DelegatedBudgetCap {
    pub model_requests: usize,
    pub tool_calls: usize,
    pub active_seconds: u64,
}

fn now_ms() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn task_secrets(config: &soyo_core::config::Config) -> Result<Vec<String>, BoundaryError> {
    config
        .secret_env_names()
        .iter()
        .map(|name| config.secret(name).map(str::to_owned))
        .collect()
}

/// Open persistent-subagent storage. The F-08 queue is the durability layer, so
/// `[tasks] enabled = true` is required.
pub fn open_subagent_persistence(
    config: &soyo_core::config::Config,
) -> Result<SubagentPersistence, BoundaryError> {
    if !config.tasks.enabled {
        return Err(failure(
            "task_queue_disabled",
            "persistent subagents require the task queue; set [tasks] enabled = true",
        ));
    }
    let store = TaskStore::open_with_settings(
        &config.data_dir,
        task_secrets(config)?,
        StoreSettings::default(),
    )?;
    SubagentPersistence::new(store, config.data_dir.join("subagents"))
}

fn subagent_limits(
    config: &soyo_core::config::Config,
) -> Result<soyo_core::subagent::SubagentLimits, BoundaryError> {
    config
        .subagents
        .resolve()?
        .map(|resolved| resolved.limits)
        .ok_or_else(|| failure("subagents_disabled", "subagents are not enabled"))
}

fn parse_task_id(raw: &str) -> Result<TaskId, BoundaryError> {
    raw.parse()
}

/// Load one persistent job by its stable subagent id (the task id string).
pub async fn load_job(
    config: &soyo_core::config::Config,
    raw: &str,
) -> Result<(TaskRecord, PersistentSubagentJob), BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    persistence
        .load_job(parse_task_id(raw)?, None)
        .await
        .map_err(|error| {
            if error.is_code(soyo_core::contract::error_codes::SUBAGENT_NOT_FOUND) {
                failure("subagent_not_found", "persistent subagent was not found")
            } else {
                error
            }
        })
}

/// List every persistent subagent job.
pub async fn list_jobs(
    config: &soyo_core::config::Config,
) -> Result<Vec<(TaskRecord, PersistentSubagentJob)>, BoundaryError> {
    open_subagent_persistence(config)?.list_jobs(None).await
}

/// Current snapshot projection for one persistent job.
pub async fn status(
    config: &soyo_core::config::Config,
    raw: &str,
) -> Result<SubagentSnapshot, BoundaryError> {
    let (task, job) = load_job(config, raw).await?;
    Ok(job.snapshot(&task))
}

/// Compute the changed-file manifest and bounded patch for a persistent job.
pub async fn diff(
    config: &soyo_core::config::Config,
    raw: &str,
    include_patch: bool,
) -> Result<soyo_core::subagent::SubagentDiffReport, BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let (task, job) = load_job(config, raw).await?;
    // Only genuinely-live states block inspection: a queued job's copy is
    // about to be written and a running one is being written now. Paused jobs
    // are inspectable — the worker either never started or already recorded
    // its exit — because the operator reviewing an interrupted attempt needs
    // the diff to decide between adoption and reset (`G-07`/`G-08`).
    if matches!(task.status, TaskStatus::Queued | TaskStatus::Running) {
        return Err(failure(
            "subagent_conflict",
            "cannot inspect diff while the persistent subagent job is queued or running",
        ));
    }
    if job.discarded {
        return Err(failure(
            "subagent_conflict",
            "subagent workspace was discarded",
        ));
    }
    if job.isolation == SubagentIsolation::ReadOnly {
        return Err(failure(
            "invalid_args",
            "read_only subagents have no isolated workspace diff",
        ));
    }
    let limits = subagent_limits(config)?;
    // The CLI diff runs without a live parent runtime, so the protected set
    // must be recomputed the same way the run-time assembly builds it; a bare
    // `Policy::new` would scan with an empty protection set and present
    // project-control paths as ordinary changes (`G-05`).
    let protected = persistent_protected_paths(config, &job)?;
    let workspace = persistence.reopen(task.id, &job)?;
    workspace.compute_diff(raw, &protected, include_patch, &limits)
}

/// Effective protected-path set for persistent-job diff/merge surfaces: the
/// host-current recomputation unioned with whatever the spawn-time snapshot
/// recorded inside the parent workspace, so a project-control directory that
/// existed at spawn but is gone now still cannot become a merge target.
fn persistent_protected_paths(
    config: &soyo_core::config::Config,
    job: &PersistentSubagentJob,
) -> Result<Vec<PathBuf>, BoundaryError> {
    let mut protected = host_protected_paths(config, &job.parent_workspace)
        .map_err(|error| failure("sandbox_prepare_failed", &error.to_string()))?;
    if let Some(snapshot) = &job.policy_snapshot {
        for path in &snapshot.protected_paths {
            if !protected.contains(path) {
                protected.push(path.clone());
            }
        }
    }
    protected.sort();
    protected.dedup();
    Ok(protected)
}

/// Result of one operator-driven merge.
pub struct MergeReport {
    pub task: TaskRecord,
    pub snapshot: SubagentSnapshot,
    pub receipts: Vec<soyo_core::subagent::SubagentMergeReceipt>,
    pub conflicts: Vec<soyo_core::subagent::SubagentConflict>,
}

/// Merge a completed persistent child into the current parent workspace with
/// the same three-way SHA-256 conflict detection used by `subagent_merge`.
/// Conflicts produce zero writes and are stored on the job.
pub async fn merge(
    config: &soyo_core::config::Config,
    raw: &str,
    paths: Option<Vec<String>>,
    discard_after: bool,
) -> Result<MergeReport, BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let (task, job) = load_job(config, raw).await?;
    // Terminal jobs are the normal merge surface. `waiting_unknown` and
    // `blocked` jobs are also mergeable because that is the operator's only
    // adoption path for inspected-but-unconfirmed output (`G-08`): the merge
    // is an explicit act after human review of the diff, never an automatic
    // replay, and the same three-way conflict detection applies. The copy is
    // static by then — the attempt's lease expired before the unknown state
    // was recorded, so no live worker can be writing it.
    if !matches!(
        task.status,
        TaskStatus::Completed
            | TaskStatus::Failed
            | TaskStatus::Cancelled
            | TaskStatus::WaitingUnknown
            | TaskStatus::Blocked
    ) {
        return Err(failure(
            "subagent_conflict",
            "cannot merge a persistent subagent that is not in a terminal state",
        ));
    }
    if job.discarded {
        return Err(failure(
            "subagent_conflict",
            "subagent workspace was discarded",
        ));
    }
    if job.isolation == SubagentIsolation::ReadOnly {
        return Err(failure(
            "invalid_args",
            "read_only subagents have no isolated changes to merge",
        ));
    }
    let limits = subagent_limits(config)?;
    let protected = persistent_protected_paths(config, &job)?;
    let policy = Policy::new(&job.parent_workspace, config.permissions.clone())?;
    let roots = policy.roots().to_vec();
    let workspace = persistence.reopen(task.id, &job)?;
    match workspace.merge_into_parent(paths.as_deref(), &roots, &protected, &limits)? {
        MergeOutcome::Conflict(conflicts) => {
            let stored = conflicts.clone();
            let (task, job) = persistence
                .update_job(task.id, |job| {
                    job.conflicts = stored.clone();
                })
                .await?;
            Ok(MergeReport {
                snapshot: job.snapshot(&task),
                task,
                receipts: Vec::new(),
                conflicts,
            })
        }
        MergeOutcome::Applied(receipts) => {
            if discard_after {
                workspace.cleanup()?;
                let _ = persistence.remove_job_dir(task.id);
            }
            let stored = receipts.clone();
            let (task, job) = persistence
                .update_job(task.id, |job| {
                    job.merge_receipts.extend(stored.clone());
                    job.conflicts.clear();
                    job.merged = true;
                    if discard_after {
                        job.discarded = true;
                    }
                })
                .await?;
            Ok(MergeReport {
                snapshot: job.snapshot(&task),
                task,
                receipts,
                conflicts: Vec::new(),
            })
        }
    }
}

/// Pause a queued or running persistent job. A running worker observes the
/// pause through its control poll and stops before the next model or tool
/// boundary; the store then records whether the interrupted attempt's outcome
/// stayed unknown (`G-07`), in which case the job can no longer be resumed.
pub async fn pause(
    config: &soyo_core::config::Config,
    raw: &str,
) -> Result<SubagentSnapshot, BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let (task, _) = load_job(config, raw).await?;
    let task = persistence
        .store()
        .transition(task.id, TaskStatus::Paused, timestamp()?)
        .await?;
    let job = task.subagent.clone().ok_or_else(|| {
        failure(
            "subagent_not_found",
            "persistent subagent job payload is missing",
        )
    })?;
    Ok(job.snapshot(&task))
}

/// Requeue a cleanly paused persistent job. The store refuses the transition
/// when the interrupted attempt left an unknown outcome behind, because
/// requeuing it would bypass the explicit `resolve` gate (`G-07`).
pub async fn resume(
    config: &soyo_core::config::Config,
    raw: &str,
) -> Result<SubagentSnapshot, BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let (task, _) = load_job(config, raw).await?;
    let task = persistence
        .store()
        .transition(task.id, TaskStatus::Queued, timestamp()?)
        .await?;
    let job = task.subagent.clone().ok_or_else(|| {
        failure(
            "subagent_not_found",
            "persistent subagent job payload is missing",
        )
    })?;
    Ok(job.snapshot(&task))
}

/// Cancel a queued or running persistent job and optionally remove its isolated
/// workspace. A running worker observes the cancellation through its control
/// poll and stops before the next model or tool boundary.
pub async fn cancel(
    config: &soyo_core::config::Config,
    raw: &str,
    discard: bool,
) -> Result<SubagentSnapshot, BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let (task, job) = load_job(config, raw).await?;
    if !task.status.is_terminal() {
        persistence
            .store()
            .transition(task.id, TaskStatus::Cancelled, timestamp()?)
            .await?;
    }
    if discard && !job.discarded {
        if let Ok(workspace) = persistence.reopen(task.id, &job) {
            workspace.cleanup()?;
        } else if let Some(scratch) = &job.scratch_root {
            let _ = std::fs::remove_dir_all(scratch);
        }
        let _ = persistence.remove_job_dir(task.id);
        let (task, job) = persistence
            .update_job(task.id, |job| {
                job.discarded = true;
            })
            .await?;
        return Ok(job.snapshot(&task));
    }
    let (task, job) = persistence.load_job(task.id, None).await?;
    Ok(job.snapshot(&task))
}

/// Resolve a persistent job waiting on an unknown outcome. `retry` explicitly
/// requeues it; otherwise it is blocked for external input. Automatic replay is
/// never performed.
///
/// `G-08`: a retry re-runs the child with a fresh session that knows nothing
/// about the previous generation's writes. Requeuing while the isolated copy
/// still diverges from the fork baseline would silently adopt those
/// unconfirmed side effects as the new generation's own output, so a dirty
/// copy fails closed — the operator must first inspect the diff and either
/// merge it or discard the workspace explicitly.
pub async fn resolve(
    config: &soyo_core::config::Config,
    raw: &str,
    retry: bool,
) -> Result<SubagentSnapshot, BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let task_id = parse_task_id(raw)?;
    let (task, job) = persistence.load_job(task_id, None).await?;
    if retry {
        if job.discarded && job.isolation != SubagentIsolation::ReadOnly {
            return Err(failure(
                "subagent_conflict",
                "the isolated workspace was already merged away or discarded; spawn a new subagent for further work instead of retrying",
            ));
        }
        require_pristine_scratch(config, &persistence, &task, &job)?;
    }
    let task = persistence
        .store()
        .resolve_unknown(task.id, retry, timestamp()?)
        .await?;
    let job = task.subagent.clone().ok_or_else(|| {
        failure(
            "subagent_not_found",
            "persistent subagent job payload is missing",
        )
    })?;
    Ok(job.snapshot(&task))
}

/// Fail closed unless the job's isolated copy is free of unconfirmed writes.
/// Read-only and discarded jobs carry no reusable scratch state, so the gate
/// does not apply to them.
fn require_pristine_scratch(
    config: &soyo_core::config::Config,
    persistence: &SubagentPersistence,
    task: &TaskRecord,
    job: &PersistentSubagentJob,
) -> Result<(), BoundaryError> {
    if job.isolation == SubagentIsolation::ReadOnly || job.discarded {
        return Ok(());
    }
    let protected = persistent_protected_paths(config, job)?;
    let limits = subagent_limits(config)?;
    let workspace = persistence.reopen(task.id, job)?;
    if workspace.scratch_has_no_unconfirmed_writes(&protected, &limits)? {
        return Ok(());
    }
    Err(failure(
        "subagent_conflict",
        "the isolated workspace still holds unconfirmed changes from the interrupted attempt; inspect `soyo subagent diff`, then merge what should be kept or `soyo subagent reset` the copy before retrying",
    ))
}

/// `G-08` retry gate shared by `soyo subagent resolve --retry` and the Goal
/// step resolution path: a delegated child may only be requeued when its
/// isolated copy carries no unconfirmed writes from the interrupted attempt.
pub async fn require_pristine_retry(
    config: &soyo_core::config::Config,
    raw: &str,
) -> Result<(), BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let (task, job) = load_job(config, raw).await?;
    require_pristine_scratch(config, &persistence, &task, &job)
}

/// Reset a waiting or blocked job's isolated copy back to the confirmed
/// parent state.
///
/// This is the explicit evidence-destruction act that unblocks `G-08` retry:
/// the operator chooses between merging the unconfirmed writes into the
/// parent (conscious adoption) and resetting them away (conscious
/// abandonment). Neither ever happens implicitly. The reset refuses to run
/// while any worker could still be live — queued and running jobs may hold
/// an active lease, and a paused job is only eligible once its interrupted
/// attempt has actually recorded its unknown outcome (the lineage marker is
/// the settle proof that no writer remains).
pub async fn reset_workspace(
    config: &soyo_core::config::Config,
    raw: &str,
) -> Result<SubagentSnapshot, BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let (task, job) = load_job(config, raw).await?;
    let paused_settled = task.status == TaskStatus::Paused
        && task
            .failure
            .as_ref()
            .is_some_and(|failure| failure.code == "task_outcome_unknown");
    if !matches!(
        task.status,
        TaskStatus::WaitingUnknown | TaskStatus::Blocked
    ) && !paused_settled
    {
        return Err(failure(
            "invalid_task_state",
            "only a job waiting for resolution, blocked for external input, or settled after an interrupted pause can have its workspace reset",
        ));
    }
    if job.isolation == SubagentIsolation::ReadOnly {
        return Err(failure(
            "invalid_args",
            "read_only subagents have no isolated workspace to reset",
        ));
    }
    if job.discarded {
        return Err(failure(
            "subagent_conflict",
            "subagent workspace was discarded",
        ));
    }
    let protected = persistent_protected_paths(config, &job)?;
    let limits = subagent_limits(config)?;
    let workspace = persistence.reopen(task.id, &job)?;
    let manifest = workspace.reset_to_parent_state(&protected, &limits)?;
    // Persist the replacement baseline only after the copy converged: a crash
    // before this point leaves the old baseline in place, and the retry gate
    // stays closed because the copy no longer matches it — never the reverse.
    persistence.replace_baseline(task.id, &job, &manifest)?;
    let (task, job) = persistence.load_job(task.id, None).await?;
    Ok(job.snapshot(&task))
}

/// Recover in-flight subagent jobs whose worker lease expired. They become
/// `waiting_unknown` and are never replayed automatically.
pub async fn recover(
    config: &soyo_core::config::Config,
) -> Result<Vec<SubagentSnapshot>, BoundaryError> {
    let recovered = crate::task_queue::recover_tasks(config).await?;
    Ok(recovered
        .into_iter()
        .filter(|task| task.run_kind == TaskRunKind::Subagent)
        .filter_map(|task| task.subagent.as_ref().map(|job| job.snapshot(&task)))
        .collect())
}

fn child_session(
    config: &soyo_core::config::Config,
    task: &TaskRecord,
    job: &PersistentSubagentJob,
) -> Result<Session, BoundaryError> {
    let selected = config
        .profiles
        .get(&task.profile)
        .ok_or_else(|| failure("invalid_task", "persistent subagent profile is missing"))?;
    let protocol = match selected.protocol {
        soyo_core::config::Protocol::ChatCompletions => ModelProtocol::ChatCompletions,
        soyo_core::config::Protocol::Responses => ModelProtocol::Responses,
        soyo_core::config::Protocol::AnthropicMessages => ModelProtocol::AnthropicMessages,
    };
    Ok(Session {
        id: SessionId::new(),
        workspace: job.workspace_root.clone(),
        work_mode: task.mode,
        profile: task.profile.clone(),
        protocol,
        model: selected.model.clone(),
        history: vec![soyo_core::contract::HistoryItem::UserText(
            task.input.clone(),
        )],
    })
}

struct ChildRuntimeRequest<'a> {
    task: &'a TaskRecord,
    job: &'a PersistentSubagentJob,
    workspace: &'a soyo_core::subagent::workspace::IsolatedWorkspace,
    persistence: &'a SubagentPersistence,
    session: &'a Session,
    run_id: RunId,
    child_store: Arc<SubagentStore>,
    context: &'a mut TaskRunContext,
    budget_cap: Option<DelegatedBudgetCap>,
}

fn build_child_runtime(
    config: &soyo_core::config::Config,
    request: ChildRuntimeRequest<'_>,
) -> Result<AgentRuntime, BoundaryError> {
    let ChildRuntimeRequest {
        task,
        job,
        workspace,
        persistence,
        session,
        run_id,
        child_store,
        context,
        budget_cap,
    } = request;
    let selected = config
        .profiles
        .get(&task.profile)
        .ok_or_else(|| failure("invalid_task", "persistent subagent profile is missing"))?;
    let limits_cfg = &config.limits;
    let known_secrets = task_secrets(config)?;
    let registry = Arc::new(SecretRegistry::default());
    registry.register(&known_secrets)?;

    let models = config
        .profiles
        .iter()
        .map(|(name, profile)| {
            Ok((
                name.clone(),
                model(
                    config,
                    name,
                    profile,
                    profile.prompt_cache
                        || (context.anthropic_prompt_cache && name == &task.profile),
                    None,
                )?,
            ))
        })
        .collect::<Result<BTreeMap<_, _>, BoundaryError>>()?;
    let routing = crate::routing_coordinator(config, None);
    let router =
        Arc::new(ProfileRouter::new(task.profile.clone(), models)?.with_routing(routing.clone()));

    // Restore the exact boundary the spawning parent held (`G-06`/`D-109`).
    // Rebuilding from raw configuration would silently drop every intermediate
    // narrowing and every deny-rule remapping down the delegation chain, so a
    // missing or drifting snapshot fails closed instead of falling back.
    let snapshot = job.policy_snapshot.as_ref().ok_or_else(|| {
        failure(
            "invalid_task",
            "persistent subagent predates the stored policy snapshot; cancel and respawn it",
        )
    })?;
    let parent_policy = Policy::restore_for_subagent(&job.parent_workspace, snapshot)?;
    let (mut sandbox, broker) = config
        .sandbox
        .resolve_with_environment(&job.parent_workspace, config.environment())?;
    configure_host_sandbox(config, &job.parent_workspace, &mut sandbox)
        .map_err(|error| failure("sandbox_prepare_failed", &error.to_string()))?;
    // The worker is a fresh process: nothing registered the runtime piecemeal
    // protected paths here, so recompute the full host set the live path would
    // hold (`G-05`) and union it with the spawn-time capture.
    let mut extra_protected = crate::host_protected_paths(config, &job.parent_workspace)
        .map_err(|error| failure("sandbox_prepare_failed", &error.to_string()))?;
    for path in parent_policy
        .protected_paths()?
        .iter()
        .chain(snapshot.protected_paths.iter())
    {
        if !extra_protected.contains(path) {
            extra_protected.push(path.clone());
        }
    }
    extra_protected.sort();
    extra_protected.dedup();
    let allowed_rel_paths = job
        .allowed_paths
        .iter()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    let isolated = job.isolation == SubagentIsolation::Isolated;
    let mut child_policy = parent_policy.derive_for_subagent(
        &job.workspace_root,
        isolated,
        &allowed_rel_paths,
        &extra_protected,
    )?;
    if !job.allow_exec {
        child_policy = child_policy.with_exec_denied();
    }
    let child_policy = Arc::new(child_policy);
    let files = Arc::new(
        ReadTools::new_restricted(
            &job.workspace_root,
            child_policy.roots(),
            ReadLimits {
                read_return_bytes: limits_cfg.read_return_max_bytes,
                file_bytes: limits_cfg.read_file_max_bytes,
                search_results: limits_cfg.search_max_results,
                search_bytes: limits_cfg.search_return_max_bytes,
                list_entries: limits_cfg.list_max_entries,
                list_bytes: limits_cfg.list_return_max_bytes,
            },
        )
        .map_err(|error| {
            failure(
                "subagent_workspace_error",
                &format!("cannot configure persistent child read roots: {error}"),
            )
        })?,
    );

    let subagent_limits = subagent_limits(config)?;
    let timeout = Duration::from_secs(job.timeout_seconds);
    let mut limits = RuntimeLimits {
        model_requests: limits_cfg
            .max_model_requests
            .min(subagent_limits.max_model_requests),
        tool_calls: limits_cfg
            .max_tool_calls
            .min(subagent_limits.max_tool_calls),
        active_time: Duration::from_secs(limits_cfg.active_run_timeout_seconds).min(timeout),
        model_connect: Duration::from_secs(limits_cfg.model_connect_timeout_seconds),
        model_idle: Duration::from_secs(limits_cfg.model_idle_timeout_seconds),
        model_total: Duration::from_secs(limits_cfg.model_timeout_seconds),
        tool_timeout: Duration::from_secs(limits_cfg.command_timeout_seconds),
        background_running: limits_cfg.max_background_running,
        background_jobs: limits_cfg.max_background_jobs,
        write_max_bytes: limits_cfg.write_max_bytes,
        ..Default::default()
    };
    if let Some(cap) = budget_cap {
        // The Goal's remaining budget is a hard cap in real time (`G-09`).
        limits.model_requests = limits.model_requests.min(cap.model_requests);
        limits.tool_calls = limits.tool_calls.min(cap.tool_calls);
        limits.active_time = limits
            .active_time
            .min(Duration::from_secs(cap.active_seconds.max(1)));
    }
    // Retries continue one subagent's cumulative budget rather than restarting
    // it (`G-22`): subtract what earlier attempts already consumed. A retry
    // with nothing left fails closed below instead of silently getting a fresh
    // allowance.
    let consumed_requests = usize::try_from(job.execution_requests).unwrap_or(usize::MAX);
    let consumed_tools = usize::try_from(job.tool_calls).unwrap_or(usize::MAX);
    let remaining_requests = limits.model_requests.saturating_sub(consumed_requests);
    let remaining_tools = limits.tool_calls.saturating_sub(consumed_tools);
    if remaining_requests == 0 || remaining_tools == 0 {
        return Err(failure(
            "task_budget",
            "persistent subagent has consumed its cumulative model-request or tool-call budget",
        ));
    }
    limits.model_requests = remaining_requests;
    limits.tool_calls = remaining_tools;
    let mut review = ReviewConfig::new(task.profile.clone());
    review.review_profile = config.review.profile.clone();
    review.max_output_tokens = config.review.max_output_tokens;
    review.connect_timeout = limits.model_connect;
    review.idle_timeout = limits.model_idle;
    review.total_timeout = limits.model_total;
    review.known_secrets = known_secrets.clone();
    let exec = ExecConfig {
        execution: None,
        environment: config.environment().clone(),
        default_timeout: Duration::from_secs(limits_cfg.command_timeout_seconds),
        max_timeout: Duration::from_secs(limits_cfg.max_command_timeout_seconds),
        stdout_max: limits_cfg.command_stdout_max_bytes,
        stderr_max: limits_cfg.command_stderr_max_bytes,
        inherit_extra: config.commands.inherit_env.clone(),
        secret_env_names: config.secret_env_names(),
    };

    let setup = RuntimeSetup {
        run: Run {
            id: run_id,
            session_id: session.id,
            work_mode: task.mode,
            permissions: task.permissions,
        },
        model: router,
        store: child_store,
        policy: child_policy,
        files,
        cancellation: context.cancellation.clone(),
        review,
        exec,
        preauthorizations: context.approvals.take().unwrap_or_default(),
        known_secrets,
        summary: format!("Persistent subagent `{}` ({})", job.label, task.id.0),
        confirmation: context.confirmation.clone(),
        limits: limits.clone(),
    };
    let mut runtime = if isolated {
        AgentRuntime::new(setup)?
    } else {
        AgentRuntime::new_read_only(setup)?
    };
    if !job.allow_exec {
        runtime = runtime.with_exec_disabled();
    }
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
    // A persistent child may itself delegate when the stored depth leaves room
    // and it was not spawned by a Goal. A Goal-delegated child has no live Goal
    // runtime behind it, so its own descendants would outlive the Goal and stay
    // invisible to its cancel, budget and merge (`G-25`): it gets no supervisor
    // at all, and the model sees no `subagent_*` tools.
    let child_supervisor = if !job.delegated_by_goal && job.depth < subagent_limits.max_depth {
        Some(SubagentConfig::at_depth(subagent_limits.clone(), job.depth))
    } else {
        None
    };
    runtime = runtime.with_subagents(child_supervisor)?;
    runtime = runtime.with_subagent_persistence(Some(persistence.clone()));
    runtime = runtime.with_secret_registry(registry)?;
    runtime = runtime.with_pricing(
        selected.pricing.clone(),
        config
            .profiles
            .get(config.review.profile.as_ref().unwrap_or(&task.profile))
            .and_then(|profile| profile.pricing.clone()),
    );
    if job.allow_exec {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let child_sandbox = workspace.derive_child_sandbox(&sandbox, true, home.as_deref());
        runtime = runtime.with_execution_settings(child_sandbox, broker)?;
    }
    if let Some(input) = &context.input {
        runtime = runtime.with_input_handler(input.clone());
    }
    runtime = runtime.with_personal_context(context.personal_context.clone());
    Ok(runtime)
}

/// Sum two optional Usage values across attempts. Missing sides stay missing;
/// a value that was ever estimated stays marked estimated.
fn accumulate_usage(
    total: Option<&soyo_core::contract::Usage>,
    next: Option<&soyo_core::contract::Usage>,
) -> Option<soyo_core::contract::Usage> {
    let (Some(total), Some(next)) = (total, next) else {
        return total.cloned().or_else(|| next.cloned());
    };
    let add = |left: Option<u64>, right: Option<u64>| match (left, right) {
        (None, None) => None,
        (left, right) => Some(left.unwrap_or(0).saturating_add(right.unwrap_or(0))),
    };
    Some(soyo_core::contract::Usage {
        input_tokens: add(total.input_tokens, next.input_tokens),
        output_tokens: add(total.output_tokens, next.output_tokens),
        cached_input_tokens: add(total.cached_input_tokens, next.cached_input_tokens),
        estimated: total.estimated || next.estimated,
    })
}

/// Record a side-effect-free failed attempt (deterministic assembly failure or
/// a Run-level boundary error) in one durable transition, mirroring the
/// ordinary task path (`G-12`). The stored result is a synthetic Failed Run so
/// the task row ends in `Failed` with the underlying error, never dangling in
/// `Running`.
async fn record_failed_attempt(
    store: &TaskStore,
    lease: &TaskLease,
    dispatch: &TaskDispatch,
    run_id: RunId,
    session_id: SessionId,
    job: &PersistentSubagentJob,
    error: BoundaryError,
) -> Result<TaskRunOutcome, BoundaryError> {
    let result = crate::task_queue::failed_result(session_id, run_id, error);
    let metrics = soyo_core::metrics::RunMetrics::default();
    let summary = TaskRunSummary::from_result(&result, timestamp()?)?;
    let task = store
        .finish_subagent_attempt(
            lease,
            dispatch,
            summary,
            &metrics,
            job.clone(),
            timestamp()?,
        )
        .await?;
    Ok(TaskRunOutcome {
        task,
        result,
        streamed: false,
    })
}

/// Drive exactly one queued persistent-subagent attempt under a durable lease.
pub async fn run_subagent_once(
    config: &soyo_core::config::Config,
    task_id: TaskId,
    mut context: TaskRunContext,
    budget_cap: Option<DelegatedBudgetCap>,
) -> Result<TaskRunOutcome, BoundaryError> {
    let persistence = open_subagent_persistence(config)?;
    let store = persistence.store().clone();
    let owner = crate::task_queue::worker_lease_owner("subagent");
    let ttl = config
        .limits
        .active_run_timeout_seconds
        .saturating_add(60)
        .max(60)
        .saturating_mul(1000);
    let lease = store
        .acquire_lease(task_id, owner, now_ms(), Some(ttl))
        .await?;
    let result = async {
        let task = store.load(task_id).await?;
        if task.run_kind != TaskRunKind::Subagent {
            return Err(failure(
                "invalid_task_state",
                "the durable task is not a persistent subagent job",
            ));
        }
        if task.status != TaskStatus::Queued {
            return Err(failure(
                "invalid_task_state",
                "persistent subagent must be queued before running an attempt",
            ));
        }
        let job = task.subagent.clone().ok_or_else(|| {
            failure(
                "subagent_not_found",
                "persistent subagent job payload is missing",
            )
        })?;
        let run_id = RunId::new();
        let dispatch = store
            .begin_attempt(&lease, run_id, now_ms(), timestamp()?)
            .await?;
        store.mark_running(&dispatch, &lease, now_ms()).await?;
        // Reopening the scratch workspace, resolving the child session and
        // assembling the child runtime are all side-effect free: each failure
        // here is provably deterministic (scratch removed, profile missing,
        // baseline damaged). Record it as a Failed attempt so the task does not
        // stay stranded in Running until a manual `recover` — and a retry does
        // not burn attempts walking into the same dead end (`G-12`).
        let assembled = persistence
            .reopen(task.id, &job)
            .and_then(|workspace| {
                let session = child_session(config, &task, &job)?;
                Ok((workspace, session))
            })
            .and_then(|(workspace, session)| {
                let child_store = Arc::new(SubagentStore::new(session.clone(), Vec::new()));
                let runtime = build_child_runtime(
                    config,
                    ChildRuntimeRequest {
                        task: &task,
                        job: &job,
                        workspace: &workspace,
                        persistence: &persistence,
                        session: &session,
                        run_id,
                        child_store: child_store.clone(),
                        context: &mut context,
                        budget_cap,
                    },
                )?;
                Ok((workspace, session, child_store, runtime))
            });
        let (workspace, session, child_store, mut runtime) = match assembled {
            Ok(parts) => parts,
            Err(error) => {
                return record_failed_attempt(
                    &store,
                    &lease,
                    &dispatch,
                    run_id,
                    task.session_id,
                    &job,
                    error,
                )
                .await;
            }
        };

        let heartbeat_store = store.clone();
        let mut heartbeat_lease = lease.clone();
        let heartbeat_ttl = lease.expires_at_ms.saturating_sub(now_ms()).max(1);
        let heartbeat_wait = Duration::from_millis((heartbeat_ttl / 3).clamp(1_000, 30_000));
        let heartbeat_error = Arc::new(std::sync::Mutex::new(None::<BoundaryError>));
        let heartbeat_failure = heartbeat_error.clone();
        let heartbeat_cancellation = context.cancellation.clone();
        let heartbeat = tokio::spawn(async move {
            loop {
                tokio::time::sleep(heartbeat_wait).await;
                if let Err(error) = heartbeat_store
                    .renew_lease(&mut heartbeat_lease, now_ms(), Some(heartbeat_ttl))
                    .await
                {
                    heartbeat_cancellation.cancel();
                    if let Ok(mut failure) = heartbeat_failure.lock() {
                        *failure = Some(error);
                    }
                    break;
                }
            }
        });
        let control_store = store.clone();
        let control_cancellation = context.cancellation.clone();
        let control_task_id = task.id;
        let control = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                match control_store.load(control_task_id).await {
                    Ok(current)
                        if matches!(current.status, TaskStatus::Paused | TaskStatus::Cancelled) =>
                    {
                        control_cancellation.cancel();
                        break;
                    }
                    Ok(_) => {}
                    Err(_) => {
                        control_cancellation.cancel();
                        break;
                    }
                }
            }
        });

        let mut session = session;
        let result = runtime
            .run(&mut session)
            .await
            // A Run-level boundary error carries no verified outcome. Record it
            // as a Failed attempt exactly like the ordinary task path instead
            // of leaving the task in Running (`G-12`).
            .unwrap_or_else(|error| crate::task_queue::failed_result(session.id, run_id, error));
        let metrics = runtime
            .metrics_snapshot()
            .map(|(metrics, _, _)| metrics)
            .unwrap_or_default();
        heartbeat.abort();
        control.abort();
        let _ = heartbeat.await;
        let _ = control.await;
        if let Some(error) = heartbeat_error
            .lock()
            .ok()
            .and_then(|mut failure| failure.take())
        {
            return Err(error);
        }

        let id = task.id.0.to_string();
        // A manifest failure must not erase a completed Run's outcome; the
        // operator can re-run `subagent diff` to see the underlying limit
        // error. The protected-set recomputation is part of that manifest
        // path, so its failure degrades to the empty manifest outcome exactly
        // like a scan error instead of failing the attempt's record.
        let (changed_files, conflicts) =
            if job.isolation == SubagentIsolation::Isolated && !job.discarded {
                let scan = persistent_protected_paths(config, &job).and_then(|protected| {
                    let limits = subagent_limits(config)?;
                    workspace.compute_diff(&id, &protected, false, &limits)
                });
                match scan {
                    Ok(report) => {
                        let conflicts = report
                            .changed_files
                            .iter()
                            .filter(|change| change.has_conflict)
                            .map(|change| soyo_core::subagent::SubagentConflict {
                                path: change.path.clone(),
                                reason: "parent file changed since subagent fork".into(),
                                base_sha256: change.base_sha256.clone(),
                                parent_sha256: None,
                                subagent_sha256: change.new_sha256.clone(),
                            })
                            .collect();
                        (report.changed_files, conflicts)
                    }
                    Err(_) => (Vec::new(), Vec::new()),
                }
            } else {
                (Vec::new(), Vec::new())
            };

        let mut updated = job.clone();
        updated.summary = result.text.clone();
        updated.changed_files = changed_files;
        updated.conflicts = conflicts;
        updated.step_traces = child_store.take_traces();
        updated.execution_requests = job
            .execution_requests
            .saturating_add(metrics.execution_requests);
        updated.tool_calls = job.tool_calls.saturating_add(metrics.tool_calls);
        updated.review_requests = job.review_requests.saturating_add(metrics.review_requests);
        updated.compaction_requests = job
            .compaction_requests
            .saturating_add(metrics.compaction_requests);
        updated.usage = accumulate_usage(job.usage.as_ref(), metrics.execution_usage.as_ref());
        let summary = TaskRunSummary::from_result(&result, timestamp()?)?;
        store
            .finish_subagent_attempt(&lease, &dispatch, summary, &metrics, updated, timestamp()?)
            .await
            .map(|task| TaskRunOutcome {
                task,
                result,
                streamed: false,
            })
    }
    .await;
    let release = store.release_lease(&lease).await;
    match (result, release) {
        (Ok(outcome), Ok(())) => Ok(outcome),
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::accumulate_usage;
    use soyo_core::contract::Usage;

    #[test]
    fn usage_accumulates_across_attempts_without_losing_missing_or_estimated_markers() {
        let first = Usage {
            input_tokens: Some(10),
            output_tokens: Some(2),
            cached_input_tokens: None,
            estimated: false,
        };
        let second = Usage {
            input_tokens: Some(5),
            output_tokens: None,
            cached_input_tokens: Some(3),
            estimated: true,
        };
        let total = accumulate_usage(Some(&first), Some(&second)).unwrap();
        assert_eq!(total.input_tokens, Some(15));
        assert_eq!(total.output_tokens, Some(2));
        assert_eq!(total.cached_input_tokens, Some(3));
        assert!(total.estimated);
        // A first attempt with no reported usage keeps the second attempt's.
        assert_eq!(
            accumulate_usage(None, Some(&second)).unwrap().input_tokens,
            Some(5)
        );
        assert!(accumulate_usage(None, None).is_none());
    }
}
