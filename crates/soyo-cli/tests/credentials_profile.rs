//! G-01 end-to-end regression for the model profile `api_key_ref`
//! indirection (D-097): the scope server id is `profile-<name>` (a
//! `valid_server_id`; `profile.<name>` previously failed the charset check at
//! scope construction, so no `api_key_ref` profile could ever build a model),
//! and resolution goes through the `GrantRunKind::Profile` scoped-grant gate.
//! Each case uses its own HOME so the helper daemon (which reads the config at
//! start) never mixes states.
#[path = "../../soyo-core/tests/fixtures/http_support/mod.rs"]
mod fixture;
use soyo_core::credentials::{
    CredentialGrant, CredentialRef, CredentialScope, CredentialStore, CredentialValue,
    GrantRunKind, GrantStore, SecretRegistry, SecretValue,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
};
use tempfile::TempDir;

fn command(root: &Path, home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_soyo"));
    command
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .current_dir(root)
        .stdin(Stdio::null());
    command
}

fn write_config(
    root: &Path,
    base_url: &str,
    reference: &str,
    grant_server: Option<&str>,
) -> PathBuf {
    let mut config = format!(
        "schema_version = 1\n\
         [defaults]\n\
         profile = \"test\"\n\
         [profiles.test]\n\
         protocol = \"openai-chat-completions\"\n\
         base_url = \"{base_url}\"\n\
         model = \"fixture\"\n\
         auth = \"bearer\"\n\
         api_key_ref = \"{reference}\"\n\
         context_window_tokens = 128000\n\
         stream = false\n"
    );
    if let Some(server) = grant_server {
        config.push_str(&format!(
            "\n[[credentials.grants]]\n\
             reference = \"{reference}\"\n\
             server_id = \"{server}\"\n\
             run_kinds = [\"profile\"]\n"
        ));
    }
    let path = root.join("config.toml");
    fs::write(&path, &config).unwrap();
    path
}

fn final_response() -> String {
    serde_json::json!({"choices":[{"index":0,"finish_reason":"stop","message":{"role":"assistant","content":"done"}}]}).to_string()
}

fn fixture_server() -> String {
    fixture::server(vec![
        ("application/json", final_response()),
        ("application/json", final_response()),
        ("application/json", final_response()),
    ])
    .unwrap()
    .0
}

/// Seed the file-backend credential store at the default state location
/// (`$HOME/.local/state/soyo/credentials`) with the profile key bound to the
/// exact `profile-test` scope.
fn seed_profile_key(home: &Path, base_url: &str) -> CredentialRef {
    let state = home.join(".local/state/soyo");
    // `IndexDir::open` creates only the final component; the XDG parents must
    // already exist (the CLI's own credentials commands do the same).
    fs::create_dir_all(&state).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let store = CredentialStore::open(
            state.join("credentials"),
            Arc::new(SecretRegistry::default()),
        )
        .unwrap();
        let scope = CredentialScope::for_mcp("profile-test", base_url, Default::default()).unwrap();
        store
            .create(
                scope,
                CredentialValue::Secret(SecretValue::new("profile-test-key").unwrap()),
            )
            .await
            .unwrap()
    })
}

fn grants(home: &Path) -> GrantStore {
    GrantStore::open(&home.join(".local/state/soyo/credentials")).unwrap()
}

fn persisted_grant(reference: CredentialRef, server_id: &str) -> CredentialGrant {
    CredentialGrant {
        grant_id: uuid::Uuid::now_v7(),
        reference,
        workspaces: Default::default(),
        run_kinds: [GrantRunKind::Profile].into_iter().collect(),
        tools: Default::default(),
        expires_at: None,
        server_id: server_id.into(),
    }
}

fn run_cli(root: &Path, home: &Path, config: &Path) -> std::process::Output {
    command(root, home)
        .arg("--config")
        .arg(config)
        .args([
            "--output",
            "json",
            "run",
            "Reply with the single word: done",
        ])
        .output()
        .unwrap()
}

fn text(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn profile_api_key_ref_scope_uses_a_valid_server_id_charset() {
    assert!(
        CredentialScope::for_mcp("profile-test", "http://127.0.0.1:1", Default::default()).is_ok()
    );
    // The historical spelling is rejected by `valid_server_id` — this is the
    // exact construction that made every `api_key_ref` profile fail closed.
    assert!(
        CredentialScope::for_mcp("profile.test", "http://127.0.0.1:1", Default::default()).is_err()
    );
}

#[test]
fn profile_api_key_ref_is_denied_without_a_grant() {
    let root = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let url = fixture_server();
    let reference = seed_profile_key(home.path(), &url);
    let config = write_config(root.path(), &url, &reference.to_string(), None);
    let output = run_cli(root.path(), home.path(), &config);
    assert!(!output.status.success(), "run succeeded without a grant");
    assert!(
        text(&output).contains("credential_grant_denied"),
        "unexpected failure shape: {}",
        text(&output)
    );
}

#[test]
fn profile_api_key_ref_is_authorized_by_a_persisted_profile_grant() {
    let root = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let url = fixture_server();
    let reference = seed_profile_key(home.path(), &url);
    grants(home.path())
        .put(&persisted_grant(reference, "profile-test"))
        .unwrap();
    let config = write_config(root.path(), &url, &reference.to_string(), None);
    let output = run_cli(root.path(), home.path(), &config);
    assert!(
        output.status.success(),
        "run with grant failed: {}",
        text(&output)
    );
}

#[test]
fn profile_api_key_ref_ignores_a_grant_bound_to_another_server() {
    let root = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let url = fixture_server();
    let reference = seed_profile_key(home.path(), &url);
    grants(home.path())
        .put(&persisted_grant(reference, "profile-other"))
        .unwrap();
    let config = write_config(root.path(), &url, &reference.to_string(), None);
    let output = run_cli(root.path(), home.path(), &config);
    assert!(!output.status.success(), "wrong-server grant authorized");
    assert!(
        text(&output).contains("credential_grant_denied"),
        "unexpected failure shape: {}",
        text(&output)
    );
}

#[test]
fn profile_api_key_ref_is_authorized_by_a_host_config_grant() {
    let root = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let url = fixture_server();
    let reference = seed_profile_key(home.path(), &url);
    // G-02: the host-configured grant alone authorizes — no persisted record
    // and no `grant-list` materialization involved.
    let config = write_config(
        root.path(),
        &url,
        &reference.to_string(),
        Some("profile-test"),
    );
    let output = run_cli(root.path(), home.path(), &config);
    assert!(
        output.status.success(),
        "config-grant run failed: {}",
        text(&output)
    );
}
