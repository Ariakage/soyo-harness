mod support;
use soyo_core::{
    contract::{PermissionMode, WorkMode},
    permissions::{Decision, Operation, PermissionConfig, Policy, PolicyDecision},
    tools::exec::ExecPlan,
};
use std::{path::Path, time::Duration};

fn empty(root: &Path) -> Result<Policy, Box<dyn std::error::Error>> {
    Ok(Policy::new(root, PermissionConfig::from_toml("")?)?)
}
fn exec(root: &Path) -> Result<Operation, Box<dyn std::error::Error>> {
    let exe = std::fs::canonicalize("/bin/echo")?;
    Ok(Operation::exec(&ExecPlan {
        argv: vec![exe.to_string_lossy().into_owned(), "hello".into()],
        cwd: root.to_path_buf(),
        timeout: Duration::from_secs(10),
        environment_digest: "test-environment".into(),
    })?)
}
#[test]
fn normalized_arguments_sort_objects_recursively_independent_of_json_features()
-> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    let operation = Operation::file(root.path(), "write_file", Path::new("out.txt"))?;
    let first = serde_json::from_str(
        r#"{"path":"out.txt","content":"hello","metadata":{"z":1,"a":[{"y":2,"b":3}]}}"#,
    )?;
    let second = serde_json::from_str(
        r#"{"metadata":{"a":[{"b":3,"y":2}],"z":1},"content":"hello","path":"out.txt"}"#,
    )?;
    assert_eq!(
        operation.normalized_arguments(first)?.to_string(),
        operation.normalized_arguments(second)?.to_string()
    );
    Ok(())
}

#[test]
fn command_facts_are_review_data_while_approvals_bind_stable_analyzer_identity()
-> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    let plan = ExecPlan {
        argv: vec![
            std::fs::canonicalize("/bin/sh")?
                .to_string_lossy()
                .into_owned(),
            "-c".into(),
            "printf '%s' \"$(cat input)\" > output".into(),
        ],
        cwd: root.path().into(),
        timeout: Duration::from_secs(10),
        environment_digest: "1a".repeat(32),
    };
    let operation = Operation::exec(&plan)?;
    let args =
        serde_json::json!({"argv":plan.argv,"__soyo_command_facts":{"effects_unknown":false}});
    let binding = operation.normalized_arguments(serde_json::json!({"argv":plan.argv}))?;
    assert_eq!(
        binding["__soyo_command_analysis"]["analyzer_version"],
        soyo_core::command_analysis::ANALYZER_VERSION
    );
    assert!(binding.get("__soyo_command_facts").is_none());
    assert_eq!(
        binding,
        Operation::exec(&plan)?.normalized_arguments(serde_json::json!({"argv":plan.argv}))?
    );
    let reviewed = operation.review_arguments(args)?;
    assert_eq!(reviewed["__soyo_command_facts"]["schema_version"], 1);
    assert_eq!(reviewed["__soyo_command_facts"]["effects_unknown"], true);
    assert!(
        !reviewed["__soyo_command_facts"]["redirections"]
            .as_array()
            .ok_or("redirections")?
            .is_empty()
    );
    assert!(reviewed["__soyo_command_facts"]["input_digest"].is_string());
    let influenced = Operation::exec_with_environment_keys(&plan, &["BASH_ENV".into()])?;
    let reviewed = influenced.review_arguments(serde_json::json!({"argv":plan.argv}))?;
    assert!(
        reviewed["__soyo_command_facts"]["unknown_effects"]
            .as_array()
            .ok_or("effects")?
            .contains(&serde_json::json!("environment_influence"))
    );
    assert_eq!(
        binding,
        influenced.normalized_arguments(serde_json::json!({"argv":plan.argv}))?
    );
    Ok(())
}

