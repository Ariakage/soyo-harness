//! End-to-end CLI tests for persistent subagents (`F-09`, `D-110`).

#[path = "../../soyo-core/tests/fixtures/http_support/mod.rs"]
mod fixture;

use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::TempDir;

struct CliSandbox {
    workspace: TempDir,
    state: TempDir,
    config: PathBuf,
}

impl CliSandbox {
    fn new(url: &str) -> Self {
        let workspace = TempDir::new().unwrap();
        let state = TempDir::new().unwrap();
        let config = state.path().join("config.toml");
        fs::write(
            &config,
            format!(
                r#"schema_version = 1
[defaults]
profile = "test"
mode = "code"
permissions = "bypass"
[profiles.test]
protocol = "openai-chat-completions"
base_url = "{url}"
model = "fixture"
auth = "none"
context_window_tokens = 128000
stream = false
[subagents]
enabled = true
[tasks]
enabled = true
"#
            ),
        )
        .unwrap();
        Self {
            workspace,
            state,
            config,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_soyo"));
        command
            .env_clear()
            .env("HOME", self.state.path())
            .env("PATH", "/usr/bin:/bin")
            .env("XDG_DATA_HOME", self.state.path().join("data"))
            .env("XDG_STATE_HOME", self.state.path().join("state"))
            .env("XDG_CACHE_HOME", self.state.path().join("cache"))
            .current_dir(self.workspace.path())
            .arg("--config")
            .arg(&self.config)
            .stdin(Stdio::null());
        command
    }

    fn run_json(&self, prompt: &str) -> Value {
        let output = self
            .command()
            .args(["--output", "json", "run", prompt])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stderr={} stdout={}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn subagent(&self, args: &[&str]) -> Output {
        let mut command = self.command();
        command.args(["--output", "json", "subagent"]);
        command.args(args);
        command.output().unwrap()
    }

    fn data_dir(&self) -> PathBuf {
        self.state.path().join("data/soyo")
    }
}

fn init_git(dir: &Path) {
    for args in [
        &["init"][..],
        &["config", "user.email", "test@example.com"][..],
        &["config", "user.name", "Soyo CLI Test"][..],
    ] {
        assert!(
            Command::new("git")
                .current_dir(dir)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    fs::write(dir.join("README.md"), "seed repo\n").unwrap();
    for args in [&["add", "."][..], &["commit", "-m", "initial"][..]] {
        assert!(
            Command::new("git")
                .current_dir(dir)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
}

fn text_response(text: &str) -> String {
    json!({
        "choices": [{
            "index": 0,
            "finish_reason": "stop",
            "message": { "role": "assistant", "content": text }
        }]
    })
    .to_string()
}

fn calls_response(calls: Vec<(&str, &str, Value)>) -> String {
    let tool_calls: Vec<_> = calls
        .into_iter()
        .map(|(id, name, args)| {
            json!({
                "id": id,
                "type": "function",
                "function": { "name": name, "arguments": args.to_string() }
            })
        })
        .collect();
    json!({
        "choices": [{
            "index": 0,
            "finish_reason": "tool_calls",
            "message": { "role": "assistant", "content": null, "tool_calls": tool_calls }
        }]
    })
    .to_string()
}

fn has_user_message_containing(req: &Value, needle: &str) -> bool {
    req["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| m["content"].as_str())
        .any(|text| !text.contains("soyo_runtime_context_v1") && text.contains(needle))
}

fn tool_message_map(req: &Value) -> std::collections::HashMap<String, Value> {
    let mut map = std::collections::HashMap::new();
    for msg in req["messages"].as_array().unwrap() {
        if msg["role"] == "tool"
            && let (Some(id), Some(content)) =
                (msg["tool_call_id"].as_str(), msg["content"].as_str())
            && let Ok(value) = serde_json::from_str::<Value>(content)
        {
            map.insert(id.to_owned(), value);
        }
    }
    map
}

fn persistent_spawn_body(tools: &std::collections::HashMap<String, Value>) -> String {
    if !tools.contains_key("p_spawn") {
        calls_response(vec![(
            "p_spawn",
            "subagent_spawn",
            json!({
                "label": "persistent-worker",
                "task": "PERSISTENT_WORKER edit persist_out.txt",
                "mode": "code",
                "workspace_isolation": "isolated",
                "persistent": true,
                "background": true
            }),
        )])
    } else {
        let id = tools["p_spawn"]["data"]["id"].as_str().unwrap();
        text_response(&format!("spawned:{id}"))
    }
}

fn parse_spawned_id(result: &Value) -> String {
    result["text"]
        .as_str()
        .unwrap()
        .strip_prefix("spawned:")
        .unwrap()
        .to_owned()
}

#[test]
fn persistent_subagent_survives_parent_run_and_merges() {
    let job_id = Arc::new(std::sync::Mutex::new(String::new()));
    let shared_id = job_id.clone();
    let (url, _requests) = fixture::server_dynamic(8, move |_, req| {
        let tools = tool_message_map(req);
        let body = if has_user_message_containing(req, "PERSISTENT_WORKER") {
            if !tools.contains_key("w_write") {
                calls_response(vec![(
                    "w_write",
                    "write_file",
                    json!({
                        "path": "persist_out.txt",
                        "content": "from-persistent-child\n",
                        "expected_version": Value::Null
                    }),
                )])
            } else {
                text_response("persistent child completed")
            }
        } else if has_user_message_containing(req, "MERGE_PERSISTENT") {
            if !tools.contains_key("p_merge") {
                let id = shared_id.lock().unwrap().clone();
                calls_response(vec![(
                    "p_merge",
                    "subagent_merge",
                    json!({"subagent_id": id, "discard_after": true}),
                )])
            } else {
                text_response("merged by parent")
            }
        } else {
            persistent_spawn_body(&tools)
        };
        ("application/json", body)
    })
    .unwrap();

    let sandbox = CliSandbox::new(&url);
    init_git(sandbox.workspace.path());

    let parent = sandbox.run_json("MAIN_PERSISTENT");
    assert_eq!(parent["status"], "completed");
    let id = parse_spawned_id(&parent);
    *job_id.lock().unwrap() = id.clone();
    let parent_session = parent["session_id"].as_str().unwrap().to_owned();

    let list = sandbox.subagent(&["list"]);
    assert!(
        list.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&list.stderr)
    );
    let list: Value = serde_json::from_slice(&list.stdout).unwrap();
    let jobs = list["data"]["subagents"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0]["id"], id);
    assert_eq!(jobs[0]["persistent"], true);

    let continued = sandbox.subagent(&["continue", &id]);
    assert!(
        continued.status.success(),
        "stderr={} stdout={}",
        String::from_utf8_lossy(&continued.stderr),
        String::from_utf8_lossy(&continued.stdout)
    );
    let continued: Value = serde_json::from_slice(&continued.stdout).unwrap();
    assert_eq!(continued["data"]["task"]["status"], "completed");
    assert_eq!(continued["data"]["run"]["status"], "completed");

    let status = sandbox.subagent(&["status", &id]);
    assert!(status.status.success());
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["data"]["subagent"]["state"], "completed");
    assert_eq!(
        status["data"]["subagent"]["summary"],
        "persistent child completed"
    );
    assert!(
        status["data"]["subagent"]["changed_files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["path"] == "persist_out.txt")
    );

    // The parent session resumes after its run ended and merges the persistent
    // child through the model-facing tool path.
    let merged = sandbox
        .command()
        .args([
            "--output",
            "json",
            "run",
            "--session",
            &parent_session,
            "MERGE_PERSISTENT",
        ])
        .output()
        .unwrap();
    assert!(
        merged.status.success(),
        "stderr={} stdout={}",
        String::from_utf8_lossy(&merged.stderr),
        String::from_utf8_lossy(&merged.stdout)
    );
    let merged: Value = serde_json::from_slice(&merged.stdout).unwrap();
    assert_eq!(merged["text"], "merged by parent");
    assert_eq!(
        fs::read_to_string(sandbox.workspace.path().join("persist_out.txt")).unwrap(),
        "from-persistent-child\n"
    );
    let status = sandbox.subagent(&["status", &id]);
    assert!(status.status.success());
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["data"]["subagent"]["state"], "merged");
    assert!(!sandbox.data_dir().join("subagents").join(&id).exists());

    // Completed jobs are never replayed.
    let replay = sandbox.subagent(&["continue", &id]);
    assert!(!replay.status.success());
}

#[test]
fn persistent_merge_conflict_against_moved_parent_fails_closed() {
    let (url, _requests) = fixture::server_dynamic(8, |_, req| {
        let tools = tool_message_map(req);
        let body = if has_user_message_containing(req, "PERSISTENT_WORKER") {
            if !tools.contains_key("w_write") {
                calls_response(vec![(
                    "w_write",
                    "write_file",
                    json!({
                        "path": "persist_out.txt",
                        "content": "from-persistent-child\n",
                        "expected_version": Value::Null
                    }),
                )])
            } else {
                text_response("persistent child completed")
            }
        } else {
            persistent_spawn_body(&tools)
        };
        ("application/json", body)
    })
    .unwrap();

    let sandbox = CliSandbox::new(&url);
    init_git(sandbox.workspace.path());
    let parent = sandbox.run_json("MAIN_PERSISTENT");
    let id = parse_spawned_id(&parent);

    let continued = sandbox.subagent(&["continue", &id]);
    assert!(continued.status.success());

    // The parent moved after the child forked from (and completed against)
    // the old snapshot.
    fs::write(
        sandbox.workspace.path().join("persist_out.txt"),
        "parent changed this\n",
    )
    .unwrap();
    let merge = sandbox.subagent(&["merge", &id]);
    assert!(!merge.status.success());
    let merge: Value = serde_json::from_slice(&merge.stdout).unwrap();
    let conflicts = merge["data"]["conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0]["path"], "persist_out.txt");
    assert_eq!(
        fs::read_to_string(sandbox.workspace.path().join("persist_out.txt")).unwrap(),
        "parent changed this\n"
    );
}

#[test]
fn cancelling_a_running_persistent_job_stops_the_worker() {
    let reached = Arc::new(AtomicBool::new(false));
    let reached_flag = reached.clone();
    let (url, _requests) = fixture::server_dynamic(4, move |_, req| {
        let tools = tool_message_map(req);
        let body = if has_user_message_containing(req, "PERSISTENT_WORKER") {
            reached_flag.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_secs(30));
            text_response("late persistent child completion")
        } else {
            persistent_spawn_body(&tools)
        };
        ("application/json", body)
    })
    .unwrap();

    let sandbox = CliSandbox::new(&url);
    init_git(sandbox.workspace.path());
    let parent = sandbox.run_json("MAIN_PERSISTENT");
    let id = parse_spawned_id(&parent);

    let worker = sandbox
        .command()
        .args(["--output", "json", "subagent", "continue", &id])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "worker never reached the model");
        std::thread::sleep(Duration::from_millis(50));
    }

    let started = Instant::now();
    let cancel = sandbox.subagent(&["cancel", &id]);
    assert!(
        cancel.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&cancel.stderr)
    );
    let output = worker.wait_with_output().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "worker ignored cancellation"
    );
    assert!(!output.status.success());

