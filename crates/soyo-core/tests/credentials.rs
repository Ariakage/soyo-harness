use rmcp::transport::auth::{CredentialStore, StoredCredentials};
use serde_json::json;
use soyo_core::credentials::{
    CredentialScope, CredentialValue, FileCredentialStore, SecretRegistry, SecretValue,
};
use std::collections::BTreeSet;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::Arc;
use std::time::Duration;

fn scope(server: &str) -> CredentialScope {
    CredentialScope::for_mcp(
        server,
        "https://example.invalid/mcp",
        BTreeSet::from(["read".into()]),
    )
    .unwrap()
}
fn store() -> (tempfile::TempDir, FileCredentialStore, Arc<SecretRegistry>) {
    let directory = tempfile::tempdir().unwrap();
    let secrets = Arc::new(SecretRegistry::default());
    let store =
        FileCredentialStore::open(directory.path().join("credentials"), secrets.clone()).unwrap();
    (directory, store, secrets)
}
fn oauth(access: &str, refresh: &str) -> StoredCredentials {
    StoredCredentials::new("fixture-client".into(),Some(serde_json::from_value(json!({"access_token":access,"token_type":"Bearer","refresh_token":refresh,"expires_in":3600})).unwrap()),vec!["read".into()],Some(1)).with_issuer(Some("https://issuer.invalid".into()))
}

#[tokio::test]
async fn private_store_resolves_only_exact_scope_and_metadata_never_contains_values() {
    let (_directory, store, secrets) = store();
    let scope = scope("one");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::Secret(SecretValue::new("fixture-private-value").unwrap()),
        )
        .await
        .unwrap();
    let resolved = store.resolve(reference, &scope).await.unwrap();
    assert!(!format!("{resolved:?}").contains("fixture-private-value"));
    assert!(
        !serde_json::to_string(&store.list().await.unwrap())
            .unwrap()
            .contains("fixture-private-value")
    );
    let CredentialValue::Secret(secret) = resolved.value else {
        panic!("wrong kind");
    };
    assert_eq!(secret.expose(), "fixture-private-value");
    assert_eq!(secrets.snapshot().unwrap(), vec!["fixture-private-value"]);
    let mut wrong = scope.clone();
    wrong.server_id = "two".into();
    assert_eq!(
        store.resolve(reference, &wrong).await.unwrap_err().0.code,
        "credential_scope"
    );
    wrong = scope.clone();
    wrong.audience = "https://example.invalid/other".into();
    assert_eq!(
        store.resolve(reference, &wrong).await.unwrap_err().0.code,
        "credential_scope"
    );
    wrong = scope.clone();
    wrong.scopes.insert("write".into());
    assert_eq!(
        store.resolve(reference, &wrong).await.unwrap_err().0.code,
        "credential_scope"
    );
    let root = std::fs::metadata(store.protected_path()).unwrap();
    assert_eq!(root.permissions().mode() & 0o777, 0o700);
    let record =
        std::fs::metadata(store.protected_path().join(format!("{reference}.json"))).unwrap();
    assert_eq!(record.permissions().mode() & 0o777, 0o600);
    store.revoke(reference, &scope).await.unwrap();
    store.revoke(reference, &scope).await.unwrap();
    assert_eq!(
        store.resolve(reference, &scope).await.unwrap_err().0.code,
        "credential_revoked"
    );
    assert!(store.list().await.unwrap()[0].revoked);
    assert_eq!(secrets.snapshot().unwrap(), vec!["fixture-private-value"]);
    assert!(
        !std::fs::read_to_string(store.protected_path().join(format!("{reference}.json")))
            .unwrap()
            .contains("fixture-private-value")
    );
}

#[test]
fn root_symlinks_and_permissive_directories_are_rejected() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("root");
    std::fs::create_dir(&root).unwrap();
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(FileCredentialStore::open(&root, Arc::new(SecretRegistry::default())).is_err());
    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = directory.path().join("link");
    symlink(&root, &link).unwrap();
    assert!(FileCredentialStore::open(link, Arc::new(SecretRegistry::default())).is_err());
}