#[test]
fn exec_environment_overrides_retain_hard_restrictions_and_rule_precedence()
-> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    let operation = exec(root.path())?;
    let arguments =
        serde_json::json!({"env":{"SOYO_APPROVAL_TEST":{"source":"literal","value":"different"}}});
    for effect in ["allow", "ask", "deny"] {
        let rules = format!("[[rules]]\neffect='{effect}'\ntool='exec'\n");
        let policy = Policy::new(root.path(), PermissionConfig::from_toml(&rules)?)?;
        for permissions in [
            PermissionMode::Auto,
            PermissionMode::Manual,
            PermissionMode::Bypass,
        ] {
            assert_eq!(
                policy
                    .evaluate_with_arguments(WorkMode::Plan, permissions, &operation, &arguments)
                    .decision,
                Decision::Deny
            );
            let expected = match (effect, permissions) {
                ("deny", _) => Decision::Deny,
                (_, PermissionMode::Bypass) => Decision::Allow,
                ("ask", _) | (_, PermissionMode::Manual) => Decision::Ask,
                _ => Decision::ModelReview,
            };
            assert_eq!(
                policy
                    .evaluate_with_arguments(WorkMode::Work, permissions, &operation, &arguments)
                    .decision,
                expected,
                "{effect}: {permissions:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn all_modes_and_permissions_enforce_plan_and_defaults() -> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    std::fs::write(root.path().join("a.txt"), "text")?;
    let policy = empty(root.path())?;
    let read = Operation::file(root.path(), "read_file", Path::new("a.txt"))?;
    let write = Operation::file(root.path(), "write_file", Path::new("new.txt"))?;
    let command = exec(root.path())?;
    let input = Operation::ask_user();
    for mode in [
        WorkMode::Plan,
        WorkMode::Build,
        WorkMode::Code,
        WorkMode::Work,
    ] {
        for permission in [
            PermissionMode::Auto,
            PermissionMode::Bypass,
            PermissionMode::Manual,
        ] {
            assert_eq!(
                policy.evaluate(mode, permission, &read).decision,
                if permission == PermissionMode::Manual {
                    Decision::Ask
                } else {
                    Decision::Allow
                }
            );
            assert_eq!(
                policy.evaluate(mode, permission, &input).decision,
                if permission == PermissionMode::Manual {
                    Decision::Ask
                } else {
                    Decision::Allow
                }
            );
            let expected_write = if mode == WorkMode::Plan {
                Decision::Deny
            } else if permission == PermissionMode::Manual {
                Decision::Ask
            } else {
                Decision::Allow
            };
            let expected_exec = if mode == WorkMode::Plan {
                Decision::Deny
            } else {
                match permission {
                    PermissionMode::Auto => Decision::ModelReview,
                    PermissionMode::Manual => Decision::Ask,
                    PermissionMode::Bypass => Decision::Allow,
                }
            };
            assert_eq!(
                policy.evaluate(mode, permission, &write).decision,
                expected_write
            );
            assert_eq!(
                policy.evaluate(mode, permission, &command).decision,
                expected_exec
            );
        }
    }
    Ok(())
}

#[test]
fn rules_have_order_independent_deny_ask_allow_precedence() -> Result<(), Box<dyn std::error::Error>>
{
    let root = support::temp_workspace()?;
    let path = root.path().canonicalize()?.join("*.txt");
    let text = format!(
        r#"
[[rules]]
effect="allow"
tool="write_file"
path_glob="{}"
[[rules]]
effect="deny"
tool="write_file"
path_glob="{}"
[[rules]]
effect="ask"
tool="write_file"
path_glob="{}"
"#,
        path.display(),
        path.display(),
        path.display()
    );
    let policy = Policy::new(root.path(), PermissionConfig::from_toml(&text)?)?;
    let operation = Operation::file(root.path(), "write_file", Path::new("a.txt"))?;
    for permission in [
        PermissionMode::Auto,
        PermissionMode::Manual,
        PermissionMode::Bypass,
    ] {
        let result = policy.evaluate(WorkMode::Work, permission, &operation);
        assert_eq!(result.decision, Decision::Deny);
        assert_eq!(result.reason, "explicit_deny");
    }
    let text = format!(
        "[[rules]]\neffect=\"allow\"\ntool=\"write_file\"\npath_glob=\"{}\"\n[[rules]]\neffect=\"ask\"\ntool=\"write_file\"\npath_glob=\"{}\"\n",
        path.display(),
        path.display()
    );
    let policy = Policy::new(root.path(), PermissionConfig::from_toml(&text)?)?;
    assert_eq!(
        policy
            .evaluate(WorkMode::Work, PermissionMode::Auto, &operation)
            .decision,
        Decision::Ask
    );
    assert_eq!(
        policy
            .evaluate(WorkMode::Work, PermissionMode::Bypass, &operation)
            .decision,
        Decision::Allow
    );
    Ok(())
}

#[test]
fn path_roots_precede_allow_and_bypass_still_obeys_deny() -> Result<(), Box<dyn std::error::Error>>
{
    let root = support::temp_workspace()?;
    let other = support::temp_workspace()?;
    let target = other.path().join("data.txt");
    std::fs::write(&target, "text")?;
    let pattern = other.path().canonicalize()?.join("*.txt");
    let text = format!(
        "[[rules]]\neffect=\"allow\"\ntool=\"read_file\"\npath_glob=\"{}\"\n",
        pattern.display()
    );
    let policy = Policy::new(root.path(), PermissionConfig::from_toml(&text)?)?;
    let operation = Operation::file(root.path(), "read_file", &target)?;
    let denied = policy.evaluate(WorkMode::Work, PermissionMode::Auto, &operation);
    assert_eq!(
        (denied.decision, denied.reason),
        (Decision::Deny, "outside_roots")
    );
    assert_eq!(
        policy
            .evaluate(WorkMode::Work, PermissionMode::Bypass, &operation)
            .decision,
        Decision::Allow
    );
    let text = format!("additional_roots=[\"{}\"]\n", other.path().display());
    let policy = Policy::new(root.path(), PermissionConfig::from_toml(&text)?)?;
    assert_eq!(
        policy
            .evaluate(WorkMode::Work, PermissionMode::Auto, &operation)
            .decision,
        Decision::Allow
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target, root.path().join("link"))?;
        let operation = Operation::file(root.path(), "read_file", Path::new("link"))?;
        assert_eq!(
            empty(root.path())?
                .evaluate(WorkMode::Work, PermissionMode::Auto, &operation)
                .reason,
            "outside_roots"
        );
    }
    Ok(())
}

#[test]
fn rule_globs_resolve_symlinked_static_prefixes_and_future_directories()
-> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    let links = support::temp_workspace()?;
    let alias = links.path().join("workspace-alias");
    std::os::unix::fs::symlink(root.path(), &alias)?;
    let pattern = alias.join("future/*.txt");
    let quoted = serde_json::to_string(pattern.to_str().ok_or("glob UTF-8")?)?;
    for effect in ["deny", "ask"] {
        let config = PermissionConfig::from_toml(&format!(
            "[[rules]]\neffect='{effect}'\ntool='read_file'\npath_glob={quoted}\n"
        ))?;
        let policy = Policy::new(&alias, config)?;
        std::fs::create_dir_all(root.path().join("future"))?;
        std::fs::write(root.path().join("future/private.txt"), "private")?;
        let operation = Operation::file(&alias, "read_file", Path::new("future/private.txt"))?;
        assert_eq!(
            policy
                .evaluate(WorkMode::Work, PermissionMode::Auto, &operation)
                .decision,
            if effect == "deny" {
                Decision::Deny
            } else {
                Decision::Ask
            }
        );
        if effect == "deny" {
            assert_eq!(
                policy
                    .evaluate(WorkMode::Work, PermissionMode::Bypass, &operation)
                    .decision,
                Decision::Deny
            );
        }
        std::fs::remove_dir_all(root.path().join("future"))?;
    }
    Ok(())
}

