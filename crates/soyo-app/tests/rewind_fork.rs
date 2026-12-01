use serde_json::json;
use soyo_app::session;
use soyo_core::{
    boundary::{Store, StoreChange},
    config::{Environment, Overrides},
    contract::{HistoryItem, ModelProtocol, SessionId, ToolCall, ToolResult},
};
use std::ffi::OsString;

fn fixture_config(root: &std::path::Path) -> (soyo_core::config::Config, std::path::PathBuf) {
    let ws = root.join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    let cfg_path = root.join("config.toml");
    std::fs::write(
        &cfg_path,
        r#"schema_version = 1
[defaults]
profile = "fixture"
[profiles.fixture]
protocol = "openai-chat-completions"
base_url = "http://127.0.0.1:9/v1"
model = "fixture-1"
auth = "none"
context_window_tokens = 128000
stream = false
"#,
    )
    .unwrap();
    let env = Environment::from_pairs([(OsString::from("HOME"), root.as_os_str().to_owned())]);
    let cfg = soyo_core::config::load(
        Overrides {
            config: Some(cfg_path.clone()),
            cwd: Some(ws.clone()),
            ..Default::default()
        },
        env,
        &ws,
    )
    .unwrap();
    (cfg, ws)
}

fn turn_history() -> Vec<HistoryItem> {
    vec![
        HistoryItem::UserText("first question".into()),
        HistoryItem::ToolCall(ToolCall {
            call_id: "c1".into(),
            name: "read_file".into(),
            arguments: r#"{"path":"src/lib.rs"}"#.into(),
        }),
        HistoryItem::ToolResult {
            call_id: "c1".into(),
            result: ToolResult::success(Some(json!({"content":"fn main(){}"}))),
        },
        HistoryItem::AssistantText("first answer".into()),
        HistoryItem::UserText("second question".into()),
        HistoryItem::AssistantText("second answer".into()),
    ]
}

async fn create_fixture_session(cfg: &soyo_core::config::Config) -> (SessionId, Vec<HistoryItem>) {
    let mut original = soyo_app::new_session(cfg).unwrap();
    original.history = turn_history();
    let id = original.id;
    let history = original.history.clone();
    let prepared = session::create(cfg, original).await.unwrap();
    drop(prepared);
    (id, history)
}

#[tokio::test]
async fn fork_at_keeps_the_prefix_and_never_touches_the_source() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, _ws) = fixture_config(tmp.path());
    let (source_id, source_history) = create_fixture_session(&cfg).await;

    // Fork before the second user turn: everything up to but excluding it.
    let forked = session::fork_at(&cfg, &source_id.0.to_string(), 4)
        .await
        .unwrap();
    assert_ne!(forked.session.id, source_id);
    assert_eq!(forked.session.workspace, source_history_workspace(&cfg));
    assert_eq!(forked.session.profile, "fixture");
    assert_eq!(forked.session.protocol, ModelProtocol::ChatCompletions);
    assert_eq!(forked.session.model, "fixture-1");
    assert_eq!(forked.session.history, source_history[..4].to_vec());

    // The source keeps every row and its identity.
    let reloaded = forked
        .store
        .load_session(source_id)
        .await
        .unwrap()
        .expect("source session survives the fork");
    assert_eq!(reloaded.id, source_id);
    assert_eq!(reloaded.history, source_history);

    // Forking before the first user turn yields an empty history, not an error.
    drop(forked);
    let empty = session::fork_at(&cfg, &source_id.0.to_string(), 0)
        .await
        .unwrap();
    assert!(empty.session.history.is_empty());
    assert_ne!(empty.session.id, source_id);
}

fn source_history_workspace(cfg: &soyo_core::config::Config) -> std::path::PathBuf {
    std::fs::canonicalize(&cfg.cwd).unwrap()
}

/// A valid-shaped durable media reference. The fork refusal only inspects
/// references and never loads them, so no OutputStore object is needed.
fn media_reference() -> String {
    format!("soyo-media://media_{}_{}", "a".repeat(32), "b".repeat(64))
}

/// Persist a session whose durable history is exactly `items`. Items are
/// committed raw (like the post-capture text the runtime stores) so fixtures
/// can carry scheme markers that no capture pass would accept.
async fn create_session_with_history(
    cfg: &soyo_core::config::Config,
    items: Vec<HistoryItem>,
) -> SessionId {
    let mut original = soyo_app::new_session(cfg).unwrap();
    original.history = Vec::new();
    let id = original.id;
    let prepared = session::create(cfg, original).await.unwrap();
    let store = prepared.store.clone();
    drop(prepared);
    let changes: Vec<StoreChange> = items
        .into_iter()
        .map(|item| StoreChange::History {
            session_id: id,
            item,
        })
        .collect();
    store.commit(&changes).await.unwrap();
    id
}

