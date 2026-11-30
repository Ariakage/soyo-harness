use super::*;
use crate::{
    contract::{PermissionMode, RunStatus, Usage},
    metrics::RunMetrics,
};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

fn record() -> TaskRecord {
    TaskRecord::new(TaskSeed {
        session_id: SessionId::new(),
        workspace: PathBuf::from("/workspace"),
        profile: "fixture".into(),
        mode: WorkMode::Build,
        permissions: PermissionMode::Auto,
        input: "Deliver a verified API".into(),
        now: "2026-11-24T00:00:00Z".into(),
    })
    .unwrap()
}

fn summary(run_id: RunId, now: &str) -> TaskRunSummary {
    TaskRunSummary {
        run_id,
        status: RunStatus::Completed,
        stop_reason: None,
        text: Some("task completed".into()),
        error_code: None,
        persistence_saved: true,
        finished_at: now.into(),
    }
}

fn failed_summary(run_id: RunId, now: &str, error_code: &str, saved: bool) -> TaskRunSummary {
    TaskRunSummary {
        run_id,
        status: RunStatus::Failed,
        stop_reason: Some("model_failure".into()),
        text: None,
        error_code: Some(error_code.into()),
        persistence_saved: saved,
        finished_at: now.into(),
    }
}

fn metrics() -> RunMetrics {
    RunMetrics {
        execution_requests: 2,
        review_requests: 1,
        compaction_requests: 0,
        tool_calls: 3,
        tool_executions: 3,
        duration_ms: 2_500,
        execution_usage: Some(Usage {
            input_tokens: Some(100),
            output_tokens: Some(20),
            cached_input_tokens: None,
            estimated: false,
        }),
        review_usage: None,
        compaction_usage: None,
        execution_cost: None,
        review_cost: None,
        compaction_cost: None,
        by_profile: Default::default(),
        route_decisions: vec![],
    }
}

#[tokio::test]
async fn store_keeps_private_revisioned_tasks_and_exclusive_leases() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let mut task = store.create(task).await.unwrap();
    let loaded = store.load(task.id).await.unwrap();
    assert_eq!(loaded, task);
    assert_eq!(store.list().await.unwrap().len(), 1);
    assert_eq!(
        fs::metadata(store.path()).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(store.path().parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );

    let owner = "worker-a".to_owned();
    store
        .acquire_lease(task.id, owner.clone(), 1_000, Some(10_000))
        .await
        .unwrap();
    assert!(
        store
            .acquire_lease(task.id, "worker-b".into(), 2_000, Some(10_000))
            .await
            .is_err()
    );
    // The same owner may re-acquire while its lease is valid.
    store
        .acquire_lease(task.id, owner.clone(), 2_000, Some(10_000))
        .await
        .unwrap();

    task.input = "Updated input".into();
    task.updated_at = "2026-11-24T00:03:00Z".into();
    let stale = task.revision;
    task = store.save(task, stale).await.unwrap();
    assert_eq!(task.revision, stale + 1);
    let mut conflicting = task.clone();
    conflicting.updated_at = "2026-11-24T00:04:00Z".into();
    assert!(store.save(conflicting, stale).await.is_err());
}

#[tokio::test]
async fn several_tasks_may_share_one_workspace() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let mut ids = Vec::new();
    for index in 0..2 {
        let mut task = record();
        task.workspace = workspace.clone();
        task.input = format!("Task {index}");
        ids.push(store.create(task).await.unwrap().id);
    }
    store
        .acquire_lease(ids[0], "worker-a".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    // A second task in the same workspace is leaseable by another worker.
    store
        .acquire_lease(ids[1], "worker-b".into(), 1_000, Some(60_000))
        .await
        .unwrap();
}