#[test]
fn canonical_glob_prefixes_keep_literal_metacharacters_and_reject_parent_components()
-> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    let links = support::temp_workspace()?;
    for (index, directory) in ["literal[dir]", "literal\\dir"].into_iter().enumerate() {
        let real = root.path().join(directory);
        std::fs::create_dir(&real)?;
        std::fs::write(real.join("secret.txt"), "private")?;
        let alias = links.path().join(format!("alias-{index}"));
        std::os::unix::fs::symlink(&real, &alias)?;
        let quoted = serde_json::to_string(alias.join("**").to_str().ok_or("glob UTF-8")?)?;
        let policy = Policy::new(
            &alias,
            PermissionConfig::from_toml(&format!(
                "[[rules]]\neffect='deny'\npath_glob={quoted}\n"
            ))?,
        )?;
        let operation = Operation::file(&alias, "read_file", Path::new("secret.txt"))?;
        assert_eq!(
            policy
                .evaluate(WorkMode::Work, PermissionMode::Bypass, &operation)
                .decision,
            Decision::Deny
        );
    }
    let quoted = serde_json::to_string(
        root.path()
            .join("*/../secret.txt")
            .to_str()
            .ok_or("glob UTF-8")?,
    )?;
    assert!(
        Policy::new(
            root.path(),
            PermissionConfig::from_toml(&format!(
                "[[rules]]\neffect='deny'\npath_glob={quoted}\n"
            ))?
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn executable_and_argv_prefix_must_all_match_and_review_still_asks()
-> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    let exe = std::fs::canonicalize("/bin/echo")?;
    let text = format!(
        "[[rules]]\neffect=\"allow\"\ntool=\"exec\"\nexecutable=\"{}\"\nargs_prefix=[\"hello\"]\n",
        exe.display()
    );
    let policy = Policy::new(root.path(), PermissionConfig::from_toml(&text)?)?;
    let op = exec(root.path())?;
    assert_eq!(
        policy
            .evaluate(WorkMode::Work, PermissionMode::Auto, &op)
            .decision,
        Decision::Allow
    );
    assert_eq!(
        policy
            .evaluate(WorkMode::Work, PermissionMode::Manual, &op)
            .decision,
        Decision::Ask
    );
    assert_eq!(
        policy
            .evaluate(WorkMode::Plan, PermissionMode::Bypass, &op)
            .decision,
        Decision::Deny
    );
    Ok(())
}

#[test]
fn invalid_config_or_unknown_tool_never_falls_through() -> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    assert!(PermissionConfig::from_toml("unknown=true").is_err());
    assert!(
        Policy::new(
            root.path(),
            PermissionConfig::from_toml(
                "[[rules]]\neffect='allow'\ntool='write_file'\nargs_prefix=['x']"
            )?
        )
        .is_err()
    );
    assert!(
        Policy::new(
            root.path(),
            PermissionConfig::from_toml("[[rules]]\neffect='allow'\npath_glob='relative/*'")?
        )
        .is_err()
    );
    assert!(Operation::file(root.path(), "unknown", Path::new("x")).is_err());
    Ok(())
}

