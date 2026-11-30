//! MCP SEP-2663 long-running tasks (`io.modelcontextprotocol/tasks`, `F-02`).
//!
//! Tasks are opt-in: the client only advertises the extension and accepts
//! task-shaped responses when `[mcp.tasks] enabled = true`. A server that
//! returns `CreateTaskResult` without the opt-in stays on the existing
//! fail-closed `outcome_unknown` path.

use super::{McpClient, bounded, error, service_error};
use crate::boundary::Cancellation;
use crate::contract::BoundaryError;
use rmcp::model::{CancelTaskParams, GetTaskParams, TaskStatus, UpdateTaskParams};
use serde_json::Value;
use std::collections::BTreeMap;

const MAX_TASK_ID_BYTES: usize = 256;
const MAX_STATUS_MESSAGE_BYTES: usize = 2048;
const MAX_INPUT_REQUESTS: usize = 64;

/// Encoded byte budget for one input-request `params` projection.
const MAX_INPUT_REQUEST_PARAMS_BYTES: usize = 8 * 1024;
/// Longest single string retained inside a projected request/terminal payload.
const MAX_PAYLOAD_STRING_BYTES: usize = 2048;
/// Depth/node caps mirror the registry's bounded-json defensive shape.
const MAX_PAYLOAD_NODES: usize = 4096;
const MAX_PAYLOAD_DEPTH: usize = 32;

/// Host-facing projection of one server task snapshot (`tasks/get` result).
///
/// `status` mirrors SEP-2663 terminal/working states; `run_state` maps them
/// onto the host's Run semantics so callers never interpret wire values.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTaskInfo {
    pub task_id: String,
    /// One of `working` | `input_required` | `completed` | `failed` | `cancelled`.
    pub status: String,
    /// Host projection: `running` | `needs_input` | `done` | `failed` |
    /// `cancelled` | `unknown`. Terminal-but-unparsable states fold into
    /// `unknown` so nothing claims an outcome the server did not confirm.
    pub run_state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_message: Option<String>,
    /// Outstanding in-task server→client requests keyed by their server id.
    /// Only present when `status == "input_required"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_requests: Vec<McpTaskInputRequest>,
    /// Terminal `result` object from `tasks/get` (`completed` only), bounded
    /// to `MAX_TERMINAL_PAYLOAD_BYTES` encoded bytes. When the payload exceeds
    /// the budget it is replaced by an omission descriptor and `truncated`
    /// is set — server-controlled JSON never enters the model context raw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Terminal `error` object from `tasks/get` (`failed` only), bounded the
    /// same way as `result`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
    /// `true` when `result`, `error` or any input-request payload was reduced
    /// to fit its projection budget.
    #[serde(default)]
    pub truncated: bool,
    /// Suggested server poll interval in milliseconds, if advertised.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poll_interval_ms: Option<u64>,
    /// Server-declared TTL in milliseconds (`None` = unlimited), if present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl_ms: Option<u64>,
}

/// One outstanding server→client request surfaced inside an input-required task.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpTaskInputRequest {
    pub key: String,
    /// Method name (`sampling/createMessage` / `elicitation/create` /
    /// `roots/list`). Untrusted server data.
    pub method: String,
    /// Bounded projection of the request's `params`: the question the server
    /// is asking (elicitation message and schema, sampling messages). Without
    /// this the model answers blind — it cannot know what a key refers to.
    /// Oversized or unencodable payloads are omitted rather than passed raw.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// Projection outcome of a `tasks/get` call: the info the model sees plus the
/// subset of input-request keys the caller may answer via `mcp_respond_task`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpTaskProjection {
    pub info: McpTaskInfo,
    /// Input-request keys still answerable (bounded to `MAX_INPUT_REQUESTS`).
    pub answerable_keys: Vec<String>,
}