#[tokio::test]
async fn task_store_rejects_configured_credentials_without_publishing() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store =
        TaskStore::open(&root.path().join("data"), vec!["task-secret-token".into()]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    task.input = "Use task-secret-token without persisting it".into();
    let error = store.create(task).await.unwrap_err();
    assert_eq!(error.0.code, "storage_sensitive_data");
    assert!(store.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn lease_expiry_and_renewal_control_ownership() {
    let root = tempfile::tempdir().unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store.create(record()).await.unwrap();
    let mut lease = store
        .acquire_lease(task.id, "worker-a".into(), 1_000, Some(10_000))
        .await
        .unwrap();
    assert!(
        store
            .acquire_lease(task.id, "worker-b".into(), 2_000, Some(10_000))
            .await
            .is_err()
    );
    store
        .renew_lease(&mut lease, 2_000, Some(10_000))
        .await
        .unwrap();
    assert_eq!(lease.expires_at_ms, 12_000);
    assert!(
        store
            .acquire_lease(task.id, "worker-b".into(), 11_000, Some(10_000))
            .await
            .is_err()
    );
    // After expiry another owner can take over.
    store
        .acquire_lease(task.id, "worker-b".into(), 12_000, Some(10_000))
        .await
        .unwrap();
    // The stale owner can no longer renew.
    assert!(
        store
            .renew_lease(&mut lease, 12_500, Some(10_000))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn begin_and_finish_attempt_record_terminal_outcomes() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let task = store.create(task).await.unwrap();
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 2_000, "2026-11-24T00:03:00Z".into())
        .await
        .unwrap();
    assert_eq!(dispatch.attempt, 1);
    store.mark_running(&dispatch, &lease, 3_000).await.unwrap();
    assert_eq!(
        store.load(task.id).await.unwrap().status,
        TaskStatus::Running
    );
    // A second attempt cannot begin while one is in flight.
    assert!(
        store
            .begin_attempt(&lease, RunId::new(), 3_500, "2026-11-24T00:03:30Z".into())
            .await
            .is_err()
    );
    let finished = store
        .finish_attempt(
            &lease,
            &dispatch,
            summary(dispatch.run_id, "2026-11-24T00:04:00Z"),
            &metrics(),
            "2026-11-24T00:04:01Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(finished.status, TaskStatus::Completed);
    assert_eq!(
        finished.last_result.as_ref().map(|result| result.run_id),
        Some(dispatch.run_id)
    );

    // A failed run records a terminal failure.
    let mut second = record();
    second.workspace = task.workspace.clone();
    let second = store.create(second).await.unwrap();
    let lease = store
        .acquire_lease(second.id, "worker".into(), 5_000, Some(60_000))
        .await
        .unwrap();
    let dispatch = store
        .begin_attempt(&lease, RunId::new(), 5_500, "2026-11-24T00:05:00Z".into())
        .await
        .unwrap();
    let failed = store
        .finish_attempt(
            &lease,
            &dispatch,
            failed_summary(
                dispatch.run_id,
                "2026-11-24T00:06:00Z",
                "model_failure",
                true,
            ),
            &metrics(),
            "2026-11-24T00:06:01Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(failed.status, TaskStatus::Failed);
    assert!(failed.failure.is_some());
}

#[tokio::test]
async fn unpersisted_or_cancelled_runs_wait_for_resolution_without_replay() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    for (index, result) in [
        TaskRunSummary {
            run_id: RunId::new(),
            status: RunStatus::Completed,
            stop_reason: None,
            text: None,
            error_code: None,
            persistence_saved: false,
            finished_at: "2026-11-24T01:00:00Z".into(),
        },
        TaskRunSummary {
            run_id: RunId::new(),
            status: RunStatus::Cancelled,
            stop_reason: Some("cancelled".into()),
            text: None,
            error_code: Some("cancelled".into()),
            persistence_saved: true,
            finished_at: "2026-11-24T01:10:00Z".into(),
        },
        failed_summary(
            RunId::new(),
            "2026-11-24T01:20:00Z",
            "tool_outcome_unknown",
            true,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut task = record();
        task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
        let task = store.create(task).await.unwrap();
        let lease = store
            .acquire_lease(task.id, format!("worker-{index}"), 1_000, Some(60_000))
            .await
            .unwrap();
        let dispatch = store
            .begin_attempt(
                &lease,
                result.run_id,
                2_000,
                format!("2026-11-24T01:0{index}:00Z"),
            )
            .await
            .unwrap();
        store.mark_running(&dispatch, &lease, 2_001).await.unwrap();
        let finished = store
            .finish_attempt(
                &lease,
                &dispatch,
                result,
                &metrics(),
                format!("2026-11-24T01:3{index}:00Z"),
            )
            .await
            .unwrap();
        assert_eq!(finished.status, TaskStatus::WaitingUnknown);
        assert_eq!(
            finished
                .failure
                .as_ref()
                .map(|failure| failure.code.as_str()),
            Some("task_outcome_unknown")
        );
        // Waiting tasks are never dispatched again automatically.
        assert!(
            store
                .begin_attempt(&lease, RunId::new(), 3_000, "2026-11-24T01:40:00Z".into())
                .await
                .is_err()
        );
        store.release_lease(&lease).await.unwrap();
    }
}

fn subagent_job(parent: SessionId, workspace: PathBuf) -> crate::subagent::PersistentSubagentJob {
    crate::subagent::PersistentSubagentJob {
        parent_session_id: parent,
        parent_workspace: workspace.clone(),
        label: "worker".into(),
        isolation: crate::subagent::SubagentIsolation::Isolated,
        isolation_kind: crate::subagent::WorkspaceIsolationKind::DirectoryCopy,
        allow_exec: false,
        allowed_paths: Vec::new(),
        timeout_seconds: 60,
        depth: 1,
        workspace_root: workspace.join("child"),
        scratch_root: Some(workspace.join("scratch")),
        git_common_dir: None,
        baseline_path: Some(workspace.join("baseline.json")),
        summary: None,
        changed_files: Vec::new(),
        conflicts: Vec::new(),
        merge_receipts: Vec::new(),
        step_traces: Vec::new(),
        usage: None,
        execution_requests: 0,
        review_requests: 0,
        compaction_requests: 0,
        tool_calls: 0,
        merged: false,
        discarded: false,
        delegated_by_goal: false,
        policy_snapshot: None,
    }
}

fn subagent_record(workspace: PathBuf) -> TaskRecord {
    let parent = SessionId::new();
    TaskRecord::new_subagent(
        TaskSeed {
            session_id: parent,
            workspace: workspace.clone(),
            profile: "fixture".into(),
            mode: WorkMode::Code,
            permissions: PermissionMode::Auto,
            input: "persistent child".into(),
            now: "2026-11-24T00:00:00Z".into(),
        },
        subagent_job(parent, workspace),
    )
    .unwrap()
}

#[tokio::test]
async fn subagent_records_keep_their_job_and_recover_as_unknown() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store
        .create(subagent_record(workspace.clone()))
        .await
        .unwrap();
    assert_eq!(task.run_kind, TaskRunKind::Subagent);
    let loaded = store.load(task.id).await.unwrap();
    assert_eq!(loaded.subagent, task.subagent);

    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(5_000))
        .await
        .unwrap();
    let dispatch = store
        .begin_attempt(&lease, RunId::new(), 1_500, "2026-11-24T02:00:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_600).await.unwrap();
    let recovered = store
        .recover_unknown(u64::MAX, "2026-11-24T02:05:00Z".into())
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].status, TaskStatus::WaitingUnknown);
    assert_eq!(recovered[0].run_kind, TaskRunKind::Subagent);
    assert!(recovered[0].subagent.is_some());
    // No automatic replay: the record is no longer queued.
    assert!(
        store
            .begin_attempt(
                &lease,
                RunId::new(),
                u64::MAX,
                "2026-11-24T02:06:00Z".into()
            )
            .await
            .is_err()
    );
    let blocked = store
        .resolve_unknown(task.id, false, "2026-11-24T02:07:00Z".into())
        .await
        .unwrap();
    assert_eq!(blocked.status, TaskStatus::Blocked);
    assert_eq!(blocked.subagent, task.subagent);
}

#[tokio::test]
async fn finish_subagent_attempt_stores_summary_and_changed_files() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store
        .create(subagent_record(workspace.clone()))
        .await
        .unwrap();
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 1_500, "2026-11-24T03:00:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_600).await.unwrap();
    let mut job = task.subagent.clone().unwrap();
    job.summary = Some("child completed".into());
    job.changed_files = vec![crate::subagent::SubagentFileChange {
        path: "src/lib.rs".into(),
        kind: crate::subagent::ChangeKind::Modified,
        base_sha256: Some("a".repeat(64)),
        new_sha256: Some("b".repeat(64)),
        bytes: 12,
        has_conflict: false,
    }];
    let task = store
        .finish_subagent_attempt(
            &lease,
            &dispatch,
            summary(run_id, "2026-11-24T03:01:00Z"),
            &metrics(),
            job,
            "2026-11-24T03:01:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(task.status, TaskStatus::Completed);
    let stored = task.subagent.as_ref().unwrap();
    assert_eq!(stored.summary.as_deref(), Some("child completed"));
    assert_eq!(stored.changed_files.len(), 1);
}

#[tokio::test]
async fn recover_unknown_marks_expired_dispatches_without_replaying() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let task = store.create(task).await.unwrap();
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 2_000, "2026-11-24T02:00:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 3_000).await.unwrap();
    // While the lease is valid nothing is recovered.
    assert!(
        store
            .recover_unknown(4_000, "2026-11-24T02:04:00Z".into())
            .await
            .unwrap()
            .is_empty()
    );
    // Once the lease expires the in-flight attempt is marked unknown.
    let recovered = store
        .recover_unknown(u64::MAX, "2026-11-24T02:05:00Z".into())
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].status, TaskStatus::WaitingUnknown);
    // Recovery never requeues: the task cannot be dispatched again.
    assert!(
        store
            .begin_attempt(
                &lease,
                RunId::new(),
                u64::MAX,
                "2026-11-24T02:06:00Z".into()
            )
            .await
            .is_err()
    );
    // Explicit retry resolution returns the task to the queue.
    let resolved = store
        .resolve_unknown(task.id, true, "2026-11-24T02:07:00Z".into())
        .await
        .unwrap();
    assert_eq!(resolved.status, TaskStatus::Queued);
    assert!(resolved.failure.is_none());
    // The crashed worker's lease row survives recovery; a new owner can only
    // take over once it has actually expired (expires_at_ms = 61_000).
    let lease = store
        .acquire_lease(task.id, "worker-b".into(), 62_000, Some(60_000))
        .await
        .unwrap();
    let retry = store
        .begin_attempt(&lease, RunId::new(), 62_500, "2026-11-24T02:08:00Z".into())
        .await
        .unwrap();
    assert_eq!(retry.attempt, 2);

    // A non-retry resolution blocks the task for external input.
    let mut other = record();
    other.workspace = task.workspace.clone();
    let other = store.create(other).await.unwrap();
    let lease = store
        .acquire_lease(other.id, "worker".into(), 1_000, Some(5_000))
        .await
        .unwrap();
    let dispatch = store
        .begin_attempt(&lease, RunId::new(), 1_500, "2026-11-24T02:09:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_600).await.unwrap();
    store
        .recover_unknown(u64::MAX, "2026-11-24T02:10:00Z".into())
        .await
        .unwrap();
    let blocked = store
        .resolve_unknown(other.id, false, "2026-11-24T02:11:00Z".into())
        .await
        .unwrap();
    assert_eq!(blocked.status, TaskStatus::Blocked);
}