#[tokio::test]
async fn record_symlinks_hardlinks_and_permissive_files_fail_closed() {
    for attack in ["symlink", "hardlink", "mode", "corrupt"] {
        let (directory, store, _) = store();
        let scope = scope("one");
        let reference = store
            .create(
                scope.clone(),
                CredentialValue::Secret(SecretValue::new("fake-value").unwrap()),
            )
            .await
            .unwrap();
        let path = store.protected_path().join(format!("{reference}.json"));
        let outside = directory.path().join("outside");
        match attack {
            "symlink" => {
                std::fs::rename(&path, &outside).unwrap();
                symlink(&outside, &path).unwrap();
            }
            "hardlink" => std::fs::hard_link(&path, outside).unwrap(),
            "mode" => {
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap()
            }
            _ => std::fs::write(&path, "{partial credential").unwrap(),
        }
        assert!(store.resolve(reference, &scope).await.is_err());
    }
}

#[tokio::test]
async fn oauth_save_observes_old_and_new_values_and_revoke_cannot_be_undone() {
    let (_directory, store, secrets) = store();
    let scope = scope("one");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::oauth(oauth("old-access", "old-refresh")),
        )
        .await
        .unwrap();
    let bridge = store.oauth(reference, scope.clone()).unwrap();
    bridge
        .save(oauth("new-access", "new-refresh"))
        .await
        .unwrap();
    let known = secrets.snapshot().unwrap();
    for value in ["old-access", "old-refresh", "new-access", "new-refresh"] {
        assert!(known.iter().any(|known| known == value));
    }
    assert!(!format!("{bridge:?}").contains("new-access"));
    assert_eq!(
        bridge.load().await.unwrap().unwrap().client_id,
        "fixture-client"
    );
    store.revoke(reference, &scope).await.unwrap();
    assert!(bridge.load().await.unwrap().is_none());
    assert!(
        bridge
            .save(oauth("resurrect-access", "resurrect-refresh"))
            .await
            .is_err()
    );
    assert!(bridge.load().await.unwrap().is_none());
}

