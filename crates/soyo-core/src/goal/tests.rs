use super::*;
use crate::{
    contract::{PermissionMode, RunResult, RunStatus, SCHEMA_VERSION, Usage},
    metrics::RunMetrics,
};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

fn record() -> GoalRecord {
    GoalRecord::new(GoalSeed {
        session_id: SessionId::new(),
        objective: "Deliver a verified API".into(),
        workspace: PathBuf::from("/workspace"),
        profile: "fixture".into(),
        mode: WorkMode::Build,
        permissions: PermissionMode::Auto,
        budget: GoalBudget::default(),
        now: "2026-11-12T00:00:00Z".into(),
    })
    .unwrap()
}

fn plan(first: StepId, second: StepId) -> GoalPlan {
    GoalPlan {
        acceptance: vec![
            AcceptanceCriterion {
                id: "api".into(),
                text: "API tests pass".into(),
                verification: VerificationSpec::Manual,
            },
            AcceptanceCriterion {
                id: "docs".into(),
                text: "Documentation exists".into(),
                verification: VerificationSpec::FileExists {
                    path: PathBuf::from("README.md"),
                },
            },
        ],
        steps: vec![
            PlannedStep {
                id: first,
                title: "Implement API".into(),
                instruction: "Implement and test the API".into(),
                depends_on: vec![],
                verifier: None,
                delegate: None,
            },
            PlannedStep {
                id: second,
                title: "Document API".into(),
                instruction: "Document the API".into(),
                depends_on: vec![first],
                verifier: None,
                delegate: None,
            },
        ],
    }
}

fn single_manual_goal() -> (GoalRecord, StepId) {
    let mut goal = record();
    let step = StepId::new();
    goal.apply_plan(
        GoalPlan {
            acceptance: vec![AcceptanceCriterion {
                id: "criterion-1".into(),
                text: "The work is verified".into(),
                verification: VerificationSpec::Manual,
            }],
            steps: vec![PlannedStep {
                id: step,
                title: "Step".into(),
                instruction: "Perform bounded work".into(),
                depends_on: vec![],
                verifier: None,
                delegate: None,
            }],
        },
        "2026-11-12T04:00:00Z".into(),
    )
    .unwrap();
    goal.confirm_plan("2026-11-12T04:01:00Z".into()).unwrap();
    (goal, step)
}

fn summary(run_id: RunId, now: &str) -> GoalRunSummary {
    GoalRunSummary {
        run_id,
        status: RunStatus::Completed,
        stop_reason: None,
        text: Some("step completed".into()),
        error_code: None,
        usage: Some(Usage {
            input_tokens: Some(100),
            output_tokens: Some(20),
            cached_input_tokens: None,
            estimated: false,
        }),
        artifacts: vec![],
        persistence_saved: true,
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
        execution_usage: None,
        review_usage: None,
        compaction_usage: None,
        execution_cost: None,
        review_cost: None,
        compaction_cost: None,
        ..RunMetrics::default()
    }
}

fn failed_summary(run_id: RunId, now: &str, error_code: &str, saved: bool) -> GoalRunSummary {
    GoalRunSummary {
        run_id,
        status: RunStatus::Failed,
        stop_reason: Some("model_failure".into()),
        text: None,
        error_code: Some(error_code.into()),
        usage: None,
        artifacts: vec![],
        persistence_saved: saved,
        finished_at: now.into(),
    }
}