#[tokio::test]
async fn fork_at_refuses_a_prefix_with_user_media() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, _ws) = fixture_config(tmp.path());
    let marker = format!("[Image 1](<{}>)", media_reference());
    let source_id = create_session_with_history(
        &cfg,
        vec![
            HistoryItem::UserText(format!("look at this {marker}")),
            HistoryItem::AssistantText("first answer".into()),
            HistoryItem::UserText("second question".into()),
        ],
    )
    .await;
    let store = session::open(&cfg).unwrap();
    let before = store.list_sessions(0, 100, None).await.unwrap().len();

    let err = match session::fork_at(&cfg, &source_id.0.to_string(), 2).await {
        Ok(_) => panic!("a media-bearing prefix must refuse the fork"),
        Err(err) => err,
    };
    assert!(
        err.to_string()
            .contains("fork prefix contains media snapshots"),
        "unexpected error: {err}"
    );
    let after = store.list_sessions(0, 100, None).await.unwrap().len();
    assert_eq!(before, after, "rejected forks must not create sessions");
}

#[tokio::test]
async fn fork_at_refuses_a_prefix_with_tool_media() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, _ws) = fixture_config(tmp.path());
    let mut screenshot = ToolResult::success(Some(json!({"content":"screenshot saved"})));
    screenshot.media_refs.push(media_reference());
    let source_id = create_session_with_history(
        &cfg,
        vec![
            HistoryItem::UserText("capture the page".into()),
            HistoryItem::ToolCall(ToolCall {
                call_id: "c1".into(),
                name: "browser_screenshot".into(),
                arguments: "{}".into(),
            }),
            HistoryItem::ToolResult {
                call_id: "c1".into(),
                result: screenshot,
            },
            HistoryItem::AssistantText("done".into()),
            HistoryItem::UserText("second question".into()),
        ],
    )
    .await;
    let store = session::open(&cfg).unwrap();
    let before = store.list_sessions(0, 100, None).await.unwrap().len();

    let err = match session::fork_at(&cfg, &source_id.0.to_string(), 4).await {
        Ok(_) => panic!("a tool-media prefix must refuse the fork"),
        Err(err) => err,
    };
    assert!(
        err.to_string()
            .contains("fork prefix contains media snapshots"),
        "unexpected error: {err}"
    );
    let after = store.list_sessions(0, 100, None).await.unwrap().len();
    assert_eq!(before, after, "rejected forks must not create sessions");
}

#[tokio::test]
async fn fork_at_allows_media_on_the_edited_message_itself() {
    // The refusal covers only the retained prefix; the message being edited is
    // dropped from the fork, so its own attachment must not block the fork.
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, _ws) = fixture_config(tmp.path());
    let marker = format!("[Image 1](<{}>)", media_reference());
    let source_id = create_session_with_history(
        &cfg,
        vec![
            HistoryItem::UserText("first question".into()),
            HistoryItem::AssistantText("first answer".into()),
            HistoryItem::UserText(format!("edit me {marker}")),
        ],
    )
    .await;

    let forked = session::fork_at(&cfg, &source_id.0.to_string(), 2)
        .await
        .unwrap();
    assert_eq!(forked.session.history.len(), 2);
    assert!(forked.session.history.iter().all(|item| !matches!(
        item,
        HistoryItem::UserText(text) if soyo_core::media::has_media(text)
    )));

    // The source keeps its own attachment-bearing message untouched.
    let reloaded = forked
        .store
        .load_session(source_id)
        .await
        .unwrap()
        .expect("source session survives the fork");
    assert_eq!(reloaded.history.len(), 3);
    assert!(matches!(
        &reloaded.history[2],
        HistoryItem::UserText(text) if soyo_core::media::has_media(text)
    ));
}

#[tokio::test]
async fn fork_at_rejects_non_turn_boundaries_without_creating_a_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, _ws) = fixture_config(tmp.path());
    let (source_id, _history) = create_fixture_session(&cfg).await;
    let raw = source_id.0.to_string();
    let store = session::open(&cfg).unwrap();
    let before = store.list_sessions(0, 100, None).await.unwrap().len();

    for boundary in [1usize, 5, 99] {
        let err = match session::fork_at(&cfg, &raw, boundary).await {
            Ok(_) => panic!("non-user boundaries must be rejected"),
            Err(err) => err,
        };
        assert!(
            err.to_string()
                .contains("fork boundary must address a user message"),
            "unexpected error for boundary {boundary}: {err}"
        );
    }
    let after = store.list_sessions(0, 100, None).await.unwrap().len();
    assert_eq!(before, after, "rejected forks must not create sessions");
}

#[tokio::test]
async fn fork_at_refuses_a_source_that_is_still_locked() {
    let tmp = tempfile::tempdir().unwrap();
    let (cfg, _ws) = fixture_config(tmp.path());
    let (source_id, _history) = create_fixture_session(&cfg).await;
    let store = session::open(&cfg).unwrap();
    let held = store.lock_session(source_id).unwrap();

    let err = match session::fork_at(&cfg, &source_id.0.to_string(), 0).await {
        Ok(_) => panic!("a locked source must refuse the fork"),
        Err(err) => err,
    };
    assert!(
        err.to_string().contains("session_busy"),
        "unexpected error while the source lock is held: {err}"
    );
    drop(held);

    // Once the exclusive owner is gone the same fork succeeds.
    let forked = session::fork_at(&cfg, &source_id.0.to_string(), 0)
        .await
        .unwrap();
    assert_ne!(forked.session.id, source_id);
}
