//! Shared Goal planning and bounded Run orchestration.

use crate::{
    Launch,
    events::timestamp,
    session::{self, ResumeOptions},
    spawn_build_runtime, subagent_jobs,
    task_queue::TaskRunContext,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use soyo_core::{
    approvals::Preauthorizations,
    boundary::{Cancellation, Model, ModelRequest, ModelUpdate},
    config::Config,
    contract::{
        BoundaryError, ErrorInfo, HistoryItem, PermissionMode, Persistence, RunId, RunResult,
        RunStatus, SCHEMA_VERSION, Usage, WorkMode,
    },
    goal::{
        AcceptanceCriterion, DelegatedUsage, GoalId, GoalLease, GoalPlan, GoalRecord,
        GoalRunSummary, GoalStatus, GoalStep, GoalStore, StepVerificationResult,
        StepVerificationStatus, VerificationSpec, verify_file_criterion,
    },
    input::InputHandler,
    metrics::RunMetrics,
    permissions::Policy,
    runtime::{ApprovalHandler, PersonalContext},
    subagent::{PersistentSpawnRequest, SpawnArgs, SubagentIsolation, spawn_persistent_job},
    task_queue::{TaskId, TaskRecord, TaskStatus},
    tools::{
        exec::{ExecConfig, HostVerifierRequest, execute_host_verifier},
        read::{ReadLimits, ReadTools},
    },
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const PLAN_RESPONSE_LIMIT: usize = 256 * 1024;
const VERIFY_RESPONSE_LIMIT: usize = 16 * 1024;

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

async fn bounded<T>(
    future: impl std::future::Future<Output = Result<T, BoundaryError>>,
    cancel: &dyn Cancellation,
    timeout: Duration,
) -> Result<T, BoundaryError> {
    tokio::select! {biased;
        () = cancel.cancelled() => Err(failure("cancelled", "Goal model request cancelled")),
        result = tokio::time::timeout(timeout, future) => result.map_err(|_| failure("model_timeout", "Goal model request timed out"))?,
    }
}

async fn complete_text(
    model: Arc<dyn Model>,
    request: ModelRequest,
    config: &Config,
    cancel: &dyn Cancellation,
    limit: usize,
) -> Result<(String, Option<Usage>), BoundaryError> {
    model.check_start(&request)?;
    let connect = Duration::from_secs(config.limits.model_connect_timeout_seconds);
    let idle = Duration::from_secs(config.limits.model_idle_timeout_seconds);
    let total = Duration::from_secs(config.limits.model_timeout_seconds);
    let started = Instant::now();
    let mut stream = bounded(model.start(&request, cancel), cancel, connect).await?;
    loop {
        let remaining = if total.is_zero() {
            idle
        } else {
            idle.min(total.saturating_sub(started.elapsed()))
        };
        match bounded(stream.next(cancel), cancel, remaining).await? {
            Some(ModelUpdate::Finished { items, usage }) => {
                let mut text = String::new();
                for item in items {
                    match item {
                        HistoryItem::AssistantText(value) => {
                            if text.len().saturating_add(value.len()) > limit {
                                return Err(failure(
                                    "goal_model_limit",
                                    "Goal model response exceeded its byte limit",
                                ));
                            }
                            text.push_str(&value);
                        }
                        HistoryItem::ProviderItem { .. } => {}
                        _ => {
                            return Err(failure(
                                "goal_model_output",
                                "Goal model returned non-text content",
                            ));
                        }
                    }
                }
                return Ok((text, usage));
            }
            Some(ModelUpdate::OutputLimitTruncated { .. }) => {
                return Err(failure(
                    "output_limit",
                    "Goal model reached provider output limit",
                ));
            }
            Some(ModelUpdate::ServerToolPaused { .. }) => {
                // Goal requests never declare server tools; a paused response
                // is unusable rather than a completed answer.
                return Err(failure(
                    "goal_model_output",
                    "Goal model paused on a server tool",
                ));
            }
            Some(
                ModelUpdate::TextDelta(_)
                | ModelUpdate::ThinkingDelta { .. }
                | ModelUpdate::Progress,
            ) => {}
            None => {
                return Err(failure(
                    "goal_model_output",
                    "Goal model stream ended without a completed response",
                ));
            }
        }
    }
}

fn planning_payload(record: &GoalRecord, existing: &[AcceptanceCriterion]) -> serde_json::Value {
    serde_json::json!({
        "objective": record.objective,
        "workspace": record.workspace,
        "mode": record.mode,
        "existing_acceptance": existing,
    })
}

fn selected_model(config: &Config, profile_name: &str) -> Result<Arc<dyn Model>, BoundaryError> {
    let profile = config.profiles.get(profile_name).ok_or_else(|| {
        failure(
            "invalid_goal",
            "Goal profile is not present in current configuration",
        )
    })?;
    super::model(config, profile_name, profile, false, None)
}

#[derive(Debug, Clone)]
pub struct GoalPlanOutcome {
    pub plan: GoalPlan,
    pub usage: Option<Usage>,
    pub request_count: u64,
}

/// Ask the configured Planning profile (with opt-in routing/failover if enabled)
/// for a structured plan. The result is parsed and validated here but is not
/// applied or confirmed by this operation.
pub async fn plan_goal(
    config: &Config,
    record: &GoalRecord,
    existing: Vec<AcceptanceCriterion>,
    cancel: &dyn Cancellation,
) -> Result<GoalPlanOutcome, BoundaryError> {
    let base_request = ModelRequest {
        request_id: RunId::new().0.to_string(),
        purpose: soyo_core::contract::ModelPurpose::Review,
        profile: record.profile.clone(),
        instructions: soyo_core::prompt::goal_planning_instructions().into(),
        dynamic_instructions: None,
        max_output_tokens: None,
        history: vec![HistoryItem::UserText(
            planning_payload(record, &existing).to_string(),
        )],
        media: Default::default(),
        tools: vec![],
        allow_server_tools: false,
    };
    let (text, usage, requests_made) = if config.routing.enabled {
        let coord = super::routing_coordinator(config, None);
        let tokens = soyo_core::context_builder::conservative_request_tokens(&base_request)?;
        let reqs = soyo_core::provider::routing::RouteRequirements {
            role: soyo_core::provider::routing::ModelRole::Planning,
            purpose: soyo_core::contract::ModelPurpose::Review,
            work_mode: WorkMode::Plan,
            session_profile: record.profile.clone(),
            review_profile: config.review.profile.clone(),
            tools_required: false,
            required_media: Default::default(),
            estimated_input_tokens: tokens,
            extra_safety_tokens: 0,
            task_type: Some("planning".into()),
            prefer_reasoning: false,
        };
        let route_plan = coord.plan(&reqs, &[], &Default::default());
        if route_plan.eligible.is_empty() {
            return Err(coord.empty_plan_error(&route_plan));
        }
        let mut last_err = None;
        let mut count = 0u64;
        let mut completed = None;
        for cand in &route_plan.eligible {
            count += 1;
            let model = selected_model(config, &cand.profile)?;
            let mut req = base_request.clone();
            req.request_id = RunId::new().0.to_string();
            req.profile = cand.profile.clone();
            match complete_text(model, req, config, cancel, PLAN_RESPONSE_LIMIT).await {
                Ok((text, usage)) => {
                    completed = Some((text, usage));
                    break;
                }
                Err(err) if err.is_transient_model_error() => {
                    last_err = Some(err);
                }
                Err(err) => return Err(err),
            }
        }
        let (text, usage) = match completed {
            Some(pair) => pair,
            None => {
                return Err(last_err.unwrap_or_else(|| {
                    failure("model_unavailable", "no planning profile succeeded")
                }));
            }
        };
        (text, usage, count)
    } else {
        let model = selected_model(config, &record.profile)?;
        let (text, usage) =
            complete_text(model, base_request, config, cancel, PLAN_RESPONSE_LIMIT).await?;
        (text, usage, 1)
    };
    let plan = GoalPlan::parse(&text)?;
    if !existing.is_empty() && plan.acceptance != existing {
        return Err(failure(
            "invalid_goal_plan",
            "planner changed caller-supplied acceptance criteria",
        ));
    }
    Ok(GoalPlanOutcome {
        plan,
        usage,
        request_count: requests_made,
    })
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GoalVerificationDecision {
    pub satisfied: bool,
    pub reason: String,
}

pub async fn verify_manual_evidence(
    config: &Config,
    record: &GoalRecord,
    criterion: &AcceptanceCriterion,
    evidence: &soyo_core::goal::GoalEvidence,
    cancel: &dyn Cancellation,
) -> Result<(GoalVerificationDecision, Option<Usage>), BoundaryError> {
    let model = selected_model(config, &record.profile)?;
    let request = ModelRequest {
        request_id: RunId::new().0.to_string(),
        purpose: soyo_core::contract::ModelPurpose::Review,
        profile: record.profile.clone(),
        instructions: soyo_core::prompt::goal_verification_instructions().into(),
        dynamic_instructions: None,
        max_output_tokens: Some(1024),
        history: vec![HistoryItem::UserText(
            serde_json::json!({
                "criterion": criterion,
                "evidence": evidence,
                "objective": record.objective,
            })
            .to_string(),
        )],
        media: Default::default(),
        tools: vec![],
        allow_server_tools: false,
    };
    let (text, usage) =
        complete_text(model, request, config, cancel, VERIFY_RESPONSE_LIMIT).await?;
    let decision: GoalVerificationDecision = serde_json::from_str(text.trim())
        .map_err(|_| failure("invalid_goal_verification", "verification JSON is invalid"))?;
    if decision.reason.trim().is_empty() || decision.reason.len() > 4096 {
        return Err(failure(
            "invalid_goal_verification",
            "verification reason is invalid",
        ));
    }
    Ok((decision, usage))
}

pub struct GoalRunContext {
    pub permissions: soyo_core::contract::PermissionMode,
    pub confirmation: Option<Arc<dyn ApprovalHandler>>,
    pub input: Option<Arc<dyn InputHandler>>,
    pub approvals: Option<Preauthorizations>,
    pub personal_context: PersonalContext,
    pub anthropic_prompt_cache: bool,
    pub accept_config_change: bool,
    pub cancellation: Arc<crate::interaction::RunCancellation>,
}

pub struct GoalRunOutcome {
    pub goal: GoalRecord,
    pub result: RunResult,
    pub streamed: bool,
}

fn failed_result(
    session_id: soyo_core::contract::SessionId,
    run_id: RunId,
    error: BoundaryError,
) -> RunResult {
    RunResult {
        schema_version: SCHEMA_VERSION,
        session_id: Some(session_id),
        run_id: Some(run_id),
        status: RunStatus::Failed,
        stop_reason: Some("goal_run_failed".into()),
        text: None,
        error: Some(error.0),
        usage: None,
        artifacts: vec![],
        persistence: None,
    }
}

async fn run_step(
    config: &Config,
    store: &GoalStore,
    lease: &GoalLease,
    goal: &GoalRecord,
    step: &GoalStep,
    context: &mut GoalRunContext,
) -> Result<GoalRunOutcome, BoundaryError> {
    if step.delegate.is_some() {
        return run_delegated_step(config, store, lease, goal, step, context).await;
    }
    let mut prepared = session::resume(
        config,
        &goal.session_id.0.to_string(),
        ResumeOptions {
            accept_config_change: context.accept_config_change,
            cwd_explicit: false,
            profile_explicit: false,
            mode_override: Some(goal.mode),
        },
    )
    .await
    .map_err(|_| failure("goal_session", "Goal session cannot be resumed"))?;
    let run_id = RunId::new();
    let now = timestamp()?;
    let dispatch = store.begin_dispatch(lease, run_id, now_ms(), now).await?;
    store.mark_running(&dispatch, lease, now_ms()).await?;
    if let Err(error) = session::append(&mut prepared, step.instruction.clone()).await {
        return Err(failure(
            "goal_session",
            if error.to_string().contains("sensitive") {
                "Goal step cannot be persisted"
            } else {
                "Goal step input cannot be persisted"
            },
        ));
    }
    let summary = format!(
        "Durable Goal: {}\nCurrent step: {}\n{}",
        goal.objective, step.title, step.instruction
    );
    // Goal steps are daemon-driven runs: journal the same durable events an
    // interactive run produces so replay/diagnose are never blind to them.
    let secrets = goal_secrets(config)?;
    let (event_writer, event_store, secret_registry) =
        crate::events::headless(prepared.store.clone(), prepared.session.id, run_id, secrets)?;
    let (mut runtime, streamed) = spawn_build_runtime(
        config.clone(),
        prepared.session.clone(),
        summary,
        Launch {
            permissions: context.permissions,
            store: event_store,
            cancellation: context.cancellation.clone(),
            confirmation: context.confirmation.clone(),
            input: context.input.clone(),
            approvals: context.approvals.take().unwrap_or_default(),
            personal_context: context.personal_context.clone(),
            anthropic_prompt_cache: context.anthropic_prompt_cache,
            run_id: Some(run_id),
            secret_registry: Some(secret_registry),
        },
        crate::events::headless_decorate(event_writer.clone()),
    )
    .await
    .map_err(|_| failure("goal_runtime", "Goal runtime cannot be assembled"))?;
    let mut session = prepared.session.clone();
    let heartbeat_store = store.clone();
    let mut heartbeat_lease = lease.clone();
    let heartbeat_ttl = lease.expires_at_ms.saturating_sub(now_ms()).max(1);
    let heartbeat_wait = Duration::from_millis((heartbeat_ttl / 3).clamp(1_000, 30_000));
    let heartbeat_error = Arc::new(Mutex::new(None::<BoundaryError>));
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
    let control_goal_id = goal.id;
    let control = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            match control_store.load(control_goal_id).await {
                Ok(current)
                    if matches!(current.status, GoalStatus::Paused | GoalStatus::Cancelled) =>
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
    let result = match runtime.run(&mut session).await {
        Ok(result) => result,
        Err(error) => {
            // A boundary failure never reached the store, so the journal
            // carries no terminal `run.finished` — emit the same fallback the
            // interactive CLI produces; a journal failure here still reports
            // the original run error.
            let result = failed_result(session.id, run_id, error);
            let _ = event_writer.emit_failure(result.clone()).await;
            result
        }
    };
    let metrics = prepared
        .store
        .run_metrics(session.id)
        .await?
        .into_iter()
        .rev()
        .find(|record| record.run_id == run_id)
        .map(|record| record.metrics)
        .unwrap_or_default();
    let verification = if step.verifier.is_some()
        && result.status == RunStatus::Completed
        && result
            .persistence
            .as_ref()
            .is_some_and(|persistence| persistence.saved)
    {
        if let Some(error) = heartbeat_error
            .lock()
            .ok()
            .and_then(|mut failure| failure.take())
        {
            heartbeat.abort();
            control.abort();
            let _ = heartbeat.await;
            let _ = control.await;
            return Err(error);
        }
        let mut verifier_goal = dispatch.goal.clone();
        verifier_goal.usage.active_seconds = verifier_goal
            .usage
            .active_seconds
            .saturating_add(metrics.duration_ms.div_ceil(1000));
        match run_step_verifier(
            config,
            &verifier_goal,
            step,
            dispatch.attempt,
            run_id,
            context.permissions,
            context.confirmation.clone(),
            context.cancellation.clone(),
        )
        .await
        {
            Ok(outcome) => Some(outcome),
            Err(error) => Some(StepVerificationResult {
                step_id: step.id,
                attempt: dispatch.attempt,
                run_id,
                argv: step
                    .verifier
                    .as_ref()
                    .map(|v| v.argv.clone())
                    .unwrap_or_default(),
                cwd: step.verifier.as_ref().and_then(|v| v.cwd.clone()),
                status: StepVerificationStatus::Unknown,
                exit_code: None,
                stdout_excerpt: String::new(),
                stderr_excerpt: String::new(),
                stdout_truncated: false,
                stderr_truncated: false,
                duration_ms: 0,
                recorded_at: timestamp()?,
                error_code: Some(error.0.code),
                error_message: Some(error.0.message),
            }),
        }
    } else {
        None
    };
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
    let goal = store
        .finish_dispatch_with_verification(
            lease,
            &dispatch,
            GoalRunSummary::from_result(&result, timestamp()?)?,
            verification,
            &metrics,
            timestamp()?,
        )
        .await?;
    let goal = refresh_goal_file_evidence(store, goal).await?;
    Ok(GoalRunOutcome {
        goal,
        result,
        streamed,
    })
}

/// Recheck workspace-relative file acceptance criteria after a step finishes.
/// Shared by direct and delegated step execution so evidence refresh semantics
/// stay identical.
async fn refresh_goal_file_evidence(
    store: &GoalStore,
    mut goal: GoalRecord,
) -> Result<GoalRecord, BoundaryError> {
    if matches!(goal.status, GoalStatus::Ready | GoalStatus::Waiting) {
        let final_verification = !goal.steps.is_empty()
            && goal
                .steps
                .iter()
                .all(|step| step.status == soyo_core::goal::StepStatus::Completed);
        let acceptance = goal.acceptance.clone();
        for criterion in &acceptance {
            if matches!(
                criterion.verification,
                soyo_core::goal::VerificationSpec::Manual
            ) || (goal.criterion_verified(&criterion.id) && !final_verification)
            {
                continue;
            }
            match verify_file_criterion(&goal.workspace, criterion, timestamp()?) {
                Ok(Some(evidence)) => {
                    goal = store
                        .record_evidence(goal.id, evidence, timestamp()?)
                        .await?;
                }
                Ok(None) => {}
                Err(_) if final_verification && goal.criterion_verified(&criterion.id) => {
                    goal = store
                        .invalidate_file_evidence(goal.id, &criterion.id, timestamp()?)
                        .await?;
                }
                Err(_) => {}
            }
        }
    }
    Ok(goal)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DelegatedFinish {
    Completed,
    Failed,
    Unknown,
}

/// A cancelled or conservatively unrecorded child attempt is treated as an
/// unknown outcome: the Goal waits for explicit resolution and never replays.
fn delegated_finish(status: TaskStatus) -> DelegatedFinish {
    match status {
        TaskStatus::Completed => DelegatedFinish::Completed,
        TaskStatus::Failed => DelegatedFinish::Failed,
        _ => DelegatedFinish::Unknown,
    }
}

enum DelegatedAttempt {
    Finished {
        task: TaskRecord,
        result: RunResult,
        verification: Option<StepVerificationResult>,
        /// Active time up to the child's terminal state, before the host merge
        /// and verifier (`G-22`).
        child_elapsed: Duration,
    },
    Unknown {
        task: TaskRecord,
        result: RunResult,
        error: ErrorInfo,
        child_elapsed: Duration,
    },
}

fn goal_delegation_label(step: &GoalStep) -> String {
    format!("goal-step-{}", step.ordinal)
}

fn delegated_result(
    mut child: RunResult,
    run_id: RunId,
    session_id: soyo_core::contract::SessionId,
) -> RunResult {
    child.run_id = Some(run_id);
    child.session_id = Some(session_id);
    child
}

fn delegated_failure(
    child: RunResult,
    run_id: RunId,
    session_id: soyo_core::contract::SessionId,
    code: &str,
    message: String,
) -> RunResult {
    let mut result = delegated_result(child, run_id, session_id);
    result.status = RunStatus::Failed;
    result.stop_reason = Some(code.to_owned());
    result.error = Some(ErrorInfo {
        code: code.to_owned(),
        message,
    });
    // The child's terminal outcome is fully recorded in the task store, so a
    // bounded replan may proceed from a known failure.
    result.persistence = Some(Persistence {
        saved: true,
        error: None,
    });
    result
}

fn delegated_usage(task: &TaskRecord, result: &RunResult, elapsed: Duration) -> DelegatedUsage {
    let job = task.subagent.as_ref();
    DelegatedUsage {
        request_count: job.map_or(0, |job| job.execution_requests),
        tool_calls: job.map_or(0, |job| job.tool_calls),
        review_requests: job.map_or(0, |job| job.review_requests),
        compaction_requests: job.map_or(0, |job| job.compaction_requests),
        active_seconds: u64::try_from(elapsed.as_millis())
            .unwrap_or(u64::MAX)
            .div_ceil(1000),
        usage: job
            .and_then(|job| job.usage.clone())
            .or_else(|| result.usage.clone()),
    }
}

fn delegated_metrics(usage: &DelegatedUsage, elapsed: Duration) -> RunMetrics {
    RunMetrics {
        execution_requests: usage.request_count,
        review_requests: usage.review_requests,
        compaction_requests: usage.compaction_requests,
        tool_calls: usage.tool_calls,
        duration_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        ..Default::default()
    }
}

/// Execute one delegated Goal step by spawning a persistent subagent (`D-112`)
/// and waiting for its terminal state under the Goal lease. The host verifier
/// runs only after the child's changes have been merged into the Goal
/// workspace; model self-report never closes the step.
async fn run_delegated_step(
    config: &Config,
    store: &GoalStore,
    lease: &GoalLease,
    goal: &GoalRecord,
    step: &GoalStep,
    context: &mut GoalRunContext,
) -> Result<GoalRunOutcome, BoundaryError> {
    let Some(verifier) = step.verifier.clone() else {
        return Err(failure(
            "invalid_goal",
            "a delegated Goal step requires a host-side step verifier",
        ));
    };
    if matches!(goal.mode, WorkMode::Plan) || matches!(step.mode, WorkMode::Plan) {
        return Err(failure(
            "plan_write_denied",
            "PLAN Goal steps cannot delegate writable subagents",
        ));
    }
    let limits = config
        .subagents
        .resolve()?
        .ok_or_else(|| failure("subagents_disabled", "subagents are not enabled"))?;
    if !config.tasks.enabled {
        return Err(failure(
            "task_queue_disabled",
            "delegated Goal steps require the task queue; set [tasks] enabled = true",
        ));
    }
    // Hold the Goal session lock for the delegated attempt as well. The child
    // runs in its own isolated workspace, but no other surface may resume this
    // Goal session while the step is in flight.
    let _prepared = session::resume(
        config,
        &goal.session_id.0.to_string(),
        ResumeOptions {
            accept_config_change: context.accept_config_change,
            cwd_explicit: false,
            profile_explicit: false,
            mode_override: Some(goal.mode),
        },
    )
    .await
    .map_err(|_| failure("goal_session", "Goal session cannot be resumed"))?;

    let run_id = RunId::new();
    let now = timestamp()?;
    let dispatch = store.begin_dispatch(lease, run_id, now_ms(), now).await?;
    store.mark_running(&dispatch, lease, now_ms()).await?;
    let started = Instant::now();

    let heartbeat_store = store.clone();
    let mut heartbeat_lease = lease.clone();
    let heartbeat_ttl = lease.expires_at_ms.saturating_sub(now_ms()).max(1);
    let heartbeat_wait = Duration::from_millis((heartbeat_ttl / 3).clamp(1_000, 30_000));
    let heartbeat_error = Arc::new(Mutex::new(None::<BoundaryError>));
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
    let control_goal_id = goal.id;
    let control = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            match control_store.load(control_goal_id).await {
                Ok(current)
                    if matches!(current.status, GoalStatus::Paused | GoalStatus::Cancelled) =>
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

    let attempt = async {
        let persistence = subagent_jobs::open_subagent_persistence(config)?;
        let parent_policy = Policy::new(&goal.workspace, config.permissions.clone())?;
        // Capture the full host-protected set into the job's policy snapshot
        // (`G-05`/`G-06`): the spawning goal runs outside a live parent
        // runtime, so the piecemeal registrations a session would perform are
        // recomputed from the same source the merge/diff surfaces use.
        let extra_protected = crate::host_protected_paths(config, &goal.workspace)
            .map_err(|error| failure("sandbox_unavailable", &error.to_string()))?;
        let remaining = goal
            .budget
            .max_active_seconds
            .saturating_sub(goal.usage.active_seconds);
        if remaining == 0 {
            return Err(failure(
                "goal_budget",
                "Goal active time budget is exhausted",
            ));
        }
        let remaining_requests = goal
            .budget
            .max_model_requests
            .saturating_sub(goal.usage.model_requests);
        let remaining_tool_calls = goal
            .budget
            .max_tool_calls
            .saturating_sub(goal.usage.tool_calls);
        if remaining_requests == 0 || remaining_tool_calls == 0 {
            return Err(failure(
                "goal_budget",
                "Goal model-request or tool-call budget is exhausted",
            ));
        }
        // Hand the remaining Goal budget to the worker so the child is capped
        // in real time instead of being reconciled only after it returns
        // (`G-09`).
        let budget_cap = subagent_jobs::DelegatedBudgetCap {
            model_requests: usize::try_from(remaining_requests).unwrap_or(usize::MAX),
            tool_calls: usize::try_from(remaining_tool_calls).unwrap_or(usize::MAX),
            active_seconds: remaining,
        };
        let timeout_secs = limits.limits.default_timeout.as_secs().min(remaining).max(1);
        let args = SpawnArgs {
            label: goal_delegation_label(step),
            task: step.instruction.clone(),
            mode: Some(step.mode),
            isolation: Some(SubagentIsolation::Isolated),
            allow_exec: true,
            allowed_paths: Vec::new(),
            background: false,
            persistent: true,
            timeout: Duration::from_secs(timeout_secs),
        };
        let snapshot = spawn_persistent_job(
            &persistence,
            PersistentSpawnRequest {
                parent_session_id: goal.session_id,
                parent_workspace: &goal.workspace,
                parent_profile: &goal.profile,
                parent_mode: goal.mode,
                parent_perm: context.permissions,
                parent_read_only: false,
                parent_policy: &parent_policy,
                limits: &limits.limits,
                extra_protected: &extra_protected,
                parent_depth: 0,
                delegated_by_goal: true,
                args: &args,
            },
        )
        .await?;
        let task_id: TaskId = snapshot.id.parse().map_err(|_| {
            failure(
                "subagent_error",
                "delegated subagent task identifier is invalid",
            )
        })?;
        if let Err(error) = store
            .begin_delegation(lease, &dispatch, task_id, timestamp()?)
            .await
        {
            let _ = subagent_jobs::cancel(config, &snapshot.id, true).await;
            return Err(error);
        }
        let task_context = TaskRunContext {
            permissions: context.permissions,
            confirmation: context.confirmation.clone(),
            input: context.input.clone(),
            approvals: context.approvals.take(),
            personal_context: context.personal_context.clone(),
            anthropic_prompt_cache: context.anthropic_prompt_cache,
            accept_config_change: context.accept_config_change,
            cancellation: context.cancellation.clone(),
        };
        let outcome =
            subagent_jobs::run_subagent_once(config, task_id, task_context, Some(budget_cap))
                .await?;
        // Active time is measured up to the child's terminal state, before the
        // host merge and verifier. The verifier's own duration is accounted
        // separately in the store, so it is never double-counted (`G-22`).
        let child_elapsed = started.elapsed();
        let task = outcome.task;
        let finish = delegated_finish(task.status);
        let child = outcome.result;
        match finish {
            DelegatedFinish::Completed => {
                let (result, verification) =
                    match subagent_jobs::merge(config, &task.id.0.to_string(), None, true).await {
                        Ok(report) if report.conflicts.is_empty() => {
                            let mut result = delegated_result(child, run_id, goal.session_id);
                            result.persistence = Some(Persistence {
                                saved: true,
                                error: None,
                            });
                            let verification = if result.status == RunStatus::Completed {
                                let mut verifier_goal = dispatch.goal.clone();
                                verifier_goal.usage.active_seconds = verifier_goal
                                    .usage
                                    .active_seconds
                                    .saturating_add(
                                        u64::try_from(child_elapsed.as_millis())
                                            .unwrap_or(u64::MAX)
                                            .div_ceil(1000),
                                    );
                                match run_step_verifier(
                                    config,
                                    &verifier_goal,
                                    step,
                                    dispatch.attempt,
                                    run_id,
                                    context.permissions,
                                    context.confirmation.clone(),
                                    context.cancellation.clone(),
                                )
                                .await
                                {
                                    Ok(outcome) => Some(outcome),
                                    Err(error) => Some(StepVerificationResult {
                                        step_id: step.id,
                                        attempt: dispatch.attempt,
                                        run_id,
                                        argv: verifier.argv.clone(),
                                        cwd: verifier.cwd.clone(),
                                        status: StepVerificationStatus::Unknown,
                                        exit_code: None,
                                        stdout_excerpt: String::new(),
                                        stderr_excerpt: String::new(),
                                        stdout_truncated: false,
                                        stderr_truncated: false,
                                        duration_ms: 0,
                                        recorded_at: timestamp()?,
                                        error_code: Some(error.0.code),
                                        error_message: Some(error.0.message),
                                    }),
                                }
                            } else {
                                None
                            };
                            (result, verification)
                        }
                        Ok(report) => (
                            delegated_failure(
                                child,
                                run_id,
                                goal.session_id,
                                "subagent_conflict",
                                format!(
                                    "persistent subagent changes conflict with the Goal workspace ({} conflicted file(s)); replan after inspecting the parent workspace",
                                    report.conflicts.len()
                                ),
                            ),
                            None,
                        ),
                        Err(error) => (
                            delegated_failure(
                                child,
                                run_id,
                                goal.session_id,
                                &error.0.code,
                                error.0.message,
                            ),
                            None,
                        ),
                    };
                Ok(DelegatedAttempt::Finished {
                    task,
                    result,
                    verification,
                    child_elapsed,
                })
            }
            DelegatedFinish::Failed => {
                let mut result = delegated_result(child, run_id, goal.session_id);
                if result.status == RunStatus::Completed {
                    result.status = RunStatus::Failed;
                    result.stop_reason = Some("subagent_failed".into());
                }
                if result.error.is_none() {
                    result.error = task.failure.clone().or_else(|| {
                        Some(ErrorInfo {
                            code: "subagent_failed".into(),
                            message: "the delegated subagent did not complete".into(),
                        })
                    });
                }
                result.persistence = Some(Persistence {
                    saved: true,
                    error: None,
                });
                Ok(DelegatedAttempt::Finished {
                    task,
                    result,
                    verification: None,
                    child_elapsed,
                })
            }
            DelegatedFinish::Unknown => {
                let error = task.failure.clone().unwrap_or(ErrorInfo {
                    code: "subagent_outcome_unknown".into(),
                    message: format!(
                        "delegated subagent {} ended with an unknown outcome; resolve the Goal step explicitly",
                        task.id.0
                    ),
                });
                let result = delegated_result(child, run_id, goal.session_id);
                Ok(DelegatedAttempt::Unknown {
                    task,
                    result,
                    error,
                    child_elapsed,
                })
            }
        }
    }
    .await;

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
    let attempt = attempt?;
    match attempt {
        DelegatedAttempt::Finished {
            task,
            result,
            verification,
            child_elapsed,
        } => {
            let usage = delegated_usage(&task, &result, child_elapsed);
            let metrics = delegated_metrics(&usage, child_elapsed);
            let goal = store
                .finish_dispatch_with_verification(
                    lease,
                    &dispatch,
                    GoalRunSummary::from_result(&result, timestamp()?)?,
                    verification,
                    &metrics,
                    timestamp()?,
                )
                .await?;
            let goal = refresh_goal_file_evidence(store, goal).await?;
            Ok(GoalRunOutcome {
                goal,
                result,
                streamed: false,
            })
        }
        DelegatedAttempt::Unknown {
            task,
            result,
            error,
            child_elapsed,
        } => {
            let usage = delegated_usage(&task, &result, child_elapsed);
            let goal = store
                .finish_unknown_dispatch(lease, &dispatch, usage, error, timestamp()?)
                .await?;
            Ok(GoalRunOutcome {
                goal,
                result,
                streamed: false,
            })
        }
    }
}

/// Execute exactly one ready Goal step under a durable lease and session lock.
/// Crashes after the dispatch intent are recovered as unknown, never replayed.
pub async fn continue_once(
    config: &Config,
    store: &GoalStore,
    goal_id: GoalId,
    mut context: GoalRunContext,
) -> Result<GoalRunOutcome, BoundaryError> {
    let now = now_ms();
    let owner = RunId::new().0.to_string();
    let ttl = config
        .limits
        .active_run_timeout_seconds
        .saturating_add(60)
        .max(60)
        .saturating_mul(1000);
    let lease = store.acquire_lease(goal_id, owner, now, Some(ttl)).await?;
    let result = async {
        let goal = store.load(goal_id).await?;
        if !goal.verifiers_confirmed() {
            return Err(failure(
                "goal_verifier_unconfirmed",
                "Goal step verifiers require explicit confirmation before continuing",
            ));
        }
        if goal.status != GoalStatus::Ready {
            return Err(failure(
                "invalid_goal_state",
                "Goal must be ready before continuing a step",
            ));
        }
        let step = goal
            .next_pending_step()
            .cloned()
            .ok_or_else(|| failure("goal_no_step", "Goal has no dependency-ready pending step"))?;
        run_step(config, store, &lease, &goal, &step, &mut context).await
    }
    .await;
    let release = store.release_lease(&lease).await;
    match (result, release) {
        (Ok(outcome), Ok(())) => Ok(outcome),
        (Err(error), _) => Err(error),
        (Ok(_), Err(error)) => Err(error),
    }
}

/// Verify one criterion after all steps complete. Manual evidence receives a
/// separate no-tools review; file criteria are always rechecked by the host.
pub async fn verify_criterion(
    config: &Config,
    store: &GoalStore,
    goal_id: GoalId,
    criterion_id: &str,
    summary: Option<String>,
    cancel: &dyn Cancellation,
) -> Result<GoalRecord, BoundaryError> {
    let mut goal = store
        .reserve_verification(goal_id, criterion_id, timestamp()?)
        .await?;
    let criterion = goal
        .acceptance
        .iter()
        .find(|criterion| criterion.id == criterion_id)
        .ok_or_else(|| failure("goal_not_found", "acceptance criterion was not found"))?
        .clone();
    if !matches!(&criterion.verification, VerificationSpec::Manual) {
        if summary.is_some() {
            return Err(failure(
                "invalid_goal_evidence",
                "file acceptance verification does not take a manual summary",
            ));
        }
        let evidence = match verify_file_criterion(&goal.workspace, &criterion, timestamp()?) {
            Ok(Some(evidence)) => evidence,
            Ok(None) => {
                return Err(failure(
                    "goal_verification_failed",
                    "file criterion did not produce host evidence",
                ));
            }
            Err(error) => {
                if goal.criterion_verified(&criterion.id) {
                    store
                        .invalidate_file_evidence(goal.id, &criterion.id, timestamp()?)
                        .await?;
                }
                return Err(error);
            }
        };
        return store.record_evidence(goal.id, evidence, timestamp()?).await;
    }
    let summary = summary
        .filter(|summary| {
            !summary.trim().is_empty() && summary.len() <= soyo_core::goal::MAX_GOAL_EVIDENCE_BYTES
        })
        .ok_or_else(|| {
            failure(
                "invalid_goal_evidence",
                "manual evidence summary is invalid",
            )
        })?;
    let evidence = soyo_core::goal::GoalEvidence {
        id: soyo_core::goal::EvidenceId::new(),
        criterion_id: criterion_id.into(),
        step_id: goal
            .steps
            .iter()
            .rev()
            .find_map(|step| step.run_id.map(|_| step.id)),
        run_id: goal.steps.iter().rev().find_map(|step| step.run_id),
        kind: soyo_core::goal::EvidenceKind::Manual,
        summary,
        path: None,
        sha256: None,
        observed_at: timestamp()?,
    };
    let (decision, usage) =
        verify_manual_evidence(config, &goal, &criterion, &evidence, cancel).await?;
    if !decision.satisfied {
        return Err(failure(
            "goal_verification_failed",
            "provided evidence does not satisfy the acceptance criterion",
        ));
    }
    goal.usage.add_usage(usage.as_ref());
    goal.updated_at = timestamp()?;
    let revision = goal.revision;
    goal = store.save(goal, revision).await?;
    store.record_evidence(goal.id, evidence, timestamp()?).await
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default()
}

pub fn account_planning(
    goal: &mut GoalRecord,
    outcome: &GoalPlanOutcome,
    now: String,
) -> Result<(), BoundaryError> {
    goal.usage.add_usage(outcome.usage.as_ref());
    goal.updated_at = now;
    Ok(())
}

pub fn configured_auto_goal(config: &Config, goal: &GoalRecord) -> Result<(), BoundaryError> {
    let Some(auth) = &goal.authorization else {
        return Err(failure(
            "goal_authorization",
            "automatic Goal continuation is not authorized",
        ));
    };
    if !auth.auto
        || auth.mode != goal.mode
        || auth.permissions != config.permissions_mode
        || auth.config_fingerprint != goal_profile_fingerprint(config, &goal.profile)?
    {
        return Err(failure(
            "goal_authorization",
            "automatic Goal authorization does not match current configuration",
        ));
    }
    Ok(())
}

pub fn goal_profile_fingerprint(config: &Config, profile: &str) -> Result<String, BoundaryError> {
    let profile_fingerprint = config
        .profiles
        .get(profile)
        .ok_or_else(|| failure("invalid_goal", "Goal profile is unavailable"))?
        .fingerprint()?;
    let mut hash = Sha256::new();
    hash.update(b"saya-goal-authorization-v1\0");
    hash.update(profile_fingerprint.as_bytes());
    hash.update(format!("{:?}", config.mode).as_bytes());
    hash.update(format!("{:?}", config.permissions_mode).as_bytes());
    hash.update(format!("{:?}", config.permissions).as_bytes());
    hash.update(serde_json::to_vec(&config.sandbox).map_err(|_| {
        failure(
            "invalid_goal",
            "Goal sandbox configuration cannot be fingerprinted",
        )
    })?);
    hash.update(serde_json::to_vec(&config.mcp).map_err(|_| {
        failure(
            "invalid_goal",
            "Goal MCP configuration cannot be fingerprinted",
        )
    })?);
    hash.update(serde_json::to_vec(&config.plugins).map_err(|_| {
        failure(
            "invalid_goal",
            "Goal Plugin configuration cannot be fingerprinted",
        )
    })?);
    if config.hooks.enabled {
        hash.update(serde_json::to_vec(&config.hooks).map_err(|_| {
            failure(
                "invalid_goal",
                "Goal hook configuration cannot be fingerprinted",
            )
        })?);
    }
    hash.update(serde_json::to_vec(&config.web).map_err(|_| {
        failure(
            "invalid_goal",
            "Goal web configuration cannot be fingerprinted",
        )
    })?);
    let (effective_browser, _) =
        soyo_core::modules::resolve_browser_settings(&config.data_dir, &config.browser)?;
    hash.update(serde_json::to_vec(&effective_browser).map_err(|_| {
        failure(
            "invalid_goal",
            "Goal browser configuration cannot be fingerprinted",
        )
    })?);
    hash.update(
        serde_json::to_vec(&serde_json::json!({
            "review_profile": config.review.profile.as_deref(),
            "review_max_output_tokens": config.review.max_output_tokens,
            "context": {
                "auto_compact": config.context.auto_compact,
                "trigger_percent": config.context.trigger_percent,
                "trigger_tokens": config.context.trigger_tokens,
                "target_percent": config.context.target_percent,
                "extra_safety_tokens": config.context.extra_safety_tokens,
                "summary_max_output_tokens": config.context.summary_max_output_tokens,
                "max_compaction_calls": config.context.max_compaction_calls,
                "compaction_timeout_seconds": config.context.compaction_timeout_seconds,
            },
            "memory": {
                "read": config.memory.read,
                "inject": config.memory.inject,
                "write": config.memory.write,
                "root": config.memory.root.as_deref(),
            },
            "output_capture_enabled": config.output_capture.enabled,
            "subagents": &config.subagents,
            "routing": &config.routing,
            "code_intel": &config.code_intel,
        }))
        .map_err(|_| {
            failure(
                "invalid_goal",
                "Goal context configuration cannot be fingerprinted",
            )
        })?,
    );
    hash.update(format!("{:?}", config.commands.inherit_env).as_bytes());
    let limits = &config.limits;
    hash.update(
        serde_json::to_vec(&serde_json::json!({
            "max_model_requests": limits.max_model_requests,
            "max_tool_calls": limits.max_tool_calls,
            "max_background_running": limits.max_background_running,
            "max_background_jobs": limits.max_background_jobs,
            "active_run_timeout_seconds": limits.active_run_timeout_seconds,
            "model_connect_timeout_seconds": limits.model_connect_timeout_seconds,
            "model_idle_timeout_seconds": limits.model_idle_timeout_seconds,
            "model_timeout_seconds": limits.model_timeout_seconds,
            "read_return_max_bytes": limits.read_return_max_bytes,
            "read_file_max_bytes": limits.read_file_max_bytes,
            "search_max_results": limits.search_max_results,
            "search_return_max_bytes": limits.search_return_max_bytes,
            "list_max_entries": limits.list_max_entries,
            "list_return_max_bytes": limits.list_return_max_bytes,
            "write_max_bytes": limits.write_max_bytes,
            "command_timeout_seconds": limits.command_timeout_seconds,
            "max_command_timeout_seconds": limits.max_command_timeout_seconds,
            "command_stdout_max_bytes": limits.command_stdout_max_bytes,
            "command_stderr_max_bytes": limits.command_stderr_max_bytes,
        }))
        .map_err(|_| failure("invalid_goal", "Goal limits cannot be fingerprinted"))?,
    );
    Ok(hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// Execute a Goal step's human-confirmed structured host verifier inside the
/// configured `ExecutionBackend` and active permission policy.
#[allow(clippy::too_many_arguments)]
pub async fn run_step_verifier(
    config: &Config,
    goal: &GoalRecord,
    step: &GoalStep,
    attempt: u32,
    run_id: RunId,
    permissions: PermissionMode,
    confirmation: Option<Arc<dyn ApprovalHandler>>,
    cancel: Arc<dyn Cancellation>,
) -> Result<StepVerificationResult, BoundaryError> {
    let Some(verifier) = &step.verifier else {
        return Err(failure(
            "invalid_goal",
            "Goal step has no configured verifier",
        ));
    };
    verifier.validate()?;

    let mut known_secrets = config
        .secret_env_names()
        .iter()
        .map(|name| config.secret(name).map(str::to_owned))
        .collect::<Result<Vec<_>, _>>()?;
    known_secrets.sort();
    known_secrets.dedup();

    if !goal.verifiers_confirmed() {
        let mut res = StepVerificationResult {
            step_id: step.id,
            attempt,
            run_id,
            argv: verifier.argv.clone(),
            cwd: verifier.cwd.clone(),
            status: StepVerificationStatus::Denied,
            exit_code: None,
            stdout_excerpt: String::new(),
            stderr_excerpt: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            duration_ms: 0,
            recorded_at: timestamp()?,
            error_code: Some("goal_verifier_unconfirmed".into()),
            error_message: Some(
                "Goal step verifiers must be locked via `goal confirm` before execution".into(),
            ),
        };
        let mut val = serde_json::to_value(&res)
            .map_err(|_| failure("goal_storage", "Step verification cannot be encoded"))?;
        soyo_core::redaction::redact(&mut val, &known_secrets)?;
        res = serde_json::from_value(val)
            .map_err(|_| failure("goal_storage", "Step verification cannot be decoded"))?;
        return Ok(res);
    }

    let remaining_budget = goal
        .budget
        .max_active_seconds
        .saturating_sub(goal.usage.active_seconds);
    if remaining_budget == 0 {
        let mut res = StepVerificationResult {
            step_id: step.id,
            attempt,
            run_id,
            argv: verifier.argv.clone(),
            cwd: verifier.cwd.clone(),
            status: StepVerificationStatus::TimedOut,
            exit_code: None,
            stdout_excerpt: String::new(),
            stderr_excerpt: String::new(),
            stdout_truncated: false,
            stderr_truncated: false,
            duration_ms: 0,
            recorded_at: timestamp()?,
            error_code: Some("goal_budget".into()),
            error_message: Some(
                "Goal active time budget was exhausted before executing step verifier".into(),
            ),
        };
        let mut val = serde_json::to_value(&res)
            .map_err(|_| failure("goal_storage", "Step verification cannot be encoded"))?;
        soyo_core::redaction::redact(&mut val, &known_secrets)?;
        res = serde_json::from_value(val)
            .map_err(|_| failure("goal_storage", "Step verification cannot be decoded"))?;
        return Ok(res);
    }

    let mut effective_verifier = verifier.clone();
    effective_verifier.timeout_seconds = effective_verifier
        .timeout_seconds
        .min(remaining_budget)
        .max(1);

    let policy = Arc::new(Policy::new(&goal.workspace, config.permissions.clone())?);
    let lim = &config.limits;
    let files = Arc::new(
        ReadTools::new(
            &goal.workspace,
            &config.permissions.additional_roots,
            permissions == PermissionMode::Bypass,
            ReadLimits {
                read_return_bytes: lim.read_return_max_bytes,
                file_bytes: lim.read_file_max_bytes,
                search_results: lim.search_max_results,
                search_bytes: lim.search_return_max_bytes,
                list_entries: lim.list_max_entries,
                list_bytes: lim.list_return_max_bytes,
            },
        )
        .map_err(|error| failure(error.code, &error.message))?,
    );

    let (mut sandbox, broker) = config
        .sandbox
        .resolve_with_environment(&goal.workspace, config.environment())?;
    let private_paths = crate::configure_host_sandbox(config, &goal.workspace, &mut sandbox)
        .map_err(|error| failure("sandbox_unavailable", &error.to_string()))?;

    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut broker_directory = None::<std::path::PathBuf>;
    let mut broker_handle = None;
    if let Some(broker_policy) = broker {
        #[cfg(target_os = "linux")]
        let mut broker_policy = broker_policy;
        #[cfg(target_os = "linux")]
        if broker_policy.unix_socket.is_none() {
            use std::os::unix::fs::DirBuilderExt;
            let workspace = sandbox.workspace.canonicalize().map_err(|_| {
                failure(
                    "invalid_workspace",
                    "Broker workspace could not be resolved",
                )
            })?;
            let roots = sandbox
                .write_roots
                .iter()
                .map(|root| root.canonicalize())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| {
                    failure(
                        "invalid_sandbox_policy",
                        "Broker writable roots could not be resolved",
                    )
                })?;
            let base = [std::env::temp_dir(), std::path::PathBuf::from("/var/tmp")]
                .into_iter()
                .filter_map(|path| path.canonicalize().ok())
                .find(|path| {
                    !path.starts_with(&workspace)
                        && !roots.iter().any(|root| path.starts_with(root))
                })
                .ok_or_else(|| {
                    failure(
                        "sandbox_unavailable",
                        "Private broker storage is unavailable outside writable roots",
                    )
                })?;
            let directory = base.join(format!("saya-goal-broker-{}", RunId::new().0));
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&directory)
                .map_err(|_| {
                    failure(
                        "sandbox_unavailable",
                        "Private broker directory could not be created",
                    )
                })?;
            broker_policy.unix_socket = Some(directory.join("proxy.sock"));
            broker_directory = Some(directory);
        }
        let handle = soyo_core::network::NetworkBroker::start(broker_policy, cancel.clone())
            .await
            .map_err(|_| failure("sandbox_unavailable", "Verifier network broker failed"))?;
        sandbox.network =
            soyo_core::execution::NetworkPolicy::Proxy(soyo_core::execution::ProxyEndpoint {
                endpoint: handle.tcp_endpoint(),
                unix_socket: handle.unix_socket().map(std::path::Path::to_path_buf),
            });
        broker_handle = Some(handle);
    }

    let prepared_env = Arc::new(soyo_core::execution::prepare(&sandbox)?);
    let exec_config = ExecConfig {
        execution: Some(prepared_env.as_ref().clone()),
        environment: config.environment().clone(),
        default_timeout: Duration::from_secs(effective_verifier.timeout_seconds),
        max_timeout: Duration::from_secs(effective_verifier.timeout_seconds)
            .max(Duration::from_secs(lim.max_command_timeout_seconds)),
        stdout_max: effective_verifier.max_output_bytes,
        stderr_max: effective_verifier.max_output_bytes,
        inherit_extra: config.commands.inherit_env.clone(),
        secret_env_names: config.secret_env_names(),
    };

    let work_mode = if goal.mode == WorkMode::Plan || step.mode == WorkMode::Plan {
        WorkMode::Plan
    } else {
        step.mode
    };
    let outcome = execute_host_verifier(HostVerifierRequest {
        workspace: &goal.workspace,
        files,
        policy,
        protected_paths: private_paths,
        config: exec_config,
        work_mode,
        permissions,
        run_id,
        step_id: step.id,
        attempt,
        verifier: &effective_verifier,
        confirmation,
        secrets: &known_secrets,
        cancel: cancel.as_ref(),
        recorded_at: timestamp()?,
    })
    .await;

    let _ = prepared_env.wait_for_process_cleanup().await;
    let _ = prepared_env.cleanup();
    if let Some(handle) = broker_handle {
        let _ = handle.shutdown().await;
    }
    if let Some(directory) = broker_directory {
        let _ = std::fs::remove_dir_all(directory);
    }
    outcome
}

// === Shared Goal workflows ===
//
// Lifecycle orchestration shared by the CLI `soyo goal` commands, the TUI
// `/goal` surface and the desktop helper RPCs so Goal semantics stay
// identical on every front end. These functions own no presentation state:
// they open the durable store, apply the transition and return the record.

fn goal_secrets(config: &Config) -> Result<Vec<String>, BoundaryError> {
    config
        .secret_env_names()
        .iter()
        .map(|name| config.secret(name).map(str::to_owned))
        .collect()
}

/// Open the durable Goal store. PLAN-mode safety is preserved: storage must
/// live outside the current workspace roots.
pub fn open_goal_store(config: &Config) -> Result<GoalStore, BoundaryError> {
    session::check_roots(config, &config.cwd, config.mode).map_err(|_| {
        failure(
            "plan_write_denied",
            "PLAN Goal storage must be outside the current workspace",
        )
    })?;
    GoalStore::open(&config.data_dir, goal_secrets(config)?)
}

/// List every persisted Goal in stable store order.
pub async fn list_goals(config: &Config) -> Result<Vec<GoalRecord>, BoundaryError> {
    open_goal_store(config)?.list().await
}

/// Load one Goal record by id.
pub async fn load_goal(config: &Config, goal_id: GoalId) -> Result<GoalRecord, BoundaryError> {
    open_goal_store(config)?.load(goal_id).await
}

/// Create a Goal and its dedicated session. `acceptance` seeds immutable
/// manual-evidence criteria; the planner may not replace them later.
pub async fn create_goal(
    config: &Config,
    objective: &str,
    acceptance: Vec<String>,
    budget: soyo_core::goal::GoalBudget,
) -> Result<GoalRecord, BoundaryError> {
    if objective.trim().is_empty() {
        return Err(failure("invalid_goal", "Goal objective cannot be empty"));
    }
    let mut selected = config.clone();
    selected.mode = config.mode;
    let mut new = crate::new_session(&selected)
        .map_err(|_| failure("invalid_goal", "Goal session configuration is invalid"))?;
    new.work_mode = config.mode;
    let prepared = session::create(&selected, new)
        .await
        .map_err(|_| failure("goal_session", "Goal session cannot be created"))?;
    let session_id = prepared.session.id;
    let workspace = prepared.session.workspace.clone();
    drop(prepared);
    let profile = selected
        .profile
        .clone()
        .ok_or_else(|| failure("invalid_goal", "Goal profile is not selected"))?;
    let mut goal = GoalRecord::new(soyo_core::goal::GoalSeed {
        session_id,
        objective: objective.to_owned(),
        workspace,
        profile,
        mode: selected.mode,
        permissions: selected.permissions_mode,
        budget,
        now: timestamp()?,
    })?;
    goal.acceptance = acceptance
        .iter()
        .enumerate()
        .map(|(index, text)| AcceptanceCriterion {
            id: format!("criterion-{}", index + 1),
            text: text.clone(),
            verification: VerificationSpec::Manual,
        })
        .collect();
    goal.validate()?;
    open_goal_store(config)?.create(goal).await
}

/// Produce and persist a structured plan. With `plan` the caller-supplied
/// document is stored directly (no model call, no model-request accounting);
/// otherwise the planning model is asked once and its usage is accounted.
/// Planning and model budgets are enforced before any call.
pub async fn run_goal_planning(
    config: &Config,
    goal_id: GoalId,
    plan: Option<GoalPlan>,
    cancel: &dyn Cancellation,
) -> Result<GoalRecord, BoundaryError> {
    let store = open_goal_store(config)?;
    let mut goal = store.load(goal_id).await?;
    let lease = store
        .acquire_lease(
            goal.id,
            format!("plan-{}", now_ms()),
            now_ms(),
            Some(300_000),
        )
        .await?;
    let result = async {
        if goal.usage.planning_attempts >= goal.budget.max_planning_attempts {
            goal.status = GoalStatus::LimitReached;
            goal.phase = soyo_core::goal::GoalPhase::Finished;
            goal.updated_at = timestamp()?;
            let revision = goal.revision;
            store.save(goal, revision).await?;
            return Err(failure("goal_budget", "Goal planning budget is exhausted"));
        }
        goal.usage.planning_attempts = goal.usage.planning_attempts.saturating_add(1);
        if plan.is_none() {
            if goal.usage.model_requests >= goal.budget.max_model_requests {
                goal.status = GoalStatus::LimitReached;
                goal.phase = soyo_core::goal::GoalPhase::Finished;
                goal.updated_at = timestamp()?;
                let revision = goal.revision;
                store.save(goal, revision).await?;
                return Err(failure(
                    "goal_budget",
                    "Goal model-request budget is exhausted",
                ));
            }
            goal.usage.model_requests = goal.usage.model_requests.saturating_add(1);
        }
        goal.updated_at = timestamp()?;
        let revision = goal.revision;
        goal = store.save(goal, revision).await?;
        let plan = if let Some(plan) = plan {
            plan
        } else {
            let existing = goal.acceptance.clone();
            let outcome = plan_goal(config, &goal, existing, cancel).await?;
            account_planning(&mut goal, &outcome, timestamp()?)?;
            let revision = goal.revision;
            goal = store.save(goal, revision).await?;
            outcome.plan
        };
        if !goal.acceptance.is_empty() && plan.acceptance != goal.acceptance {
            return Err(failure(
                "invalid_goal_plan",
                "plan changed caller-supplied acceptance criteria",
            ));
        }
        goal.apply_plan(plan, timestamp()?)?;
        let revision = goal.revision;
        store.save(goal, revision).await
    }
    .await;
    let _ = store.release_lease(&lease).await;
    result
}

/// Confirm the current plan; the first dependency-ready step becomes
/// runnable and step verifiers are locked against further edits.
pub async fn confirm_goal_plan(
    config: &Config,
    goal_id: GoalId,
) -> Result<GoalRecord, BoundaryError> {
    let store = open_goal_store(config)?;
    let mut goal = store.load(goal_id).await?;
    goal.confirm_plan(timestamp()?)?;
    let revision = goal.revision;
    store.save(goal, revision).await
}

/// Attach or clear a structured host verifier on one step. The store enforces
/// that verifiers may only change while the plan is unconfirmed.
pub async fn assign_step_verifier(
    config: &Config,
    goal_id: GoalId,
    step_id: soyo_core::goal::StepId,
    verifier: Option<soyo_core::goal::StepVerifier>,
) -> Result<GoalRecord, BoundaryError> {
    if let Some(verifier) = &verifier {
        verifier.validate()?;
    }
    open_goal_store(config)?
        .set_step_verifier(goal_id, step_id, verifier, timestamp()?)
        .await
}

/// Apply a direct lifecycle transition (`pause`, `resume`, `cancel`).
pub async fn transition_goal(
    config: &Config,
    goal_id: GoalId,
    status: GoalStatus,
    phase: soyo_core::goal::GoalPhase,
    reason: Option<soyo_core::goal::GoalWaitReason>,
) -> Result<GoalRecord, BoundaryError> {
    open_goal_store(config)?
        .transition(goal_id, status, phase, reason, timestamp()?)
        .await
}

/// Verify one acceptance criterion after all steps complete. Manual evidence
/// receives a separate no-tools model review; file criteria are rechecked by
/// the host.
pub async fn verify_goal_criterion(
    config: &Config,
    goal_id: GoalId,
    criterion_id: &str,
    summary: Option<String>,
    cancel: &dyn Cancellation,
) -> Result<GoalRecord, BoundaryError> {
    let store = open_goal_store(config)?;
    verify_criterion(config, &store, goal_id, criterion_id, summary, cancel).await
}

/// Resolve an unknown step outcome; retry is never implicit.
///
/// When the step was delegated (`D-112`), its persistent child ran with a
/// fresh session in an isolated copy. Requeuing while that copy still
/// diverges from its fork baseline would silently adopt the interrupted
/// generation's unconfirmed side effects (`G-08`), so the operator must first
/// inspect and merge or discard the child workspace — exactly the gate
/// `soyo subagent resolve --retry` applies.
pub async fn resolve_goal_step(
    config: &Config,
    goal_id: GoalId,
    step_id: soyo_core::goal::StepId,
    retry: bool,
) -> Result<GoalRecord, BoundaryError> {
    if retry {
        let goal = open_goal_store(config)?.load(goal_id).await?;
        if let Some(step) = goal.steps.iter().find(|step| step.id == step_id)
            && let Some(subagent_id) = step.subagent_id
        {
            crate::subagent_jobs::require_pristine_retry(config, &subagent_id.0.to_string())
                .await?;
        }
    }
    open_goal_store(config)?
        .resolve_unknown_step(goal_id, step_id, retry, timestamp()?)
        .await
}

/// Apply one bounded replan to a known failed step.
pub async fn replan_goal(config: &Config, goal_id: GoalId) -> Result<GoalRecord, BoundaryError> {
    open_goal_store(config)?
        .replan_failed_step(goal_id, timestamp()?)
        .await
}

/// Render a standalone Goal report. `markdown` selects the human-readable
/// format; otherwise the machine-readable JSON receipt is produced.
pub async fn report_goal(
    config: &Config,
    goal_id: GoalId,
    markdown: bool,
) -> Result<Vec<u8>, BoundaryError> {
    let goal = load_goal(config, goal_id).await?;
    if markdown {
        soyo_core::goal::goal_report_markdown(&goal)
    } else {
        soyo_core::goal::goal_report_json(&goal)
    }
}

/// Enforce automatic-start preconditions and stamp explicit authorization on
/// the record (fingerprint of profile, mode, permissions and runtime-relevant
/// configuration). `chain` is the D-111 opt-in: it persists `auto_chain` so a
/// durable worker keeps scheduling the next pending step while every guard
/// holds. The caller persists the returned record.
pub async fn authorize_auto_goal(
    config: &Config,
    goal: &mut GoalRecord,
    chain: bool,
) -> Result<(), BoundaryError> {
    if config.permissions_mode == PermissionMode::Manual {
        return Err(failure(
            "goal_authorization",
            "finite automatic continuation requires auto or bypass permissions",
        ));
    }
    if !goal.verifiers_confirmed() {
        return Err(failure(
            "goal_verifier_unconfirmed",
            "Goal step verifiers require explicit confirmation before automatic start",
        ));
    }
    if goal.status != GoalStatus::Ready {
        return Err(failure(
            "invalid_goal_state",
            "Goal must be confirmed and ready before automatic start",
        ));
    }
    goal.auto_chain = chain;
    goal.authorization = Some(soyo_core::goal::GoalAuthorization {
        auto: true,
        mode: goal.mode,
        permissions: config.permissions_mode,
        config_fingerprint: {
            let owned = config.clone();
            let profile = goal.profile.clone();
            crate::offload_boundary(move || goal_profile_fingerprint(&owned, &profile)).await?
        },
        authorized_at: timestamp()?,
    });
    goal.updated_at = timestamp()?;
    Ok(())
}

/// Finite automatic continuation: repeat `continue_once` while the Goal stays
/// ready, honoring its authorization fingerprint, budgets, cancellation and a
/// single bounded replan for external-input blocks. Returns the final record
/// and every step run result in dispatch order.
pub async fn auto_continue_goal(
    config: &Config,
    mut goal: GoalRecord,
    make_context: &(dyn Fn() -> GoalRunContext + Send + Sync),
    cancelled: &(dyn Fn() -> bool + Send + Sync),
) -> Result<(GoalRecord, Vec<RunResult>), BoundaryError> {
    let store = open_goal_store(config)?;
    let mut runs = Vec::new();
    loop {
        {
            let owned = config.clone();
            let record = goal.clone();
            crate::offload_boundary(move || configured_auto_goal(&owned, &record)).await?;
        }
        if goal.status != GoalStatus::Ready || cancelled() {
            break;
        }
        if goal.budget_exhausted() {
            goal.status = GoalStatus::LimitReached;
            goal.phase = soyo_core::goal::GoalPhase::Finished;
            goal.updated_at = timestamp()?;
            let revision = goal.revision;
            goal = store.save(goal, revision).await?;
            break;
        }
        let outcome = match continue_once(config, &store, goal.id, make_context()).await {
            Ok(outcome) => outcome,
            Err(error) if error.is_code("goal_budget") => {
                goal = store.load(goal.id).await?;
                break;
            }
            Err(error) => return Err(error),
        };
        runs.push(outcome.result);
        goal = outcome.goal;
        if cancelled() {
            break;
        }
        if goal.status == GoalStatus::Blocked
            && goal.wait_reason == Some(soyo_core::goal::GoalWaitReason::ExternalInput)
        {
            goal = store.replan_failed_step(goal.id, timestamp()?).await?;
        }
        if !matches!(goal.status, GoalStatus::Ready) {
            break;
        }
    }
    Ok((goal, runs))
}
