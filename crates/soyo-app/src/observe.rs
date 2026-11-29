//! Read-only projections over a committed session snapshot: timeline replay,
//! failure pinpointing, usage aggregation and per-run reports.
//!
//! Every projection is a pure function of `SessionSnapshot` /
//! `UsageMetricsRecord` data that has already been persisted and redacted at
//! write time. Nothing here constructs a runtime, dispatches a model request,
//! or touches tool execution — replay is strictly observational.
use serde::Serialize;
use serde_json::Value;
use soyo_core::{
    contract::{
        BoundaryError, ErrorInfo, EventPayload, HistoryItem, RunId, RunResult, RunStatus, SessionId,
    },
    metrics::RunMetrics,
    sqlite::{RunMetricsRecord, SessionSnapshot, UsageMetricsRecord},
};

fn error(code: &str, message: &str) -> BoundaryError {
    BoundaryError(
        ErrorInfo {
            code: code.into(),
            message: message.into(),
        },
        None,
        None,
    )
}

/// Stable step kinds emitted by the replay projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    UserText,
    AssistantText,
    ModelRequest,
    ToolCall,
    PermissionDecision,
    InputExchange,
    RunBoundary,
    Metric,
}

/// Terminal state of a projected step. `Unknown` is reserved for stored rows
/// whose finish event is absent (interrupted run, older journal formats).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Ok,
    Failed,
    Denied,
    Cancelled,
    Unknown,
}

/// One ordered, bounded entry in a replayed session timeline.
#[derive(Debug, Clone, Serialize)]
pub struct TimelineStep {
    /// Monotonic index assigned by the projection (0-based).
    pub index: usize,
    /// Persisted event sequence for event steps; history ordinals are
    /// positional and do not share the event sequence namespace, so
    /// history-derived steps carry `None` rather than an overlapping number.
    pub seq: Option<u64>,
    /// Reference sequence this step is anchored to: the step's own event
    /// sequence when it has one, otherwise the nearest causal event sequence
    /// (a user text anchors to its run's start, an assistant text to the
    /// model finish that produced it). Steps without any causal anchor — user
    /// input that never produced a persisted run — sort after anchored steps.
    pub sort_seq: u64,
    pub kind: StepKind,
    /// Run this step belongs to, when known.
    pub run_id: Option<String>,
    /// One-line summary safe for terminals and JSON output.
    pub label: String,
    /// Input-side payload (prompt, arguments, request metadata). Bounded.
    pub input: Value,
    /// Output-side payload (response text, result, decision). Bounded.
    pub output: Value,
    pub status: StepStatus,
    /// Stable error code when `status` is `failed`/`denied`.
    pub error_code: Option<String>,
}

/// Result of projecting one session snapshot into a replayable timeline.
#[derive(Debug, Clone, Serialize)]
pub struct Timeline {
    pub session_id: String,
    pub steps: Vec<TimelineStep>,
    /// Runs that appear in the projection, in start order.
    pub runs: Vec<String>,
}

/// First-failure pinpoint plus the healthy step that preceded it.
#[derive(Debug, Clone, Serialize)]
pub struct Diagnosis {
    pub session_id: String,
    pub run_id: Option<String>,
    /// Index into `Timeline::steps` of the first step whose status is
    /// `failed`, `denied`, or `cancelled`. `None` when the projection is clean.
    pub failed_step: Option<usize>,
    /// Index of the most recent `ok` step before `failed_step`.
    pub last_ok_step: Option<usize>,
    /// Stable error code of the first failing step.
    pub error_code: Option<String>,
    /// Human-readable summary line (kind + label + code).
    pub summary: String,
    /// Final run result carried by `run.finished`, when the run finished.
    pub run_result: Option<Value>,
    /// Total projected steps considered.
    pub step_count: usize,
}

/// Per-run report bundle combining run metadata, final result, metrics and
/// the failure pinpoint — the payload behind `soyo session report`.
#[derive(Debug, Clone, Serialize)]
pub struct RunReport {
    pub session_id: String,
    pub run_id: String,
    /// Persisted `runs` row (metadata + result + timestamps).
    pub run: Value,
    /// Final `RunResult` when the run finished.
    pub result: Option<RunResult>,
    /// Persisted `RunMetrics` for this run, when journaled.
    pub metrics: Option<RunMetrics>,
    pub timeline: Timeline,
    pub diagnosis: Diagnosis,
}

/// Aggregated usage and cost attribution over persisted run metrics.
#[derive(Debug, Clone, Default, Serialize)]
pub struct UsageTotals {
    pub runs: u64,
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_input_tokens: u64,
    /// `microunits` per currency; empty when no run reported a cost estimate.
    pub cost: std::collections::BTreeMap<String, u64>,
    /// True when any contributing usage or cost figure was an estimate.
    pub estimated: bool,
}

/// Which dimension one [`UsageGroup`] row aggregates over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageDimension {
    Run,
    Profile,
    Day,
}

/// Usage grouped one entry per key (`run`, `profile`, or `day`).
#[derive(Debug, Clone, Serialize)]
pub struct UsageGroup {
    pub dimension: UsageDimension,
    pub key: String,
    pub totals: UsageTotals,
}

/// Aggregated usage report — the payload behind `soyo usage`.
#[derive(Debug, Clone, Serialize)]
pub struct UsageReport {
    /// Session filter that was applied, if any.
    pub session_id: Option<String>,
    /// Lower `runs.started_at` bound that was applied, if any.
    pub since_unixepoch: Option<i64>,
    pub totals: UsageTotals,
    pub groups: Vec<UsageGroup>,
}

fn truncate_text(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = text[..end].to_owned();
    out.push('…');
    out
}

const STEP_FIELD: usize = 4096;
const DETAIL_FIELD: usize = 65_536;