#[tokio::test]
async fn refresh_lock_serializes_with_revoke_without_reentrant_record_deadlock() {
    let (_directory, store, _) = store();
    let scope = scope("one");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::oauth(oauth("old-access", "old-refresh")),
        )
        .await
        .unwrap();
    let bridge = store.oauth(reference, scope.clone()).unwrap();
    let guard = bridge.acquire_refresh_guard().await.unwrap().unwrap();
    let revoker = store.clone();
    let revoke_scope = scope.clone();
    let revoke = tokio::spawn(async move { revoker.revoke(reference, &revoke_scope).await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!revoke.is_finished());
    tokio::time::timeout(Duration::from_secs(1), bridge.load())
        .await
        .unwrap()
        .unwrap();
    tokio::time::timeout(
        Duration::from_secs(1),
        bridge.save(oauth("rotated-access", "rotated-refresh")),
    )
    .await
    .unwrap()
    .unwrap();
    drop(guard);
    tokio::time::timeout(Duration::from_secs(1), revoke)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(bridge.load().await.unwrap().is_none());
    assert!(
        bridge
            .save(oauth("too-late-access", "too-late-refresh"))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn rejected_refresh_only_clears_matching_credentials_and_never_reenters_guard() {
    let (_directory, store, _) = store();
    let scope = scope("one");
    let old = oauth("old-access", "old-refresh");
    let reference = store
        .create(scope.clone(), CredentialValue::oauth(old.clone()))
        .await
        .unwrap();
    let bridge = store.oauth(reference, scope).unwrap();
    let guard = bridge.acquire_refresh_guard().await.unwrap().unwrap();
    let new = oauth("current-access", "current-refresh");
    bridge.save(new.clone()).await.unwrap();
    bridge.on_refresh_token_rejected(&old).await.unwrap();
    assert!(bridge.load().await.unwrap().is_some());
    tokio::time::timeout(
        Duration::from_secs(1),
        bridge.on_refresh_token_rejected(&new),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(bridge.load().await.unwrap().is_none());
    drop(guard);
}

#[tokio::test]
async fn distinct_store_handles_coordinate_and_client_issuer_changes_fail_closed() {
    let (_directory, store, _) = store();
    let scope = scope("one");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::oauth(oauth("old-access", "old-refresh")),
        )
        .await
        .unwrap();
    let second =
        FileCredentialStore::open(store.protected_path(), Arc::new(SecretRegistry::default()))
            .unwrap();
    let bridge = store.oauth(reference, scope.clone()).unwrap();
    let other = second.oauth(reference, scope).unwrap();
    let guard = bridge.acquire_refresh_guard().await.unwrap().unwrap();
    let waiter = tokio::spawn(async move { other.acquire_refresh_guard().await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!waiter.is_finished());
    bridge
        .save(oauth("current-access", "current-refresh"))
        .await
        .unwrap();
    drop(guard);
    let acquired = tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    drop(acquired);
    let mut wrong = oauth("wrong-access", "wrong-refresh");
    wrong.client_id = "different-client".into();
    assert!(bridge.save(wrong).await.is_err());
    assert!(bridge.load().await.unwrap().is_some());
    let bound = oauth("issuer-access", "issuer-refresh")
        .with_issuer(Some("https://issuer-one.invalid".into()));
    let reference = store
        .create(crate::scope("issuer"), CredentialValue::oauth(bound))
        .await
        .unwrap();
    let bound_store = store.oauth(reference, crate::scope("issuer")).unwrap();
    let wrong = oauth("wrong-issuer-access", "wrong-issuer-refresh")
        .with_issuer(Some("https://issuer-two.invalid".into()));
    assert!(bound_store.save(wrong).await.is_err());
}

#[test]
fn secret_registry_is_bounded_and_registration_is_atomic() {
    let registry = SecretRegistry::default();
    registry.register(&["existing".into()]).unwrap();
    let oversized = "x".repeat(65537);
    assert!(registry.register(&["new".into(), oversized]).is_err());
    assert_eq!(registry.snapshot().unwrap(), vec!["existing"]);
    assert!(!format!("{registry:?}").contains("existing"));
    let too_many = (0..4097)
        .map(|index| format!("fixture-value-{index}"))
        .collect::<Vec<_>>();
    assert!(registry.register(&too_many).is_err());
    assert_eq!(registry.snapshot().unwrap(), vec!["existing"]);
}

#[tokio::test]
async fn metadata_rejects_values_embedded_in_the_resource_path() {
    let (_directory, store, _) = store();
    let scope = CredentialScope::for_mcp(
        "one",
        "https://example.invalid/mcp/fake-path-token",
        BTreeSet::new(),
    )
    .unwrap();
    let error = store
        .create(
            scope,
            CredentialValue::Secret(SecretValue::new("fake-path-token").unwrap()),
        )
        .await
        .unwrap_err();
    assert_eq!(error.0.code, "credential_scope");
    assert!(!format!("{error:?}").contains("fake-path-token"));
    assert!(store.list().await.unwrap().is_empty());
}

#[tokio::test]
async fn credential_refresh_lock_child() {
    let Some(root) = std::env::var_os("SOYO_CREDENTIAL_LOCK_TEST_ROOT")
        .or_else(|| std::env::var_os("SAYA_CREDENTIAL_LOCK_TEST_ROOT"))
    else {
        return;
    };
    let reference = std::env::var("SOYO_CREDENTIAL_LOCK_TEST_REF")
        .or_else(|_| std::env::var("SAYA_CREDENTIAL_LOCK_TEST_REF"))
        .unwrap()
        .parse()
        .unwrap();
    let store = FileCredentialStore::open(&root, Arc::new(SecretRegistry::default())).unwrap();
    let bridge = store.oauth(reference, scope("one")).unwrap();
    let _guard = bridge.acquire_refresh_guard().await.unwrap().unwrap();
    std::fs::write(
        std::path::Path::new(&root).join("child-acquired"),
        b"acquired",
    )
    .unwrap();
}

#[tokio::test]
async fn refresh_lock_coordinates_with_an_independent_process() {
    let (_directory, store, _) = store();
    let reference = store
        .create(
            scope("one"),
            CredentialValue::oauth(oauth("cross-access", "cross-refresh")),
        )
        .await
        .unwrap();
    let bridge = store.oauth(reference, scope("one")).unwrap();
    let guard = bridge.acquire_refresh_guard().await.unwrap().unwrap();
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "credential_refresh_lock_child", "--nocapture"])
        .env("SOYO_CREDENTIAL_LOCK_TEST_ROOT", store.protected_path())
        .env("SOYO_CREDENTIAL_LOCK_TEST_REF", reference.to_string())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(child.try_wait().unwrap().is_none());
    assert!(!store.protected_path().join("child-acquired").exists());
    drop(guard);
    let status = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::task::spawn_blocking(move || child.wait()),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap();
    assert!(status.success());
    assert!(store.protected_path().join("child-acquired").exists());
}

#[tokio::test]
async fn invalid_refresh_material_leaves_the_existing_record_intact() {
    let (_directory, store, _) = store();
    let reference = store
        .create(
            scope("one"),
            CredentialValue::oauth(oauth("stable-access", "stable-refresh")),
        )
        .await
        .unwrap();
    let bridge = store.oauth(reference, scope("one")).unwrap();
    let path = store.protected_path().join(format!("{reference}.json"));
    let before = std::fs::read(&path).unwrap();
    assert!(
        bridge
            .save(oauth(&"x".repeat(65537), "oversized-refresh"))
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(bridge.load().await.unwrap().is_some());
}

#[tokio::test]
async fn active_oauth_requires_a_valid_issuer_and_registration_placeholder_can_bind_once() {
    let (_directory, store, _) = store();
    for issuer in [
        None,
        Some("http://public.invalid"),
        Some("https://user:password@issuer.invalid"),
        Some("https://issuer.invalid?credential=private"),
    ] {
        let credentials = oauth("fake-active-access", "fake-active-refresh")
            .with_issuer(issuer.map(String::from));
        assert_eq!(
            store
                .create(scope("one"), CredentialValue::oauth(credentials))
                .await
                .unwrap_err()
                .0
                .code,
            "credential_scope"
        );
    }
    let placeholder = StoredCredentials::new("fixture-client".into(), None, Vec::new(), None);
    let reference = store
        .create(scope("one"), CredentialValue::oauth(placeholder))
        .await
        .unwrap();
    let bridge = store.oauth(reference, scope("one")).unwrap();
    bridge
        .save(oauth("bound-access", "bound-refresh"))
        .await
        .unwrap();
    assert_eq!(
        bridge.load().await.unwrap().unwrap().issuer.as_deref(),
        Some("https://issuer.invalid")
    );
    assert!(
        bridge
            .save(
                oauth("changed-access", "changed-refresh")
                    .with_issuer(Some("https://different-issuer.invalid".into()))
            )
            .await
            .is_err()
    );
}

#[tokio::test]
async fn oauth_refresh_cannot_expand_the_approved_scopes_or_change_an_active_client() {
    let (_directory, store, known) = store();
    let reference = store
        .create(
            scope("one"),
            CredentialValue::oauth(oauth("read-access", "read-refresh")),
        )
        .await
        .unwrap();
    let bridge = store.oauth(reference, scope("one")).unwrap();
    let mut expanded = oauth("admin-access", "admin-refresh");
    expanded.granted_scopes.push("admin".into());
    assert!(bridge.save(expanded).await.is_err());
    let mut token_expanded = oauth("scope-access", "scope-refresh");
    token_expanded.token_response=Some(serde_json::from_value(json!({"access_token":"scope-access","refresh_token":"scope-refresh","token_type":"Bearer","scope":"read admin"})).unwrap());
    assert!(bridge.save(token_expanded).await.is_err());
    for value in [
        "admin-access",
        "admin-refresh",
        "scope-access",
        "scope-refresh",
    ] {
        assert!(known.snapshot().unwrap().contains(&value.into()));
    }
    let mut empty = oauth("empty-access", "empty-refresh");
    empty.client_id.clear();
    assert!(
        store
            .create(scope("empty"), CredentialValue::oauth(empty))
            .await
            .is_err()
    );
    let no_scope =
        CredentialScope::for_mcp("default", "https://example.invalid/mcp", BTreeSet::new())
            .unwrap();
    assert!(
        store
            .create(
                no_scope.clone(),
                CredentialValue::oauth(oauth("bad-default-access", "bad-default-refresh"))
            )
            .await
            .is_err()
    );
    let mut unspecified = oauth("unspecified-access", "unspecified-refresh");
    unspecified.granted_scopes.clear();
    store
        .create(no_scope, CredentialValue::oauth(unspecified))
        .await
        .unwrap();
    assert!(
        bridge
            .load()
            .await
            .unwrap()
            .unwrap()
            .granted_scopes
            .iter()
            .all(|scope| scope == "read")
    );
}

#[tokio::test]
async fn metadata_listing_rechecks_values_learned_from_later_records() {
    let (_directory, store, _) = store();
    let first = CredentialScope::for_mcp(
        "first",
        "https://example.invalid/mcp/later-private-value",
        BTreeSet::new(),
    )
    .unwrap();
    store
        .create(
            first,
            CredentialValue::Secret(SecretValue::new("first-private-value").unwrap()),
        )
        .await
        .unwrap();
    store
        .create(
            scope("second"),
            CredentialValue::Secret(SecretValue::new("later-private-value").unwrap()),
        )
        .await
        .unwrap();
    let reopened =
        FileCredentialStore::open(store.protected_path(), Arc::new(SecretRegistry::default()))
            .unwrap();
    assert_eq!(
        reopened.list().await.unwrap_err().0.code,
        "credential_scope"
    );
}

// --- F-18: backend selection, scoped grants, rotation, controlled resolve ---

use soyo_core::credentials::{
    CredentialBackend, CredentialStore as HostCredentialStore, GrantRunKind, GrantStore,
};

fn backend_store() -> (tempfile::TempDir, HostCredentialStore, Arc<SecretRegistry>) {
    let directory = tempfile::tempdir().unwrap();
    let secrets = Arc::new(SecretRegistry::default());
    let store = HostCredentialStore::open_backend(
        CredentialBackend::File,
        directory.path(),
        secrets.clone(),
    )
    .unwrap();
    (directory, store, secrets)
}

#[test]
fn default_backend_is_file_and_system_fails_closed_where_unsupported() {
    assert_eq!(CredentialBackend::default(), CredentialBackend::File);
    // `system` is opt-in. Where the platform cannot serve it the open must be
    // an explicit error, never a silent file fallback.
    if !CredentialBackend::system_supported() {
        let directory = tempfile::tempdir().unwrap();
        let error = HostCredentialStore::open_backend(
            CredentialBackend::System,
            directory.path(),
            Arc::new(SecretRegistry::default()),
        )
        .unwrap_err();
        assert_eq!(error.0.code, "credential_backend_unavailable");
    }
    // Selecting the file backend explicitly is identical to the default open.
    let directory = tempfile::tempdir().unwrap();
    let store = HostCredentialStore::open_backend(
        CredentialBackend::File,
        directory.path(),
        Arc::new(SecretRegistry::default()),
    )
    .unwrap();
    assert_eq!(store.backend_name(), "file");
    assert!(store.protected_path().ends_with("credentials"));
}

#[tokio::test]
async fn grant_gate_filters_resolution_by_kind_tool_workspace_and_expiry() {
    let (directory, store, _) = backend_store();
    let scope = scope("srv");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::Secret(SecretValue::new("granted-secret").unwrap()),
        )
        .await
        .unwrap();
    let grants = GrantStore::open(store.protected_path()).unwrap();
    let now = soyo_core::credentials::now_rfc3339();

    // No grant → denied for every kind.
    for kind in [
        GrantRunKind::Tool,
        GrantRunKind::Subagent,
        GrantRunKind::Profile,
    ] {
        assert_eq!(
            store
                .resolve_granted(reference, &scope, &grants, kind, Some("srv"), None)
                .await
                .unwrap_err()
                .0
                .code,
            "credential_grant_denied"
        );
    }

    // A grant for a different tool does not authorize this server.
    let wrong_tool = soyo_core::credentials::CredentialGrant {
        grant_id: uuid::Uuid::now_v7(),
        reference,
        workspaces: Default::default(),
        run_kinds: [GrantRunKind::Tool].into_iter().collect(),
        tools: ["other-tool".to_owned()].into_iter().collect(),
        expires_at: None,
        server_id: "srv".into(),
    };
    grants.put(&wrong_tool).unwrap();
    assert!(
        !grants
            .check(reference, GrantRunKind::Tool, Some("srv"), None, &now)
            .unwrap()
    );

    // Matching tool grant authorizes; a different run kind still does not.
    let grant = soyo_core::credentials::CredentialGrant {
        grant_id: uuid::Uuid::now_v7(),
        reference,
        workspaces: Default::default(),
        run_kinds: [GrantRunKind::Tool].into_iter().collect(),
        tools: ["srv".to_owned()].into_iter().collect(),
        expires_at: None,
        server_id: "srv".into(),
    };
    grants.put(&grant).unwrap();
    let resolved = store
        .resolve_granted(
            reference,
            &scope,
            &grants,
            GrantRunKind::Tool,
            Some("srv"),
            None,
        )
        .await
        .unwrap();
    let CredentialValue::Secret(value) = resolved.value else {
        panic!("wrong kind")
    };
    assert_eq!(value.expose(), "granted-secret");
    assert!(
        store
            .resolve_granted(
                reference,
                &scope,
                &grants,
                GrantRunKind::Subagent,
                Some("srv"),
                None,
            )
            .await
            .is_err()
    );

    // Workspace-bound grant only applies to that workspace. Ids are `ws_` +
    // 64 lowercase hex (the workspace identity digest shape).
    let ws_id = format!("ws_{}", "a".repeat(64));
    let other_ws = format!("ws_{}", "b".repeat(64));
    let ws_grant = soyo_core::credentials::CredentialGrant {
        grant_id: uuid::Uuid::now_v7(),
        reference,
        workspaces: [ws_id.clone()].into_iter().collect(),
        run_kinds: [GrantRunKind::Tool].into_iter().collect(),
        tools: Default::default(),
        expires_at: None,
        server_id: "srv".into(),
    };
    grants.put(&ws_grant).unwrap();
    assert!(
        grants
            .check(reference, GrantRunKind::Tool, None, Some(&ws_id), &now)
            .unwrap()
    );
    assert!(
        !grants
            .check(reference, GrantRunKind::Tool, None, Some(&other_ws), &now)
            .unwrap()
    );
    assert!(
        !grants
            .check(reference, GrantRunKind::Tool, None, None, &now)
            .unwrap()
    );

    drop(directory);
}

/// G-03: the grant's `server_id` is part of the gate — a grant written for a
/// different server never authorizes a scope-bound resolve.
#[tokio::test]
async fn resolve_granted_rejects_a_grant_bound_to_another_server() {
    let (_directory, store, _) = backend_store();
    let scope = scope("srv");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::Secret(SecretValue::new("server-bound").unwrap()),
        )
        .await
        .unwrap();
    let grants = GrantStore::open(store.protected_path()).unwrap();
    grants
        .put(&soyo_core::credentials::CredentialGrant {
            grant_id: uuid::Uuid::now_v7(),
            reference,
            workspaces: Default::default(),
            run_kinds: [GrantRunKind::Tool].into_iter().collect(),
            tools: Default::default(),
            expires_at: None,
            server_id: "other".into(),
        })
        .unwrap();
    assert_eq!(
        store
            .resolve_granted(reference, &scope, &grants, GrantRunKind::Tool, None, None)
            .await
            .unwrap_err()
            .0
            .code,
        "credential_grant_denied"
    );

    // The same grant passes once it names the credential's own server.
    grants.list().unwrap().into_iter().for_each(|grant| {
        grants.remove(grant.grant_id).unwrap();
    });
    grants
        .put(&soyo_core::credentials::CredentialGrant {
            grant_id: uuid::Uuid::now_v7(),
            reference,
            workspaces: Default::default(),
            run_kinds: [GrantRunKind::Tool].into_iter().collect(),
            tools: Default::default(),
            expires_at: None,
            server_id: "srv".into(),
        })
        .unwrap();
    store
        .resolve_granted(reference, &scope, &grants, GrantRunKind::Tool, None, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn expired_grant_never_applies_and_revoke_drops_grants() {
    let (_directory, store, _) = backend_store();
    let scope = scope("srv");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::Secret(SecretValue::new("short-lived").unwrap()),
        )
        .await
        .unwrap();
    let grants = GrantStore::open(store.protected_path()).unwrap();
    let expired = soyo_core::credentials::CredentialGrant {
        grant_id: uuid::Uuid::now_v7(),
        reference,
        workspaces: Default::default(),
        run_kinds: [GrantRunKind::Tool].into_iter().collect(),
        tools: Default::default(),
        expires_at: Some("2000-01-01T00:00:00Z".into()),
        server_id: "srv".into(),
    };
    grants.put(&expired).unwrap();
    let now = soyo_core::credentials::now_rfc3339();
    assert!(
        !grants
            .check(reference, GrantRunKind::Tool, None, None, &now)
            .unwrap()
    );
    assert!(
        store
            .resolve_granted(reference, &scope, &grants, GrantRunKind::Tool, None, None)
            .await
            .is_err()
    );

    // Revoke drops the grant records alongside the tombstone.
    let removed = store.revoke(reference, &scope).await.unwrap();
    assert!(removed >= 1);
    assert!(grants.list().unwrap().is_empty());
    assert_eq!(
        store.resolve(reference, &scope).await.unwrap_err().0.code,
        "credential_revoked"
    );
}

#[tokio::test]
async fn rotate_secret_keeps_reference_bumps_revision_and_fails_oauth() {
    let (_directory, store, secrets) = backend_store();
    let scope = scope("srv");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::Secret(SecretValue::new("value-v1").unwrap()),
        )
        .await
        .unwrap();
    let revision = store
        .rotate_secret(reference, &scope, SecretValue::new("value-v2").unwrap())
        .await
        .unwrap();
    assert_eq!(revision, 2);
    let resolved = store.resolve(reference, &scope).await.unwrap();
    assert_eq!(resolved.metadata.revision, 2);
    let CredentialValue::Secret(value) = resolved.value else {
        panic!("wrong kind")
    };
    assert_eq!(value.expose(), "value-v2");
    // Both old and new remain registered for redaction.
    let known = secrets.snapshot().unwrap();
    assert!(known.contains(&"value-v1".to_owned()) && known.contains(&"value-v2".to_owned()));

    // OAuth credentials do not rotate in place.
    let oauth_ref = store
        .create(
            scope.clone(),
            CredentialValue::oauth(oauth("oauth-access-token", "oauth-refresh-token")),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .rotate_secret(
                oauth_ref,
                &scope,
                SecretValue::new("unused-rotate-value").unwrap()
            )
            .await
            .unwrap_err()
            .0
            .code,
        "credential_kind"
    );
    // Revoked cannot rotate.
    store.revoke(reference, &scope).await.unwrap();
    assert_eq!(
        store
            .rotate_secret(reference, &scope, SecretValue::new("value-v3").unwrap())
            .await
            .unwrap_err()
            .0
            .code,
        "credential_revoked"
    );
}

