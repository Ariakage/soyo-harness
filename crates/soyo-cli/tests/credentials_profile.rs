//! G-01 end-to-end regression for the model profile `api_key_ref`
//! indirection (D-097), exercised entirely through the CLI: `credentials
//! import` mints a key bound to the profile scope (`server_id = profile-<name>`
//! — `profile.<name>` previously failed the `valid_server_id` charset check at
//! scope construction, so no `api_key_ref` profile could ever build a model),
//! `credentials grant --run-kind profile` (or a `[[credentials.grants]]`
//! entry) authorizes it, and the run then authenticates the model through the
//! `GrantRunKind::Profile` gate. Each case uses its own HOME so the helper
//! daemon (which reads the config at start) never mixes states.
#[path = "../../soyo-core/tests/fixtures/http_support/mod.rs"]
mod fixture;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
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

/// Write the config. With `reference` set the profile authenticates via
/// `api_key_ref`; without it the profile is inert (`auth = "none"`) so the
/// import command can bind the scope in a second step, mirroring the real
/// provisioning order.
fn write_config(
    root: &Path,
    base_url: &str,
    reference: Option<&str>,
    grant_server: Option<&str>,
) -> PathBuf {
    let (auth, key) = match reference {
        Some(reference) => ("bearer", format!("api_key_ref = \"{reference}\"\n")),
        None => ("none", String::new()),
    };
    let mut config = format!(
        "schema_version = 1\n\
         [defaults]\n\
         profile = \"test\"\n\
         [profiles.test]\n\
         protocol = \"openai-chat-completions\"\n\
         base_url = \"{base_url}\"\n\
         model = \"fixture\"\n\
         auth = \"{auth}\"\n\
         {key}\
         context_window_tokens = 128000\n\
         stream = false\n"
    );
    if let (Some(reference), Some(server)) = (reference, grant_server) {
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

fn json_value(output: &std::process::Output) -> serde_json::Value {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .unwrap_or_else(|| panic!("no JSON output: {}", text(output)))
}

fn text(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Import the profile key through the CLI, asserting the minted scope names
/// the profile and the base URL.
fn import_profile(root: &Path, home: &Path, config: &Path, base_url: &str) -> String {
    let output = command(root, home)
        .arg("--config")
        .arg(config)
        .env("PROFILE_KEY", "profile-test-key")
        .args([
            "--output",
            "json",
            "credentials",
            "import",
            "test",
            "--from-env",
            "PROFILE_KEY",
            "--approve-scopes",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "import failed: {}", text(&output));
    let reference = json_value(&output)["data"]["reference"]
        .as_str()
        .expect("import did not report a reference")
        .to_owned();
    let listed = command(root, home)
        .arg("--config")
        .arg(config)
        .args(["--output", "json", "credentials", "list"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    let listing = String::from_utf8_lossy(&listed.stdout);
    assert!(
        listing.contains("profile-test") && listing.contains(base_url),
        "imported scope does not bind the profile server id and base url: {listing}"
    );
    reference
}

fn grant_profile(
    root: &Path,
    home: &Path,
    config: &Path,
    reference: &str,
    server_id: Option<&str>,
) -> std::process::Output {
    let mut command = command(root, home);
    command
        .arg("--config")
        .arg(config)
        .args(["--output", "json", "credentials", "grant"])
        .arg(reference)
        .args(["--run-kind", "profile"]);
    if let Some(server_id) = server_id {
        command.args(["--server-id", server_id]);
    }
    command.output().unwrap()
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

#[test]
fn profile_api_key_ref_scope_uses_a_valid_server_id_charset() {
    assert!(
        soyo_core::credentials::CredentialScope::for_mcp(
            "profile-test",
            "http://127.0.0.1:1",
            Default::default(),
        )
        .is_ok()
    );
    // The historical spelling is rejected by `valid_server_id` — this is the
    // exact construction that made every `api_key_ref` profile fail closed.
    assert!(
        soyo_core::credentials::CredentialScope::for_mcp(
            "profile.test",
            "http://127.0.0.1:1",
            Default::default(),
        )
        .is_err()
    );
}

#[test]
fn profile_api_key_ref_is_denied_without_a_grant() {
    let root = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let url = fixture_server();
    let inert = write_config(root.path(), &url, None, None);
    let reference = import_profile(root.path(), home.path(), &inert, &url);
    let config = write_config(root.path(), &url, Some(&reference), None);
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
    let inert = write_config(root.path(), &url, None, None);
    let reference = import_profile(root.path(), home.path(), &inert, &url);
    let granted = grant_profile(root.path(), home.path(), &inert, &reference, None);
    assert!(granted.status.success(), "grant failed: {}", text(&granted));
    let config = write_config(root.path(), &url, Some(&reference), None);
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
    let inert = write_config(root.path(), &url, None, None);
    let reference = import_profile(root.path(), home.path(), &inert, &url);
    let granted = grant_profile(
        root.path(),
        home.path(),
        &inert,
        &reference,
        Some("profile-other"),
    );
    assert!(granted.status.success(), "grant failed: {}", text(&granted));
    let config = write_config(root.path(), &url, Some(&reference), None);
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
    let inert = write_config(root.path(), &url, None, None);
    let reference = import_profile(root.path(), home.path(), &inert, &url);
    // G-02: the host-configured grant alone authorizes — no persisted record
    // and no `grant-list` materialization involved.
    let config = write_config(root.path(), &url, Some(&reference), Some("profile-test"));
    let output = run_cli(root.path(), home.path(), &config);
    assert!(
        output.status.success(),
        "config-grant run failed: {}",
        text(&output)
    );
}