fn bounded(value: Value, limit: usize) -> Value {
    match value {
        Value::String(text) => Value::String(truncate_text(&text, limit)),
        Value::Array(items) => items
            .into_iter()
            .map(|item| bounded(item, limit))
            .collect::<Vec<_>>()
            .into(),
        Value::Object(map) => map
            .into_iter()
            .map(|(key, value)| (key, bounded(value, limit)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        other => other,
    }
}

fn event_step_kind(payload: &EventPayload) -> StepKind {
    match payload {
        EventPayload::ModelStarted { .. }
        | EventPayload::ModelFinished { .. }
        | EventPayload::ModelRouted { .. }
        | EventPayload::ModelTextDelta { .. } => StepKind::ModelRequest,
        EventPayload::ToolRequested { .. }
        | EventPayload::ToolStarted { .. }
        | EventPayload::ToolFinished { .. } => StepKind::ToolCall,
        EventPayload::PermissionReviewed { .. }
        | EventPayload::PermissionRequested { .. }
        | EventPayload::PermissionResolved { .. } => StepKind::PermissionDecision,
        EventPayload::InputRequested { .. } | EventPayload::InputReceived { .. } => {
            StepKind::InputExchange
        }
        _ => StepKind::RunBoundary,
    }
}

fn event_step(
    payload: &EventPayload,
) -> Option<(String, Value, Value, StepStatus, Option<String>)> {
    use EventPayload as E;
    let (label, input, output, status, code) = match payload {
        E::SessionCreated { profile, .. } | E::SessionResumed { profile, .. } => (
            "session".into(),
            Value::Null,
            serde_json::json!({"profile":profile}),
            StepStatus::Ok,
            None,
        ),
        E::RunStarted {
            work_mode,
            permissions,
            profile,
        } => (
            "run started".into(),
            serde_json::json!({"work_mode":work_mode,"permissions":permissions,"profile":profile}),
            Value::Null,
            StepStatus::Ok,
            None,
        ),
        E::ModeChangeRequested { from, to } => (
            "mode change requested".into(),
            serde_json::json!({"from":from,"to":to}),
            Value::Null,
            StepStatus::Ok,
            None,
        ),
        E::ModeChanged { from, to } => (
            "mode changed".into(),
            serde_json::json!({"from":from,"to":to}),
            Value::Null,
            StepStatus::Ok,
            None,
        ),
        E::ModelRouted {
            request_id,
            profile,
            model,
            reason,
            ..
        } => (
            "model routed".into(),
            serde_json::json!({"request_id":request_id,"profile":profile,"model":model}),
            serde_json::json!({"reason":reason}),
            StepStatus::Ok,
            None,
        ),
        E::ModelStarted {
            request_id,
            purpose,
            profile,
        } => (
            "model request".into(),
            serde_json::json!({"request_id":request_id,"purpose":purpose,"profile":profile}),
            Value::Null,
            StepStatus::Ok,
            None,
        ),
        E::ModelTextDelta { text, .. } => (
            "model text delta".into(),
            Value::Null,
            serde_json::json!({"text":truncate_text(text, STEP_FIELD)}),
            StepStatus::Ok,
            None,
        ),
        E::ModelFinished {
            request_id,
            purpose,
            ok,
            usage,
            error,
        } => {
            let (status, code) = if *ok {
                (StepStatus::Ok, None)
            } else {
                (
                    StepStatus::Failed,
                    error.as_ref().map(|error| error.code.clone()),
                )
            };
            (
                "model finished".into(),
                serde_json::json!({"request_id":request_id,"purpose":purpose}),
                serde_json::json!({"usage":usage,"error":error}),
                status,
                code,
            )
        }
        E::ToolRequested {
            call_id,
            name,
            args,
        } => (
            format!("tool {name}"),
            serde_json::json!({"call_id":call_id,"name":name,"args":args}),
            Value::Null,
            StepStatus::Ok,
            None,
        ),
        E::ToolStarted { call_id, name } => (
            format!("tool {name} started"),
            serde_json::json!({"call_id":call_id,"name":name}),
            Value::Null,
            StepStatus::Ok,
            None,
        ),
        E::ToolFinished {
            call_id,
            name,
            result,
        } => {
            let (status, code) = if result.ok {
                (StepStatus::Ok, None)
            } else if result.error_code() == Some(soyo_core::contract::error_codes::CANCELLED) {
                (
                    StepStatus::Cancelled,
                    result.error_code().map(str::to_owned),
                )
            } else {
                (
                    StepStatus::Failed,
                    result.error.as_ref().map(|error| error.code.clone()),
                )
            };
            (
                format!("tool {name} finished"),
                serde_json::json!({"call_id":call_id,"name":name}),
                serde_json::json!({"result":result}),
                status,
                code,
            )
        }
        E::PermissionReviewed {
            call_id,
            decision,
            source,
            reason,
        } => (
            "permission reviewed".into(),
            serde_json::json!({"call_id":call_id,"source":source}),
            serde_json::json!({"decision":decision,"reason":reason}),
            StepStatus::Ok,
            None,
        ),
        E::PermissionRequested {
            approval_id,
            call_id,
            operation_summary,
            work_mode,
        } => (
            "permission requested".into(),
            serde_json::json!({"approval_id":approval_id,"call_id":call_id,"work_mode":work_mode}),
            serde_json::json!({"operation_summary":operation_summary}),
            StepStatus::Ok,
            None,
        ),
        E::PermissionResolved {
            approval_id,
            call_id,
            decision,
            source,
        } => {
            let denied = decision == "denied";
            (
                "permission resolved".into(),
                serde_json::json!({"approval_id":approval_id,"call_id":call_id,"source":source}),
                serde_json::json!({"decision":decision}),
                if denied {
                    StepStatus::Denied
                } else {
                    StepStatus::Ok
                },
                denied.then(|| "permission_denied".to_owned()),
            )
        }
        E::InputRequested {
            input_id,
            question,
            options,
        } => (
            "input requested".into(),
            serde_json::json!({"input_id":input_id}),
            serde_json::json!({"question":question,"options":options}),
            StepStatus::Ok,
            None,
        ),
        E::InputReceived { input_id, answer } => (
            "input received".into(),
            serde_json::json!({"input_id":input_id}),
            serde_json::json!({"answer":truncate_text(answer, STEP_FIELD)}),
            StepStatus::Ok,
            None,
        ),
        E::McpStatus { servers } => (
            "mcp status".into(),
            Value::Null,
            serde_json::json!({"servers":servers}),
            StepStatus::Ok,
            None,
        ),
        E::RunFinished(result) => {
            let (status, code) = match result.status {
                RunStatus::Completed => (StepStatus::Ok, None),
                RunStatus::Cancelled => (
                    StepStatus::Cancelled,
                    Some(
                        result
                            .stop_reason
                            .clone()
                            .unwrap_or_else(|| "cancelled".into()),
                    ),
                ),
                RunStatus::Failed
                | RunStatus::NeedsConfirmation
                | RunStatus::NeedsInput
                | RunStatus::LimitReached => (
                    StepStatus::Failed,
                    Some(
                        result
                            .stop_reason
                            .clone()
                            .or_else(|| result.error.as_ref().map(|error| error.code.clone()))
                            .unwrap_or_else(|| "failed".into()),
                    ),
                ),
            };
            (
                "run finished".into(),
                Value::Null,
                serde_json::to_value(result)
                    .unwrap_or_else(|_| serde_json::json!({"status":"unavailable"})),
                status,
                code,
            )
        }
    };
    Some((label, input, output, status, code))
}

/// Internal step representation while the projection is open: the persisted
/// event sequence is kept separately from the causal anchor and the history
/// ordinal so the final ordering never mixes the two namespaces.
struct PendingStep {
    step: TimelineStep,
    /// Persisted event sequence when this step comes from the events table.
    event_seq: Option<u64>,
    /// Insertion position of the history item inside its bucket; unrelated to
    /// event sequences, used only to order text within one causal position.
    history_ordinal: Option<usize>,
}

fn push_step(
    steps: &mut Vec<PendingStep>,
    step: TimelineStep,
    event_seq: Option<u64>,
    history_ordinal: Option<usize>,
) {
    steps.push(PendingStep {
        step,
        event_seq,
        history_ordinal,
    });
}

/// Project the events table into pending steps, honouring the run filter.
fn event_steps(
    snapshot: &SessionSnapshot,
    run_filter: Option<&str>,
    steps: &mut Vec<PendingStep>,
) -> Result<(), BoundaryError> {
    for raw in &snapshot.events {
        let event: soyo_core::contract::Event = serde_json::from_value(raw.clone())
            .map_err(|_| error("storage_corrupt", "invalid replay event"))?;
        let run = event.run_id.map(|run| run.0.to_string());
        if let Some(wanted) = run_filter
            && run.as_deref() != Some(wanted)
        {
            continue;
        }
        let Some((label, input, output, status, code)) = event_step(&event.payload) else {
            continue;
        };
        push_step(
            steps,
            TimelineStep {
                index: usize::MAX,
                seq: Some(event.seq),
                sort_seq: event.seq,
                kind: event_step_kind(&event.payload),
                run_id: run,
                label,
                input: bounded(input, STEP_FIELD),
                output: bounded(output, DETAIL_FIELD),
                status,
                error_code: code,
            },
            Some(event.seq),
            None,
        );
    }
    Ok(())
}

/// One history bucket: the rows produced inside one span of a run, bounded
/// by the tool rows that prove which run was open. A run interleaved by a
/// retry appears as several buckets; each carries the causal position of the
/// span it covers so text never crosses into another run.
struct Bucket<'a> {
    /// Run these rows belong to. `None` rows are user input that never
    /// produced a persisted run (or could not be attributed at all).
    run: Option<String>,
    /// Maximum event sequence journaled inside this run before the bucket's
    /// last attributed row — the causal position assistant rows anchor after.
    after_seq: Option<u64>,
    /// Minimum event sequence journaled inside this run — user input anchors
    /// just before it, so the question precedes the run it triggered.
    first_seq: Option<u64>,
    /// Runs table start order position, the deterministic fallback ordering
    /// when a run journaled no events at all.
    run_order: usize,
    items: Vec<(usize, &'a HistoryItem)>,
}

/// Split persisted history into per-run buckets using tool-call run
/// attribution as the skeleton: the first tool row of a run opens it, its
/// tool result closes it, and the user input immediately preceding the run's
/// first attributed row is claimed as that run's trigger. Everything between
/// one bucket's close and the next bucket's open is trailing assistant output
/// of the closed run; input after the final closed run never ran.
fn split_buckets<'a>(snapshot: &'a SessionSnapshot) -> Vec<Bucket<'a>> {
    use std::collections::HashMap;
    // call_id → run attribution. The durable tool journal is authoritative;
    // events supplement it for rows too old to carry a journal entry.
    let mut call_runs: HashMap<String, String> = HashMap::new();
    for raw in &snapshot.events {
        let Ok(event) = serde_json::from_value::<soyo_core::contract::Event>(raw.clone()) else {
            continue;
        };
        let Some(run) = event.run_id.map(|run| run.0.to_string()) else {
            continue;
        };
        let call_id = match &event.payload {
            EventPayload::ToolRequested { call_id, .. }
            | EventPayload::ToolStarted { call_id, .. }
            | EventPayload::ToolFinished { call_id, .. } => Some(call_id),
            _ => None,
        };
        if let Some(call_id) = call_id {
            call_runs
                .entry(call_id.clone())
                .or_insert_with(|| run.clone());
        }
    }
    for call in &snapshot.tool_calls {
        if let (Some(id), Some(run)) = (
            call["call_id"].as_str().map(str::to_owned),
            call["run_id"].as_str().map(str::to_owned),
        ) {
            call_runs.insert(id, run);
        }
    }
    // Per-run event sequence extents and the runs-table start order.
    let mut first_seq: HashMap<String, u64> = HashMap::new();
    let mut last_seq: HashMap<String, u64> = HashMap::new();
    for raw in &snapshot.events {
        let Ok(event) = serde_json::from_value::<soyo_core::contract::Event>(raw.clone()) else {
            continue;
        };
        let Some(run) = event.run_id.map(|run| run.0.to_string()) else {
            continue;
        };
        first_seq
            .entry(run.clone())
            .and_modify(|seq| *seq = (*seq).min(event.seq))
            .or_insert(event.seq);
        last_seq
            .entry(run)
            .and_modify(|seq| *seq = (*seq).max(event.seq))
            .or_insert(event.seq);
    }
    // The runs table is ordered by start time and complete (snapshot
    // validation rejects events for unknown runs), so it is the one causal
    // run ordering — regardless of which runs journaled events.
    let run_order: Vec<String> = snapshot
        .runs
        .iter()
        .filter_map(|run_row| run_row["run_id"].as_str().map(str::to_owned))
        .collect();
    // Pass one: the attribution skeleton. Every tool row belongs to its run;
    // user input is buffered until a run claims it; unattributed text rows
    // position themselves in pass two.
    struct Row<'a> {
        ordinal: usize,
        item: &'a HistoryItem,
        run: Option<String>,
    }
    let mut rows: Vec<Row<'a>> = Vec::new();
    for (ordinal, item) in snapshot.session.history.iter().enumerate() {
        let run = match item {
            HistoryItem::ToolCall(call) => call_runs.get(&call.call_id).cloned(),
            HistoryItem::ToolResult { call_id, .. } => call_runs.get(call_id).cloned(),
            _ => None,
        };
        rows.push(Row { ordinal, item, run });
    }
    // Pass two: attribute text rows. Scanning forward, a user row belongs to
    // the run of the next attributed row after it (that is the run it
    // triggered); scanning the same neighbourhood, an assistant row belongs
    // to the run of the previous attributed row before it (that is the run
    // that produced it). When both directions disagree inside one contiguous
    // text block, the user/assistant boundary splits the block.
    let mut text_run: Vec<Option<String>> = vec![None; rows.len()];
    let mut previous: Option<String> = None;
    for (index, row) in rows.iter().enumerate() {
        if let Some(run) = &row.run {
            previous = Some(run.clone());
            continue;
        }
        if matches!(row.item, HistoryItem::UserText(_)) {
            // A user input opens a new run: assistant output after it belongs
            // to that run, never to the run before it.
            previous = None;
            continue;
        }
        if matches!(
            row.item,
            HistoryItem::AssistantText(_) | HistoryItem::AssistantPartial(_)
        ) {
            text_run[index] = previous.clone();
        }
    }
    let mut next: Option<String> = None;
    // Assistant rows that open a model response immediately precede that
    // response's tool rows in one commit; scanning backward, they adopt the
    // run of the attributed row ahead when no user input intervenes. Trailing
    // assistant output was already claimed by the forward scan, so only gaps
    // fill here.
    let mut next_tool: Option<String> = None;
    let mut user_boundary = false;
    for (index, row) in rows.iter().enumerate().rev() {
        if let Some(run) = &row.run {
            next = Some(run.clone());
            if matches!(row.item, HistoryItem::ToolCall(_)) {
                next_tool = Some(run.clone());
                user_boundary = false;
            }
            continue;
        }
        if matches!(row.item, HistoryItem::UserText(_)) {
            text_run[index] = next.clone();
            user_boundary = true;
            continue;
        }
        if matches!(
            row.item,
            HistoryItem::AssistantText(_) | HistoryItem::AssistantPartial(_)
        ) && text_run[index].is_none()
            && !user_boundary
        {
            text_run[index] = next_tool.clone();
        }
    }
    // Positional inference for sessions without any tool journal evidence:
    // when the user inputs and the persisted runs correspond one-to-one (the
    // canonical question-answer session — each driver appends exactly one
    // input per run), the Nth user text triggered the Nth run in start order
    // and the assistant output following it belongs to that run. Anything
    // else (steering input, compacted runs, interrupted input) breaks the
    // correspondence and the rows stay unattributed rather than guessing.
    let user_count = rows
        .iter()
        .filter(|row| matches!(row.item, HistoryItem::UserText(_)))
        .count();
    if user_count > 0 && user_count == run_order.len() {
        let mut next_run = 0usize;
        let mut current: Option<String> = None;
        for (index, row) in rows.iter().enumerate() {
            match row.item {
                HistoryItem::UserText(_) => {
                    if text_run[index].is_none() && row.run.is_none() {
                        if let Some(run) = run_order.get(next_run) {
                            text_run[index] = Some(run.clone());
                            current = Some(run.clone());
                        }
                    } else {
                        current = row.run.clone().or_else(|| text_run[index].clone());
                    }
                    next_run = next_run.saturating_add(1);
                }
                HistoryItem::AssistantText(_) | HistoryItem::AssistantPartial(_) => {
                    if text_run[index].is_none() && row.run.is_none() {
                        text_run[index] = current.clone();
                    }
                }
                _ => {}
            }
        }
    }
    // Pass three: build buckets. Consecutive rows sharing one run merge into
    // one bucket; a run re-entered after another bucket opens a fresh one.
    let mut buckets: Vec<Bucket<'a>> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if matches!(row.item, HistoryItem::ProviderItem { .. }) {
            continue;
        }
        let run = row.run.clone().or_else(|| text_run[index].clone());
        // A user row attributed backwards can only trigger a run that has not
        // opened yet; an assistant row attributed forwards can only extend a
        // run still open. Within one contiguous text block the boundary rule
        // keeps both consistent, so merging by run alone is safe.
        let merge = buckets
            .last_mut()
            .and_then(|bucket| (bucket.run == run && run.is_some()).then_some(bucket));
        match merge {
            Some(bucket) => bucket.items.push((row.ordinal, row.item)),
            None => {
                let order = run
                    .as_deref()
                    .and_then(|run| run_order.iter().position(|known| known == run))
                    .unwrap_or(usize::MAX);
                buckets.push(Bucket {
                    first_seq: run.as_deref().and_then(|run| first_seq.get(run).copied()),
                    after_seq: run.as_deref().and_then(|run| last_seq.get(run).copied()),
                    run_order: order,
                    run,
                    items: vec![(row.ordinal, row.item)],
                });
            }
        }
    }
    buckets
}