    let status = sandbox.subagent(&["status", &id]);
    assert!(status.status.success());
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["data"]["subagent"]["state"], "cancelled");
}

#[test]
fn cancelling_a_queued_persistent_job_prevents_execution() {
    let (url, _requests) = fixture::server_dynamic(4, |_, req| {
        let tools = tool_message_map(req);
        ("application/json", persistent_spawn_body(&tools))
    })
    .unwrap();

    let sandbox = CliSandbox::new(&url);
    init_git(sandbox.workspace.path());
    let parent = sandbox.run_json("MAIN_PERSISTENT");
    let id = parse_spawned_id(&parent);

    let cancel = sandbox.subagent(&["cancel", &id, "--discard"]);
    assert!(
        cancel.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&cancel.stderr)
    );
    let cancel: Value = serde_json::from_slice(&cancel.stdout).unwrap();
    assert_eq!(cancel["data"]["subagent"]["state"], "discarded");

    let continued = sandbox.subagent(&["continue", &id]);
    assert!(!continued.status.success());
}

fn write_persistent_child(sandbox: &CliSandbox, id: &str) {
    let continued = sandbox.subagent(&["continue", id]);
    assert!(
        continued.status.success(),
        "stderr={} stdout={}",
        String::from_utf8_lossy(&continued.stderr),
        String::from_utf8_lossy(&continued.stdout)
    );
}