#[test]
fn gate_never_treats_ask_or_model_review_as_authorization() -> Result<(), Box<dyn std::error::Error>>
{
    use soyo_core::{
        boundary::ToolContext,
        contract::{Run, RunId, SessionId, ToolCall},
        permissions::PolicyGate,
        tools::{exec::ExecGate, write::WriteGate},
    };
    use std::sync::Arc;
    let root = support::temp_workspace()?;
    let gate = PolicyGate::new(Arc::new(empty(root.path())?));
    let run = Run {
        id: RunId::new(),
        session_id: SessionId::new(),
        work_mode: WorkMode::Work,
        permissions: PermissionMode::Auto,
    };
    let mut context = ToolContext {
        run,
        workspace: root.path().into(),
    };
    let file = ToolCall {
        call_id: "w".into(),
        name: "write_file".into(),
        arguments: serde_json::json!({"path":"a.txt","content":"x","expected_version":null})
            .to_string(),
    };
    assert!(WriteGate::authorize(
        &gate,
        &file,
        &context,
        &root.path().join("a.txt")
    )?);
    context.run.permissions = PermissionMode::Manual;
    assert!(!WriteGate::authorize(
        &gate,
        &file,
        &context,
        &root.path().join("a.txt")
    )?);
    context.run.permissions = PermissionMode::Bypass;
    context.run.work_mode = WorkMode::Plan;
    assert!(!WriteGate::authorize(
        &gate,
        &file,
        &context,
        &root.path().join("a.txt")
    )?);
    context.run.work_mode = WorkMode::Work;
    context.run.permissions = PermissionMode::Auto;
    let exe = std::fs::canonicalize("/bin/echo")?;
    let plan = ExecPlan {
        argv: vec![exe.to_string_lossy().into_owned(), "hello".into()],
        cwd: root.path().canonicalize()?,
        timeout: Duration::from_secs(1),
        environment_digest: "test-environment".into(),
    };
    let command = ToolCall {
        call_id: "c".into(),
        name: "exec".into(),
        arguments: serde_json::json!({"argv":["echo","hello"]}).to_string(),
    };
    assert!(!ExecGate::authorize(&gate, &plan, &command, &context)?);
    context.run.permissions = PermissionMode::Bypass;
    assert!(ExecGate::authorize(&gate, &plan, &command, &context)?);
    Ok(())
}