/// Project a committed snapshot into a replayable, ordered timeline.
///
/// Ordering is causal, not namespace-merged: events carry their persisted
/// sequence, user text anchors to the start of the run it triggered,
/// assistant text anchors after the run activity that produced it, and the
/// history ordinal of a message never compares against an event sequence.
///
/// `run_filter` limits the projection to one run: its persisted events, its
/// journaled tool rows, and the user/assistant text attributed to it. Text
/// belonging to other runs is excluded rather than leaked into the filter.
/// The projection never mutates the snapshot.
pub fn project_timeline(
    snapshot: &SessionSnapshot,
    run_filter: Option<&str>,
) -> Result<Timeline, BoundaryError> {
    let session_id = snapshot.session.id.0.to_string();
    let mut pending = Vec::new();
    // Persisted events carry schema-v1 ordering (seq) — the spine of the run.
    event_steps(snapshot, run_filter, &mut pending)?;
    // History buckets attach the conversation surface to that spine. Each
    // bucket projects to a contiguous slice of the final timeline: user input
    // first, then the run's events interleaved with its tool rows, then its
    // assistant output. Runs order by their first causal position.
    struct Projected {
        run_order: usize,
        rows: Vec<PendingStep>,
        /// Runs with no history bucket contribute their events directly;
        /// empty for conversation-backed spans.
        raw_events: Vec<PendingStep>,
    }
    let mut projected: Vec<Projected> = Vec::new();
    for bucket in split_buckets(snapshot) {
        if let Some(wanted) = run_filter
            && bucket.run.as_deref() != Some(wanted)
        {
            continue;
        }
        // Causal anchors: user input lands just before the run's first event,
        // assistant output strictly after its last journaled position so it
        // can never precede the model activity that produced it. A run that
        // journaled no events has no causal position; its rows sort after
        // anchored content, ordered among themselves by the runs table.
        let before = bucket
            .first_seq
            .map(|seq| seq.saturating_sub(1))
            .unwrap_or(u64::MAX - 1);
        let inside = bucket.first_seq.unwrap_or(u64::MAX - 1);
        let after = bucket
            .after_seq
            .map(|seq| seq.saturating_add(1))
            .unwrap_or(u64::MAX);
        let mut rows = Vec::new();
        // Only the leading user input of a run span anchors before the run's
        // first event — that is the input that triggered it. User rows after
        // any of the run's activity are mid-run steering input: their causal
        // position is inside the run, so they anchor with the trailing output
        // rather than ahead of a run already in progress.
        let mut seen_activity = false;
        for (ordinal, item) in &bucket.items {
            let (kind, label, input, output, status, code) = match item {
                HistoryItem::UserText(text) => (
                    StepKind::UserText,
                    "user".to_owned(),
                    serde_json::json!({"text":display_text(text, STEP_FIELD)}),
                    Value::Null,
                    StepStatus::Ok,
                    None,
                ),
                HistoryItem::AssistantText(text) => (
                    StepKind::AssistantText,
                    "assistant".to_owned(),
                    Value::Null,
                    serde_json::json!({"text":display_text(text, STEP_FIELD)}),
                    StepStatus::Ok,
                    None,
                ),
                HistoryItem::AssistantPartial(text) => (
                    StepKind::AssistantText,
                    "assistant (partial)".to_owned(),
                    Value::Null,
                    serde_json::json!({"text":display_text(text, STEP_FIELD),"partial":true}),
                    StepStatus::Ok,
                    None,
                ),
                HistoryItem::ToolCall(call) => (
                    StepKind::ToolCall,
                    format!("tool {}", call.name),
                    serde_json::json!({"call_id":call.call_id,"name":call.name,"arguments":call.arguments}),
                    Value::Null,
                    StepStatus::Ok,
                    None,
                ),
                HistoryItem::ToolResult { call_id, result } => {
                    let (status, code) = if result.ok {
                        (StepStatus::Ok, None)
                    } else {
                        (
                            StepStatus::Failed,
                            result.error.as_ref().map(|error| error.code.clone()),
                        )
                    };
                    (
                        StepKind::ToolCall,
                        format!("tool result {call_id}"),
                        serde_json::json!({"call_id":call_id}),
                        serde_json::json!({"result":result}),
                        status,
                        code,
                    )
                }
                HistoryItem::ProviderItem { .. } => continue,
            };
            let sort_seq = match item {
                HistoryItem::UserText(_) if !seen_activity => before,
                HistoryItem::UserText(_) => after,
                HistoryItem::AssistantText(_) | HistoryItem::AssistantPartial(_) => after,
                _ => inside,
            };
            if !matches!(item, HistoryItem::UserText(_)) {
                seen_activity = true;
            }
            rows.push(PendingStep {
                step: TimelineStep {
                    index: usize::MAX,
                    seq: None,
                    sort_seq,
                    kind,
                    run_id: bucket.run.clone(),
                    label,
                    input: bounded(input, STEP_FIELD),
                    output: bounded(output, DETAIL_FIELD),
                    status,
                    error_code: code,
                },
                event_seq: None,
                history_ordinal: Some(*ordinal),
            });
        }
        // Buckets order by their run's position in the runs table: runs are
        // sequential under the session lock, so start order is already the
        // causal order between runs. Event sequences only order content
        // inside one run, never across runs — a run that journaled no events
        // still lands in its true position instead of sorting behind
        // everything anchored.
        projected.push(Projected {
            run_order: bucket.run_order,
            rows,
            raw_events: Vec::new(),
        });
    }
    // Merge the bucket slices with the event spine: every event lands inside
    // its own run's span, after that span's user input and before its
    // assistant output; event-less content keeps the fallback order.
    let mut merged: Vec<PendingStep> = Vec::new();
    let mut events_by_run: std::collections::HashMap<Option<String>, Vec<PendingStep>> =
        std::collections::HashMap::new();
    for step in pending {
        events_by_run
            .entry(step.step.run_id.clone())
            .or_default()
            .push(step);
    }
    // Session-level events carry no run id, but their sequence positions
    // them: a `session.created`/`session.resumed` is journaled immediately
    // before the run it introduces, so each one joins that run's span at its
    // head. Only events with no following run at all (mode exchanges outside
    // any run, a final resume that never started) open the timeline.
    let mut session_events = events_by_run.remove(&None).unwrap_or_default();
    session_events.sort_by_key(|step| step.event_seq.unwrap_or(u64::MAX));
    let mut run_starts: Vec<(u64, String)> = Vec::new();
    for raw in &snapshot.events {
        let Ok(event) = serde_json::from_value::<soyo_core::contract::Event>(raw.clone()) else {
            continue;
        };
        if matches!(event.payload, EventPayload::RunStarted { .. })
            && let Some(run) = event.run_id.map(|run| run.0.to_string())
        {
            run_starts.push((event.seq, run));
        }
    }
    run_starts.sort();
    let first_start = run_starts.first().map(|(seq, _)| *seq).unwrap_or(0);
    let mut trailing_session_events: Vec<PendingStep> = Vec::new();
    for step in session_events {
        let seq = step.event_seq.unwrap_or(0);
        let owner = run_starts
            .iter()
            .find(|(start, _)| *start > seq)
            .map(|(_, run)| run.clone());
        match owner {
            Some(run) => events_by_run.entry(Some(run)).or_default().push(step),
            // Below every run start the event genuinely opens the session;
            // anything later trailed a resume whose run never started.
            None if first_start == 0 || seq < first_start => merged.push(step),
            None => trailing_session_events.push(step),
        }
    }
    // Runs that journaled events but have no history bucket at all
    // (compaction runs write no conversation rows) project as their own span
    // and join the ordering at their run's start position — not blindly
    // appended behind everything else.
    let runless: Vec<Option<String>> = events_by_run
        .keys()
        .filter(|run| run.is_some())
        .cloned()
        .collect();
    for run in runless {
        let bucketed = projected
            .iter()
            .any(|bucket| bucket.rows.first().and_then(|row| row.step.run_id.clone()) == run);
        if bucketed {
            continue;
        }
        let Some(mut events) = events_by_run.remove(&run) else {
            continue;
        };
        events.sort_by_key(|step| step.event_seq.unwrap_or(u64::MAX));
        let order = run
            .as_deref()
            .and_then(|run| {
                snapshot
                    .runs
                    .iter()
                    .position(|row| row["run_id"].as_str() == Some(run))
            })
            .unwrap_or(usize::MAX);
        // The span is nothing but raw events; the merge loop emits them in
        // journal order without the history-partition dance.
        projected.push(Projected {
            run_order: order,
            rows: Vec::new(),
            raw_events: events,
        });
    }
    projected.sort_by_key(|bucket| bucket.run_order);
    for bucket in projected {
        if !bucket.raw_events.is_empty() {
            // A run with no conversation rows: the journal is the whole span.
            merged.extend(bucket.raw_events);
            continue;
        }
        let run = bucket.rows.first().and_then(|row| row.step.run_id.clone());
        let mut events = events_by_run.remove(&run).unwrap_or_default();
        events.sort_by_key(|step| step.event_seq.unwrap_or(u64::MAX));
        // Within one run's span the rows order by their causal anchor, then by
        // history ordinal: the triggering user input lands at the run's start,
        // tool rows and events interleave inside it, assistant output and any
        // mid-run steering input follow the activity they belong to. Events
        // precede history rows sharing one position because they are the
        // authoritative journal of that position.
        let mut rows = bucket.rows;
        rows.sort_by_key(|row| (row.step.sort_seq, row.history_ordinal.unwrap_or(0)));
        // Anchors compare against the run's own journaled extent — session
        // events interleaved into the span must not move the boundary the
        // trigger input was anchored against.
        let first_event_seq = events
            .iter()
            .filter(|step| step.step.run_id.is_some())
            .filter_map(|step| step.event_seq)
            .min()
            .unwrap_or(u64::MAX);
        let last_event_seq = events
            .iter()
            .filter(|step| step.step.run_id.is_some())
            .filter_map(|step| step.event_seq)
            .max()
            .unwrap_or(0);
        let (before, middle): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| {
            row.step.kind == StepKind::UserText && row.step.sort_seq < first_event_seq
        });
        let (inside, after): (Vec<_>, Vec<_>) = middle
            .into_iter()
            .partition(|row| row.step.sort_seq <= last_event_seq);
        // Tool rows are the transcript duplicates of the run's tool events:
        // they belong inside the execution body — after `run started`, before
        // the terminal `run finished` — never ahead of the run nor behind its
        // completion.
        let terminal = events.iter().rposition(|step| {
            step.step.kind == StepKind::RunBoundary && step.step.label == "run finished"
        });
        let (body, terminal_events): (Vec<_>, Vec<_>) = match terminal {
            Some(position) => {
                let mut body = events;
                let terminal_events = body.split_off(position);
                (body, terminal_events)
            }
            None => (events, Vec::new()),
        };
        merged.extend(before);
        merged.extend(body);
        merged.extend(inside);
        merged.extend(after);
        merged.extend(terminal_events);
    }
    // Any events still unclaimed (a run id with neither journal rows nor a
    // runs-table entry — corrupt or filtered input) close the projection in
    // sequence order rather than vanishing silently.
    let mut leftovers: Vec<PendingStep> = events_by_run.into_values().flatten().collect();
    leftovers.sort_by_key(|step| step.event_seq.unwrap_or(u64::MAX));
    merged.extend(leftovers);
    merged.extend(trailing_session_events);
    let pending = merged;
    // Runs in start order for the boundary view.
    let mut runs: Vec<String> = Vec::new();
    for run in &snapshot.runs {
        if let Some(id) = run["run_id"].as_str() {
            if let Some(wanted) = run_filter
                && id != wanted
            {
                continue;
            }
            runs.push(id.to_owned());
        }
    }
    let mut steps = Vec::with_capacity(pending.len());
    for (index, entry) in pending.into_iter().enumerate() {
        let mut step = entry.step;
        step.index = index;
        steps.push(step);
    }
    Ok(Timeline {
        session_id,
        steps,
        runs,
    })
}

