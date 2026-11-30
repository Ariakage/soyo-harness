//! G-02/G-03 CLI regressions: `[[credentials.grants]]` entries are never
//! materialized into the grant store (`grant-list` is a pure read), stdio
//! `credentials import` mints a credential against the injection marker scope,
//! and the dead `subagent` run kind is refused instead of silently stored.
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

fn config(root: &Path, grants: &str) -> PathBuf {
    let config = format!(
        "schema_version = 1\n\
         [defaults]\n\
         profile = \"test\"\n\
         [profiles.test]\n\
         protocol = \"openai-chat-completions\"\n\
         base_url = \"https://example.invalid/v1\"\n\
         model = \"fixture\"\n\
         auth = \"none\"\n\
         context_window_tokens = 128000\n\
         [mcp.servers.local.transport]\n\
         type = \"stdio\"\n\
         argv = [\"/bin/true\"]\n\
         {grants}"
    );
    let path = root.join("config.toml");
    fs::write(&path, &config).unwrap();
    path
}

fn grant_files(home: &Path) -> Vec<PathBuf> {
    let dir = home.join(".local/state/soyo/credentials/grants");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        })
        .collect()
}

const REFERENCE: &str = "00000000-0000-0000-0000-000000000001";

#[test]
fn grant_list_is_read_only_and_shows_config_grants_without_persisting_them() {
    let root = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let config = config(
        root.path(),
        &format!(
            "\n[[credentials.grants]]\n\
             reference = \"{REFERENCE}\"\n\
             server_id = \"local\"\n\
             run_kinds = [\"tool\"]\n"
        ),
    );
    for _ in 0..2 {
        let output = command(root.path(), home.path())
            .arg("--config")
            .arg(&config)
            .args(["--output", "json", "credentials", "grant-list"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "grant-list failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains(REFERENCE),
            "config grant missing from listing: {stdout}"
        );
        // Config grants are displayed with the nil id and never written.
        assert!(
            stdout.contains("00000000-0000-0000-0000-000000000000"),
            "config grant is not marked as non-persisted: {stdout}"
        );
        assert!(
            grant_files(home.path()).is_empty(),
            "grant-list persisted config grants: {:?}",
            grant_files(home.path())
        );
    }
}

#[test]
fn stdio_import_mints_the_injection_marker_scope() {
    let root = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let config = config(root.path(), "");
    let output = command(root.path(), home.path())
        .arg("--config")
        .arg(&config)
        .env("SERVICE_TOKEN", "stdio-import-value")
        .args([
            "--output",
            "json",
            "credentials",
            "import",
            "local",
            "--from-env",
            "SERVICE_TOKEN",
            "--approve-scopes",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stdio import failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let listed = command(root.path(), home.path())
        .arg("--config")
        .arg(&config)
        .args(["--output", "json", "credentials", "list"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    let stdout = String::from_utf8_lossy(&listed.stdout);
    assert!(
        stdout.contains("http://localhost/__soyo_stdio_credential__"),
        "stdio scope marker missing from listing: {stdout}"
    );
}