#[test]
fn symlinked_executable_still_matches_canonical_policy_rules()
-> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::symlink;

    let root = support::temp_workspace()?;
    let workspace = root.path().canonicalize()?;
    let link = workspace.join("alias_echo");
    let canonical = std::fs::canonicalize("/bin/echo")?;
    symlink(&canonical, &link)?;
    let config = PermissionConfig::from_toml(&format!(
        "[[rules]]\neffect='deny'\ntool='exec'\nexecutable={:?}\n",
        canonical.display().to_string()
    ))?;
    let policy = Policy::new(&workspace, config)?;
    let plan = ExecPlan {
        argv: vec![link.to_string_lossy().into_owned(), "hello".into()],
        cwd: workspace,
        timeout: Duration::from_secs(1),
        environment_digest: "test".into(),
    };
    let op = Operation::exec(&plan)?;
    let decision = policy.evaluate(WorkMode::Work, PermissionMode::Auto, &op);
    assert_eq!(decision.decision, Decision::Deny);
    assert_eq!(decision.reason, "explicit_deny");
    Ok(())
}

#[test]
fn repository_control_paths_are_denied_in_every_mode() -> Result<(), Box<dyn std::error::Error>> {
    let root = support::temp_workspace()?;
    let policy = empty(root.path())?;
    for target in [
        ".git/config",
        ".git/hooks/pre-commit",
        "sub/.git",
        "sub/.git/config",
        "modules/lib/.git/modules/x/config",
    ] {
        let absolute = root.path().join(target);
        if target != "sub/.git" {
            std::fs::create_dir_all(absolute.parent().ok_or("parent")?)?;
            std::fs::write(&absolute, b"fixture")?;
        } else {
            std::fs::create_dir_all(&absolute)?;
        }
        for tool in ["read_file", "write_file"] {
            let operation = Operation::file(root.path(), tool, Path::new(target))?;
            for permission in [
                PermissionMode::Auto,
                PermissionMode::Manual,
                PermissionMode::Bypass,
            ] {
                for mode in [WorkMode::Plan, WorkMode::Work] {
                    let result = policy.evaluate(mode, permission, &operation);
                    assert_eq!(
                        (result.decision, result.reason),
                        (Decision::Deny, "repository_control_data"),
                        "{tool} {target} {mode:?} {permission:?}"
                    );
                }
            }
        }
    }
    // `.gitignore` and lookalike names stay ordinary file targets.
    std::fs::create_dir_all(root.path().join(".git2"))?;
    for target in [".gitignore", ".gitattributes", ".git2/config"] {
        let operation = Operation::file(root.path(), "write_file", Path::new(target))?;
        assert_ne!(
            policy
                .evaluate(WorkMode::Work, PermissionMode::Auto, &operation)
                .decision,
            Decision::Deny,
            "{target}"
        );
    }
    Ok(())
}

#[test]
fn project_control_paths_are_denied_independent_of_host_registration()
-> Result<(), Box<dyn std::error::Error>> {
    // `G-05`: `.soyo/local` / `.saya/local` must never be a merge target or
    // file target even when nothing registered them as protected — the guard
    // is existence-independent, so a deleted or not-yet-created project
    // control directory cannot become mergeable.
    let root = support::temp_workspace()?;
    let policy = empty(root.path())?;
    assert!(policy.protected_paths()?.is_empty());
    for target in [
        ".soyo/local/config.toml",
        ".saya/local/instructions.md",
        ".soyo/local",
    ] {
        std::fs::create_dir_all(root.path().join(target).parent().ok_or("parent")?)?;
        let operation = Operation::file(root.path(), "write_file", Path::new(target))?;
        for permission in [
            PermissionMode::Auto,
            PermissionMode::Manual,
            PermissionMode::Bypass,
        ] {
            let result = policy.evaluate(WorkMode::Work, permission, &operation);
            assert_eq!(
                (result.decision, result.reason),
                (Decision::Deny, "host_managed_resource"),
                "{target} {permission:?}"
            );
        }
        // Merge targets are host-resolved absolute paths in production (the
        // workspace is canonicalized when the policy opens), so the test
        // constructs them canonical the same way.
        let merge = Operation::subagent_merge(
            vec![root.path().canonicalize()?.join(target)],
            "test-binding".into(),
            serde_json::json!({}),
        )?;
        let result = policy.evaluate(WorkMode::Work, PermissionMode::Bypass, &merge);
        assert_eq!(
            (result.decision, result.reason),
            (Decision::Deny, "host_managed_resource"),
            "merge {target}"
        );
    }
    // Neighboring lookalike paths stay ordinary file targets.
    for target in [
        ".soyo/config.toml",
        ".soyo-local notes.txt",
        "local/file.txt",
    ] {
        if let Some(parent) = Path::new(target).parent()
            && parent != Path::new("")
        {
            std::fs::create_dir_all(root.path().join(parent))?;
        }
        let operation = Operation::file(root.path(), "write_file", Path::new(target))?;
        assert_ne!(
            policy
                .evaluate(WorkMode::Work, PermissionMode::Auto, &operation)
                .decision,
            Decision::Deny,
            "{target}"
        );
    }
    Ok(())
}