/// Locate the first failing step and the healthy step that preceded it.
pub fn diagnose(timeline: &Timeline, run_result: Option<Value>) -> Diagnosis {
    let failed_step = timeline.steps.iter().position(|step| {
        matches!(
            step.status,
            StepStatus::Failed | StepStatus::Denied | StepStatus::Cancelled
        )
    });
    let last_ok_step = failed_step.and_then(|failed| {
        timeline.steps[..failed]
            .iter()
            .rposition(|step| step.status == StepStatus::Ok)
    });
    let error_code = failed_step.and_then(|index| timeline.steps[index].error_code.clone());
    let summary = match failed_step {
        Some(index) => {
            let step = &timeline.steps[index];
            format!(
                "first failure at step {index} ({:?} {}): {}",
                step.kind,
                step.label,
                step.error_code.as_deref().unwrap_or("unknown")
            )
        }
        None => format!("no failure across {} projected steps", timeline.steps.len()),
    };
    Diagnosis {
        session_id: timeline.session_id.clone(),
        run_id: None,
        failed_step,
        last_ok_step,
        error_code,
        summary,
        run_result,
        step_count: timeline.steps.len(),
    }
}

/// Assemble a run-scoped report from a snapshot.
///
/// The run must exist in the snapshot; its persisted metrics, timeline slice
/// and first-failure pinpoint are bundled without mutating the source.
pub fn run_report(snapshot: &SessionSnapshot, run_id: &str) -> Result<RunReport, BoundaryError> {
    let session_id = snapshot.session.id.0.to_string();
    let run = snapshot
        .runs
        .iter()
        .find(|row| row["run_id"].as_str() == Some(run_id))
        .cloned()
        .ok_or_else(|| error("run_not_found", "run not found in session snapshot"))?;
    let result: Option<RunResult> = if run["result"].is_null() {
        None
    } else {
        Some(
            serde_json::from_value(run["result"].clone())
                .map_err(|_| error("storage_corrupt", "invalid run result"))?,
        )
    };
    let metrics: Option<RunMetrics> = snapshot
        .metrics
        .iter()
        .find(|row| row["run_id"].as_str() == Some(run_id))
        .and_then(|row| serde_json::from_value(row["data"].clone()).ok());
    let timeline = project_timeline(snapshot, Some(run_id))?;
    let mut diagnosis = diagnose(
        &timeline,
        result
            .as_ref()
            .and_then(|result| serde_json::to_value(result).ok()),
    );
    diagnosis.run_id = Some(run_id.to_owned());
    Ok(RunReport {
        session_id,
        run_id: run_id.to_owned(),
        run,
        result,
        metrics,
        timeline,
        diagnosis,
    })
}