#[tokio::test]
async fn file_backend_zero_drift_revoked_record_has_no_material() {
    let (_directory, store, _) = store();
    let scope = scope("one");
    let reference = store
        .create(
            scope.clone(),
            CredentialValue::Secret(SecretValue::new("drift-check").unwrap()),
        )
        .await
        .unwrap();
    store.revoke(reference, &scope).await.unwrap();
    // The tombstone keeps metadata but the on-disk record must not carry the
    // secret material — the historical invariant `revoked == material.is_none()`.
    let raw =
        std::fs::read_to_string(store.protected_path().join(format!("{reference}.json"))).unwrap();
    assert!(!raw.contains("drift-check"));
    let record: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(record["metadata"]["revoked"], true);
    assert!(record.get("material").is_none() || record["material"].is_null());
}

// ---- F-13 D-113 path (b): remote bearer tokens -----------------------------

#[tokio::test]
async fn remote_token_issue_verify_and_revoke_is_fail_closed() {
    let (directory, store, _) = backend_store();
    let endpoint = "https://helper.example.invalid:8443";
    let issued = store.issue_remote_token(endpoint, 30).await.unwrap();
    let token = issued.token.expose().to_owned();
    assert!(token.starts_with("soyo_rt_"));
    assert_eq!(store.verify_remote_token(&token).unwrap(), issued.reference);

    // Only the digest is persisted: no record byte may contain the token.
    for entry in std::fs::read_dir(store.protected_path()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() && path.extension().is_some_and(|ext| ext == "json") {
            let raw = std::fs::read_to_string(&path).unwrap();
            assert!(
                !raw.contains(&token),
                "plaintext token leaked into {path:?}"
            );
        }
    }
    let grants = GrantStore::open(store.protected_path()).unwrap();
    let stored = grants.list().unwrap();
    assert_eq!(stored.len(), 1);
    assert!(stored[0].run_kinds.contains(&GrantRunKind::Remote));
    assert!(stored[0].expires_at.is_some());

    // Audit journal records issuance and later denials without the token.
    let audit = std::fs::read_to_string(store.protected_path().join("audit.log")).unwrap();
    assert!(audit.contains("remote_token_issue"));
    assert!(!audit.contains(&token));

    // Unknown values fail closed.
    assert_eq!(
        store
            .verify_remote_token("soyo_rt_not-a-token")
            .unwrap_err()
            .0
            .code,
        "helper_unauthorized"
    );
    assert_eq!(
        store.verify_remote_token("").unwrap_err().0.code,
        "helper_unauthorized"
    );

    // Revocation removes the digest and the grant; the old token stops
    // verifying instead of resurrecting.
    assert_eq!(
        store.revoke(issued.reference, &issued.scope).await.unwrap(),
        1
    );
    assert_eq!(
        store.verify_remote_token(&token).unwrap_err().0.code,
        "helper_unauthorized"
    );
    assert!(grants.list().unwrap().is_empty());
    drop(directory);
}