/// Result of `tools/call` when the server materialized a SEP-2663 task
/// instead of a final result. Surfaced only when the opt-in and the server
/// capability are both present; otherwise the call stays fail-closed.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolTaskHandle {
    /// Server-assigned task identifier for `tasks/get`/`tasks/cancel`.
    pub task_id: String,
    /// Seed status at creation (`working` by spec).
    pub status: String,
    /// Suggested server poll interval in milliseconds, if advertised.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub poll_interval_ms: Option<u64>,
}

fn check_task_id(value: &str) -> Result<String, BoundaryError> {
    if value.is_empty()
        || value.len() > MAX_TASK_ID_BYTES
        || value.chars().any(crate::text::is_terminal_control)
    {
        return Err(error(
            "invalid_args",
            "MCP task identifier is empty, oversized, or invalid",
        ));
    }
    Ok(value.to_owned())
}

fn status_to_run_state(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Working => "running",
        TaskStatus::InputRequired => "needs_input",
        TaskStatus::Completed => "done",
        TaskStatus::Failed => "failed",
        TaskStatus::Cancelled => "cancelled",
        _ => "unknown",
    }
}

fn status_label(status: TaskStatus) -> &'static str {
    match status {
        TaskStatus::Working => "working",
        TaskStatus::InputRequired => "input_required",
        TaskStatus::Completed => "completed",
        TaskStatus::Failed => "failed",
        TaskStatus::Cancelled => "cancelled",
        _ => "unknown",
    }
}

fn input_request_method(request: &rmcp::model::InputRequest) -> &'static str {
    match request {
        rmcp::model::InputRequest::CreateMessage(_) => "sampling/createMessage",
        rmcp::model::InputRequest::Elicitation(_) => "elicitation/create",
        rmcp::model::InputRequest::ListRoots(_) => "roots/list",
        _ => "unknown",
    }
}

/// Extract the `params` object of one server-initiated input request, the
/// question the model must see before it can answer. Everything except the
/// envelope kind is data the server controls.
fn input_request_params(request: &rmcp::model::InputRequest) -> Option<Value> {
    let value = serde_json::to_value(request).ok()?;
    value.get("params").cloned()
}

fn truncate_string(text: &mut String, mut length: usize) {
    while !text.is_char_boundary(length) {
        length -= 1;
    }
    text.truncate(length);
}

/// Defensive shape+size reduction for server-controlled JSON. Strings are
/// capped per-node and control characters other than `\n`/`\t` are stripped;
/// structure beyond the node/depth caps is replaced by an omission marker.
/// Returns `true` when anything was cut or stripped. The result is serialized
/// once more by the caller's byte budget.
fn reduce_json(value: &mut Value, depth: usize, nodes: &mut usize, cut: &mut bool) {
    *nodes += 1;
    if *nodes > MAX_PAYLOAD_NODES || depth > MAX_PAYLOAD_DEPTH {
        *value = Value::String("[omitted: structure limit]".into());
        *cut = true;
        return;
    }
    match value {
        Value::String(text) => {
            if text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            {
                *text = text
                    .chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                    .collect();
                *cut = true;
            }
            if text.len() > MAX_PAYLOAD_STRING_BYTES {
                truncate_string(text, MAX_PAYLOAD_STRING_BYTES);
                *cut = true;
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                reduce_json(item, depth + 1, nodes, cut);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                reduce_json(item, depth + 1, nodes, cut);
            }
        }
        _ => {}
    }
}

/// Project one bounded piece of server-controlled JSON. Returns `(value,
/// truncated)`; oversized or unencodable payloads become an omission
/// descriptor instead of passing raw content into the model context.
fn project_bounded_json(value: Value, kind: &str, max_bytes: usize) -> (Value, bool) {
    let mut reduced = value;
    let mut cut = false;
    reduce_json(&mut reduced, 0, &mut 0, &mut cut);
    let encoded = match serde_json::to_vec(&reduced) {
        Ok(bytes) => bytes,
        Err(_) => {
            return (
                serde_json::json!({
                    "omitted": kind,
                    "reason": "payload cannot be encoded",
                }),
                true,
            );
        }
    };
    if encoded.len() <= max_bytes {
        return (reduced, cut);
    }
    (
        serde_json::json!({
            "omitted": kind,
            "encoded_bytes": encoded.len(),
            "byte_limit": max_bytes,
        }),
        true,
    )
}