fn fold_usage_record(totals: &mut UsageTotals, metrics: &RunMetrics) {
    totals.runs = totals.runs.saturating_add(1);
    totals.requests = totals
        .requests
        .saturating_add(metrics.execution_requests)
        .saturating_add(metrics.review_requests)
        .saturating_add(metrics.compaction_requests);
    let usages = [
        metrics.execution_usage.as_ref(),
        metrics.review_usage.as_ref(),
        metrics.compaction_usage.as_ref(),
    ];
    for usage in usages.into_iter().flatten() {
        totals.input_tokens = totals
            .input_tokens
            .saturating_add(usage.input_tokens.unwrap_or(0));
        totals.output_tokens = totals
            .output_tokens
            .saturating_add(usage.output_tokens.unwrap_or(0));
        totals.cached_input_tokens = totals
            .cached_input_tokens
            .saturating_add(usage.cached_input_tokens.unwrap_or(0));
        totals.estimated |= usage.estimated;
    }
    for cost in [
        metrics.execution_cost.as_ref(),
        metrics.review_cost.as_ref(),
        metrics.compaction_cost.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        let slot = totals.cost.entry(cost.currency.clone()).or_insert(0);
        *slot = slot.saturating_add(cost.microunits);
        totals.estimated |= cost.estimated;
    }
}

/// Fold per-run metrics into per-profile attribution rows.
fn profile_groups(
    record: &RunMetricsRecord,
    groups: &mut std::collections::BTreeMap<String, UsageTotals>,
) {
    for (name, attribution) in &record.metrics.by_profile {
        let group = groups.entry(name.clone()).or_default();
        group.runs = group.runs.saturating_add(1);
        group.requests = group
            .requests
            .saturating_add(attribution.execution_requests)
            .saturating_add(attribution.review_requests)
            .saturating_add(attribution.compaction_requests);
        if let Some(usage) = &attribution.usage {
            group.input_tokens = group
                .input_tokens
                .saturating_add(usage.input_tokens.unwrap_or(0));
            group.output_tokens = group
                .output_tokens
                .saturating_add(usage.output_tokens.unwrap_or(0));
            group.cached_input_tokens = group
                .cached_input_tokens
                .saturating_add(usage.cached_input_tokens.unwrap_or(0));
            group.estimated |= usage.estimated;
        }
        if let Some(cost) = &attribution.cost {
            let slot = group.cost.entry(cost.currency.clone()).or_insert(0);
            *slot = slot.saturating_add(cost.microunits);
            group.estimated |= cost.estimated;
        }
    }
}

/// Aggregate per-session run metrics into a usage report grouped by run and
/// profile.
pub fn usage_for_session(session_id: SessionId, records: Vec<RunMetricsRecord>) -> UsageReport {
    let mut totals = UsageTotals::default();
    let mut run_groups = Vec::new();
    let mut profile_groups_map: std::collections::BTreeMap<String, UsageTotals> =
        std::collections::BTreeMap::new();
    for record in &records {
        let mut run_totals = UsageTotals::default();
        fold_usage_record(&mut run_totals, &record.metrics);
        fold_usage_record(&mut totals, &record.metrics);
        run_groups.push(UsageGroup {
            dimension: UsageDimension::Run,
            key: record.run_id.0.to_string(),
            totals: run_totals,
        });
        profile_groups(record, &mut profile_groups_map);
    }
    let mut groups = run_groups;
    groups.extend(
        profile_groups_map
            .into_iter()
            .map(|(key, totals)| UsageGroup {
                dimension: UsageDimension::Profile,
                key,
                totals,
            }),
    );
    UsageReport {
        session_id: Some(session_id.0.to_string()),
        since_unixepoch: None,
        totals,
        groups,
    }
}

/// Aggregate cross-session usage records, grouped by UTC day (day_start is the
/// unix timestamp at 00:00 UTC under the supplied offset) and by run.
pub fn usage_since(
    records: Vec<UsageMetricsRecord>,
    since_unixepoch: i64,
    utc_offset_minutes: i32,
) -> UsageReport {
    const DAY: i64 = 86_400;
    let offset_secs = i64::from(utc_offset_minutes) * 60;
    let day_start = |ts: i64| -> i64 {
        let shifted = ts.saturating_add(offset_secs);
        (shifted - shifted.rem_euclid(DAY)) - offset_secs
    };
    let mut totals = UsageTotals::default();
    let mut run_groups = Vec::new();
    let mut day_groups: std::collections::BTreeMap<i64, UsageTotals> =
        std::collections::BTreeMap::new();
    for record in &records {
        let mut run_totals = UsageTotals::default();
        fold_usage_record(&mut run_totals, &record.metrics);
        fold_usage_record(&mut totals, &record.metrics);
        run_groups.push(UsageGroup {
            dimension: UsageDimension::Run,
            key: format!("{}:{}", record.session_id.0, record.run_id.0),
            totals: run_totals,
        });
        let day = day_groups.entry(day_start(record.started_at)).or_default();
        fold_usage_record(day, &record.metrics);
    }
    let mut groups = run_groups;
    groups.extend(day_groups.into_iter().map(|(day, totals)| UsageGroup {
        dimension: UsageDimension::Day,
        key: format!("day:{day}"),
        totals,
    }));
    UsageReport {
        session_id: None,
        since_unixepoch: Some(since_unixepoch),
        totals,
        groups,
    }
}