#[test]
fn project_control_ancestors_stay_per_operation_targets_but_never_merge_targets()
-> Result<(), Box<dyn std::error::Error>> {
    // `A-12`: the per-operation guard refuses only targets *inside* the
    // control directories; ancestors (the workspace root, `.soyo`/`.saya`,
    // a parent directory listed in `additional_roots`) must remain usable
    // for reads and searches. Merging into any ancestor is still refused,
    // because the merge would create or overwrite the control directory
    // wholesale.
    let parent = support::temp_workspace()?;
    let workspace = parent.path().join("workspace");
    std::fs::create_dir_all(workspace.join(".soyo/local"))?;
    std::fs::create_dir_all(workspace.join(".saya"))?;
    let text = format!("additional_roots=[\"{}\"]\n", parent.path().display());
    let policy = Policy::new(&workspace, PermissionConfig::from_toml(&text)?)?;
    for (tool, target) in [
        ("list_dir", Path::new(".")),
        ("find_files", Path::new(".")),
        ("search_text", Path::new(".")),
        ("list_dir", Path::new(".soyo")),
        ("find_files", Path::new(".soyo")),
        ("search_text", Path::new(".soyo")),
        ("list_dir", Path::new(".saya")),
        ("find_files", Path::new(".saya")),
        ("search_text", Path::new(".saya")),
        ("list_dir", Path::new(parent.path())),
        ("find_files", Path::new(parent.path())),
        ("search_text", Path::new(parent.path())),
    ] {
        let operation = Operation::file(&workspace, tool, target)?;
        let result = policy.evaluate(WorkMode::Work, PermissionMode::Auto, &operation);
        assert_ne!(
            result.decision,
            Decision::Deny,
            "{tool} on ancestor {} must stay a per-operation target: {}",
            target.display(),
            result.reason
        );
    }
    // Merging into any of those ancestors would create or overwrite the
    // control directory wholesale, so the merge surface keeps refusing them.
    let workspace_canon = workspace.canonicalize()?;
    let sibling = parent.path().join("sibling");
    std::fs::create_dir_all(&sibling)?;
    for merge_target in [
        workspace_canon.clone(),
        workspace_canon.join(".soyo"),
        parent.path().canonicalize()?,
    ] {
        let merge = Operation::subagent_merge(
            vec![merge_target.clone()],
            "test-binding".into(),
            serde_json::json!({}),
        )?;
        assert_eq!(
            policy.evaluate(WorkMode::Work, PermissionMode::Bypass, &merge),
            PolicyDecision {
                decision: Decision::Deny,
                reason: "host_managed_resource"
            },
            "merge into ancestor {} must stay refused",
            merge_target.display()
        );
        // A non-ancestor sibling inside the additional root keeps merging
        // fine, so the ancestor rule is not over-broad.
        let sibling_merge = Operation::subagent_merge(
            vec![sibling.canonicalize()?],
            "test-binding".into(),
            serde_json::json!({}),
        )?;
        assert_ne!(
            policy
                .evaluate(WorkMode::Work, PermissionMode::Bypass, &sibling_merge)
                .decision,
            Decision::Deny,
            "merge into the non-ancestor sibling must stay allowed"
        );
    }
    Ok(())
}