fn terminal_payload_budget(limits: &super::McpLimits) -> usize {
    // Mirror the direct-call contract exactly: the same envelope reserve
    // `project_result` applies to `tools/call` results. A tight configured
    // result budget tightens terminal payloads the same way.
    limits.max_result_bytes.saturating_sub(128)
}

fn project_detailed(task: rmcp::model::DetailedTask, terminal_budget: usize) -> McpTaskProjection {
    let rmcp::model::DetailedTask { task, payload, .. } = task;
    let mut info = McpTaskInfo {
        task_id: task.task_id,
        status: status_label(task.status).to_owned(),
        run_state: status_to_run_state(task.status).to_owned(),
        status_message: task.status_message.filter(|m| {
            !m.is_empty()
                && m.len() <= MAX_STATUS_MESSAGE_BYTES
                && !m.chars().any(crate::text::is_terminal_control)
        }),
        input_requests: Vec::new(),
        result: None,
        error: None,
        truncated: false,
        poll_interval_ms: task.poll_interval_ms,
        ttl_ms: task.ttl_ms,
    };
    let mut answerable = Vec::new();
    match payload {
        rmcp::model::TaskPayload::Working | rmcp::model::TaskPayload::Cancelled => {}
        rmcp::model::TaskPayload::InputRequired { input_requests } => {
            for (key, request) in input_requests.iter().take(MAX_INPUT_REQUESTS) {
                let params = input_request_params(request).map(|params| {
                    let (projected, reduced) = project_bounded_json(
                        params,
                        "input_request_params",
                        MAX_INPUT_REQUEST_PARAMS_BYTES,
                    );
                    info.truncated |= reduced;
                    projected
                });
                info.input_requests.push(McpTaskInputRequest {
                    key: key.clone(),
                    method: input_request_method(request).to_owned(),
                    params,
                });
                answerable.push(key.clone());
            }
        }
        rmcp::model::TaskPayload::Completed { result } => {
            let (projected, reduced) =
                project_bounded_json(Value::Object(result), "task_result", terminal_budget);
            info.result = Some(projected);
            info.truncated |= reduced;
        }
        rmcp::model::TaskPayload::Failed { error: failure } => {
            let (projected, reduced) =
                project_bounded_json(Value::Object(failure), "task_error", terminal_budget);
            info.error = Some(projected);
            info.truncated |= reduced;
        }
        _ => {
            // Unknown future payload variant: surface the status label but do
            // not claim a terminal outcome the spec does not define.
            info.run_state = "unknown".into();
        }
    }
    // `DetailedTask` keeps `task.status` in agreement with `payload` by
    // construction, so an unparsed terminal variant only ever lands in the
    // catch-all above with `run_state = "unknown"`.
    McpTaskProjection {
        info,
        answerable_keys: answerable,
    }
}

impl McpClient {
    /// `true` when this connection opted into SEP-2663 tasks at initialize.
    pub fn tasks_enabled(&self) -> bool {
        self.tasks_enabled
    }

    /// Shared preconditions for every `tasks/*` wire call: the connection is
    /// alive and both the client opt-in and the server capability are present.
    fn ensure_tasks_supported(&self) -> Result<(), BoundaryError> {
        self.ensure_connected()?;
        if !self.tasks_enabled || !self.server_capabilities().tasks {
            return Err(error(
                "mcp_unsupported",
                "MCP server does not advertise the tasks extension, or tasks are disabled",
            ));
        }
        Ok(())
    }

    /// `tasks/get` without timeout/cancellation wrapping: the caller composes
    /// it into larger critical sections where the combined exchange must fit
    /// inside one bounded window (see `respond_task`).
    pub(crate) async fn get_task_unbounded(
        &self,
        task_id: &str,
    ) -> Result<McpTaskProjection, BoundaryError> {
        self.ensure_tasks_supported()?;
        let result = self
            .service
            .get_task(GetTaskParams::new(task_id))
            .await
            .map_err(service_error)?;
        Ok(project_detailed(
            result.task,
            terminal_payload_budget(&self.limits),
        ))
    }