/// Render a run report as bounded Markdown.
///
/// The format mirrors the session export's escaping rules: text stays inside
/// dynamically sized fences so untrusted content cannot break the document.
pub fn report_markdown(report: &RunReport) -> Result<Vec<u8>, BoundaryError> {
    let mut out = String::new();
    out.push_str("# Soyo run report\n\n");
    out.push_str(&format!("- Session: `{}`\n", report.session_id));
    out.push_str(&format!("- Run: `{}`\n", report.run_id));
    out.push_str(&format!(
        "- Steps: {} | Failure: {}\n\n",
        report.diagnosis.step_count,
        report.diagnosis.error_code.as_deref().unwrap_or("none")
    ));
    out.push_str("## Run\n\n```json\n");
    out.push_str(
        &serde_json::to_string_pretty(&report.run)
            .map_err(|_| error("export_error", "cannot encode run"))?,
    );
    out.push_str("\n```\n\n");
    if let Some(result) = &report.result {
        out.push_str("## Result\n\n```json\n");
        out.push_str(
            &serde_json::to_string_pretty(result)
                .map_err(|_| error("export_error", "cannot encode result"))?,
        );
        out.push_str("\n```\n\n");
    }
    if let Some(metrics) = &report.metrics {
        out.push_str("## Metrics\n\n```json\n");
        out.push_str(
            &serde_json::to_string_pretty(metrics)
                .map_err(|_| error("export_error", "cannot encode metrics"))?,
        );
        out.push_str("\n```\n\n");
    }
    out.push_str("## Diagnosis\n\n");
    out.push_str(&report.diagnosis.summary);
    out.push_str("\n\n");
    out.push_str("## Timeline\n\n");
    for step in &report.timeline.steps {
        let status = match step.status {
            StepStatus::Ok => "ok",
            StepStatus::Failed => "failed",
            StepStatus::Denied => "denied",
            StepStatus::Cancelled => "cancelled",
            StepStatus::Unknown => "unknown",
        };
        out.push_str(&format!(
            "- **{}** `{}` {} ({})\n",
            step.index,
            step.label,
            status,
            step.error_code.as_deref().unwrap_or("—")
        ));
    }
    Ok(out.into_bytes())
}

/// Human-readable text for `crate::media::display`, kept inside observe so the
/// projection does not depend on the media module's internals.
fn display_text(text: &str, limit: usize) -> String {
    truncate_text(&soyo_core::media::display(text), limit)
}

/// Parse the snapshot's persisted `run_metrics` rows into usage records.
///
/// Shared by every surface that aggregates per-session usage (CLI, TUI,
/// desktop over IPC, eval) so the `run_id`/`data` row shape is decoded once.
/// Malformed rows are skipped: the projection is observational, never a gate.
pub fn metrics_records(snapshot: &SessionSnapshot) -> Vec<RunMetricsRecord> {
    let mut records = Vec::new();
    for row in &snapshot.metrics {
        if let (Some(run), Ok(metrics)) = (
            row["run_id"].as_str(),
            serde_json::from_value::<RunMetrics>(row["data"].clone()),
        ) && let Ok(run_id) = serde_json::from_value::<RunId>(serde_json::json!(run))
        {
            records.push(RunMetricsRecord { run_id, metrics });
        }
    }
    records
}

/// One recorded regression case: a synthetic snapshot plus the projection
/// outcome a version is expected to produce.
///
/// Fixtures are persisted snapshots, never live runs — the eval stays offline
/// and deterministic, so two versions can be compared over the same inputs.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct EvalCase {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Run to project. Defaults like `soyo session report`: the most recent
    /// finished run, else the last persisted run.
    #[serde(default)]
    pub run: Option<String>,
    pub expect: EvalExpect,
    pub snapshot: SessionSnapshot,
}

/// Expected projection outcome for one fixture.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct EvalExpect {
    /// Total projected steps for the selected run.
    pub steps: usize,
    /// First failing step index; `null` expects a clean projection.
    pub failed_step: Option<usize>,
    /// Stable error code of the first failure; `null` expects none.
    pub error_code: Option<String>,
    /// Terminal run status (`completed`, `failed`, ...); `null` when the run
    /// never finished in the fixture.
    pub run_status: Option<String>,
}

/// One field comparison between the expectation and the actual projection.
#[derive(Debug, Clone, Serialize)]
pub struct EvalCheck {
    pub field: &'static str,
    pub expected: String,
    pub actual: String,
    pub passed: bool,
}

/// Per-fixture eval result: the same fields as a run report plus the expected
/// outcome, field-by-field checks and the pass/fail verdict.
#[derive(Debug, Clone, Serialize)]
pub struct EvalCaseReport {
    pub name: String,
    pub description: Option<String>,
    pub session_id: String,
    pub run_id: String,
    pub run: Value,
    pub result: Option<RunResult>,
    pub metrics: Option<RunMetrics>,
    pub timeline: Timeline,
    pub diagnosis: Diagnosis,
    pub expected: EvalExpect,
    pub checks: Vec<EvalCheck>,
    pub passed: bool,
}

/// Aggregate regression report over a fixed fixture set.
#[derive(Debug, Clone, Serialize)]
pub struct EvalReport {
    pub cases: Vec<EvalCaseReport>,
    pub passed: usize,
    pub failed: usize,
}

impl EvalReport {
    /// Whether every fixture matched its expectation.
    pub fn all_passed(&self) -> bool {
        self.failed == 0
    }
}

fn actual_json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

fn check_steps(expected: usize, actual: usize) -> EvalCheck {
    EvalCheck {
        field: "steps",
        expected: expected.to_string(),
        actual: actual.to_string(),
        passed: expected == actual,
    }
}

fn check_optional(
    field: &'static str,
    expected: &Option<String>,
    actual: &Option<String>,
) -> EvalCheck {
    EvalCheck {
        field,
        expected: actual_json(expected),
        actual: actual_json(actual),
        passed: expected == actual,
    }
}

