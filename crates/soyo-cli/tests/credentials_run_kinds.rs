//! G-03 CLI regression: the `subagent` run kind has no evaluation path (child
//! agents do not assemble MCP), so `credentials grant --run-kind subagent` is
//! refused instead of storing a grant that can never authorize anything; the
//! evaluated kinds (profile here) remain accepted.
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

fn config(root: &Path) -> PathBuf {
    // An enabled HTTP server is enough to bind an import scope; no dialing
    // happens during import.
    let config = "schema_version = 1\n\
         [defaults]\n\
         profile = \"test\"\n\
         [profiles.test]\n\
         protocol = \"openai-chat-completions\"\n\
         base_url = \"https://example.invalid/v1\"\n\
         model = \"fixture\"\n\
         auth = \"none\"\n\
         context_window_tokens = 128000\n\
         [mcp.servers.remote.transport]\n\
         type = \"http\"\n\
         endpoint = \"https://example.invalid/mcp\"\n";
    let path = root.join("config.toml");
    fs::write(&path, config).unwrap();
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

fn import(root: &Path, home: &Path, config: &Path) -> String {
    let output = command(root, home)
        .arg("--config")
        .arg(config)
        .env("REMOTE_TOKEN", "run-kind-test-value")
        .args([
            "--output",
            "json",
            "credentials",
            "import",
            "remote",
            "--from-env",
            "REMOTE_TOKEN",
            "--approve-scopes",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "import failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| {
            serde_json::from_str::<serde_json::Value>(line)
                .ok()
                .and_then(|value| value["data"]["reference"].as_str().map(str::to_owned))
        })
        .expect("import did not report a reference")
}

#[test]
fn subagent_run_kind_is_refused_while_evaluated_kinds_are_accepted() {
    let root = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let config = config(root.path());
    let reference = import(root.path(), home.path(), &config);

    let refused = command(root.path(), home.path())
        .arg("--config")
        .arg(&config)
        .args(["--output", "json", "credentials", "grant"])
        .arg(&reference)
        .args(["--run-kind", "subagent"])
        .output()
        .unwrap();
    assert!(!refused.status.success(), "subagent grant was accepted");
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&refused.stdout),
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(
        combined.contains("subagent"),
        "refusal does not name the dead run kind: {combined}"
    );
    assert!(
        grant_files(home.path()).is_empty(),
        "refused grant was persisted: {:?}",
        grant_files(home.path())
    );

    // Positive control: an evaluated kind persists normally.
    let accepted = command(root.path(), home.path())
        .arg("--config")
        .arg(&config)
        .args(["--output", "json", "credentials", "grant"])
        .arg(&reference)
        .args(["--run-kind", "profile"])
        .output()
        .unwrap();
    assert!(
        accepted.status.success(),
        "profile grant failed: {}{}",
        String::from_utf8_lossy(&accepted.stdout),
        String::from_utf8_lossy(&accepted.stderr)
    );
    assert_eq!(grant_files(home.path()).len(), 1);
}