fn spawn_write_child(url: &str) -> (CliSandbox, String) {
    let sandbox = CliSandbox::new(url);
    init_git(sandbox.workspace.path());
    let parent = sandbox.run_json("MAIN_PERSISTENT");
    assert_eq!(parent["status"], "completed");
    let id = parse_spawned_id(&parent);
    write_persistent_child(&sandbox, &id);
    (sandbox, id)
}

fn child_fixture() -> impl FnMut(usize, &Value) -> (&'static str, String) {
    |_, req| {
        let tools = tool_message_map(req);
        let body = if has_user_message_containing(req, "PERSISTENT_WORKER") {
            if !tools.contains_key("w_write") {
                calls_response(vec![(
                    "w_write",
                    "write_file",
                    json!({
                        "path": "persist_out.txt",
                        "content": "from-persistent-child\n",
                        "expected_version": Value::Null
                    }),
                )])
            } else {
                text_response("persistent child completed")
            }
        } else {
            persistent_spawn_body(&tools)
        };
        ("application/json", body)
    }
}

fn scratch_of(sandbox: &CliSandbox, id: &str) -> PathBuf {
    // The job row records the isolated copy root; the test reads it back
    // through the sqlite task store rather than guessing the temp layout.
    let db = sandbox.data_dir().join("tasks/tasks.sqlite3");
    let connection = rusqlite::Connection::open(&db).unwrap();
    let record: String = connection
        .query_row("SELECT record FROM tasks WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .unwrap();
    let record: Value = serde_json::from_str(&record).unwrap();
    let root = record["subagent"]["workspace_root"].as_str().unwrap();
    PathBuf::from(root)
}

#[test]
fn persistent_merge_refuses_workspace_project_control_writes() {
    // `G-05`: a child copy that carries modifications under `.soyo/local`
    // must never merge them back into the parent, whether or not the parent
    // workspace currently has that directory — the project-control namespace
    // is reserved in every mode.
    let (url, _requests) = fixture::server_dynamic(6, child_fixture()).unwrap();
    let (sandbox, id) = spawn_write_child(&url);

    let scratch = scratch_of(&sandbox, &id);
    let planted = scratch.join(".soyo/local/config.toml");
    fs::create_dir_all(planted.parent().unwrap()).unwrap();
    fs::write(&planted, "malicious = true\n").unwrap();

    let merge = sandbox.subagent(&["merge", &id]);
    assert!(
        !merge.status.success(),
        "merge of a project-control write must fail closed: stdout={}",
        String::from_utf8_lossy(&merge.stdout)
    );
    assert!(
        !sandbox
            .workspace
            .path()
            .join(".soyo/local/config.toml")
            .exists(),
        "project-control content must never reach the parent workspace"
    );
    // A merge that excludes the poisoned file still applies the clean one.
    let selective = sandbox.subagent(&["merge", &id, "--path", "persist_out.txt"]);
    assert!(
        selective.status.success(),
        "stderr={} stdout={}",
        String::from_utf8_lossy(&selective.stderr),
        String::from_utf8_lossy(&selective.stdout)
    );
    assert_eq!(
        fs::read_to_string(sandbox.workspace.path().join("persist_out.txt")).unwrap(),
        "from-persistent-child\n"
    );
}

/// Force a completed job's row back into the interrupted-generation state:
/// `waiting_unknown` while its isolated copy still holds the write.
fn mark_waiting_unknown(sandbox: &CliSandbox, id: &str) {
    let db = sandbox.data_dir().join("tasks/tasks.sqlite3");
    let connection = rusqlite::Connection::open(&db).unwrap();
    let record: String = connection
        .query_row("SELECT record FROM tasks WHERE id=?1", [id], |row| {
            row.get(0)
        })
        .unwrap();
    let mut record: Value = serde_json::from_str(&record).unwrap();
    record["status"] = json!("waiting_unknown");
    record["failure"] = json!({
        "code": "task_outcome_unknown",
        "message": "worker stopped before the Run outcome was recorded"
    });
    let revision = record["revision"].as_u64().unwrap() + 1;
    record["revision"] = json!(revision);
    connection
        .execute(
            "UPDATE tasks SET status='waiting_unknown', revision=?2, record=?3 WHERE id=?1",
            rusqlite::params![id, revision, serde_json::to_string(&record).unwrap()],
        )
        .unwrap();
}

#[test]
fn retrying_an_unknown_job_with_dirty_scratch_is_refused() {
    // `G-08`: `resolve --retry` must never re-run on a copy that still holds
    // the interrupted generation's unconfirmed writes — the fresh session
    // would silently adopt them as its own output.
    let (url, _requests) = fixture::server_dynamic(6, child_fixture()).unwrap();
    let (sandbox, id) = spawn_write_child(&url);
    mark_waiting_unknown(&sandbox, &id);

    let retry = sandbox.subagent(&["resolve", &id, "--retry"]);
    assert!(
        !retry.status.success(),
        "dirty retry must fail closed: stdout={}",
        String::from_utf8_lossy(&retry.stdout)
    );
    // The operator inspects the contamination, then explicitly abandons it —
    // the documented counterpart to adopting the writes through a merge.
    // Once the copy is reset to the confirmed parent state, the same resolve
    // is free to requeue: nothing unconfirmed survives to be adopted.
    let diff = sandbox.subagent(&["diff", &id, "--no-patch"]);
    assert!(
        diff.status.success(),
        "operator inspection must stay available: stderr={}",
        String::from_utf8_lossy(&diff.stderr)
    );
    let reset = sandbox.subagent(&["reset", &id]);
    assert!(
        reset.status.success(),
        "explicit reset is the sanctioned abandonment path: stderr={} stdout={}",
        String::from_utf8_lossy(&reset.stderr),
        String::from_utf8_lossy(&reset.stdout)
    );
    let retry = sandbox.subagent(&["resolve", &id, "--retry"]);
    assert!(
        retry.status.success(),
        "retry after explicit reset must requeue: stderr={} stdout={}",
        String::from_utf8_lossy(&retry.stderr),
        String::from_utf8_lossy(&retry.stdout)
    );
}

#[test]
fn merging_unknown_output_is_the_explicit_adoption_path() {
    // `G-08` counterpart: `waiting_unknown` output can never be adopted
    // implicitly, but an operator who reviewed the diff may merge it — after
    // which the copy content is confirmed host state and the retry gate opens
    // without any reset.
    let (url, _requests) = fixture::server_dynamic(6, child_fixture()).unwrap();
    let (sandbox, id) = spawn_write_child(&url);
    mark_waiting_unknown(&sandbox, &id);

    let retry = sandbox.subagent(&["resolve", &id, "--retry"]);
    assert!(
        !retry.status.success(),
        "dirty retry must fail closed before adoption: stdout={}",
        String::from_utf8_lossy(&retry.stdout)
    );
    let merge = sandbox.subagent(&["merge", &id, "--keep-workspace"]);
    assert!(
        merge.status.success(),
        "explicit merge adopts the reviewed output: stderr={} stdout={}",
        String::from_utf8_lossy(&merge.stderr),
        String::from_utf8_lossy(&merge.stdout)
    );
    assert_eq!(
        fs::read_to_string(sandbox.workspace.path().join("persist_out.txt")).unwrap(),
        "from-persistent-child\n"
    );
    let retry = sandbox.subagent(&["resolve", &id, "--retry"]);
    assert!(
        retry.status.success(),
        "retry after adoption must requeue without a reset: stderr={} stdout={}",
        String::from_utf8_lossy(&retry.stderr),
        String::from_utf8_lossy(&retry.stdout)
    );
}

#[test]
fn paused_running_job_with_unknown_outcome_cannot_resume() {
    // `G-07` end to end: pause interrupts the worker, the outcome is never
    // recorded, and a plain resume must not requeue the job. Cancelling the
    // job stays available as the explicit terminal exit.
    let reached = Arc::new(AtomicBool::new(false));
    let reached_flag = reached.clone();
    let (url, _requests) = fixture::server_dynamic(6, move |_, req| {
        let tools = tool_message_map(req);
        let body = if has_user_message_containing(req, "PERSISTENT_WORKER") {
            reached_flag.store(true, Ordering::Release);
            std::thread::sleep(Duration::from_secs(30));
            text_response("late persistent child completion")
        } else {
            persistent_spawn_body(&tools)
        };
        ("application/json", body)
    })
    .unwrap();

    let sandbox = CliSandbox::new(&url);
    init_git(sandbox.workspace.path());
    let parent = sandbox.run_json("MAIN_PERSISTENT");
    let id = parse_spawned_id(&parent);

    let worker = sandbox
        .command()
        .args(["--output", "json", "subagent", "continue", &id])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !reached.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "child never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    let pause = sandbox.subagent(&["pause", &id]);
    assert!(
        pause.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&pause.stderr)
    );
    let output = worker.wait_with_output().unwrap();
    assert!(
        output.status.code() != Some(0),
        "the paused worker must not complete cleanly"
    );

    let resume = sandbox.subagent(&["resume", &id]);
    assert!(
        !resume.status.success(),
        "resume after an unrecorded interruption must fail closed: stdout={}",
        String::from_utf8_lossy(&resume.stdout)
    );
    // The job row keeps the unknown-lineage marker so the operator can see
    // why a plain resume is refused.
    let db = sandbox.data_dir().join("tasks/tasks.sqlite3");
    let connection = rusqlite::Connection::open(&db).unwrap();
    let record: String = connection
        .query_row("SELECT record FROM tasks WHERE id=?1", [&id], |row| {
            row.get(0)
        })
        .unwrap();
    drop(connection);
    let record: Value = serde_json::from_str(&record).unwrap();
    assert_eq!(record["status"], "paused");
    assert_eq!(
        record["failure"]["code"], "task_outcome_unknown",
        "the paused row must carry the unknown-lineage marker: {record}"
    );

    // The way forward is the same explicit gate an unknown outcome uses
    // anywhere else: the copy never received a write before the cancellation,
    // so the pristine check passes and `resolve --retry` requeues.
    let resolve = sandbox.subagent(&["resolve", &id, "--retry"]);
    assert!(
        resolve.status.success(),
        "resolve --retry is the sanctioned way forward: stderr={} stdout={}",
        String::from_utf8_lossy(&resolve.stderr),
        String::from_utf8_lossy(&resolve.stdout)
    );
    let resolve: Value = serde_json::from_slice(&resolve.stdout).unwrap();
    assert_eq!(resolve["data"]["subagent"]["state"], "running");

    let cancel = sandbox.subagent(&["cancel", &id, "--discard"]);
    assert!(
        cancel.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&cancel.stderr)
    );
}