#[test]
fn plans_require_acyclic_dependencies_and_confirmation() {
    let mut goal = record();
    let first = StepId::new();
    let second = StepId::new();
    goal.apply_plan(plan(first, second), "2026-11-12T00:01:00Z".into())
        .unwrap();
    assert_eq!(goal.status, GoalStatus::Waiting);
    assert_eq!(goal.wait_reason, Some(GoalWaitReason::PlanConfirmation));
    goal.confirm_plan("2026-11-12T00:02:00Z".into()).unwrap();
    assert_eq!(goal.status, GoalStatus::Ready);
    assert_eq!(goal.next_pending_step().unwrap().id, first);

    let mut cyclic = record();
    let mut invalid = plan(first, second);
    invalid.steps[0].depends_on = vec![second];
    assert!(
        cyclic
            .apply_plan(invalid, "2026-11-12T00:01:00Z".into())
            .is_err()
    );
    let parsed = GoalPlan::parse(&format!(
        "```json\n{}\n```",
        serde_json::to_string(&plan(first, second)).unwrap()
    ))
    .unwrap();
    assert_eq!(parsed.steps.len(), 2);
    assert!(GoalPlan::parse(r#"{"acceptance":[],"steps":[],"unknown":true}"#).is_err());
}

#[test]
fn file_evidence_is_bounded_relative_and_never_follows_links() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(root.path().join("result.txt"), b"hello").unwrap();
    fs::write(outside.path().join("secret.txt"), b"secret").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("linked")).unwrap();
    let digest = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    let evidence = verify_file_criterion(
        root.path(),
        &AcceptanceCriterion {
            id: "criterion-1".into(),
            text: "Result digest".into(),
            verification: VerificationSpec::FileSha256 {
                path: "result.txt".into(),
                sha256: digest.into(),
            },
        },
        "2026-11-12T00:00:00Z".into(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(evidence.kind, EvidenceKind::FileDigest);
    assert_eq!(evidence.sha256.as_deref(), Some(digest));
    assert!(
        verify_file_criterion(
            root.path(),
            &AcceptanceCriterion {
                id: "criterion-2".into(),
                text: "Outside file".into(),
                verification: VerificationSpec::FileExists {
                    path: "linked/secret.txt".into(),
                },
            },
            "2026-11-12T00:00:00Z".into(),
        )
        .is_err()
    );
    assert!(
        verify_file_criterion(
            root.path(),
            &AcceptanceCriterion {
                id: "criterion-3".into(),
                text: "Wrong digest".into(),
                verification: VerificationSpec::FileSha256 {
                    path: "result.txt".into(),
                    sha256: "0".repeat(64),
                },
            },
            "2026-11-12T00:00:00Z".into(),
        )
        .is_err()
    );
}

#[tokio::test]
async fn store_keeps_private_revisioned_goals_and_exclusive_leases() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut goal = record();
    goal.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let first = StepId::new();
    let second = StepId::new();
    goal.apply_plan(plan(first, second), "2026-11-12T00:01:00Z".into())
        .unwrap();
    goal.confirm_plan("2026-11-12T00:02:00Z".into()).unwrap();
    let mut goal = store.create(goal).await.unwrap();
    let loaded = store.load(goal.id).await.unwrap();
    assert_eq!(loaded, goal);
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
        .acquire_lease(goal.id, owner.clone(), 1_000, Some(10_000))
        .await
        .unwrap();
    assert!(
        store
            .acquire_lease(goal.id, "worker-b".into(), 2_000, Some(10_000))
            .await
            .is_err()
    );

    goal.objective = "Updated objective".into();
    goal.updated_at = "2026-11-12T00:03:00Z".into();
    let stale = goal.revision;
    goal = store.save(goal, stale).await.unwrap();
    assert_eq!(goal.revision, stale + 1);
    let mut conflicting = goal.clone();
    conflicting.updated_at = "2026-11-12T00:04:00Z".into();
    assert!(store.save(conflicting, stale).await.is_err());
}

#[tokio::test]
async fn goal_worker_lease_excludes_another_goal_in_the_same_workspace() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let mut goals = Vec::new();
    for index in 0..2 {
        let mut goal = record();
        goal.workspace = workspace.clone();
        goal.objective = format!("Goal {index}");
        let first = StepId::new();
        goal.apply_plan(
            GoalPlan {
                acceptance: vec![AcceptanceCriterion {
                    id: "criterion-1".into(),
                    text: "Verified".into(),
                    verification: VerificationSpec::Manual,
                }],
                steps: vec![PlannedStep {
                    id: first,
                    title: "Step".into(),
                    instruction: "Do work".into(),
                    depends_on: vec![],
                    verifier: None,
                    delegate: None,
                }],
            },
            format!("2026-11-12T03:0{index}:00Z"),
        )
        .unwrap();
        goal.confirm_plan(format!("2026-11-12T03:1{index}:00Z"))
            .unwrap();
        goals.push(store.create(goal).await.unwrap());
    }
    let lease = store
        .acquire_lease(goals[0].id, "worker-a".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let error = store
        .acquire_lease(goals[1].id, "worker-b".into(), 1_000, Some(60_000))
        .await
        .unwrap_err();
    assert_eq!(error.0.code, "goal_workspace_busy");
    store.release_lease(&lease).await.unwrap();
    store
        .acquire_lease(goals[1].id, "worker-b".into(), 1_001, Some(60_000))
        .await
        .unwrap();
}

#[tokio::test]
async fn goal_store_rejects_configured_credentials_without_publishing() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store =
        GoalStore::open(&root.path().join("data"), vec!["goal-secret-token".into()]).unwrap();
    let mut goal = record();
    goal.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    goal.objective = "Use goal-secret-token without persisting it".into();
    let error = store.create(goal).await.unwrap_err();
    assert_eq!(error.0.code, "storage_sensitive_data");
    assert!(store.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn dispatch_intent_usage_and_unknown_recovery_never_replay_a_run() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut goal = record();
    goal.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let first = StepId::new();
    let second = StepId::new();
    goal.apply_plan(plan(first, second), "2026-11-12T00:01:00Z".into())
        .unwrap();
    goal.confirm_plan("2026-11-12T00:02:00Z".into()).unwrap();
    let goal = store.create(goal).await.unwrap();
    let lease = store
        .acquire_lease(goal.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let run_id = RunId::new();
    let dispatch = store
        .begin_dispatch(&lease, run_id, 2_000, "2026-11-12T00:03:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 3_000).await.unwrap();
    assert!(
        store
            .recover_unknown("2026-11-12T00:04:00Z".into(), 4_000)
            .await
            .unwrap()
            .is_empty()
    );
    let recovered = store
        .recover_unknown("2026-11-12T00:04:00Z".into(), u64::MAX)
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].status, GoalStatus::Waiting);
    assert!(matches!(
        recovered[0].wait_reason,
        Some(GoalWaitReason::UnknownSideEffect { step_id }) if step_id == first
    ));
    assert!(
        store
            .begin_dispatch(&lease, RunId::new(), 4_000, "2026-11-12T00:05:00Z".into())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn successful_run_records_usage_and_goal_completion_needs_every_criterion() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut goal = record();
    goal.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let first = StepId::new();
    let second = StepId::new();
    goal.apply_plan(plan(first, second), "2026-11-12T00:01:00Z".into())
        .unwrap();
    goal.confirm_plan("2026-11-12T00:02:00Z".into()).unwrap();
    let mut goal = store.create(goal).await.unwrap();
    let lease = store
        .acquire_lease(goal.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    for (index, step) in [first, second].into_iter().enumerate() {
        let dispatch = store
            .begin_dispatch(
                &lease,
                RunId::new(),
                u64::try_from(index).unwrap() * 10 + 2_000,
                format!("2026-11-12T00:0{}:00Z", index + 3),
            )
            .await
            .unwrap();
        assert_eq!(dispatch.step_id, step);
        store.mark_running(&dispatch, &lease, 3_000).await.unwrap();
        goal = store
            .finish_dispatch(
                &lease,
                &dispatch,
                summary(
                    dispatch.run_id,
                    &format!("2026-11-12T00:0{}:30Z", index + 3),
                ),
                &metrics(),
                format!("2026-11-12T00:0{}:31Z", index + 3),
            )
            .await
            .unwrap();
    }
    assert_eq!(goal.status, GoalStatus::Waiting);
    assert_eq!(goal.wait_reason, Some(GoalWaitReason::Verification));
    assert_eq!(goal.usage.runs, 2);
    assert_eq!(goal.usage.model_requests, 6);
    assert_eq!(goal.usage.tool_calls, 6);
    assert_eq!(goal.usage.input_tokens, 200);
    assert_eq!(goal.usage.output_tokens, 40);

    goal = store
        .record_evidence(
            goal.id,
            GoalEvidence {
                id: EvidenceId::new(),
                criterion_id: "api".into(),
                step_id: Some(first),
                run_id: None,
                kind: EvidenceKind::Manual,
                summary: "Acceptance test output was reviewed".into(),
                path: None,
                sha256: None,
                observed_at: "2026-11-12T00:06:00Z".into(),
            },
            "2026-11-12T00:06:01Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(goal.status, GoalStatus::Waiting);
    goal = store
        .record_evidence(
            goal.id,
            GoalEvidence {
                id: EvidenceId::new(),
                criterion_id: "docs".into(),
                step_id: Some(second),
                run_id: None,
                kind: EvidenceKind::FileExists,
                summary: "README.md exists".into(),
                path: Some("README.md".into()),
                sha256: None,
                observed_at: "2026-11-12T00:07:00Z".into(),
            },
            "2026-11-12T00:07:01Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(goal.status, GoalStatus::Completed);
}

#[tokio::test]
async fn failed_known_work_is_replanned_once_but_unknown_side_effects_wait() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    for (index, (code, saved, expected_status)) in [
        ("model_failure", true, GoalStatus::Ready),
        ("tool_outcome_unknown", true, GoalStatus::Waiting),
        ("model_failure", false, GoalStatus::Waiting),
    ]
    .into_iter()
    .enumerate()
    {
        let mut goal = record();
        goal.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
        goal.budget.max_replans = 1;
        let first = StepId::new();
        goal.apply_plan(
            GoalPlan {
                acceptance: vec![AcceptanceCriterion {
                    id: "criterion-1".into(),
                    text: "The work is verified".into(),
                    verification: VerificationSpec::Manual,
                }],
                steps: vec![PlannedStep {
                    id: first,
                    title: "Attempt work".into(),
                    instruction: "Perform the work".into(),
                    depends_on: vec![],
                    verifier: None,
                    delegate: None,
                }],
            },
            format!("2026-11-12T01:0{index}:00Z"),
        )
        .unwrap();
        goal.confirm_plan(format!("2026-11-12T01:1{index}:00Z"))
            .unwrap();
        let goal = store.create(goal).await.unwrap();
        let lease = store
            .acquire_lease(goal.id, format!("worker-{index}"), 2_000, Some(60_000))
            .await
            .unwrap();
        let dispatch = store
            .begin_dispatch(
                &lease,
                RunId::new(),
                2_000,
                format!("2026-11-12T01:2{index}:00Z"),
            )
            .await
            .unwrap();
        store.mark_running(&dispatch, &lease, 2_001).await.unwrap();
        let failed = store
            .finish_dispatch(
                &lease,
                &dispatch,
                failed_summary(
                    dispatch.run_id,
                    &format!("2026-11-12T01:3{index}:00Z"),
                    code,
                    saved,
                ),
                &RunMetrics::default(),
                format!("2026-11-12T01:4{index}:00Z"),
            )
            .await
            .unwrap();
        assert_eq!(failed.status, GoalStatus::Blocked);
        let replanned = store
            .replan_failed_step(failed.id, format!("2026-11-12T01:5{index}:00Z"))
            .await
            .unwrap_or_else(|error| panic!("replan index {index}: {error}"));
        assert_eq!(replanned.status, expected_status);
        if expected_status == GoalStatus::Ready {
            assert_eq!(replanned.usage.replans, 1);
            assert!(
                replanned.steps[0]
                    .instruction
                    .contains("Previous attempt failed")
            );
        } else {
            assert_eq!(replanned.usage.replans, 0);
            assert!(matches!(
                replanned.wait_reason,
                Some(GoalWaitReason::UnknownSideEffect { .. })
            ));
        }
        store.release_lease(&lease).await.unwrap();
    }
}

#[tokio::test]
async fn pause_and_resume_restore_confirmation_instead_of_authorizing_execution() {
    let root = tempfile::tempdir().unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut goal = record();
    goal.apply_plan(
        plan(StepId::new(), StepId::new()),
        "2026-11-12T05:00:00Z".into(),
    )
    .unwrap();
    let goal = store.create(goal).await.unwrap();
    let paused = store
        .transition(
            goal.id,
            GoalStatus::Paused,
            GoalPhase::Executing,
            None,
            "2026-11-12T05:01:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(paused.wait_reason, Some(GoalWaitReason::PlanConfirmation));
    let resumed = store
        .transition(
            goal.id,
            GoalStatus::Ready,
            GoalPhase::Executing,
            None,
            "2026-11-12T05:02:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(resumed.status, GoalStatus::Waiting);
    assert_eq!(resumed.wait_reason, Some(GoalWaitReason::PlanConfirmation));
}

#[tokio::test]
async fn evidence_cannot_complete_ready_cancelled_or_empty_goals() {
    let root = tempfile::tempdir().unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let (goal, step) = single_manual_goal();
    let evidence = GoalEvidence {
        id: EvidenceId::new(),
        criterion_id: "criterion-1".into(),
        step_id: Some(step),
        run_id: None,
        kind: EvidenceKind::Manual,
        summary: "Reviewed".into(),
        path: None,
        sha256: None,
        observed_at: "2026-11-12T05:03:00Z".into(),
    };
    let mut ready = goal.clone();
    assert!(ready.add_evidence(evidence.clone()).is_err());
    let goal = store.create(goal).await.unwrap();
    let cancelled = store
        .transition(
            goal.id,
            GoalStatus::Cancelled,
            GoalPhase::Finished,
            None,
            "2026-11-12T05:04:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(cancelled.status, GoalStatus::Cancelled);
    assert!(
        store
            .record_evidence(goal.id, evidence, "2026-11-12T05:05:00Z".into())
            .await
            .is_err()
    );
    assert_eq!(
        store.load(goal.id).await.unwrap().status,
        GoalStatus::Cancelled
    );
}

#[test]
fn missing_persistence_and_successful_token_usage_fail_closed() {
    let run_id = RunId::new();
    let result = RunResult {
        schema_version: SCHEMA_VERSION,
        session_id: None,
        run_id: Some(run_id),
        status: RunStatus::Failed,
        stop_reason: Some("storage_error".into()),
        text: None,
        error: None,
        usage: None,
        artifacts: vec![],
        persistence: None,
    };
    let summary = GoalRunSummary::from_result(&result, "2026-11-12T05:06:00Z".into()).unwrap();
    assert!(!summary.persistence_saved);

    let (mut goal, _) = single_manual_goal();
    goal.usage.add_usage(None);
    assert!(goal.usage.token_usage_unknown);
    assert!(goal.budget_exhausted());
    let mut failed_run = GoalUsage::default();
    failed_run.add_incomplete_usage(None);
    assert!(!failed_run.token_usage_unknown);

    let mut legacy = serde_json::to_value(GoalUsage::default()).unwrap();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("token_usage_unknown");
    let decoded: GoalUsage = serde_json::from_value(legacy).unwrap();
    assert!(!decoded.token_usage_unknown);
}

#[tokio::test]
async fn dispatch_rejects_every_exhausted_budget_before_starting() {
    let root = tempfile::tempdir().unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let (mut goal, _) = single_manual_goal();
    goal.budget.max_model_requests = 1;
    goal.usage.model_requests = 1;
    let goal = store.create(goal).await.unwrap();
    let lease = store
        .acquire_lease(goal.id, "budget".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let error = store
        .begin_dispatch(&lease, RunId::new(), 1_001, "2026-11-12T05:07:00Z".into())
        .await
        .unwrap_err();
    assert_eq!(error.0.code, "goal_budget");
    assert_eq!(
        store.load(goal.id).await.unwrap().status,
        GoalStatus::LimitReached
    );
}

#[tokio::test]
async fn active_pause_and_cancel_survive_run_completion() {
    let root = tempfile::tempdir().unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    for action in [GoalStatus::Paused, GoalStatus::Cancelled] {
        let (mut goal, _) = single_manual_goal();
        goal.workspace = PathBuf::from(format!("/workspace-{action:?}"));
        let goal = store.create(goal).await.unwrap();
        let lease = store
            .acquire_lease(goal.id, format!("worker-{action:?}"), 1_000, Some(60_000))
            .await
            .unwrap();
        let dispatch = store
            .begin_dispatch(&lease, RunId::new(), 1_001, "2026-11-12T05:08:00Z".into())
            .await
            .unwrap();
        store.mark_running(&dispatch, &lease, 1_002).await.unwrap();
        let requested = store
            .transition(
                goal.id,
                action,
                GoalPhase::Executing,
                None,
                "2026-11-12T05:09:00Z".into(),
            )
            .await
            .unwrap();
        assert_eq!(requested.status, action);
        let finished = store
            .finish_dispatch(
                &lease,
                &dispatch,
                summary(dispatch.run_id, "2026-11-12T05:10:00Z"),
                &metrics(),
                "2026-11-12T05:11:00Z".into(),
            )
            .await
            .unwrap();
        assert_eq!(finished.status, action);
        store.release_lease(&lease).await.unwrap();
        if action == GoalStatus::Paused {
            let resumed = store
                .transition(
                    goal.id,
                    GoalStatus::Ready,
                    GoalPhase::Executing,
                    None,
                    "2026-11-12T05:12:00Z".into(),
                )
                .await
                .unwrap();
            assert_eq!(resumed.status, GoalStatus::Waiting);
            assert_eq!(resumed.wait_reason, Some(GoalWaitReason::Verification));
        }
    }
}

#[test]
fn digest_reading_enforces_the_actual_byte_limit() {
    assert!(bounded_file_digest(std::io::repeat(0)).is_err());
    assert_eq!(
        bounded_file_digest(std::io::Cursor::new(b"hello")).unwrap(),
        "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    );
}

#[test]
fn step_verifier_validates_argv_cwd_limits_and_denies_unknown_fields() {
    let valid = StepVerifier {
        argv: vec!["cargo".into(), "test".into(), "--lib".into()],
        cwd: Some("crates/soyo-core".into()),
        timeout_seconds: 60,
        max_output_bytes: 4096,
    };
    assert!(valid.validate().is_ok());

    for invalid in [
        StepVerifier {
            argv: vec![],
            cwd: None,
            timeout_seconds: 60,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["   ".into()],
            cwd: None,
            timeout_seconds: 60,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["echo".into(), "a\0b".into()],
            cwd: None,
            timeout_seconds: 60,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["echo".into(), "bad\x1b[31m".into()],
            cwd: None,
            timeout_seconds: 60,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["true".into()],
            cwd: Some("../outside".into()),
            timeout_seconds: 60,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["true".into()],
            cwd: Some("/tmp".into()),
            timeout_seconds: 60,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["true".into()],
            cwd: Some(".git/hooks".into()),
            timeout_seconds: 60,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["true".into()],
            cwd: None,
            timeout_seconds: 0,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["true".into()],
            cwd: None,
            timeout_seconds: MAX_VERIFIER_TIMEOUT_SECONDS + 1,
            max_output_bytes: 4096,
        },
        StepVerifier {
            argv: vec!["true".into()],
            cwd: None,
            timeout_seconds: 60,
            max_output_bytes: MIN_VERIFIER_OUTPUT_BYTES - 1,
        },
        StepVerifier {
            argv: vec!["true".into()],
            cwd: None,
            timeout_seconds: 60,
            max_output_bytes: MAX_VERIFIER_OUTPUT_BYTES + 1,
        },
    ] {
        assert!(invalid.validate().is_err());
    }

    assert!(serde_json::from_str::<StepVerifier>(r#"{"argv":["true"],"shell":true}"#).is_err());
}

#[test]
fn goal_invariants_reject_unverified_completion_and_unconfirmed_verifiers() {
    let mut goal = record();
    let step_id = StepId::new();
    let verifier = StepVerifier {
        argv: vec!["/bin/test".into(), "-f".into(), "ready.txt".into()],
        cwd: None,
        timeout_seconds: 30,
        max_output_bytes: 4096,
    };
    goal.apply_plan(
        GoalPlan {
            acceptance: vec![AcceptanceCriterion {
                id: "criterion-1".into(),
                text: "Verified".into(),
                verification: VerificationSpec::Manual,
            }],
            steps: vec![PlannedStep {
                id: step_id,
                title: "Build artifact".into(),
                instruction: "Create ready.txt".into(),
                depends_on: vec![],
                verifier: Some(verifier.clone()),
                delegate: None,
            }],
        },
        "2026-11-19T00:00:00Z".into(),
    )
    .unwrap();
    assert!(!goal.verifiers_confirmed());
    assert_eq!(goal.wait_reason, Some(GoalWaitReason::PlanConfirmation));

    // Unconfirmed verifier cannot enter Ready directly.
    let mut unconfirmed_ready = goal.clone();
    unconfirmed_ready.status = GoalStatus::Ready;
    unconfirmed_ready.wait_reason = None;
    assert_eq!(
        unconfirmed_ready.validate().unwrap_err().0.code,
        "goal_verifier_unconfirmed"
    );

    goal.confirm_plan("2026-11-19T00:01:00Z".into()).unwrap();
    assert!(goal.verifiers_confirmed());

    // Step with verifier cannot be marked Completed without passing host verification.
    let mut bad_complete = goal.clone();
    bad_complete.steps[0].status = StepStatus::Completed;
    assert_eq!(
        bad_complete.validate().unwrap_err().0.code,
        "goal_not_verified"
    );

    let run_id = RunId::new();
    bad_complete.steps[0].run_id = Some(run_id);
    bad_complete.steps[0].last_verification = Some(StepVerificationResult {
        step_id,
        attempt: 1,
        run_id,
        argv: verifier.argv.clone(),
        cwd: None,
        status: StepVerificationStatus::Failed,
        exit_code: Some(1),
        stdout_excerpt: String::new(),
        stderr_excerpt: "missing ready.txt".into(),
        stdout_truncated: false,
        stderr_truncated: false,
        duration_ms: 12,
        recorded_at: "2026-11-19T00:02:00Z".into(),
        error_code: Some("command_failed".into()),
        error_message: Some("Step verifier exited with code 1".into()),
    });
    assert_eq!(
        bad_complete.validate().unwrap_err().0.code,
        "goal_not_verified"
    );

    // Passing verification satisfies step completion invariant and appears in Markdown report.
    bad_complete.steps[0]
        .last_verification
        .as_mut()
        .unwrap()
        .status = StepVerificationStatus::Passed;
    bad_complete.steps[0]
        .last_verification
        .as_mut()
        .unwrap()
        .exit_code = Some(0);
    assert!(bad_complete.validate().is_ok());
    let md = String::from_utf8(goal_report_markdown(&bad_complete).unwrap()).unwrap();
    assert!(md.contains("/bin/test -f ready.txt"));
    assert!(md.contains("Passed"));

    // Updating verifier via set_step_verifier resets confirmation digest and returns to PlanConfirmation.
    goal.set_step_verifier(
        step_id,
        Some(StepVerifier {
            argv: vec!["/bin/true".into()],
            cwd: None,
            timeout_seconds: 15,
            max_output_bytes: 2048,
        }),
        "2026-11-19T00:03:00Z".into(),
    )
    .unwrap();
    assert!(!goal.verifiers_confirmed());
    assert_eq!(goal.status, GoalStatus::Waiting);
    assert_eq!(goal.wait_reason, Some(GoalWaitReason::PlanConfirmation));
}

#[tokio::test]
async fn sqlite_v1_migrates_to_v3_and_persists_step_verifications() {
    let root = tempfile::tempdir().unwrap();
    let data_dir = root.path().join("data");
    let goals_dir = data_dir.join("goals");
    fs::create_dir_all(&goals_dir).unwrap();
    let db_path = goals_dir.join("goals.sqlite3");

    // Seed a real v1 database and legacy v1 Goal JSON lacking new fields.
    let (legacy_goal, _) = single_manual_goal();
    let mut legacy_value = serde_json::to_value(&legacy_goal).unwrap();
    legacy_value
        .as_object_mut()
        .unwrap()
        .remove("confirmed_verifiers_digest");
    for step in legacy_value["steps"].as_array_mut().unwrap() {
        step.as_object_mut().unwrap().remove("verifier");
        step.as_object_mut().unwrap().remove("last_verification");
    }
    let legacy_raw = serde_json::to_string(&legacy_value).unwrap();
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE goals (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                workspace TEXT NOT NULL,
                profile TEXT NOT NULL,
                status TEXT NOT NULL,
                revision INTEGER NOT NULL,
                record TEXT NOT NULL
            );
            CREATE INDEX goals_status ON goals(status, revision);
            CREATE TABLE leases (
                goal_id TEXT PRIMARY KEY REFERENCES goals(id) ON DELETE CASCADE,
                owner TEXT NOT NULL,
                expires_at_ms INTEGER NOT NULL
            );
            CREATE TABLE workspace_leases (
                workspace TEXT PRIMARY KEY,
                goal_id TEXT NOT NULL,
                owner TEXT NOT NULL,
                expires_at_ms INTEGER NOT NULL
            );
            CREATE TABLE dispatches (
                goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
                step_id TEXT NOT NULL,
                attempt INTEGER NOT NULL,
                run_id TEXT NOT NULL,
                state TEXT NOT NULL,
                PRIMARY KEY(goal_id, step_id, attempt)
            );
            CREATE INDEX dispatches_state ON dispatches(state);
            PRAGMA application_id = 1397182257;
            PRAGMA user_version = 1;
            "#,
        )
        .unwrap();
        conn.execute(
            "INSERT INTO goals(id,session_id,workspace,profile,status,revision,record) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![
                legacy_goal.id.0.to_string(),
                legacy_goal.session_id.0.to_string(),
                legacy_goal.workspace.to_string_lossy().into_owned(),
                legacy_goal.profile,
                "ready",
                i64::try_from(legacy_goal.revision).unwrap(),
                legacy_raw,
            ],
        )
        .unwrap();
    }
    fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600)).unwrap();

    let store = GoalStore::open(&data_dir, vec!["super-secret-token".into()]).unwrap();
    let loaded = store.load(legacy_goal.id).await.unwrap();
    assert_eq!(loaded.id, legacy_goal.id);
    assert!(loaded.verifiers_confirmed());

    // Confirm user_version upgraded through every step to the current schema,
    // the step_verifications table exists, dispatches gained the delegation
    // link column, and both lease tables gained fencing generations.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let ver: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        // v4 is the fencing-generation schema (`G-18`).
        assert_eq!(ver, 4);
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='step_verifications'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(exists, 1);
        let has_subagent_id: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('dispatches') WHERE name='subagent_id'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(has_subagent_id, 1);
    }

    // Create a second Goal with a StepVerifier, lock via confirm_plan, and persist redacted failure + pass.
    let mut goal = record();
    goal.workspace = root.path().join("ws2");
    let step_id = StepId::new();
    goal.apply_plan(
        GoalPlan {
            acceptance: vec![AcceptanceCriterion {
                id: "criterion-1".into(),
                text: "Verified".into(),
                verification: VerificationSpec::Manual,
            }],
            steps: vec![PlannedStep {
                id: step_id,
                title: "Verify step".into(),
                instruction: "Run task".into(),
                depends_on: vec![],
                verifier: Some(StepVerifier {
                    argv: vec!["/bin/true".into()],
                    cwd: None,
                    timeout_seconds: 30,
                    max_output_bytes: 1024,
                }),
                delegate: None,
            }],
        },
        "2026-11-19T00:00:00Z".into(),
    )
    .unwrap();
    let goal = store.create(goal).await.unwrap();
    let updated = store
        .set_step_verifier(
            goal.id,
            step_id,
            Some(StepVerifier {
                argv: vec!["/bin/test".into(), "-f".into(), "ok".into()],
                cwd: None,
                timeout_seconds: 20,
                max_output_bytes: 1024,
            }),
            "2026-11-19T00:01:00Z".into(),
        )
        .await
        .unwrap();
    assert!(!updated.verifiers_confirmed());
    let mut confirmed = updated;
    confirmed
        .confirm_plan("2026-11-19T00:02:00Z".into())
        .unwrap();
    let rev = confirmed.revision;
    let confirmed = store.save(confirmed, rev).await.unwrap();
    assert!(confirmed.verifiers_confirmed());

    let lease = store
        .acquire_lease(confirmed.id, "v2-worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let dispatch = store
        .begin_dispatch(&lease, RunId::new(), 1_001, "2026-11-19T00:03:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_002).await.unwrap();
    let failed_goal = store
        .finish_dispatch_with_verification(
            &lease,
            &dispatch,
            summary(dispatch.run_id, "2026-11-19T00:04:00Z"),
            Some(StepVerificationResult {
                step_id,
                attempt: dispatch.attempt,
                run_id: dispatch.run_id,
                argv: vec!["/bin/test".into(), "-f".into(), "ok".into()],
                cwd: None,
                status: StepVerificationStatus::Failed,
                exit_code: Some(1),
                stdout_excerpt: "leaked super-secret-token here".into(),
                stderr_excerpt: "err super-secret-token".into(),
                stdout_truncated: false,
                stderr_truncated: false,
                duration_ms: 15,
                recorded_at: "2026-11-19T00:04:01Z".into(),
                error_code: Some("command_failed".into()),
                error_message: Some("exited 1".into()),
            }),
            &metrics(),
            "2026-11-19T00:04:02Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(failed_goal.status, GoalStatus::Blocked);
    assert_eq!(failed_goal.wait_reason, Some(GoalWaitReason::ExternalInput));
    assert_eq!(failed_goal.steps[0].status, StepStatus::Failed);
    let logged = failed_goal.steps[0].last_verification.as_ref().unwrap();
    assert!(!logged.stdout_excerpt.contains("super-secret-token"));
    assert!(logged.stdout_excerpt.contains("[REDACTED]"));

    let history = store.step_verifications(confirmed.id).await.unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].status, StepVerificationStatus::Failed);
    assert!(!history[0].stderr_excerpt.contains("super-secret-token"));
}

#[tokio::test]
async fn replan_handles_failed_timed_out_and_denied_step_verifiers_appropriately() {
    let root = tempfile::tempdir().unwrap();
    let data_dir = root.path().join("data");
    let store = GoalStore::open(&data_dir, vec!["super-secret-token".into()]).unwrap();

    // 1. Failed host verifier replans cleanly with bounded redacted excerpt and keeps verifier.
    let mut failed_goal = record();
    failed_goal.workspace = root.path().join("ws-fail");
    failed_goal.budget.max_replans = 2;
    let step_id = StepId::new();
    failed_goal
        .apply_plan(
            GoalPlan {
                acceptance: vec![AcceptanceCriterion {
                    id: "criterion-1".into(),
                    text: "Verified".into(),
                    verification: VerificationSpec::Manual,
                }],
                steps: vec![PlannedStep {
                    id: step_id,
                    title: "Fix tests".into(),
                    instruction: "Implement feature".into(),
                    depends_on: vec![],
                    verifier: Some(StepVerifier {
                        argv: vec!["/bin/test".into(), "-f".into(), "ready.txt".into()],
                        cwd: None,
                        timeout_seconds: 30,
                        max_output_bytes: 1024,
                    }),
                    delegate: None,
                }],
            },
            "2026-11-19T00:00:00Z".into(),
        )
        .unwrap();
    failed_goal
        .confirm_plan("2026-11-19T00:01:00Z".into())
        .unwrap();
    let failed_goal = store.create(failed_goal).await.unwrap();
    let lease = store
        .acquire_lease(failed_goal.id, "w1".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let dispatch = store
        .begin_dispatch(&lease, RunId::new(), 1_001, "2026-11-19T00:02:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_002).await.unwrap();
    let blocked = store
        .finish_dispatch_with_verification(
            &lease,
            &dispatch,
            summary(dispatch.run_id, "2026-11-19T00:03:00Z"),
            Some(StepVerificationResult {
                step_id,
                attempt: dispatch.attempt,
                run_id: dispatch.run_id,
                argv: vec!["/bin/test".into(), "-f".into(), "ready.txt".into()],
                cwd: None,
                status: StepVerificationStatus::Failed,
                exit_code: Some(1),
                stdout_excerpt: String::new(),
                stderr_excerpt: "missing ready.txt near super-secret-token".into(),
                stdout_truncated: false,
                stderr_truncated: false,
                duration_ms: 10,
                recorded_at: "2026-11-19T00:03:01Z".into(),
                error_code: Some("command_failed".into()),
                error_message: Some("Step verifier exited with code 1".into()),
            }),
            &metrics(),
            "2026-11-19T00:03:02Z".into(),
        )
        .await
        .unwrap();
    store.release_lease(&lease).await.unwrap();
    assert_eq!(blocked.status, GoalStatus::Blocked);
    assert_eq!(blocked.wait_reason, Some(GoalWaitReason::ExternalInput));

    let replanned = store
        .replan_failed_step(failed_goal.id, "2026-11-19T00:04:00Z".into())
        .await
        .unwrap();
    assert_eq!(replanned.status, GoalStatus::Ready);
    assert_eq!(replanned.phase, GoalPhase::Replanning);
    assert_eq!(replanned.usage.replans, 1);
    assert!(replanned.verifiers_confirmed());
    assert!(replanned.steps[0].verifier.is_some());
    assert!(replanned.steps[0].last_verification.is_none());
    assert!(
        replanned.steps[0]
            .instruction
            .contains("Host step verifier")
    );
    assert!(replanned.steps[0].instruction.contains("[REDACTED]"));
    assert!(
        !replanned.steps[0]
            .instruction
            .contains("super-secret-token")
    );
    assert!(
        replanned.steps[0]
            .instruction
            .ends_with("Original task: Implement feature")
    );

    // 2. Denied verifier cannot be auto-replanned (Blocked/Authorization stops before replan).
    let mut denied_goal = record();
    denied_goal.workspace = root.path().join("ws-deny");
    let deny_step = StepId::new();
    denied_goal
        .apply_plan(
            GoalPlan {
                acceptance: vec![AcceptanceCriterion {
                    id: "criterion-1".into(),
                    text: "Verified".into(),
                    verification: VerificationSpec::Manual,
                }],
                steps: vec![PlannedStep {
                    id: deny_step,
                    title: "Denied".into(),
                    instruction: "Run task".into(),
                    depends_on: vec![],
                    verifier: Some(StepVerifier {
                        argv: vec!["/bin/echo".into()],
                        cwd: None,
                        timeout_seconds: 10,
                        max_output_bytes: 1024,
                    }),
                    delegate: None,
                }],
            },
            "2026-11-19T00:00:00Z".into(),
        )
        .unwrap();
    denied_goal
        .confirm_plan("2026-11-19T00:01:00Z".into())
        .unwrap();
    let denied_goal = store.create(denied_goal).await.unwrap();
    let lease = store
        .acquire_lease(denied_goal.id, "w2".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let dispatch = store
        .begin_dispatch(&lease, RunId::new(), 1_001, "2026-11-19T00:02:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 1_002).await.unwrap();
    let blocked_auth = store
        .finish_dispatch_with_verification(
            &lease,
            &dispatch,
            summary(dispatch.run_id, "2026-11-19T00:03:00Z"),
            Some(StepVerificationResult {
                step_id: deny_step,
                attempt: dispatch.attempt,
                run_id: dispatch.run_id,
                argv: vec!["/bin/echo".into()],
                cwd: None,
                status: StepVerificationStatus::Denied,
                exit_code: None,
                stdout_excerpt: String::new(),
                stderr_excerpt: String::new(),
                stdout_truncated: false,
                stderr_truncated: false,
                duration_ms: 1,
                recorded_at: "2026-11-19T00:03:01Z".into(),
                error_code: Some("permission_denied".into()),
                error_message: Some("denied".into()),
            }),
            &metrics(),
            "2026-11-19T00:03:02Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(blocked_auth.status, GoalStatus::Blocked);
    assert_eq!(
        blocked_auth.wait_reason,
        Some(GoalWaitReason::Authorization)
    );
    assert!(
        store
            .replan_failed_step(denied_goal.id, "2026-11-19T00:04:00Z".into())
            .await
            .is_err()
    );
}

#[test]
fn delegated_goal_plan_requires_a_host_verifier_and_rejects_disabled_delegation() {
    let step_id = StepId::new();
    let mut plan = GoalPlan {
        acceptance: vec![AcceptanceCriterion {
            id: "criterion-1".into(),
            text: "The delegated work is verified".into(),
            verification: VerificationSpec::Manual,
        }],
        steps: vec![PlannedStep {
            id: step_id,
            title: "Delegate".into(),
            instruction: "Run the delegated work".into(),
            depends_on: vec![],
            verifier: None,
            delegate: Some(StepDelegation { subagent: true }),
        }],
    };
    let encoded = serde_json::to_string(&plan).unwrap();
    assert!(GoalPlan::parse(&encoded).is_err());

    plan.steps[0].verifier = Some(StepVerifier {
        argv: vec!["/bin/true".into()],
        cwd: None,
        timeout_seconds: 15,
        max_output_bytes: 1024,
    });
    let parsed = GoalPlan::parse(&serde_json::to_string(&plan).unwrap()).unwrap();
    assert_eq!(
        parsed.steps[0].delegate,
        Some(StepDelegation { subagent: true })
    );

    plan.steps[0].delegate = Some(StepDelegation { subagent: false });
    assert!(plan.validate().is_err());
}

#[tokio::test]
async fn delegated_step_links_its_subagent_and_unknown_finish_never_replays() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut goal = record();
    goal.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let step_id = StepId::new();
    goal.apply_plan(
        GoalPlan {
            acceptance: vec![AcceptanceCriterion {
                id: "criterion-1".into(),
                text: "The delegated work is verified".into(),
                verification: VerificationSpec::Manual,
            }],
            steps: vec![PlannedStep {
                id: step_id,
                title: "Delegate".into(),
                instruction: "Run the delegated work".into(),
                depends_on: vec![],
                verifier: Some(StepVerifier {
                    argv: vec!["/bin/true".into()],
                    cwd: None,
                    timeout_seconds: 15,
                    max_output_bytes: 1024,
                }),
                delegate: Some(StepDelegation { subagent: true }),
            }],
        },
        "2026-11-24T00:00:00Z".into(),
    )
    .unwrap();
    goal.confirm_plan("2026-11-24T00:01:00Z".into()).unwrap();
    let goal = store.create(goal).await.unwrap();
    let lease = store
        .acquire_lease(goal.id, "worker".into(), 1_000, Some(60_000))
        .await
        .unwrap();
    let dispatch = store
        .begin_dispatch(&lease, RunId::new(), 2_000, "2026-11-24T00:02:00Z".into())
        .await
        .unwrap();
    store.mark_running(&dispatch, &lease, 3_000).await.unwrap();

    let task_id = crate::task_queue::TaskId::new();
    let goal = store
        .begin_delegation(&lease, &dispatch, task_id, "2026-11-24T00:02:30Z".into())
        .await
        .unwrap();
    assert_eq!(goal.steps[0].subagent_id, Some(task_id));

    let goal = store
        .finish_unknown_dispatch(
            &lease,
            &dispatch,
            DelegatedUsage {
                request_count: 3,
                tool_calls: 5,
                review_requests: 1,
                compaction_requests: 0,
                active_seconds: 2,
                usage: Some(Usage {
                    input_tokens: Some(4),
                    output_tokens: Some(2),
                    cached_input_tokens: None,
                    estimated: false,
                }),
            },
            ErrorInfo {
                code: "task_outcome_unknown".into(),
                message: "the child worker disappeared".into(),
            },
            "2026-11-24T00:03:00Z".into(),
        )
        .await
        .unwrap();
    assert_eq!(goal.status, GoalStatus::Waiting);
    assert_eq!(
        goal.wait_reason,
        Some(GoalWaitReason::UnknownSideEffect { step_id })
    );
    assert_eq!(goal.steps[0].status, StepStatus::Failed);
    assert_eq!(goal.steps[0].subagent_id, Some(task_id));
    // `G-09`: review requests count toward the Goal's model-request budget
    // exactly like execution requests (3 execution + 1 review here).
    assert_eq!(goal.usage.model_requests, 4);
    assert_eq!(goal.usage.tool_calls, 5);
    assert_eq!(goal.usage.active_seconds, 2);
    assert_eq!(goal.usage.input_tokens, 4);
    assert_eq!(goal.usage.output_tokens, 2);

    // Conservative stop: the same worker may not dispatch a replay.
    assert!(
        store
            .begin_dispatch(&lease, RunId::new(), 4_000, "2026-11-24T00:04:00Z".into())
            .await
            .is_err()
    );
    // Only explicit resolution requeues, and it drops the stale child link.
    let goal = store
        .resolve_unknown_step(goal.id, step_id, true, "2026-11-24T00:05:00Z".into())
        .await
        .unwrap();
    assert_eq!(goal.status, GoalStatus::Ready);
    assert_eq!(goal.steps[0].status, StepStatus::Pending);
    assert!(goal.steps[0].subagent_id.is_none());
}

#[tokio::test]
async fn sqlite_v2_migrates_to_v3_and_preserves_goals() {
    let root = tempfile::tempdir().unwrap();
    let data_dir = root.path().join("data");
    let goals_dir = data_dir.join("goals");
    fs::create_dir_all(&goals_dir).unwrap();
    let db_path = goals_dir.join("goals.sqlite3");

    let (legacy_goal, _) = single_manual_goal();
    let legacy_raw = serde_json::to_string(&legacy_goal).unwrap();
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE goals (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                workspace TEXT NOT NULL,
                profile TEXT NOT NULL,
                status TEXT NOT NULL,
                revision INTEGER NOT NULL,
                record TEXT NOT NULL
            );
            CREATE INDEX goals_status ON goals(status, revision);
            CREATE TABLE leases (
                goal_id TEXT PRIMARY KEY REFERENCES goals(id) ON DELETE CASCADE,
                owner TEXT NOT NULL,
                expires_at_ms INTEGER NOT NULL
            );
            CREATE TABLE workspace_leases (
                workspace TEXT PRIMARY KEY,
                goal_id TEXT NOT NULL,
                owner TEXT NOT NULL,
                expires_at_ms INTEGER NOT NULL
            );
            CREATE TABLE dispatches (
                goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
                step_id TEXT NOT NULL,
                attempt INTEGER NOT NULL,
                run_id TEXT NOT NULL,
                state TEXT NOT NULL,
                PRIMARY KEY(goal_id, step_id, attempt)
            );
            CREATE INDEX dispatches_state ON dispatches(state);
            CREATE TABLE step_verifications (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                goal_id TEXT NOT NULL REFERENCES goals(id) ON DELETE CASCADE,
                step_id TEXT NOT NULL,
                attempt INTEGER NOT NULL,
                run_id TEXT NOT NULL,
                status TEXT NOT NULL,
                exit_code INTEGER,
                record_json TEXT NOT NULL,
                recorded_at TEXT NOT NULL
            );
            CREATE INDEX step_verifications_lookup
                ON step_verifications(goal_id, step_id, attempt DESC, id DESC);
            PRAGMA application_id = 1397182257;
            PRAGMA user_version = 2;
            "#,
        )
        .unwrap();
        conn.execute(
            "INSERT INTO goals(id,session_id,workspace,profile,status,revision,record) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![
                legacy_goal.id.0.to_string(),
                legacy_goal.session_id.0.to_string(),
                legacy_goal.workspace.to_string_lossy().into_owned(),
                legacy_goal.profile,
                "ready",
                i64::try_from(legacy_goal.revision).unwrap(),
                legacy_raw,
            ],
        )
        .unwrap();
    }
    fs::set_permissions(&db_path, fs::Permissions::from_mode(0o600)).unwrap();

    let store = GoalStore::open(&data_dir, vec![]).unwrap();
    let loaded = store.load(legacy_goal.id).await.unwrap();
    assert_eq!(loaded.id, legacy_goal.id);
    assert!(loaded.steps.iter().all(|step| step.delegate.is_none()));

    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let ver: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    // v4 is the fencing-generation schema (`G-18`).
    assert_eq!(ver, 4);
    let has_subagent_id: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM pragma_table_info('dispatches') WHERE name='subagent_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(has_subagent_id, 1);
}

#[tokio::test]
async fn goal_lease_generation_fences_off_a_superseded_worker() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("workspace")).unwrap();
    let store = GoalStore::open(&root.path().join("data"), vec![]).unwrap();
    let mut goal = record();
    goal.workspace = fs::canonicalize(root.path().join("workspace")).unwrap();
    let first = StepId::new();
    let second = StepId::new();
    goal.apply_plan(plan(first, second), "2026-11-12T00:01:00Z".into())
        .unwrap();
    goal.confirm_plan("2026-11-12T00:02:00Z".into()).unwrap();
    let goal = store.create(goal).await.unwrap();

    // worker-a holds a short lease, then stalls past its expiry.
    let stalled = store
        .acquire_lease(goal.id, "worker-a".into(), 1_000, Some(1_000))
        .await
        .unwrap();
    assert_eq!(stalled.generation, 1);

    // worker-b takes the expired lease over: a new generation starts.
    let mut takeover = store
        .acquire_lease(goal.id, "worker-b".into(), 3_000, Some(60_000))
        .await
        .unwrap();
    assert_eq!(takeover.generation, stalled.generation + 1);

    // The stalled worker waking up cannot resurrect its lease: renewing with
    // the old generation fails even though the owner row is the same shape.
    let mut zombie = stalled.clone();
    assert_eq!(
        store
            .renew_lease(&mut zombie, 3_100, Some(60_000))
            .await
            .unwrap_err()
            .0
            .code,
        "goal_lease_lost"
    );
    store
        .renew_lease(&mut takeover, 3_100, Some(60_000))
        .await
        .unwrap();

    // It can no longer start a step either.
    assert!(
        store
            .begin_dispatch(&stalled, RunId::new(), 3_200, "2026-11-12T00:05:00Z".into())
            .await
            .is_err()
    );

    // The new owner drives the step; the stale generation can never finish it.
    let run_id = RunId::new();
    let dispatch = store
        .begin_dispatch(&takeover, run_id, 3_300, "2026-11-12T00:06:00Z".into())
        .await
        .unwrap();
    store
        .mark_running(&dispatch, &takeover, 3_400)
        .await
        .unwrap();
    let metrics = RunMetrics::default();
    let now = "2026-11-12T00:07:00Z".to_owned();
    assert_eq!(
        store
            .finish_dispatch(
                &zombie,
                &dispatch,
                summary(run_id, &now),
                &metrics,
                now.clone(),
            )
            .await
            .unwrap_err()
            .0
            .code,
        "goal_lease_lost"
    );
    store
        .finish_dispatch(&takeover, &dispatch, summary(run_id, &now), &metrics, now)
        .await
        .unwrap();
}