#[tokio::test]
async fn transition_pauses_resumes_and_cancels_conservatively() {
    let root = tempfile::tempdir().unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store.create(record()).await.unwrap();
    let paused = store
        .transition(task.id, TaskStatus::Paused, "2026-11-24T03:00:00Z".into())
        .await
        .unwrap();
    assert_eq!(paused.status, TaskStatus::Paused);
    // Paused tasks cannot be dispatched.
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    assert!(
        store
            .begin_attempt(&lease, RunId::new(), 1_500, "2026-11-24T03:01:00Z".into())
            .await
            .is_err()
    );
    let resumed = store
        .transition(task.id, TaskStatus::Queued, "2026-11-24T03:02:00Z".into())
        .await
        .unwrap();
    assert_eq!(resumed.status, TaskStatus::Queued);
    store
        .begin_attempt(&lease, RunId::new(), 1_600, "2026-11-24T03:03:00Z".into())
        .await
        .unwrap();
    // Resume is only allowed from Paused.
    assert!(
        store
            .transition(task.id, TaskStatus::Queued, "2026-11-24T03:04:00Z".into())
            .await
            .is_err()
    );
    let cancelled = store
        .transition(
            task.id,
            TaskStatus::Cancelled,
            "2026-11-24T03:05:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);
    // Terminal tasks cannot transition further.
    assert!(
        store
            .transition(task.id, TaskStatus::Paused, "2026-11-24T03:06:00Z".into())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn paused_after_unknown_interruption_cannot_resume() {
    // `G-07`: pause→resume must not launder an unconfirmed interruption into
    // a clean requeue. The operator's only exits are cancel/discard — or, for
    // a task that reached `waiting_unknown` proper, an explicit resolve.
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let task = store.create(task).await.unwrap();
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 1_500, "2026-11-24T03:00:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_600).await.unwrap();
    // The operator pauses the running task; the worker then reports a
    // cancelled run whose outcome was never recorded.
    let paused = store
        .transition(task.id, TaskStatus::Paused, "2026-11-24T03:01:00Z".into())
        .await
        .unwrap();
    assert_eq!(paused.status, TaskStatus::Paused);
    let cancelled_run = TaskRunSummary {
        run_id,
        status: RunStatus::Cancelled,
        stop_reason: Some("operator pause".into()),
        text: None,
        error_code: Some("cancelled".into()),
        persistence_saved: true,
        finished_at: "2026-11-24T03:02:00Z".into(),
    };
    let finished = store
        .finish_attempt(
            &lease,
            &dispatch,
            cancelled_run,
            &metrics(),
            "2026-11-24T03:02:01Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(finished.status, TaskStatus::Paused);
    assert_eq!(
        finished
            .failure
            .as_ref()
            .map(|failure| failure.code.as_str()),
        Some("task_outcome_unknown")
    );
    // Resume is refused: the interrupted attempt's side effects were never
    // confirmed, so requeueing would bypass the resolve gate.
    assert!(
        store
            .transition(task.id, TaskStatus::Queued, "2026-11-24T03:03:00Z".into())
            .await
            .is_err()
    );
    // The way forward is the same explicit resolution an unknown outcome
    // would need anywhere else: `resolve --retry` requeues from the paused
    // lineage, never implicitly.
    let resolved = store
        .resolve_unknown(task.id, true, "2026-11-24T03:03:30Z".into())
        .await
        .unwrap();
    assert_eq!(resolved.status, TaskStatus::Queued);
    assert!(resolved.failure.is_none());

    // The same gate on a second interrupted attempt: cancel stays available
    // as the explicit terminal exit.
    let mut second = record();
    second.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let second = store.create(second).await.unwrap();
    let lease = store
        .acquire_lease(second.id, "worker".into(), 4_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 4_500, "2026-11-24T03:04:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 4_600).await.unwrap();
    store
        .transition(second.id, TaskStatus::Paused, "2026-11-24T03:05:00Z".into())
        .await
        .unwrap();
    let cancelled_run = TaskRunSummary {
        run_id,
        status: RunStatus::Cancelled,
        stop_reason: Some("operator pause".into()),
        text: None,
        error_code: Some("cancelled".into()),
        persistence_saved: true,
        finished_at: "2026-11-24T03:06:00Z".into(),
    };
    store
        .finish_attempt(
            &lease,
            &dispatch,
            cancelled_run,
            &metrics(),
            "2026-11-24T03:06:01Z".into(),
        )
        .await
        .unwrap();
    assert!(
        store
            .transition(second.id, TaskStatus::Queued, "2026-11-24T03:07:00Z".into())
            .await
            .is_err()
    );
    let cancelled = store
        .transition(
            second.id,
            TaskStatus::Cancelled,
            "2026-11-24T03:08:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);
}

#[tokio::test]
async fn blocked_after_unknown_then_paused_cannot_resume() {
    // `G-07` second leg: waiting_unknown → resolve (no retry) → Blocked →
    // Paused → Queued must not reassemble a requeue path for unknown lineage.
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let task = store.create(task).await.unwrap();
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(5_000))
        .await
        .unwrap();
    let dispatch = store
        .begin_attempt(&lease, RunId::new(), 1_500, "2026-11-24T04:00:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_600).await.unwrap();
    store
        .recover_unknown(u64::MAX, "2026-11-24T04:05:00Z".into())
        .await
        .unwrap();
    let blocked = store
        .resolve_unknown(task.id, false, "2026-11-24T04:06:00Z".into())
        .await
        .unwrap();
    assert_eq!(blocked.status, TaskStatus::Blocked);
    let paused = store
        .transition(task.id, TaskStatus::Paused, "2026-11-24T04:07:00Z".into())
        .await
        .unwrap();
    assert_eq!(paused.status, TaskStatus::Paused);
    assert!(
        store
            .transition(task.id, TaskStatus::Queued, "2026-11-24T04:08:00Z".into())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn cleanly_paused_task_still_resumes() {
    // A queued (never-started) task paused and resumed keeps working: no
    // attempt ever ran, so there is no unknown lineage to honor.
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let task = store.create(task).await.unwrap();
    store
        .transition(task.id, TaskStatus::Paused, "2026-11-24T05:00:00Z".into())
        .await
        .unwrap();
    let resumed = store
        .transition(task.id, TaskStatus::Queued, "2026-11-24T05:01:00Z".into())
        .await
        .unwrap();
    assert_eq!(resumed.status, TaskStatus::Queued);
    assert!(resumed.failure.is_none());
}

#[tokio::test]
async fn restart_preserves_state_and_marks_in_flight_unknown() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let data_dir = root.path().join("data");
    let workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let (task_id, run_id) = {
        let store = TaskStore::open(&data_dir, vec![]).unwrap();
        let mut queued = record();
        queued.workspace = workspace.clone();
        let _queued = store.create(queued).await.unwrap();
        let mut running = record();
        running.workspace = workspace.clone();
        let running = store.create(running).await.unwrap();
        let lease = store
            .acquire_lease(running.id, "worker".into(), 1_000, Some(60_000))
            .await
            .unwrap();
        let run_id = RunId::new();
        let dispatch = store
            .begin_attempt(&lease, run_id, 2_000, "2026-11-24T04:00:00Z".into())
            .await
            .unwrap();
        store.mark_running(&dispatch, &lease, 3_000).await.unwrap();
        (running.id, run_id)
    };
    // Reopen the store: queued tasks stay queued and the in-flight attempt is
    // recovered as unknown rather than replayed.
    let store = TaskStore::open(&data_dir, vec![]).unwrap();
    let tasks = store.list().await.unwrap();
    assert_eq!(tasks.len(), 2);
    let recovered = store
        .recover_unknown(u64::MAX, "2026-11-24T04:05:00Z".into())
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].id, task_id);
    assert_eq!(recovered[0].status, TaskStatus::WaitingUnknown);
    assert_eq!(recovered[0].last_run_id, Some(run_id));
    let reloaded = store.load(task_id).await.unwrap();
    assert_eq!(reloaded.status, TaskStatus::WaitingUnknown);
}

#[test]
fn task_records_enforce_schema_and_terminal_invariants() {
    let task = record();
    assert_eq!(task.status, TaskStatus::Queued);

    let mut invalid = task.clone();
    invalid.input = "   ".into();
    assert!(invalid.validate().is_err());
    let mut invalid = task.clone();
    invalid.workspace = PathBuf::from("relative/path");
    assert!(invalid.validate().is_err());
    let mut invalid = task.clone();
    invalid.status = TaskStatus::Running;
    assert!(invalid.validate().is_err());
    let mut invalid = task.clone();
    invalid.status = TaskStatus::Completed;
    invalid.failure = Some(ErrorInfo {
        code: "x".into(),
        message: "y".into(),
    });
    assert!(invalid.validate().is_err());
    let mut invalid = task.clone();
    invalid.last_result = Some(summary(RunId::new(), "2026-11-24T05:00:00Z"));
    assert!(invalid.validate().is_err());
}

fn remote_result(run_id: RunId, worker_id: &str) -> crate::remote::RemoteTaskResult {
    crate::remote::RemoteTaskResult {
        schema_version: crate::remote::REMOTE_PROTOCOL_SCHEMA_VERSION,
        worker_id: worker_id.into(),
        run_id,
        summary: Some("remote task completed".into()),
        changed_files: vec![crate::remote::RemoteFileChange {
            path: "out.txt".into(),
            kind: crate::remote::RemoteChangeKind::Added,
            base_sha256: None,
            new_sha256: Some("a".repeat(64)),
            bytes: 3,
            executable: false,
        }],
        received_at: "2026-11-24T06:00:00Z".into(),
    }
}

#[tokio::test]
async fn assign_worker_binds_only_queued_tasks() {
    let root = tempfile::tempdir().unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store.create(record()).await.unwrap();
    let assigned = store
        .assign_worker(
            task.id,
            Some("worker-1".into()),
            "2026-11-24T06:00:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(assigned.remote_worker.as_deref(), Some("worker-1"));
    assert_eq!(assigned.revision, 1);
    let reloaded = store.load(task.id).await.unwrap();
    assert_eq!(reloaded.remote_worker.as_deref(), Some("worker-1"));
    // Invalid identifiers are refused before any write.
    assert!(
        store
            .assign_worker(
                task.id,
                Some("bad id".into()),
                "2026-11-24T06:01:00Z".into()
            )
            .await
            .is_err()
    );
    // A running task cannot be redirected mid-flight.
    let lease = store
        .acquire_lease(task.id, "remote:worker-1".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let _dispatch = store
        .begin_attempt(&lease, RunId::new(), 1_000, "2026-11-24T06:02:00Z".into())
        .await
        .unwrap();
    assert!(
        store
            .assign_worker(task.id, None, "2026-11-24T06:03:00Z".into())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn remote_finish_stores_the_unverified_result() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let task = store.create(task).await.unwrap();
    let task = store
        .assign_worker(
            task.id,
            Some("worker-1".into()),
            "2026-11-24T06:00:00Z".into(),
        )
        .await
        .unwrap();
    let lease = store
        .acquire_lease(task.id, "remote:worker-1".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 1_000, "2026-11-24T06:01:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_001).await.unwrap();
    let stored = store
        .finish_remote_attempt(
            &lease,
            &dispatch,
            summary(run_id, "2026-11-24T06:02:00Z"),
            &RunMetrics::default(),
            remote_result(run_id, "worker-1"),
            "2026-11-24T06:02:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(stored.status, TaskStatus::Completed);
    let remote = stored.remote_result.as_ref().expect("remote result");
    assert_eq!(remote.worker_id, "worker-1");
    assert_eq!(remote.changed_files.len(), 1);
    assert_eq!(stored.last_result.as_ref().unwrap().run_id, run_id);
    // A result from a different worker can never be attached to this task.
    let mut other = record();
    other.workspace = task.workspace.clone();
    let other = store.create(other).await.unwrap();
    let other = store
        .assign_worker(
            other.id,
            Some("worker-2".into()),
            "2026-11-24T06:03:00Z".into(),
        )
        .await
        .unwrap();
    let lease = store
        .acquire_lease(other.id, "remote:worker-2".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 1_000, "2026-11-24T06:04:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_001).await.unwrap();
    assert!(
        store
            .finish_remote_attempt(
                &lease,
                &dispatch,
                summary(run_id, "2026-11-24T06:05:00Z"),
                &RunMetrics::default(),
                remote_result(run_id, "worker-1"),
                "2026-11-24T06:05:00Z".into(),
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn unstarted_remote_dispatch_returns_to_the_queue() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let task = store.create(task).await.unwrap();
    let task = store
        .assign_worker(
            task.id,
            Some("worker-1".into()),
            "2026-11-24T06:00:00Z".into(),
        )
        .await
        .unwrap();
    let lease = store
        .acquire_lease(task.id, "remote:worker-1".into(), 1_000, Some(5_000))
        .await
        .unwrap();
    let _dispatch = store
        .begin_attempt(&lease, RunId::new(), 1_000, "2026-11-24T06:01:00Z".into())
        .await
        .unwrap();
    // The claimant never confirmed the start, so the expired intent is
    // requeued instead of waiting for a manual resolution.
    let recovered = store
        .recover_unknown(u64::MAX, "2026-11-24T06:02:00Z".into())
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].status, TaskStatus::Queued);
    assert!(recovered[0].failure.is_none());
    assert!(recovered[0].last_run_id.is_none());
    assert!(recovered[0].remote_result.is_none());
    // It is dispatchable again; the attempt counter advanced.
    let lease = store
        .acquire_lease(task.id, "remote:worker-1".into(), 7_000, Some(5_000))
        .await
        .unwrap();
    let retry = store
        .begin_attempt(&lease, RunId::new(), 7_000, "2026-11-24T06:03:00Z".into())
        .await
        .unwrap();
    assert_eq!(retry.attempt, 2);
}

#[tokio::test]
async fn started_remote_dispatch_never_requeues_automatically() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut task = record();
    task.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let task = store.create(task).await.unwrap();
    let task = store
        .assign_worker(
            task.id,
            Some("worker-1".into()),
            "2026-11-24T06:00:00Z".into(),
        )
        .await
        .unwrap();
    let lease = store
        .acquire_lease(task.id, "remote:worker-1".into(), 1_000, Some(5_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 1_000, "2026-11-24T06:01:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_100).await.unwrap();
    let recovered = store
        .recover_unknown(u64::MAX, "2026-11-24T06:02:00Z".into())
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].status, TaskStatus::WaitingUnknown);
    assert_eq!(recovered[0].last_run_id, Some(run_id));
    // Only an explicit retry resolution can requeue it.
    assert!(
        store
            .begin_attempt(
                &lease,
                RunId::new(),
                u64::MAX,
                "2026-11-24T06:03:00Z".into()
            )
            .await
            .is_err()
    );
    let resolved = store
        .resolve_unknown(task.id, true, "2026-11-24T06:04:00Z".into())
        .await
        .unwrap();
    assert_eq!(resolved.status, TaskStatus::Queued);
}

#[tokio::test]
async fn live_task_count_and_orphan_cancel_follow_session_binding() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let workspace = fs::canonicalize(root.path().join("workspace")).unwrap();

    let mut task = record();
    task.workspace = workspace.clone();
    let session_id = task.session_id;
    let task = store.create(task).await.unwrap();

    // A queued task counts as live for its session.
    assert_eq!(
        store
            .count_live_tasks_for_session(session_id)
            .await
            .unwrap(),
        1
    );
    // An unrelated session has none.
    assert_eq!(
        store
            .count_live_tasks_for_session(SessionId::new())
            .await
            .unwrap(),
        0
    );

    // Cancelling orphans marks the row terminal with an explicit failure and
    // the row can never be dispatched or resolved again.
    let cancelled = store
        .cancel_orphaned_for_session(session_id, "2026-11-29T00:00:00Z".into())
        .await
        .unwrap();
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0].status, TaskStatus::Cancelled);
    assert_eq!(
        cancelled[0].failure.as_ref().map(|f| f.code.as_str()),
        Some("task_session_deleted")
    );
    assert_eq!(
        store
            .count_live_tasks_for_session(session_id)
            .await
            .unwrap(),
        0
    );

    // A second pass is a no-op: terminal rows are not rewritten again.
    let revision = cancelled[0].revision;
    let again = store
        .cancel_orphaned_for_session(session_id, "2026-11-29T00:01:00Z".into())
        .await
        .unwrap();
    assert!(again.is_empty());
    assert_eq!(store.load(task.id).await.unwrap().revision, revision);
}

#[tokio::test]
async fn orphan_cancel_covers_waiting_unknown_and_skips_terminal_rows() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let workspace = fs::canonicalize(root.path().join("workspace")).unwrap();

    let mut task = record();
    task.workspace = workspace.clone();
    let session_id = task.session_id;
    let task = store.create(task).await.unwrap();

    // Drive the task into waiting_unknown: lease + intent, lease expiry,
    // recovery pass.
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(2_000))
        .await
        .unwrap();
    store
        .begin_attempt(&lease, RunId::new(), 1_000, "2026-11-24T06:01:00Z".into())
        .await
        .unwrap();
    let recovered = store
        .recover_unknown(u64::MAX, "2026-11-24T06:02:00Z".into())
        .await
        .unwrap();
    assert_eq!(recovered[0].status, TaskStatus::WaitingUnknown);

    // waiting_unknown counts as live — the session must not be deleted out
    // from under an unresolved task.
    assert_eq!(
        store
            .count_live_tasks_for_session(session_id)
            .await
            .unwrap(),
        1
    );

    // The orphan cancel resolves it to terminal cancelled even though the
    // resolution path would otherwise need the session context.
    let cancelled = store
        .cancel_orphaned_for_session(session_id, "2026-11-29T00:00:00Z".into())
        .await
        .unwrap();
    assert_eq!(cancelled.len(), 1);
    assert_eq!(cancelled[0].status, TaskStatus::Cancelled);

    // A completed task in the same session is untouched by the scan.
    let mut done = record();
    done.workspace = workspace;
    let mut done = done;
    done.session_id = session_id;
    let done = store.create(done).await.unwrap();
    let lease = store
        .acquire_lease(done.id, "worker".into(), 5_000, Some(5_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 5_000, "2026-11-24T06:03:00Z".into())
        .await
        .unwrap();
    store
        .finish_attempt(
            &lease,
            &dispatch,
            summary(run_id, "2026-11-24T06:04:00Z"),
            &metrics(),
            "2026-11-24T06:04:00Z".into(),
        )
        .await
        .unwrap();
    let leftover = store
        .cancel_orphaned_for_session(session_id, "2026-11-29T00:02:00Z".into())
        .await
        .unwrap();
    assert!(leftover.is_empty());
    assert_eq!(
        store.load(done.id).await.unwrap().status,
        TaskStatus::Completed
    );
}

#[tokio::test]
async fn lease_ttl_is_persisted_and_honored_by_renewal() {
    let root = tempfile::tempdir().unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store.create(record()).await.unwrap();
    // Acquire with a custom 10-minute TTL (the remote worker claim path).
    let lease = store
        .acquire_lease(task.id, "remote:worker-1".into(), 1_000, Some(600_000))
        .await
        .unwrap();
    assert_eq!(lease.ttl_ms, 600_000);
    assert_eq!(lease.expires_at_ms, 601_000);
    // Drop the in-memory copy: the TTL must survive through the stored row.
    let mut reloaded = store.lease(task.id).await.unwrap().unwrap();
    assert_eq!(reloaded.ttl_ms, 600_000);
    // A renewal without an explicit TTL must honor the negotiated 10 minutes,
    // not silently fall back to the 60-second store default (SR-04).
    store.renew_lease(&mut reloaded, 2_000, None).await.unwrap();
    assert_eq!(reloaded.expires_at_ms, 602_000);
    // An explicit TTL still wins over the stored one.
    store
        .renew_lease(&mut reloaded, 3_000, Some(5_000))
        .await
        .unwrap();
    assert_eq!(reloaded.expires_at_ms, 8_000);
}

#[tokio::test]
async fn schema_v1_databases_migrate_and_keep_default_ttl_behavior() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    // Build a v1 database by hand: the original three-table layout without
    // the ttl column.
    {
        let store_dir = data.join("tasks");
        fs::create_dir_all(&store_dir).unwrap();
        let path = store_dir.join("tasks.sqlite3");
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE tasks (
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
                    expires_at_ms INTEGER NOT NULL
                );
                CREATE TABLE task_dispatches (
                    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                    attempt INTEGER NOT NULL,
                    run_id TEXT NOT NULL,
                    state TEXT NOT NULL,
                    PRIMARY KEY(task_id, attempt)
                );
                CREATE INDEX task_dispatches_state ON task_dispatches(state);",
            )
            .unwrap();
        connection
            .pragma_update(None, "application_id", 0x5354_5131i64)
            .unwrap();
        connection
            .pragma_update(None, "user_version", 1i64)
            .unwrap();
    }
    let store = TaskStore::open(&data, vec![]).unwrap();
    let version: i64 = {
        let connection = rusqlite::Connection::open(store.path()).unwrap();
        connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap()
    };
    assert_eq!(version, 2);
    // Rows written through the v2 schema carry their negotiated TTL.
    let task = store.create(record()).await.unwrap();
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(30_000))
        .await
        .unwrap();
    assert_eq!(lease.ttl_ms, 30_000);
    let reloaded = store.lease(task.id).await.unwrap().unwrap();
    assert_eq!(reloaded.ttl_ms, 30_000);
}

#[tokio::test]
async fn dispatch_failure_counter_blocks_after_bounded_attempts() {
    let root = tempfile::tempdir().unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store.create(record()).await.unwrap();
    for expected in 1..super::MAX_REMOTE_DISPATCH_FAILURES {
        let updated = store
            .record_dispatch_failure(
                task.id,
                "remote_sync_limit",
                "workspace exceeds the sync bound",
                "2026-11-29T00:00:00Z".into(),
            )
            .await
            .unwrap();
        assert_eq!(updated.remote_dispatch_failures, expected);
        assert_eq!(updated.status, TaskStatus::Queued);
    }
    let blocked = store
        .record_dispatch_failure(
            task.id,
            "remote_sync_limit",
            "workspace exceeds the sync bound",
            "2026-11-29T00:01:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(blocked.status, TaskStatus::Blocked);
    let failure = blocked.failure.expect("blocked task carries its failure");
    assert_eq!(failure.code, "remote_sync_limit");
    assert!(failure.message.contains("3 times"));
}

#[tokio::test]
async fn successful_attempt_start_resets_dispatch_failure_counter() {
    let root = tempfile::tempdir().unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store.create(record()).await.unwrap();
    store
        .record_dispatch_failure(
            task.id,
            "remote_sync_limit",
            "transient scan error",
            "2026-11-29T00:00:00Z".into(),
        )
        .await
        .unwrap();
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    store
        .begin_attempt(&lease, RunId::new(), 1_000, "2026-11-29T00:01:00Z".into())
        .await
        .unwrap();
    let reloaded = store.load(task.id).await.unwrap();
    assert_eq!(reloaded.remote_dispatch_failures, 0);
}

#[tokio::test]
async fn current_dispatch_returns_the_latest_attempt() {
    let root = tempfile::tempdir().unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store.create(record()).await.unwrap();
    assert_eq!(store.current_dispatch(task.id).await.unwrap(), None);
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 1_000, "2026-11-29T00:01:00Z".into())
        .await
        .unwrap();
    assert_eq!(dispatch.attempt, 1);
    assert_eq!(
        store.current_dispatch(task.id).await.unwrap(),
        Some((1, run_id, DispatchState::Intent))
    );
}

#[tokio::test]
async fn finish_subagent_attempt_preserves_a_concurrent_operator_discard() {
    // `G-13`: the worker finishes with the job snapshot it took when the
    // attempt started. An operator discard that landed in between must survive
    // that late finish — the attempt payload may only carry attempt outputs.
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let store = TaskStore::open(&root.path().join("data"), vec![]).unwrap();
    let task = store
        .create(subagent_record(workspace.clone()))
        .await
        .unwrap();
    let lease = store
        .acquire_lease(task.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_attempt(&lease, run_id, 1_500, "2026-11-24T03:00:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_600).await.unwrap();
    let attempt_snapshot = task.subagent.clone().unwrap();

    // Operator discards the workspace while the worker is still running.
    let mut operator = store.load(task.id).await.unwrap();
    {
        let job = operator.subagent.as_mut().unwrap();
        job.discarded = true;
        job.merged = true;
        job.merge_receipts
            .push(crate::subagent::SubagentMergeReceipt {
                path: "kept.txt".into(),
                operation: "created".into(),
                pre_parent_sha256: None,
                post_parent_sha256: Some("c".repeat(64)),
            });
    }
    operator.updated_at = "2026-11-24T03:00:30Z".into();
    let revision = operator.revision;
    store.save(operator, revision).await.unwrap();

    let mut finished = attempt_snapshot;
    finished.summary = Some("child completed anyway".into());
    finished.execution_requests = 3;
    finished.tool_calls = 5;
    let task = store
        .finish_subagent_attempt(
            &lease,
            &dispatch,
            summary(run_id, "2026-11-24T03:01:00Z"),
            &metrics(),
            finished,
            "2026-11-24T03:01:00Z".into(),
        )
        .await
        .unwrap();
    let stored = task.subagent.as_ref().unwrap();
    assert!(stored.discarded, "operator discard must not be rolled back");
    assert!(stored.merged);
    assert_eq!(stored.merge_receipts.len(), 1);
    // Attempt outputs still land.
    assert_eq!(stored.summary.as_deref(), Some("child completed anyway"));
    assert_eq!(stored.execution_requests, 3);
    assert_eq!(stored.tool_calls, 5);
}