    /// `tasks/get`: poll the current state of one task.
    ///
    /// Fails closed: requires the client opt-in AND a server that advertised
    /// the tasks extension during capability negotiation.
    pub async fn get_task(
        &self,
        task_id: &str,
        cancel: &dyn Cancellation,
    ) -> Result<McpTaskProjection, BoundaryError> {
        let task_id = check_task_id(task_id)?;
        bounded(
            self.get_task_inner(task_id),
            self.limits.request_timeout,
            cancel,
        )
        .await?
    }

    async fn get_task_inner(&self, task_id: String) -> Result<McpTaskProjection, BoundaryError> {
        self.get_task_unbounded(&task_id).await
    }

    /// `tasks/cancel`: signal cooperative cancellation. The acknowledgement
    /// does not guarantee the task stopped — poll `get_task` to observe the
    /// terminal `cancelled` state.
    pub async fn cancel_task(
        &self,
        task_id: &str,
        cancel: &dyn Cancellation,
    ) -> Result<(), BoundaryError> {
        let task_id = check_task_id(task_id)?;
        bounded(
            self.cancel_task_inner(task_id),
            self.limits.request_timeout,
            cancel,
        )
        .await?
    }

    async fn cancel_task_inner(&self, task_id: String) -> Result<(), BoundaryError> {
        self.ensure_tasks_supported()?;
        self.service
            .cancel_task(CancelTaskParams::new(task_id))
            .await
            .map_err(service_error)
    }

    /// `tasks/update`: deliver responses to outstanding in-task input
    /// requests previously surfaced by `get_task`. Only keys the server listed
    /// as outstanding may be answered — the host never invents request ids.
    pub async fn respond_task(
        &self,
        task_id: &str,
        input_responses: BTreeMap<String, Value>,
        cancel: &dyn Cancellation,
    ) -> Result<(), BoundaryError> {
        let task_id = check_task_id(task_id)?;
        if input_responses.is_empty() {
            return Err(error(
                "invalid_args",
                "MCP task update requires at least one input response",
            ));
        }
        if input_responses.len() > MAX_INPUT_REQUESTS {
            return Err(error(
                "invalid_args",
                "MCP task update response count exceeds its limit",
            ));
        }
        bounded(
            self.respond_task_inner(task_id, input_responses),
            self.limits.request_timeout,
            cancel,
        )
        .await?
    }