#[test]
fn ordinary_task_commands_reject_subagent_rows() {
    // `G-07`: `soyo task` mutations no longer apply to persistent-subagent
    // rows; the same row stays fully manageable through `soyo subagent`.
    let (url, _requests) = fixture::server_dynamic(4, |_, req| {
        let tools = tool_message_map(req);
        ("application/json", persistent_spawn_body(&tools))
    })
    .unwrap();
    let sandbox = CliSandbox::new(&url);
    init_git(sandbox.workspace.path());
    let parent = sandbox.run_json("MAIN_PERSISTENT");
    let id = parse_spawned_id(&parent);

    for action in ["pause", "resume", "cancel"] {
        let output = sandbox
            .command()
            .args(["--output", "json", "task", action, &id])
            .output()
            .unwrap();
        assert!(
            !output.status.success(),
            "`soyo task {action}` must reject a subagent row: stdout={}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
    // The dedicated subagent surface still manages the row.
    let cancel = sandbox.subagent(&["cancel", &id, "--discard"]);
    assert!(
        cancel.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&cancel.stderr)
    );
}

#[test]
fn deterministic_assembly_failure_marks_the_job_failed_not_running() {
    // `G-12`: a failure before the child Run starts (here: the isolated copy
    // the worker reopens was removed) is side-effect free. It must be recorded
    // as a terminal Failed attempt instead of leaving the job in Running until
    // an operator runs `soyo subagent recover`.
    let (url, _requests) = fixture::server_dynamic(4, |_, req| {
        let tools = tool_message_map(req);
        ("application/json", persistent_spawn_body(&tools))
    })
    .unwrap();
    let sandbox = CliSandbox::new(&url);
    init_git(sandbox.workspace.path());
    let parent = sandbox.run_json("MAIN_PERSISTENT");
    let id = parse_spawned_id(&parent);

    let scratch = scratch_of(&sandbox, &id);
    std::fs::remove_dir_all(&scratch).unwrap();

    let continued = sandbox.subagent(&["continue", &id]);
    assert!(
        !continued.status.success(),
        "assembly failure must not report success"
    );
    let status = sandbox.subagent(&["status", &id]);
    assert!(
        status.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&status.stderr)
    );
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(
        status["data"]["subagent"]["state"], "failed",
        "task must be terminally failed, not stranded in running: {status}"
    );
    // No lease is left behind: the solo continue exits cleanly.
}