#[test]
fn project_control_guard_folds_case_for_control_segment_variants()
-> Result<(), Box<dyn std::error::Error>> {
    // `A-12`: on the default case-insensitive volumes a casing variant of a
    // control segment is the live control directory, and a variant whose
    // tail does not exist yet keeps the requested casing past canonicalization
    // — the guard itself must fold the comparison either way.
    let root = support::temp_workspace()?;
    let policy = empty(root.path())?;
    std::fs::create_dir_all(root.path().join(".soyo"))?;
    std::fs::create_dir_all(root.path().join(".saya"))?;
    // Not-yet-existing variants: only the segment parent exists, so the
    // operation keeps the requested casing and the fold is what denies it.
    for target in [".soyo/LOCAL", ".saya/Local"] {
        let operation = Operation::file(root.path(), "write_file", Path::new(target))?;
        assert_eq!(
            policy.evaluate(WorkMode::Work, PermissionMode::Auto, &operation),
            PolicyDecision {
                decision: Decision::Deny,
                reason: "host_managed_resource"
            },
            "casing variant {target} must fold onto the control segment"
        );
    }
    // A variant directory created under its own casing is the control
    // directory on case-insensitive volumes, and a deliberate lookalike on
    // case-sensitive ones — both stay refused.
    std::fs::create_dir_all(root.path().join(".soyo/LOCAL"))?;
    for target in [".soyo/LOCAL", ".soyo/LOCAL/notes.md"] {
        let operation = Operation::file(root.path(), "write_file", Path::new(target))?;
        assert_eq!(
            policy.evaluate(WorkMode::Work, PermissionMode::Auto, &operation),
            PolicyDecision {
                decision: Decision::Deny,
                reason: "host_managed_resource"
            },
            "existing variant {target} must stay refused"
        );
    }
    // The fold is equality, not a prefix match: neighboring names that merely
    // share a prefix with a control segment stay ordinary targets.
    for target in [".soyo/LOCALIZATION/notes.md", ".soyo/locate/notes.md"] {
        std::fs::create_dir_all(root.path().join(target).parent().ok_or("parent")?)?;
        let operation = Operation::file(root.path(), "write_file", Path::new(target))?;
        assert_ne!(
            policy
                .evaluate(WorkMode::Work, PermissionMode::Auto, &operation)
                .decision,
            Decision::Deny,
            "neighbor {target} must stay an ordinary target"
        );
    }
    // Merge targets fold the same way.
    let control_variant = root.path().canonicalize()?.join(".soyo/LOCAL");
    let merge = Operation::subagent_merge(
        vec![control_variant],
        "test-binding".into(),
        serde_json::json!({}),
    )?;
    assert_eq!(
        policy.evaluate(WorkMode::Work, PermissionMode::Bypass, &merge),
        PolicyDecision {
            decision: Decision::Deny,
            reason: "host_managed_resource"
        },
        "merge into a casing variant must stay refused"
    );
    Ok(())
}

#[test]
fn policy_snapshot_roundtrip_preserves_rules_and_monotonic_narrowing()
-> Result<(), Box<dyn std::error::Error>> {
    // `G-06`: capture at spawn and worker-side restore must rebuild exactly
    // the boundary the parent held — rules in order, narrowed roots, and the
    // bypass-containment flag — rather than the raw config compilation.
    let parent = support::temp_workspace()?;
    std::fs::create_dir_all(parent.path().join("src/secrets"))?;
    std::fs::create_dir_all(parent.path().join("src/sub"))?;
    let config = PermissionConfig::from_toml(&format!(
        r#"[[rules]]
effect = "deny"
path_glob = "{}/src/secrets/**"
"#,
        parent.path().display()
    ))?;
    let top = Policy::new(parent.path(), config)?;
    // Derive the depth-1 child exactly like the live chain does, narrowed to
    // the `src` subtree. The copy layout mirrors the parent's.
    let scratch_a = support::temp_workspace()?;
    std::fs::create_dir_all(scratch_a.path().join("src/secrets"))?;
    std::fs::create_dir_all(scratch_a.path().join("src/sub"))?;
    let depth_one =
        top.derive_for_subagent(scratch_a.path(), true, &[Path::new("src").into()], &[])?;
    let scratch_a_canon = scratch_a.path().canonicalize()?;
    assert_eq!(
        depth_one.roots(),
        &[scratch_a_canon.join("src").canonicalize()?],
        "depth-1 narrowing must confine roots to the copied subtree"
    );
    let snapshot = depth_one.snapshot_for_subagent(&scratch_a_canon, &[])?;
    assert!(snapshot.enforce_roots_in_bypass);
    assert!(!snapshot.rules.is_empty());

    // Restore in a fresh process context: the narrowed root set must come back
    // exactly, not the workspace root a raw recompile would produce.
    let restored = Policy::restore_for_subagent(&scratch_a_canon, &snapshot)?;
    assert_eq!(
        restored.roots(),
        depth_one.roots(),
        "restored parent roots must match the spawn-time narrowing"
    );
    // Derive the depth-2 grandchild one hop further down.
    let scratch_b = support::temp_workspace()?;
    std::fs::create_dir_all(scratch_b.path().join("src/secrets"))?;
    std::fs::create_dir_all(scratch_b.path().join("src/sub"))?;
    let scratch_b_canon = scratch_b.path().canonicalize()?;
    let grandchild = restored.derive_for_subagent(
        &scratch_b_canon,
        true,
        &[Path::new("src/sub").into()],
        &[],
    )?;
    assert_eq!(
        grandchild.roots(),
        &[scratch_b_canon.join("src/sub").canonicalize()?],
        "depth-2 narrowing must recompose hop by hop instead of resetting to the full copy"
    );
    // Root containment stays enforced in Bypass even inside the copy.
    let escape = Operation::file(&scratch_b_canon, "write_file", Path::new("src/other.txt"))?;
    assert_eq!(
        grandchild
            .evaluate(WorkMode::Work, PermissionMode::Bypass, &escape)
            .reason,
        "outside_roots"
    );
    // The deny rule must have been remapped into the depth-2 copy — the exact
    // invariant the raw-config rebuild used to drop (`G-06`). The narrowed
    // root keeps the target inside scope, so the denial is the *rule's*, not
    // mere root containment. Note: `src/secrets` is outside the `src/sub`
    // narrowing, so exercise the unnarrowed sibling where the rule's remap is
    // the decisive layer.
    let unnarrowed = restored.derive_for_subagent(&scratch_b_canon, true, &[], &[])?;
    assert_eq!(
        unnarrowed.roots(),
        &[scratch_b_canon.join("src").canonicalize()?],
        "unnarrowed depth-2 inherits the parent's narrowed roots remapped, never the full copy"
    );
    let denied = Operation::file(
        &scratch_b_canon,
        "write_file",
        Path::new("src/secrets/key.pem"),
    )?;
    let decision = unnarrowed.evaluate(WorkMode::Work, PermissionMode::Auto, &denied);
    assert_eq!(
        (decision.decision, decision.reason),
        (Decision::Deny, "explicit_deny"),
        "the parent deny rule must remap into the depth-2 copy"
    );
    Ok(())
}