#[tokio::test]
async fn remote_token_expired_or_wrong_kind_grant_denies_but_still_fails_closed() {
    let (_directory, store, _) = backend_store();
    let issued = store
        .issue_remote_token("http://127.0.0.1:7101", 1)
        .await
        .unwrap();
    let token = issued.token.expose().to_owned();
    let grants = GrantStore::open(store.protected_path()).unwrap();

    // Replace the issued grant with an expired one: the digest still matches,
    // so the error names the grant instead of a generic unauthorized.
    grants.remove(issued.grant_id).unwrap();
    let mut expired = soyo_core::credentials::CredentialGrant {
        grant_id: uuid::Uuid::now_v7(),
        reference: issued.reference,
        workspaces: Default::default(),
        run_kinds: [GrantRunKind::Remote].into_iter().collect(),
        tools: Default::default(),
        expires_at: Some("2000-01-01T00:00:00Z".into()),
        server_id: "remote".into(),
    };
    grants.put(&expired).unwrap();
    assert_eq!(
        store.verify_remote_token(&token).unwrap_err().0.code,
        "credential_grant_denied"
    );

    // A grant for another run kind never authorizes remote access.
    grants.remove(expired.grant_id).unwrap();
    expired.grant_id = uuid::Uuid::now_v7();
    expired.expires_at = None;
    expired.run_kinds = [GrantRunKind::Tool].into_iter().collect();
    grants.put(&expired).unwrap();
    assert_eq!(
        store.verify_remote_token(&token).unwrap_err().0.code,
        "credential_grant_denied"
    );
}

#[tokio::test]
async fn remote_token_lifetime_is_bounded() {
    let (_directory, store, _) = backend_store();
    for days in [0, soyo_core::config::MAX_TOKEN_TTL_DAYS + 1] {
        assert_eq!(
            store
                .issue_remote_token("https://helper.example.invalid", days)
                .await
                .unwrap_err()
                .0
                .code,
            "invalid_credential"
        );
    }
}