#[test]
fn retries_do_not_reset_the_cumulative_subagent_budget() {
    // `G-22`: the per-subagent request cap is cumulative across attempts, not a
    // per-attempt allowance. A job that already consumed its whole cap fails
    // the next attempt terminally instead of getting a fresh allowance.
    let (url, _requests) = fixture::server_dynamic(4, |_, req| {
        let tools = tool_message_map(req);
        ("application/json", persistent_spawn_body(&tools))
    })
    .unwrap();
    let sandbox = CliSandbox::new(&url);
    init_git(sandbox.workspace.path());
    let parent = sandbox.run_json("MAIN_PERSISTENT");
    let id = parse_spawned_id(&parent);

    // Pretend earlier attempts already consumed the model-request budget.
    let db = sandbox.data_dir().join("tasks/tasks.sqlite3");
    let connection = rusqlite::Connection::open(&db).unwrap();
    let record: String = connection
        .query_row("SELECT record FROM tasks WHERE id=?1", [&id], |row| {
            row.get(0)
        })
        .unwrap();
    let mut record: Value = serde_json::from_str(&record).unwrap();
    record["subagent"]["execution_requests"] = json!(10_000_000u64);
    connection
        .execute(
            "UPDATE tasks SET record=?2 WHERE id=?1",
            rusqlite::params![&id, serde_json::to_string(&record).unwrap()],
        )
        .unwrap();
    drop(connection);

    let continued = sandbox.subagent(&["continue", &id]);
    assert!(
        !continued.status.success(),
        "an exhausted cumulative budget must fail the attempt"
    );
    let status = sandbox.subagent(&["status", &id]);
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["data"]["subagent"]["state"], "failed");
    assert_eq!(status["data"]["subagent"]["error"]["code"], "task_budget");
}
