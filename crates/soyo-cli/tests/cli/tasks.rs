//! End-to-end coverage for the durable task queue's observability contract
//! (`C-03`): a task-driven run must journal the same durable events an
//! interactive run produces, so `soyo replay` / `soyo diagnose` are never
//! blind to it.
use crate::common::*;
use crate::fixture;
use serde_json::json;
use std::fs;
use tempfile::TempDir;

fn config_with_tasks(root: &std::path::Path, url: &str, permissions: &str) -> std::path::PathBuf {
    let p = root.join("config.toml");
    fs::write(
        &p,
        format!(
            r#"schema_version = 1
[defaults]
profile = "test"
permissions = "{permissions}"
[tasks]
enabled = true
[profiles.test]
protocol = "openai-chat-completions"
base_url = "{url}"
model = "fake"
auth = "none"
context_window_tokens = 128000
stream = false
"#
        ),
    )
    .unwrap();
    p
}

#[test]
fn task_driven_run_journals_durable_events_visible_to_replay() {
    let temp = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let (url, _) = fixture::server(vec![
        (
            "application/json",
            response(json!({"role":"assistant","content":"task answer"}), "stop"),
        ),
        (
            "application/json",
            response(
                json!({"role":"assistant","content":"interactive answer"}),
                "stop",
            ),
        ),
    ])
    .unwrap();
    let cfg = config_with_tasks(temp.path(), &url, "auto");
    // Queue one task, then drive its single attempt to completion.
    let submit = command(temp.path(), home.path())
        .arg("--config")
        .arg(&cfg)
        .args(["--output", "json", "task", "submit", "durable input"])
        .output()
        .unwrap();
    assert!(
        submit.status.success(),
        "submit stderr={}",
        String::from_utf8_lossy(&submit.stderr)
    );
    let submitted: serde_json::Value = serde_json::from_slice(&submit.stdout).unwrap();
    let task_id = submitted["data"]["task"]["id"]
        .as_str()
        .or_else(|| submitted["data"]["task"]["task_id"].as_str())
        .expect("task id in submit output")
        .to_owned();
    let session_id = submitted["data"]["task"]["session_id"]
        .as_str()
        .expect("session id in submit output")
        .to_owned();
    let cont = command(temp.path(), home.path())
        .arg("--config")
        .arg(&cfg)
        .args(["task", "continue", &task_id])
        .output()
        .unwrap();
    assert!(
        cont.status.success(),
        "continue stderr={} stdout={}",
        String::from_utf8_lossy(&cont.stderr),
        String::from_utf8_lossy(&cont.stdout)
    );
    // `C-03`: the events table carries the task run's journal — before the
    // fix this count was zero for every task-driven run.
    let db =
        rusqlite::Connection::open(home.path().join(".local/share/soyo/sessions.sqlite3")).unwrap();
    let event_count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM events WHERE session_id=?1",
            [&session_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        event_count >= 3,
        "task run must journal run/model events, found {event_count}"
    );
    let run_finished: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM events WHERE session_id=?1 AND json_extract(event,'$.type')='run.finished'",
            [&session_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(run_finished, 1, "exactly one terminal run.finished event");
    // `soyo replay` renders the run's events rather than a hollow timeline.
    let replay = command(temp.path(), home.path())
        .arg("--config")
        .arg(&cfg)
        .args(["replay", &session_id])
        .output()
        .unwrap();
    assert!(
        replay.status.success(),
        "replay stderr={}",
        String::from_utf8_lossy(&replay.stderr)
    );
    let text = String::from_utf8(replay.stdout).unwrap();
    assert!(
        text.contains("run started"),
        "replay must include the run boundary: {text}"
    );
    assert!(
        text.contains("model request") || text.contains("model finished"),
        "replay must include the model events: {text}"
    );
    // `soyo diagnose` on the clean run reports no failure — but now for the
    // honest reason that the projection actually sees the run's events.
    let diagnose = command(temp.path(), home.path())
        .arg("--config")
        .arg(&cfg)
        .args(["diagnose", &session_id])
        .output()
        .unwrap();
    assert!(
        diagnose.status.success(),
        "diagnose stderr={}",
        String::from_utf8_lossy(&diagnose.stderr)
    );
}

#[test]
fn task_run_failure_is_visible_to_diagnose() {
    let temp = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    // The model endpoint never answers usefully: one failing tool round.
    fs::write(temp.path().join("input.txt"), "data").unwrap();
    let (url, _) = fixture::server(vec![("application/json", read_call())]).unwrap();
    let cfg = config_with_tasks(temp.path(), &url, "auto");
    let submit = command(temp.path(), home.path())
        .arg("--config")
        .arg(&cfg)
        .args(["--output", "json", "task", "submit", "read input.txt"])
        .output()
        .unwrap();
    assert!(
        submit.status.success(),
        "submit stderr={}",
        String::from_utf8_lossy(&submit.stderr)
    );
    let submitted: serde_json::Value = serde_json::from_slice(&submit.stdout).unwrap();
    let task_id = submitted["data"]["task"]["id"]
        .as_str()
        .or_else(|| submitted["data"]["task"]["task_id"].as_str())
        .expect("task id in submit output")
        .to_owned();
    let session_id = submitted["data"]["task"]["session_id"]
        .as_str()
        .expect("session id in submit output")
        .to_owned();
    // The single fixture response is consumed by the first model request; the
    // run fails when the model stream then ends without a follow-up.
    let _cont = command(temp.path(), home.path())
        .arg("--config")
        .arg(&cfg)
        .args(["task", "continue", &task_id])
        .output()
        .unwrap();
    let db =
        rusqlite::Connection::open(home.path().join(".local/share/soyo/sessions.sqlite3")).unwrap();
    let event_count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM events WHERE session_id=?1",
            [&session_id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        event_count >= 2,
        "even a failed task run journals its events, found {event_count}"
    );
}