    /// Validation, refresh and update are one serialized critical section:
    /// the key check must observe the same task snapshot the update answers,
    /// and a concurrent `mcp_respond_task` on this connection must not
    /// interleave between them.
    async fn respond_task_inner(
        &self,
        task_id: String,
        input_responses: BTreeMap<String, Value>,
    ) -> Result<(), BoundaryError> {
        let _flight = self.task_update_lock.lock().await;
        self.ensure_tasks_supported()?;
        let current = self.get_task_unbounded(&task_id).await?;
        let outstanding: std::collections::BTreeSet<&str> =
            current.answerable_keys.iter().map(String::as_str).collect();
        if input_responses
            .keys()
            .any(|key| !outstanding.contains(key.as_str()))
        {
            return Err(error(
                "invalid_args",
                "MCP task update answers a key the server did not list as outstanding",
            ));
        }
        self.service
            .update_task(UpdateTaskParams::new(task_id, input_responses))
            .await
            .map_err(service_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::{DetailedTask, InputRequest, InputRequests, Task, TaskPayload};
    use serde_json::json;

    fn project_detailed_with_test_budget(task: DetailedTask) -> McpTaskProjection {
        project_detailed(task, 64 * 1024)
    }

    fn base_task(status: TaskStatus) -> Task {
        Task::new(
            "task-1",
            status,
            "2026-11-24T00:00:00Z",
            "2026-11-24T00:00:01Z",
        )
        .with_ttl_ms(60_000)
        .with_poll_interval_ms(2_000)
    }

    #[test]
    fn projection_maps_each_status_to_run_state() {
        for (status, run_state) in [
            (TaskStatus::Working, "running"),
            (TaskStatus::InputRequired, "needs_input"),
            (TaskStatus::Completed, "done"),
            (TaskStatus::Failed, "failed"),
            (TaskStatus::Cancelled, "cancelled"),
        ] {
            let payload = match status {
                TaskStatus::Working => TaskPayload::Working,
                TaskStatus::InputRequired => TaskPayload::InputRequired {
                    input_requests: InputRequests::new(),
                },
                TaskStatus::Completed => TaskPayload::Completed {
                    result: serde_json::Map::from_iter([("isError".to_owned(), json!(false))]),
                },
                TaskStatus::Failed => TaskPayload::Failed {
                    error: serde_json::Map::from_iter([("code".to_owned(), json!(-32603))]),
                },
                TaskStatus::Cancelled => TaskPayload::Cancelled,
                _ => unreachable!("non-exhaustive status"),
            };
            let proj =
                project_detailed_with_test_budget(DetailedTask::new(base_task(status), payload));
            assert_eq!(proj.info.run_state, run_state);
            assert_eq!(proj.info.poll_interval_ms, Some(2_000));
            assert_eq!(proj.info.ttl_ms, Some(60_000));
        }
    }

    #[test]
    fn projection_caps_input_requests_and_strips_control_chars() {
        let mut input_requests = InputRequests::new();
        for index in 0..(MAX_INPUT_REQUESTS + 8) {
            let request: InputRequest = serde_json::from_value(json!({
                "method": "roots/list",
                "params": {}
            }))
            .unwrap_or_else(|_| {
                // `roots/list` is the lightest InputRequest variant to build.
                // Fall back to a form elicitation if the wire shape changes.
                serde_json::from_value(json!({
                    "method": "elicitation/create",
                    "params": {
                        "mode": "form",
                        "message": format!("q{index}"),
                        "requestedSchema": {"type": "object", "properties": {}}
                    }
                }))
                .expect("test input request must deserialize")
            });
            input_requests.insert(format!("key-{index:03}"), request);
        }
        let mut task = base_task(TaskStatus::InputRequired);
        task.status_message = Some("bad\u{7}message".into());
        let proj = project_detailed_with_test_budget(DetailedTask::new(
            task,
            TaskPayload::InputRequired { input_requests },
        ));
        assert_eq!(proj.info.input_requests.len(), MAX_INPUT_REQUESTS);
        assert_eq!(proj.answerable_keys.len(), MAX_INPUT_REQUESTS);
        assert_eq!(proj.info.input_requests[0].method, "roots/list");
        // Control characters in the status message are stripped entirely.
        assert_eq!(proj.info.status_message, None);
    }

    #[test]
    fn projection_completed_and_failed_carry_terminal_payloads() {
        let completed = project_detailed_with_test_budget(DetailedTask::new(
            base_task(TaskStatus::Completed),
            TaskPayload::Completed {
                result: serde_json::Map::from_iter([("ok".to_owned(), json!(true))]),
            },
        ));
        assert_eq!(completed.info.result.as_ref().unwrap()["ok"], true);
        let failed = project_detailed_with_test_budget(DetailedTask::new(
            base_task(TaskStatus::Failed),
            TaskPayload::Failed {
                error: serde_json::Map::from_iter([("code".to_owned(), json!(-32603))]),
            },
        ));
        assert_eq!(failed.info.error.as_ref().unwrap()["code"], -32603);
    }

    #[test]
    fn task_id_validation_rejects_oversized_or_control() {
        for bad in ["", &"x".repeat(MAX_TASK_ID_BYTES + 1), "bad\u{7}id"] {
            assert!(check_task_id(bad).is_err());
        }
        assert!(check_task_id("task-abc").is_ok());
    }

    #[test]
    fn terminal_payload_above_budget_is_omitted_and_marked_truncated() {
        // Aggregate size above the budget with every string individually
        // under the per-node cap, so the byte budget (not string capping)
        // drives the omission.
        let entries: Vec<String> = (0..300)
            .map(|index| format!("entry-{index}-{}", "y".repeat(1000)))
            .collect();
        let huge = serde_json::Map::from_iter([("entries".to_owned(), json!(entries))]);
        let proj = project_detailed_with_test_budget(DetailedTask::new(
            base_task(TaskStatus::Completed),
            TaskPayload::Completed { result: huge },
        ));
        let result = proj.info.result.expect("completed payload");
        assert!(proj.info.truncated);
        assert_eq!(result["omitted"], "task_result");
        assert!(result.get("content").is_none());
    }

    #[test]
    fn small_terminal_payload_passes_through_unmarked() {
        let small = serde_json::Map::from_iter([(
            "content".to_owned(),
            json!([{"type": "text", "text": "done"}]),
        )]);
        let proj = project_detailed_with_test_budget(DetailedTask::new(
            base_task(TaskStatus::Completed),
            TaskPayload::Completed { result: small },
        ));
        let result = proj.info.result.expect("completed payload");
        assert!(!proj.info.truncated);
        assert_eq!(result["content"][0]["text"], "done");
    }

    #[test]
    fn input_request_params_are_projected_with_bounds() {
        let mut input_requests = InputRequests::new();
        let request: InputRequest = serde_json::from_value(json!({
            "method": "elicitation/create",
            "params": {
                "mode": "form",
                "message": "Confirm delivery?",
                "requestedSchema": {"type": "object", "properties": {"confirm": {"type": "boolean"}}}
            }
        }))
        .expect("elicitation input request must deserialize");
        input_requests.insert("elic-1".into(), request);
        let proj = project_detailed_with_test_budget(DetailedTask::new(
            base_task(TaskStatus::InputRequired),
            TaskPayload::InputRequired { input_requests },
        ));
        let entry = &proj.info.input_requests[0];
        assert_eq!(entry.method, "elicitation/create");
        let params = entry.params.as_ref().expect("params must be projected");
        assert_eq!(params["message"], "Confirm delivery?");

        // Oversized params are omitted rather than passed verbatim. The bulk
        // rides in many small sampling messages: every string stays under
        // the per-node cap while the aggregate exceeds the params budget.
        let mut input_requests = InputRequests::new();
        let messages: Vec<Value> = (0..12)
            .map(|index| {
                json!({"role": "user", "content": {"type": "text", "text": format!("entry-{index}-{}", "y".repeat(1000))}})
            })
            .collect();
        let request: InputRequest = serde_json::from_value(json!({
            "method": "sampling/createMessage",
            "params": {
                "messages": messages,
                "maxTokens": 100
            }
        }))
        .expect("sampling input request must deserialize");
        input_requests.insert("elic-big".into(), request);
        let proj = project_detailed_with_test_budget(DetailedTask::new(
            base_task(TaskStatus::InputRequired),
            TaskPayload::InputRequired { input_requests },
        ));
        let params = proj.info.input_requests[0]
            .params
            .as_ref()
            .expect("params placeholder must exist");
        assert_eq!(params["omitted"], "input_request_params");
        assert!(proj.info.truncated);
    }

    #[test]
    fn payload_strings_are_capped_and_control_characters_stripped() {
        let long = "a".repeat(MAX_PAYLOAD_STRING_BYTES + 16);
        let result =
            serde_json::Map::from_iter([("note".to_owned(), json!(format!("{long}\u{7}")))]);
        let proj = project_detailed_with_test_budget(DetailedTask::new(
            base_task(TaskStatus::Completed),
            TaskPayload::Completed { result },
        ));
        let note = proj.info.result.unwrap()["note"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(proj.info.truncated);
        assert!(note.len() <= MAX_PAYLOAD_STRING_BYTES);
        assert!(!note.contains('\u{7}'));
    }
}