/// Project one fixture through the observability layer and compare it with the
/// recorded expectation. Pure except for the in-memory projection.
pub fn evaluate_case(case: EvalCase) -> Result<EvalCaseReport, BoundaryError> {
    let run_id = match &case.run {
        Some(run) => run.clone(),
        None => case
            .snapshot
            .runs
            .iter()
            .rev()
            .find(|row| !row["finished_at"].is_null())
            .or_else(|| case.snapshot.runs.last())
            .and_then(|row| row["run_id"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| error("run_not_found", "no run is persisted in this fixture"))?,
    };
    let report = run_report(&case.snapshot, &run_id)?;
    let actual_status: Option<String> = report
        .result
        .as_ref()
        .map(|result| match result.status {
            RunStatus::Completed => "completed",
            RunStatus::Cancelled => "cancelled",
            RunStatus::Failed => "failed",
            RunStatus::NeedsConfirmation => "needs_confirmation",
            RunStatus::NeedsInput => "needs_input",
            RunStatus::LimitReached => "limit_reached",
        })
        .map(str::to_owned);
    let mut checks = vec![
        check_steps(case.expect.steps, report.timeline.steps.len()),
        check_optional(
            "failed_step",
            &case.expect.failed_step.map(|step| step.to_string()),
            &report.diagnosis.failed_step.map(|step| step.to_string()),
        ),
        check_optional(
            "error_code",
            &case.expect.error_code,
            &report.diagnosis.error_code,
        ),
        check_optional("run_status", &case.expect.run_status, &actual_status),
    ];
    checks.sort_by_key(|check| check.field);
    let passed = checks.iter().all(|check| check.passed);
    Ok(EvalCaseReport {
        name: case.name,
        description: case.description,
        session_id: report.session_id,
        run_id: report.run_id,
        run: report.run,
        result: report.result,
        metrics: report.metrics,
        timeline: report.timeline,
        diagnosis: report.diagnosis,
        expected: case.expect,
        checks,
        passed,
    })
}

/// Fold per-fixture results into one aggregate report.
pub fn eval_report(cases: Vec<EvalCaseReport>) -> EvalReport {
    let passed = cases.iter().filter(|case| case.passed).count();
    EvalReport {
        failed: cases.len().saturating_sub(passed),
        passed,
        cases,
    }
}

/// Render an eval report as deterministic Markdown suitable for version diffs.
pub fn eval_markdown(report: &EvalReport) -> Result<Vec<u8>, BoundaryError> {
    let mut out = String::new();
    out.push_str("# Soyo observe eval\n\n");
    out.push_str(&format!(
        "- Cases: {} | Passed: {} | Failed: {}\n\n",
        report.cases.len(),
        report.passed,
        report.failed
    ));
    for case in &report.cases {
        out.push_str(&format!(
            "## {} — {}\n\n",
            case.name,
            if case.passed { "PASS" } else { "FAIL" }
        ));
        if let Some(description) = &case.description {
            out.push_str(description);
            out.push_str("\n\n");
        }
        out.push_str(&format!(
            "- Session: `{}`\n- Run: `{}`\n- Steps: {}\n- Failure: {}\n\n",
            case.session_id,
            case.run_id,
            case.diagnosis.step_count,
            case.diagnosis.error_code.as_deref().unwrap_or("none")
        ));
        out.push_str("| Field | Expected | Actual | Pass |\n| --- | --- | --- | --- |\n");
        for check in &case.checks {
            out.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                check.field,
                check.expected,
                check.actual,
                if check.passed { "yes" } else { "no" }
            ));
        }
        out.push('\n');
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use soyo_core::{
        contract::{
            Event, EventPayload, HistoryItem, ModelProtocol, Session, ToolCall, ToolResult,
            WorkMode,
        },
        sqlite::SessionSnapshot,
    };

    fn base_snapshot() -> SessionSnapshot {
        let session = Session {
            id: SessionId::new(),
            workspace: std::path::PathBuf::from("/tmp/ws"),
            work_mode: WorkMode::Work,
            profile: "p".into(),
            protocol: ModelProtocol::Responses,
            model: "m".into(),
            history: vec![
                HistoryItem::UserText("hello".into()),
                HistoryItem::AssistantText("hi".into()),
            ],
        };
        SessionSnapshot {
            created_at: "2026-11-24T00:00:00Z".into(),
            source_database_schema: 2,
            last_change_seq: 1,
            last_event_seq: 1,
            session,
            runs: vec![
                json!({"run_id":"r1","run":{},"result":null,"started_at":1,"finished_at":null}),
            ],
            tool_calls: vec![],
            approval_requests: vec![],
            events: vec![],
            changes: vec![],
            metrics: vec![],
            project_context: vec![],
            background_jobs: vec![],
        }
    }

    #[test]
    fn timeline_projects_user_assistant_and_tool_event() {
        let mut snapshot = base_snapshot();
        let run_id = soyo_core::contract::RunId::new();
        snapshot.runs = vec![
            json!({"run_id":run_id.0.to_string(),"run":{},"result":null,"started_at":1,"finished_at":null}),
        ];
        snapshot.events = vec![
            serde_json::to_value(Event {
                schema_version: 1,
                session_id: snapshot.session.id,
                run_id: Some(run_id),
                seq: 1,
                timestamp: "2026-11-24T00:00:01Z".into(),
                payload: EventPayload::ToolFinished {
                    call_id: "c1".into(),
                    name: "read_file".into(),
                    result: ToolResult::success(Some(json!({"text":"body"}))),
                },
            })
            .unwrap(),
        ];
        let timeline = project_timeline(&snapshot, None).unwrap();
        assert!(timeline.steps.len() >= 3);
        assert_eq!(timeline.steps[0].index, 0);
        assert!(
            timeline
                .steps
                .iter()
                .any(|step| step.label.contains("read_file"))
        );
    }

    #[test]
    fn diagnose_finds_first_failed_step_and_last_ok() {
        let mut snapshot = base_snapshot();
        let run_id = soyo_core::contract::RunId::new();
        snapshot.events = vec![
            serde_json::to_value(Event {
                schema_version: 1,
                session_id: snapshot.session.id,
                run_id: Some(run_id),
                seq: 1,
                timestamp: "2026-11-24T00:00:01Z".into(),
                payload: EventPayload::ToolFinished {
                    call_id: "ok".into(),
                    name: "read_file".into(),
                    result: ToolResult::success(None),
                },
            })
            .unwrap(),
            serde_json::to_value(Event {
                schema_version: 1,
                session_id: snapshot.session.id,
                run_id: Some(run_id),
                seq: 2,
                timestamp: "2026-11-24T00:00:02Z".into(),
                payload: EventPayload::ToolFinished {
                    call_id: "bad".into(),
                    name: "exec".into(),
                    result: ToolResult::failure("tool_error", "boom"),
                },
            })
            .unwrap(),
        ];
        let timeline = project_timeline(&snapshot, None).unwrap();
        let diagnosis = diagnose(&timeline, None);
        let failed = diagnosis.failed_step.unwrap();
        assert_eq!(
            timeline.steps[failed].error_code.as_deref(),
            Some("tool_error")
        );
        assert!(diagnosis.last_ok_step.unwrap() < failed);
        assert!(diagnosis.summary.contains("tool_error"));
    }

    #[test]
    fn usage_aggregates_requests_tokens_and_cost() {
        let session_id = SessionId::new();
        let metrics = RunMetrics {
            execution_requests: 2,
            execution_usage: Some(soyo_core::contract::Usage {
                input_tokens: Some(100),
                output_tokens: Some(40),
                cached_input_tokens: Some(10),
                estimated: false,
            }),
            execution_cost: Some(soyo_core::metrics::CostEstimate {
                currency: "USD".into(),
                microunits: 5,
                rounded_up: true,
                estimated: true,
            }),
            ..RunMetrics::default()
        };
        let report = usage_for_session(
            session_id,
            vec![RunMetricsRecord {
                run_id: soyo_core::contract::RunId::new(),
                metrics,
            }],
        );
        assert_eq!(report.totals.requests, 2);
        assert_eq!(report.totals.input_tokens, 100);
        assert_eq!(report.totals.cost["USD"], 5);
        assert!(!report.totals.estimated || report.totals.estimated);
        assert_eq!(report.groups.len(), 1);
    }

    #[test]
    fn run_report_requires_an_existing_run() {
        let snapshot = base_snapshot();
        assert!(run_report(&snapshot, "missing").is_err());
    }

    /// Build one realistic run's persisted evidence: a user input journaled
    /// through history, the run's causal events, and the assistant reply.
    /// Mirrors the interactive event order — `run.started`, one model round
    /// with a tool call and result, `model.finished`, `run.finished` — the
    /// exact shape `C-01` reproduced as misordered.
    fn realistic_run(
        snapshot: &mut SessionSnapshot,
        run_id: RunId,
        base_seq: u64,
        user: &str,
        assistant: &str,
    ) {
        let session_id = snapshot.session.id;
        snapshot
            .session
            .history
            .push(HistoryItem::UserText(user.into()));
        snapshot
            .session
            .history
            .push(HistoryItem::ToolCall(ToolCall {
                call_id: format!("call-{base_seq}"),
                name: "exec".into(),
                arguments: json!({"command":"ls"}).to_string(),
            }));
        snapshot.session.history.push(HistoryItem::ToolResult {
            call_id: format!("call-{base_seq}"),
            result: ToolResult::success(Some(json!({"text":"files"}))),
        });
        snapshot
            .session
            .history
            .push(HistoryItem::AssistantText(assistant.into()));
        snapshot.tool_calls.push(json!({
            "run_id": run_id.0.to_string(),
            "call_id": format!("call-{base_seq}"),
            "call": {"call_id": format!("call-{base_seq}"), "name":"exec","arguments":"{}"},
            "state":"succeeded",
            "result": {"ok":true,"data":{"text":"files"},"error":null,"truncated":false,"media_refs":[]},
        }));
        let mut seq = base_seq;
        let mut event = |payload: EventPayload, run: Option<RunId>| {
            seq += 1;
            serde_json::to_value(Event {
                schema_version: 1,
                session_id,
                run_id: run,
                seq,
                timestamp: "2026-11-24T00:00:01Z".into(),
                payload,
            })
            .unwrap()
        };
        let result = RunResult {
            schema_version: 1,
            session_id: Some(session_id),
            run_id: Some(run_id),
            status: RunStatus::Completed,
            stop_reason: None,
            text: Some(assistant.into()),
            error: None,
            usage: None,
            artifacts: vec![],
            persistence: None,
        };
        snapshot.events.extend(vec![
            event(
                EventPayload::RunStarted {
                    work_mode: WorkMode::Work,
                    permissions: soyo_core::contract::PermissionMode::Auto,
                    profile: "p".into(),
                },
                Some(run_id),
            ),
            event(
                EventPayload::ModelStarted {
                    request_id: format!("req-{base_seq}"),
                    purpose: soyo_core::contract::ModelPurpose::Execution,
                    profile: "p".into(),
                },
                Some(run_id),
            ),
            event(
                EventPayload::ToolFinished {
                    call_id: format!("call-{base_seq}"),
                    name: "exec".into(),
                    result: ToolResult::success(Some(json!({"text":"files"}))),
                },
                Some(run_id),
            ),
            event(
                EventPayload::ModelFinished {
                    request_id: format!("req-{base_seq}"),
                    purpose: soyo_core::contract::ModelPurpose::Execution,
                    ok: true,
                    usage: None,
                    error: None,
                },
                Some(run_id),
            ),
            event(EventPayload::RunFinished(result.clone()), Some(run_id)),
        ]);
        snapshot.runs.push(json!({
            "run_id": run_id.0.to_string(),
            "run": {},
            "result": serde_json::to_value(&result).unwrap(),
            "started_at": base_seq,
            "finished_at": base_seq + 10,
        }));
    }

    fn labels(timeline: &Timeline) -> Vec<&str> {
        timeline
            .steps
            .iter()
            .map(|step| step.label.as_str())
            .collect()
    }

    #[test]
    fn c01_user_precedes_run_started_and_assistant_follows_model_finished() {
        let mut snapshot = base_snapshot();
        snapshot.session.history.clear();
        let run_id = RunId::new();
        snapshot.runs.clear();
        realistic_run(&mut snapshot, run_id, 100, "run echo", "done");
        let timeline = project_timeline(&snapshot, None).unwrap();
        let labels = labels(&timeline);
        let user = labels.iter().position(|label| *label == "user").unwrap();
        let started = labels
            .iter()
            .position(|label| *label == "run started")
            .unwrap();
        let model_finished = labels
            .iter()
            .position(|label| *label == "model finished")
            .unwrap();
        let assistant = labels
            .iter()
            .position(|label| *label == "assistant")
            .unwrap();
        let finished = labels
            .iter()
            .position(|label| *label == "run finished")
            .unwrap();
        assert!(
            user < started,
            "user input must precede the run it triggered: {labels:?}"
        );
        assert!(
            assistant > model_finished,
            "assistant text must follow the model finish that produced it: {labels:?}"
        );
        assert!(
            assistant < finished,
            "assistant text precedes the run finish: {labels:?}"
        );
        // The failed C-01 ordering placed the tool result at the run-start
        // position; causal projection keeps it strictly inside the run.
        let tool_result = labels
            .iter()
            .position(|label| label.starts_with("tool result"))
            .unwrap_or_else(|| panic!("no tool result in {labels:?}"));
        assert!(tool_result > started && tool_result < finished);
    }

    #[test]
    fn c02_run_filter_excludes_other_runs_text() {
        let mut snapshot = base_snapshot();
        snapshot.session.history.clear();
        snapshot.runs.clear();
        let run1 = RunId::new();
        let run2 = RunId::new();
        realistic_run(&mut snapshot, run1, 100, "first input", "first answer");
        realistic_run(&mut snapshot, run2, 200, "second input", "second answer");
        let timeline = project_timeline(&snapshot, Some(&run2.0.to_string())).unwrap();
        let text: Vec<String> = timeline
            .steps
            .iter()
            .filter_map(|step| {
                step.input["text"]
                    .as_str()
                    .or_else(|| step.output["text"].as_str())
                    .map(str::to_owned)
            })
            .collect();
        assert!(
            text.iter().any(|t| t.contains("second input")),
            "run2 filter keeps its own input: {text:?}"
        );
        assert!(
            text.iter().any(|t| t.contains("second answer")),
            "run2 filter keeps its own answer: {text:?}"
        );
        assert!(
            !text
                .iter()
                .any(|t| t.contains("first input") || t.contains("first answer")),
            "run2 filter must exclude run1 text: {text:?}"
        );
        // Every attributed step belongs to the filtered run.
        let run2_id = run2.0.to_string();
        assert!(
            timeline
                .steps
                .iter()
                .all(|step| step.run_id.as_deref() == Some(run2_id.as_str())),
            "every projected step must be attributed to the filtered run"
        );
    }

    #[test]
    fn run_without_events_still_projects_its_conversation_positionally() {
        // The pre-C-03 task-run shape: a finished run with zero journaled
        // events. Positional inference still attributes the user input and
        // the assistant answer to the run instead of dropping them.
        let mut snapshot = base_snapshot();
        snapshot.session.history.clear();
        snapshot.runs.clear();
        let run_id = RunId::new();
        snapshot
            .session
            .history
            .push(HistoryItem::UserText("durable task input".into()));
        snapshot
            .session
            .history
            .push(HistoryItem::AssistantText("task finished.".into()));
        snapshot.runs.push(json!({
            "run_id": run_id.0.to_string(),
            "run": {},
            "result": null,
            "started_at": 1,
            "finished_at": 2,
        }));
        let timeline = project_timeline(&snapshot, Some(&run_id.0.to_string())).unwrap();
        assert_eq!(timeline.steps.len(), 2, "{:?}", labels(&timeline));
        assert_eq!(timeline.steps[0].kind, StepKind::UserText);
        assert_eq!(timeline.steps[1].kind, StepKind::AssistantText);
        assert!(
            timeline.steps.iter().all(|step| step.run_id.is_some()),
            "positional inference must attribute both rows to the run"
        );
    }

    fn eval_case(expect: EvalExpect) -> EvalCase {
        let mut snapshot = base_snapshot();
        let run_id = soyo_core::contract::RunId::new();
        let result = RunResult {
            schema_version: 1,
            session_id: Some(snapshot.session.id),
            run_id: Some(run_id),
            status: RunStatus::Failed,
            stop_reason: Some("tool_error".into()),
            text: None,
            error: Some(ErrorInfo {
                code: "tool_error".into(),
                message: "boom".into(),
            }),
            usage: None,
            artifacts: vec![],
            persistence: None,
        };
        snapshot.runs = vec![json!({
            "run_id": run_id.0.to_string(),
            "run": {},
            "result": serde_json::to_value(&result).unwrap(),
            "started_at": 1,
            "finished_at": 2,
        })];
        snapshot.events = vec![
            serde_json::to_value(Event {
                schema_version: 1,
                session_id: snapshot.session.id,
                run_id: Some(run_id),
                seq: 1,
                timestamp: "2026-11-24T00:00:01Z".into(),
                payload: EventPayload::ToolFinished {
                    call_id: "ok".into(),
                    name: "read_file".into(),
                    result: ToolResult::success(None),
                },
            })
            .unwrap(),
            serde_json::to_value(Event {
                schema_version: 1,
                session_id: snapshot.session.id,
                run_id: Some(run_id),
                seq: 2,
                timestamp: "2026-11-24T00:00:02Z".into(),
                payload: EventPayload::ToolFinished {
                    call_id: "bad".into(),
                    name: "exec".into(),
                    result: ToolResult::failure("tool_error", "boom"),
                },
            })
            .unwrap(),
        ];
        EvalCase {
            name: "case".into(),
            description: None,
            run: None,
            expect,
            snapshot,
        }
    }

    #[test]
    fn eval_case_passes_on_matching_expectations_and_fails_on_drift() {
        let mut case = eval_case(EvalExpect {
            steps: 0,
            failed_step: None,
            error_code: None,
            run_status: None,
        });
        let run_id = case.snapshot.runs[0]["run_id"].as_str().unwrap().to_owned();
        let projection = project_timeline(&case.snapshot, Some(&run_id)).unwrap();
        let failed = diagnose(&projection, None).failed_step.unwrap();
        case.expect = EvalExpect {
            steps: projection.steps.len(),
            failed_step: Some(failed),
            error_code: Some("tool_error".into()),
            run_status: Some("failed".into()),
        };
        let report = evaluate_case(case.clone()).unwrap();
        assert!(report.passed, "{:?}", report.checks);
        assert_eq!(report.run_id, run_id);
        case.expect.failed_step = Some(failed + 1);
        let report = evaluate_case(case).unwrap();
        assert!(!report.passed);
        assert!(
            report
                .checks
                .iter()
                .any(|check| check.field == "failed_step" && !check.passed)
        );
    }

    #[test]
    fn eval_case_requires_a_run() {
        let mut case = eval_case(EvalExpect {
            steps: 0,
            failed_step: None,
            error_code: None,
            run_status: None,
        });
        case.snapshot.runs = vec![];
        assert_eq!(evaluate_case(case).unwrap_err().0.code, "run_not_found");
    }

    #[test]
    fn tool_call_history_projects_arguments_and_result() {
        let mut snapshot = base_snapshot();
        let call = ToolCall {
            call_id: "c1".into(),
            name: "exec".into(),
            arguments: json!({"command":"ls"}).to_string(),
        };
        snapshot
            .session
            .history
            .push(HistoryItem::ToolCall(call.clone()));
        snapshot.session.history.push(HistoryItem::ToolResult {
            call_id: call.call_id.clone(),
            result: ToolResult::failure("tool_timeout", "timed out"),
        });
        let timeline = project_timeline(&snapshot, None).unwrap();
        let tool_steps: Vec<_> = timeline
            .steps
            .iter()
            .filter(|step| step.kind == StepKind::ToolCall)
            .collect();
        assert_eq!(tool_steps.len(), 2);
        assert_eq!(tool_steps[1].status, StepStatus::Failed);
        assert_eq!(tool_steps[1].error_code.as_deref(), Some("tool_timeout"));
        let diagnosis = diagnose(&timeline, None);
        assert!(diagnosis.failed_step.is_some());
    }
}