#[test]
fn policy_snapshot_restore_fails_closed_on_glob_identity_drift()
-> Result<(), Box<dyn std::error::Error>> {
    // `G-06` tamper/drift resistance: a snapshot whose stored normalized glob
    // no longer matches what the rule fragment compiles to must fail closed
    // rather than silently re-anchor the boundary.
    let parent = support::temp_workspace()?;
    std::fs::create_dir_all(parent.path().join("secrets"))?;
    let config = PermissionConfig::from_toml(&format!(
        r#"[[rules]]
effect = "deny"
path_glob = "{}/secrets/**"
"#,
        parent.path().display()
    ))?;
    let policy = Policy::new(parent.path(), config)?;
    let mut snapshot = policy.snapshot_for_subagent(parent.path(), &[])?;
    assert!(Policy::restore_for_subagent(parent.path(), &snapshot).is_ok());
    snapshot.normalized_globs[0] = Some("/elsewhere/secrets/**".into());
    assert!(Policy::restore_for_subagent(parent.path(), &snapshot).is_err());
    Ok(())
}

#[test]
fn policy_snapshot_records_workspace_protected_paths() -> Result<(), Box<dyn std::error::Error>> {
    // `G-05`/`G-06`: host-protected paths inside the parent workspace (the
    // project-control directories) survive in the snapshot so the child copy
    // keeps them protected even if the host path is moved or deleted later.
    let parent = support::temp_workspace()?;
    let parent_canon = parent.path().canonicalize()?;
    let control = parent_canon.join(".soyo/local");
    std::fs::create_dir_all(&control)?;
    let policy = empty(parent.path())?;
    let snapshot = policy.snapshot_for_subagent(&parent_canon, std::slice::from_ref(&control))?;
    assert!(
        snapshot
            .protected_paths
            .iter()
            .any(|path| control.starts_with(path) || path.starts_with(&control)),
        "the project-control path must be recorded: {:?}",
        snapshot.protected_paths
    );
    // Paths outside the parent workspace are not captured: they are host
    // facts recomputed at worker time, not workspace-boundary facts.
    let outside = support::temp_workspace()?;
    let snapshot = policy.snapshot_for_subagent(&parent_canon, &[outside.path().to_path_buf()])?;
    assert!(snapshot.protected_paths.is_empty());
    Ok(())
}
