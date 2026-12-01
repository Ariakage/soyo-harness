//! Anthropic Messages text and local-tool subset, including signed blocks.
use super::{
    ModelSettings, failure, object,
    transport::{EventStream, HttpTransport},
};
use crate::{
    boundary::{Cancellation, Model, ModelRequest, ModelStream, ModelUpdate, Operation},
    contract::{BoundaryError, HistoryItem, ModelProtocol, ModelPurpose, Session, ToolCall, Usage},
    media,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const MAX_BLOCKS: usize = 256;
/// Documented server-side web search tool version. The provider executes the
/// searches and returns result blocks inside the same assistant message.
const WEB_SEARCH_TOOL_TYPE: &str = "web_search_20250305";
const MAX_WEB_RESULTS: usize = 100;
const MAX_CITATIONS: usize = 256;
/// Supported Messages API versions. No beta features are enabled.
#[derive(Debug, Clone, Copy, Default)]
pub enum AnthropicVersion {
    #[default]
    V20261021,
    V20230601,
}
impl AnthropicVersion {
    fn header(self) -> &'static str {
        match self {
            Self::V20261021 => "2026-10-21",
            Self::V20230601 => "2023-06-01",
        }
    }
}
pub struct AnthropicModel {
    transport: Arc<HttpTransport>,
    settings: ModelSettings,
    version: AnthropicVersion,
    prompt_cache: bool,
    official_provider: bool,
    native_web_search: bool,
    native_search_max_uses: u32,
    warmups: Mutex<BTreeMap<String, Arc<AsyncMutex<Option<Instant>>>>>,
}
impl AnthropicModel {
    pub fn new(
        transport: Arc<HttpTransport>,
        settings: ModelSettings,
        version: AnthropicVersion,
    ) -> Self {
        Self {
            transport,
            settings,
            version,
            prompt_cache: false,
            official_provider: false,
            native_web_search: false,
            native_search_max_uses: crate::web::DEFAULT_NATIVE_MAX_USES,
            warmups: Mutex::new(BTreeMap::new()),
        }
    }
    /// Declare the provider-native server web search tool for execution
    /// requests. Only the official Anthropic Messages endpoint implements the
    /// server tool; compatible endpoints keep the host fallback instead.
    /// The declaration is bounded with `max_uses` because the provider, not
    /// the host, executes and bills these searches.
    pub fn with_native_web_search(mut self, enabled: bool) -> Self {
        self.native_web_search = enabled;
        self
    }
    /// Bound the provider-native search tool per request. Anthropic accepts
    /// 1..=20 uses of `web_search_20250305`; the host default stays small.
    pub fn with_native_search_max_uses(mut self, max_uses: u32) -> Self {
        self.native_search_max_uses = max_uses;
        self
    }
    fn declares_native_web_search(&self, request: &ModelRequest) -> bool {
        self.native_web_search
            && self.official_provider
            && request.purpose == ModelPurpose::Execution
            && request.allow_server_tools
    }
    /// Enable Anthropic ephemeral caching when the endpoint explicitly supports it.
    pub fn with_prompt_cache(mut self, enabled: bool) -> Self {
        self.prompt_cache = enabled;
        self
    }
    /// Enable official Anthropic Messages endpoint capabilities: ephemeral prompt
    /// caching, adaptive thinking with summarized display, and resumable text
    /// truncation handling at `max_tokens`.
    pub fn with_official_provider(mut self, enabled: bool) -> Self {
        self.official_provider = enabled;
        if enabled {
            self.prompt_cache = true;
        }
        self
    }
    fn warmup_slot(&self, body: &Value) -> Option<Arc<AsyncMutex<Option<Instant>>>> {
        let key = json!({"tools":body.get("tools"),"static_system":body["system"][0]["text"]})
            .to_string();
        let key: String = Sha256::digest(key.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut slots = self.warmups.lock().ok()?;
        if !slots.contains_key(&key) && slots.len() >= 128 {
            slots.retain(|_, slot| Arc::strong_count(slot) > 1);
            if slots.len() >= 128 {
                return None;
            }
        }
        Some(
            slots
                .entry(key)
                .or_insert_with(|| Arc::new(AsyncMutex::new(None)))
                .clone(),
        )
    }
    fn request_body(&self, request: &ModelRequest) -> Result<Value, BoundaryError> {
        self.serialized_request(request, true)
    }
    fn serialized_request(
        &self,
        request: &ModelRequest,
        check_budget: bool,
    ) -> Result<Value, BoundaryError> {
        let output = self.settings.validate(request)?;
        let mut messages = history(
            &request.history,
            self.settings.multimodal,
            &request.media,
            request.purpose == ModelPurpose::Execution,
        )?;
        let cached_system = self.prompt_cache && !request.instructions.is_empty();
        let system = if self.prompt_cache {
            let mut blocks = Vec::new();
            if !request.instructions.is_empty() {
                blocks.push(json!({
                    "type": "text",
                    "text": request.instructions,
                    "cache_control": {"type": "ephemeral"},
                }));
            }
            if let Some(dynamic) = &request.dynamic_instructions
                && !dynamic.is_empty()
            {
                blocks.push(json!({"type":"text","text":dynamic}));
            }
            json!(blocks)
        } else {
            json!(request.combined_instructions())
        };
        let native_search = self.declares_native_web_search(request);
        // Only client tool definitions carry the cache breakpoint. Server tool
        // definitions stay unmarked so official endpoints never receive a
        // cache marker on a provider-owned tool schema.
        let cached_tools = self.prompt_cache && !request.tools.is_empty();
        if self.prompt_cache && !messages.is_empty() {
            let used = usize::from(cached_tools) + usize::from(cached_system);
            let remaining = 4usize.saturating_sub(used);
            if remaining >= 2 && messages.len() >= 3 {
                let index = messages.len() - 3;
                mark_message_cache_control(&mut messages[index]);
            }
            if remaining >= 1
                && let Some(last) = messages.last_mut()
            {
                mark_message_cache_control(last);
            }
        }
        let mut body = json!({"model":self.settings.model,"messages":messages,"max_tokens":output,"stream":self.settings.stream});
        let map = body
            .as_object_mut()
            .ok_or_else(|| failure("invalid_config", "invalid request body"))?;
        if !request.combined_instructions().is_empty() {
            map.insert("system".into(), system);
        }
        if self.official_provider && matches!(self.version, AnthropicVersion::V20261021) {
            map.insert(
                "thinking".into(),
                json!({"type": "adaptive", "display": "summarized"}),
            );
        }
        if let Some(effort) = self.settings.thinking_effort {
            map.insert("output_config".into(), json!({"effort":effort}));
        }
        if native_search || !request.tools.is_empty() {
            let mut tools: Vec<_> = request
                .tools
                .iter()
                .filter(|tool| !(native_search && tool.name == super::WEB_SEARCH_TOOL))
                .map(|tool| {
                    let mut definition = json!({
                        "name": tool.name,
                        "description": super::projected_tool_description(tool),
                        "input_schema": tool.input_schema,
                    });
                    if self.settings.strict_tools {
                        definition["strict"] = json!(true);
                    }
                    definition
                })
                .collect();
            if cached_tools && let Some(last) = tools.last_mut() {
                last["cache_control"] = json!({"type": "ephemeral"});
            }
            if native_search {
                // The provider executes this tool and returns `server_tool_use`
                // and `web_search_tool_result` blocks; the host never
                // dispatches a call named `web_search` for it. `max_uses`
                // bounds the provider-side searches per request.
                tools.push(json!({
                    "type": WEB_SEARCH_TOOL_TYPE,
                    "name": super::WEB_SEARCH_TOOL,
                    "max_uses": self.native_search_max_uses,
                }));
            }
            map.insert("tools".into(), Value::Array(tools));
        }
        self.settings
            .fit_output(&mut body, "max_tokens", output, check_budget)?;
        Ok(body)
    }
}
impl crate::context_builder::RequestCounter for AnthropicModel {
    fn count(
        &self,
        request: &ModelRequest,
        identity: &crate::context_builder::CountingIdentity,
        fingerprint: &str,
    ) -> Result<crate::context_builder::CountEvidence, BoundaryError> {
        let body = self.serialized_request(request, false)?;
        super::count_wire(
            request,
            identity,
            fingerprint,
            &self.settings,
            crate::contract::ModelProtocol::AnthropicMessages,
            &body,
        )
    }
}
impl Model for AnthropicModel {
    fn request_counter(&self) -> Option<&dyn crate::context_builder::RequestCounter> {
        Some(self)
    }

    fn validate_session(&self, session: &Session) -> Result<(), BoundaryError> {
        if session.protocol != ModelProtocol::AnthropicMessages
            || session.profile != self.settings.profile
            || session.model != self.settings.model
        {
            return Err(failure(
                "invalid_config",
                "session model or protocol differs from the configured profile",
            ));
        }
        Ok(())
    }
    fn start<'a>(
        &'a self,
        request: &'a ModelRequest,
        cancel: &'a dyn Cancellation,
    ) -> Operation<'a, Box<dyn ModelStream>> {
        Box::pin(async move {
            let body = self.request_body(request)?;
            let warmup_eligible = body["system"][0].get("cache_control").is_some()
                || body["tools"]
                    .as_array()
                    .and_then(|tools| tools.last())
                    .and_then(|tool| tool.get("cache_control"))
                    .is_some();
            let mut warmup = if warmup_eligible {
                if let Some(slot) = self.warmup_slot(&body) {
                    let guard = tokio::select! { biased; () = cancel.cancelled() => return Err(failure("cancelled", "request cancelled")), guard = slot.lock_owned() => guard };
                    if guard.is_some_and(|at| at.elapsed() < Duration::from_secs(240)) {
                        None
                    } else {
                        Some(guard)
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let response = self
                .transport
                .post("messages", &body, Some(self.version.header()), cancel)
                .await?;
            let allow_truncated =
                self.official_provider && request.purpose == ModelPurpose::Execution;
            if self.settings.stream {
                let stream = AnthropicStream {
                    events: response.events()?,
                    state: StreamState::default(),
                    finished: false,
                    settings: self.settings.clone(),
                    allow_truncated,
                };
                Ok(Box::new(WarmStream {
                    inner: stream,
                    warmup,
                }) as Box<dyn ModelStream>)
            } else {
                let value = response.json(cancel).await?;
                self.settings.observe_output_limit(&value);
                let (parsed, usage) = parse_message(&value, allow_truncated)?;
                if let Some(mut guard) = warmup.take() {
                    *guard = Some(Instant::now());
                }
                let update = match parsed {
                    ParsedBlocks::Complete(items) => ModelUpdate::Finished { items, usage },
                    ParsedBlocks::Truncated(items) => {
                        ModelUpdate::OutputLimitTruncated { items, usage }
                    }
                    ParsedBlocks::Paused(items) => ModelUpdate::ServerToolPaused { items, usage },
                };
                Ok(Box::new(Ready(Some(update))) as Box<dyn ModelStream>)
            }
        })
    }
}
struct WarmStream {
    inner: AnthropicStream,
    warmup: Option<OwnedMutexGuard<Option<Instant>>>,
}
impl ModelStream for WarmStream {
    fn next<'a>(&'a mut self, cancel: &'a dyn Cancellation) -> Operation<'a, Option<ModelUpdate>> {
        Box::pin(async move {
            let result = self.inner.next(cancel).await;
            if let Some(mut guard) = self.warmup.take()
                && matches!(result, Ok(Some(_)))
            {
                *guard = Some(Instant::now());
            }
            result
        })
    }
}
struct Ready(Option<ModelUpdate>);
impl ModelStream for Ready {
    fn next<'a>(&'a mut self, cancel: &'a dyn Cancellation) -> Operation<'a, Option<ModelUpdate>> {
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(failure("cancelled", "request cancelled"));
            }
            Ok(self.0.take())
        })
    }
}

fn web_text(value: Option<&Value>, limit: usize) -> Result<(), BoundaryError> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(());
    };
    let text = value.as_str().ok_or_else(|| {
        failure(
            "invalid_model_response",
            "web search result field is not text",
        )
    })?;
    if text.len() > limit || text.chars().any(char::is_control) {
        return Err(failure(
            "invalid_model_response",
            "web search result field exceeds its bound",
        ));
    }
    Ok(())
}

/// Validate a `server_tool_use` block returned for the native web search tool.
/// The provider executed it; the host only replays the block.
fn validate_server_tool_use(obj: &serde_json::Map<String, Value>) -> Result<(), BoundaryError> {
    if obj
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
        || obj.get("name").and_then(Value::as_str) != Some(super::WEB_SEARCH_TOOL)
    {
        return Err(failure(
            "invalid_model_response",
            "invalid server tool use block",
        ));
    }
    let input = obj
        .get("input")
        .filter(|value| value.is_object())
        .ok_or_else(|| {
            failure(
                "invalid_model_response",
                "server tool input is not an object",
            )
        })?;
    if let Some(query) = input.get("query")
        && (!query.is_string() || query.as_str().is_some_and(|value| value.len() > 4096))
    {
        return Err(failure(
            "invalid_model_response",
            "server tool query is invalid",
        ));
    }
    Ok(())
}

/// Validate a `web_search_tool_result` block. Results carry title/url (and
/// optional page age); the raw block is preserved for model replay so sources
/// reach the model unchanged.
fn validate_web_search_tool_result(
    obj: &serde_json::Map<String, Value>,
) -> Result<(), BoundaryError> {
    if obj
        .get("tool_use_id")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        return Err(failure(
            "invalid_model_response",
            "web search result has no tool use ID",
        ));
    }
    match obj.get("content") {
        Some(Value::Array(results)) => {
            if results.len() > MAX_WEB_RESULTS {
                return Err(failure(
                    "invalid_model_response",
                    "web search result contains too many entries",
                ));
            }
            for result in results {
                let result = object(result)?;
                if result.get("type").and_then(Value::as_str) != Some("web_search_result") {
                    return Err(failure(
                        "invalid_model_response",
                        "unsupported web search result entry",
                    ));
                }
                web_text(result.get("url"), 8192)?;
                web_text(result.get("title"), 4096)?;
                web_text(result.get("page_age"), 256)?;
                if result
                    .get("url")
                    .and_then(Value::as_str)
                    .is_none_or(|url| !url.starts_with("http://") && !url.starts_with("https://"))
                {
                    return Err(failure(
                        "invalid_model_response",
                        "web search result URL is invalid",
                    ));
                }
            }
        }
        Some(Value::Object(error)) => {
            if error.get("type").and_then(Value::as_str) != Some("web_search_tool_result_error")
                || error
                    .get("error_code")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
            {
                return Err(failure(
                    "invalid_model_response",
                    "invalid web search error result",
                ));
            }
        }
        _ => {
            return Err(failure(
                "invalid_model_response",
                "web search result content is invalid",
            ));
        }
    }
    Ok(())
}

fn semantic(block: &Value) -> Result<Option<HistoryItem>, BoundaryError> {
    let obj = object(block)?;
    match obj.get("type").and_then(Value::as_str) {
        Some("text") => Ok(Some(HistoryItem::AssistantText(
            obj.get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| failure("invalid_model_response", "invalid text block"))?
                .into(),
        ))),
        Some("tool_use") => {
            let id = obj
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| failure("invalid_model_response", "tool use ID missing"))?;
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| failure("invalid_model_response", "tool name missing"))?;
            let input = obj
                .get("input")
                .filter(|v| v.is_object())
                .ok_or_else(|| failure("invalid_model_response", "tool input is not an object"))?;
            Ok(Some(HistoryItem::ToolCall(ToolCall {
                call_id: id.into(),
                name: name.into(),
                arguments: input.to_string(),
            })))
        }
        Some("server_tool_use") => {
            validate_server_tool_use(obj)?;
            Ok(None)
        }
        Some("web_search_tool_result") => {
            validate_web_search_tool_result(obj)?;
            Ok(None)
        }
        Some("thinking") => {
            if obj.get("thinking").and_then(Value::as_str).is_none()
                || obj
                    .get("signature")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
            {
                return Err(failure(
                    "invalid_model_response",
                    "signed thinking block is incomplete",
                ));
            }
            Ok(None)
        }
        Some("redacted_thinking") => {
            if obj
                .get("data")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            {
                return Err(failure(
                    "invalid_model_response",
                    "redacted thinking block is incomplete",
                ));
            }
            Ok(None)
        }
        _ => Err(failure(
            "invalid_model_response",
            "unsupported message content block",
        )),
    }
}
enum ParsedBlocks {
    Complete(Vec<HistoryItem>),
    Truncated(Vec<HistoryItem>),
    /// `pause_turn`: the server-side tool loop paused; the blocks replay as an
    /// assistant prefix on the next request within the same model turn.
    Paused(Vec<HistoryItem>),
}
fn collect_blocks(
    blocks: &[Value],
    allow_open_server_tool: bool,
) -> Result<Vec<HistoryItem>, BoundaryError> {
    if blocks.len() > MAX_BLOCKS {
        return Err(failure(
            "invalid_model_response",
            "too many message content blocks",
        ));
    }
    let mut items = Vec::new();
    let mut ids = HashSet::new();
    let mut server_calls = HashSet::new();
    let mut server_results = HashSet::new();
    let mut bytes = 0usize;
    for block in blocks {
        bytes = bytes.saturating_add(block.to_string().len());
        if bytes > MAX_OUTPUT_BYTES {
            return Err(failure(
                "invalid_model_response",
                "provider output exceeds size limit",
            ));
        }
        let item = semantic(block)?;
        // Native web search results must follow the server tool use that
        // produced them; the pair is replayed verbatim on later requests.
        match block.get("type").and_then(Value::as_str) {
            Some("server_tool_use") => {
                if let Some(id) = block.get("id").and_then(Value::as_str)
                    && !server_calls.insert(id.to_owned())
                {
                    return Err(failure(
                        "invalid_model_response",
                        "duplicate server tool use ID",
                    ));
                }
            }
            Some("web_search_tool_result") => {
                let id = block
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !server_calls.contains(id) || !server_results.insert(id.to_owned()) {
                    return Err(failure(
                        "invalid_model_response",
                        "web search result has no matching server tool use",
                    ));
                }
            }
            _ => {}
        }
        if matches!(&item, Some(HistoryItem::AssistantText(text)) if text.is_empty()) {
            continue;
        }
        if let Some(HistoryItem::ToolCall(call)) = &item
            && !ids.insert(call.call_id.clone())
        {
            return Err(failure("invalid_model_response", "duplicate tool use ID"));
        }
        items.push(HistoryItem::ProviderItem {
            protocol: ModelProtocol::AnthropicMessages,
            value: block.clone(),
        });
        if let Some(item) = item {
            items.push(item);
        }
    }
    if server_calls.len() != server_results.len()
        && !(allow_open_server_tool && server_calls.len() == server_results.len() + 1)
    {
        return Err(failure(
            "invalid_model_response",
            "server tool use has no matching web search result",
        ));
    }
    Ok(items)
}
fn parse_truncated_blocks(blocks: &[Value]) -> Result<Vec<HistoryItem>, BoundaryError> {
    let items = collect_blocks(blocks, false)
        .map_err(|_| failure("output_limit", "provider output limit reached"))?;
    let has_tools = items
        .iter()
        .any(|item| matches!(item, HistoryItem::ToolCall(_)));
    let has_text = items
        .iter()
        .any(|item| matches!(item, HistoryItem::AssistantText(s) if !s.is_empty()));
    let has_signed_thinking = items.iter().any(|item| {
        matches!(
            item,
            HistoryItem::ProviderItem {
                protocol: ModelProtocol::AnthropicMessages,
                value,
            } if matches!(
                value.get("type").and_then(Value::as_str),
                Some("thinking" | "redacted_thinking")
            )
        )
    });
    if has_tools || (!has_text && !has_signed_thinking) {
        return Err(failure("output_limit", "provider output limit reached"));
    }
    Ok(items)
}
fn parse_blocks(
    blocks: &[Value],
    stop: &str,
    allow_truncated: bool,
    invalid_input: bool,
) -> Result<ParsedBlocks, BoundaryError> {
    match stop {
        // `pause_turn` means the provider paused its own server-side tool loop
        // at its iteration limit. The client continues the turn by replaying
        // the response as an assistant prefix; it is NOT a normal end.
        "end_turn" | "tool_use" | "pause_turn" => {}
        "max_tokens" => {
            if !allow_truncated || invalid_input {
                return Err(failure("output_limit", "provider output limit reached"));
            }
            return parse_truncated_blocks(blocks).map(ParsedBlocks::Truncated);
        }
        "model_context_window_exceeded" => {
            return Err(failure("context_budget", "provider context limit reached"));
        }
        "refusal" => return Err(failure("provider_refusal", "provider refused the request")),
        _ => {
            return Err(failure(
                "invalid_model_response",
                "unsupported message stop reason",
            ));
        }
    }
    // A pause may land after a `server_tool_use` whose result block arrives on
    // the continuation request; relax the pairing check only in that case.
    let items = collect_blocks(blocks, stop == "pause_turn")?;
    let tools = items
        .iter()
        .any(|item| matches!(item, HistoryItem::ToolCall(_)));
    let text = items
        .iter()
        .any(|item| matches!(item, HistoryItem::AssistantText(s) if !s.is_empty()));
    if stop == "pause_turn" {
        // A pause carries the accumulated prefix; it may end right after a
        // bare `server_tool_use` without any visible text, but a client tool
        // call or an empty message would be contradictory.
        if tools {
            return Err(failure(
                "invalid_model_response",
                "paused message includes a client tool call",
            ));
        }
        if items.is_empty() {
            return Err(failure(
                "invalid_model_response",
                "paused message carries no content",
            ));
        }
        if invalid_input {
            return Err(failure(
                "invalid_model_response",
                "tool input JSON is invalid or incomplete",
            ));
        }
        return Ok(ParsedBlocks::Paused(items));
    }
    if (stop == "tool_use") != tools || (!tools && !text) {
        return Err(failure(
            "invalid_model_response",
            "message stop reason does not match its content",
        ));
    }
    if invalid_input {
        return Err(failure(
            "invalid_model_response",
            "tool input JSON is invalid or incomplete",
        ));
    }
    Ok(ParsedBlocks::Complete(items))
}
fn usage(value: Option<&Value>) -> Result<Option<Usage>, BoundaryError> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let obj = object(value)?;
    let input = token_count(obj, "input_tokens")?;
    let output = token_count(obj, "output_tokens")?;
    if input.is_none() || output.is_none() {
        return Err(failure(
            "invalid_model_response",
            "provider usage is incomplete",
        ));
    }
    let cache_read = token_count(obj, "cache_read_input_tokens")?;
    Ok(Some(Usage {
        input_tokens: total_input_tokens(
            input,
            token_count(obj, "cache_creation_input_tokens")?,
            cache_read,
        )?,
        output_tokens: output,
        cached_input_tokens: cache_read,
        estimated: false,
    }))
}
fn token_count(
    obj: &serde_json::Map<String, Value>,
    field: &str,
) -> Result<Option<u64>, BoundaryError> {
    obj.get(field)
        .filter(|value| !value.is_null())
        .map(|value| {
            value
                .as_u64()
                .ok_or_else(|| failure("invalid_model_response", "invalid provider token count"))
        })
        .transpose()
}
fn total_input_tokens(
    input: Option<u64>,
    created: Option<u64>,
    read: Option<u64>,
) -> Result<Option<u64>, BoundaryError> {
    input
        .map(|input| {
            input
                .checked_add(created.unwrap_or(0))
                .and_then(|input| input.checked_add(read.unwrap_or(0)))
                .ok_or_else(|| failure("invalid_model_response", "provider token count overflow"))
        })
        .transpose()
}
fn parse_message(
    value: &Value,
    allow_truncated: bool,
) -> Result<(ParsedBlocks, Option<Usage>), BoundaryError> {
    let obj = object(value)?;
    if obj.get("role").and_then(Value::as_str) != Some("assistant") {
        return Err(failure("invalid_model_response", "invalid message role"));
    }
    let blocks = obj
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| failure("invalid_model_response", "message content missing"))?;
    let stop = obj
        .get("stop_reason")
        .and_then(Value::as_str)
        .ok_or_else(|| failure("incomplete_model_response", "message stop reason missing"))?;
    Ok((
        parse_blocks(blocks, stop, allow_truncated, false)?,
        usage(obj.get("usage"))?,
    ))
}
fn mark_message_cache_control(message: &mut Value) {
    if let Some(last_block) = message
        .get_mut("content")
        .and_then(Value::as_array_mut)
        .and_then(|blocks| blocks.last_mut())
        .and_then(Value::as_object_mut)
    {
        last_block.insert("cache_control".into(), json!({"type": "ephemeral"}));
    }
}

fn append_message(messages: &mut Vec<Value>, role: &str, block: Value) {
    if let Some(last) = messages.last_mut()
        && last.get("role").and_then(Value::as_str) == Some(role)
        && let Some(content) = last.get_mut("content").and_then(Value::as_array_mut)
    {
        content.push(block);
        return;
    }
    messages.push(json!({"role":role,"content":[block]}));
}
fn history(
    items: &[HistoryItem],
    capabilities: crate::config::MediaCapabilities,
    snapshots: &crate::media::MediaAttachments,
    expand: bool,
) -> Result<Vec<Value>, BoundaryError> {
    let mut messages = Vec::new();
    let mut pending = HashSet::new();
    // A reference may be attached to more than one host tool result. Emit each
    // loaded image once so the wire total stays within the loader's budget.
    let mut emitted_images = HashSet::new();
    // Extracted File text shares the same dedup rule: a File artifact attached
    // to several results emits its citation envelope exactly once.
    let mut emitted_files = HashSet::new();
    let mut index = 0;
    while index < items.len() {
        match &items[index] {
            HistoryItem::UserText(text) => {
                if !pending.is_empty() {
                    return Err(failure("invalid_history", "tool results are incomplete"));
                }
                for part in media::expand_user_for_purpose(text, capabilities, snapshots, expand)? {
                    match part {
                        media::ContentPart::Text(text) => {
                            append_message(
                                &mut messages,
                                "user",
                                json!({"type":"text","text":text}),
                            );
                        }
                        media::ContentPart::Media(item) if item.kind == media::MediaKind::Image => {
                            append_message(
                                &mut messages,
                                "user",
                                json!({
                                    "type":"image",
                                    "source":{
                                        "type":"base64",
                                        "media_type":item.mime,
                                        "data":item.data
                                    }
                                }),
                            );
                        }
                        media::ContentPart::Media(_) => {
                            return Err(failure(
                                "unsupported_media",
                                "Anthropic Messages supports image media only",
                            ));
                        }
                    }
                }
            }
            HistoryItem::AssistantText(text) | HistoryItem::AssistantPartial(text) => {
                if !pending.is_empty()
                    && messages
                        .last()
                        .and_then(|v| v.get("role"))
                        .and_then(Value::as_str)
                        != Some("assistant")
                {
                    return Err(failure("invalid_history", "tool results are incomplete"));
                }
                if !text.is_empty() {
                    append_message(
                        &mut messages,
                        "assistant",
                        json!({"type":"text","text":text}),
                    );
                }
            }
            HistoryItem::ToolCall(call) => {
                if !pending.is_empty()
                    && messages
                        .last()
                        .and_then(|v| v.get("role"))
                        .and_then(Value::as_str)
                        != Some("assistant")
                {
                    return Err(failure("invalid_history", "tool results are incomplete"));
                }
                let args: Value = serde_json::from_str(&call.arguments)
                    .map_err(|_| failure("invalid_history", "invalid tool arguments"))?;
                if !args.is_object()
                    || call.call_id.is_empty()
                    || !pending.insert(call.call_id.clone())
                {
                    return Err(failure("invalid_history", "invalid or duplicate tool call"));
                }
                append_message(
                    &mut messages,
                    "assistant",
                    json!({"type":"tool_use","id":call.call_id,"name":call.name,"input":args}),
                );
            }
            HistoryItem::ToolResult { call_id, result } => {
                if !pending.remove(call_id) {
                    return Err(failure(
                        "invalid_history",
                        "tool result has no matching call",
                    ));
                }
                let content = serde_json::to_string(&result.model_view())
                    .map_err(|_| failure("invalid_history", "tool result cannot be serialized"))?;
                let content = if expand {
                    let images = snapshots
                        .tool_result_images(result)?
                        .into_iter()
                        .filter(|image| match &image.reference {
                            Some(reference) => emitted_images.insert(reference.clone()),
                            None => true,
                        })
                        .collect::<Vec<_>>();
                    let file_texts = snapshots
                        .tool_result_file_texts(result)
                        .into_iter()
                        .filter(|text| emitted_files.insert(text.reference.clone()))
                        .collect::<Vec<_>>();
                    if images.is_empty() && file_texts.is_empty() {
                        Value::String(content)
                    } else {
                        let mut blocks = Vec::with_capacity(
                            images
                                .len()
                                .saturating_add(1)
                                .saturating_add(file_texts.len()),
                        );
                        blocks.push(json!({"type":"text","text":content}));
                        for text in file_texts {
                            blocks.push(json!({"type":"text","text":text.text}));
                        }
                        for image in images {
                            blocks.push(json!({
                                "type":"image",
                                "source":{
                                    "type":"base64",
                                    "media_type":image.mime,
                                    "data":image.data
                                }
                            }));
                        }
                        Value::Array(blocks)
                    }
                } else {
                    Value::String(content)
                };
                append_message(
                    &mut messages,
                    "user",
                    json!({"type":"tool_result","tool_use_id":call_id,"content":content,"is_error":!result.ok}),
                );
            }
            HistoryItem::ProviderItem {
                protocol: ModelProtocol::AnthropicMessages,
                value,
            } => {
                if !pending.is_empty()
                    && messages
                        .last()
                        .and_then(|v| v.get("role"))
                        .and_then(Value::as_str)
                        != Some("assistant")
                {
                    return Err(failure("invalid_history", "tool results are incomplete"));
                }
                let item = semantic(value)
                    .map_err(|_| failure("invalid_history", "invalid provider content block"))?;
                let empty_text =
                    matches!(&item, Some(HistoryItem::AssistantText(text)) if text.is_empty());
                match item {
                    Some(HistoryItem::ToolCall(call)) => {
                        if !pending.insert(call.call_id.clone())
                            || items.get(index + 1) != Some(&HistoryItem::ToolCall(call))
                        {
                            return Err(failure(
                                "invalid_history",
                                "provider tool block does not match local call",
                            ));
                        }
                        index += 1;
                    }
                    Some(HistoryItem::AssistantText(text)) => {
                        if items.get(index + 1) != Some(&HistoryItem::AssistantText(text)) {
                            return Err(failure(
                                "invalid_history",
                                "provider text block does not match local text",
                            ));
                        }
                        index += 1;
                    }
                    None => {}
                    _ => return Err(failure("invalid_history", "unsupported provider content")),
                }
                if !empty_text {
                    append_message(&mut messages, "assistant", value.clone());
                }
            }
            HistoryItem::ProviderItem { .. } => {
                return Err(failure("invalid_history", "incompatible provider history"));
            }
        }
        index += 1;
    }
    if !pending.is_empty() {
        return Err(failure("invalid_history", "tool results are incomplete"));
    }
    Ok(messages)
}

#[derive(Default)]
struct Block {
    value: Value,
    arguments: String,
    stopped: bool,
    invalid_input: bool,
}
#[derive(Default)]
struct StreamState {
    started: bool,
    stopped: bool,
    blocks: BTreeMap<usize, Block>,
    stop_reason: Option<String>,
    input_tokens: Option<u64>,
    cache_creation_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    output_tokens: Option<u64>,
    bytes: usize,
}
fn index(value: &Value) -> Result<usize, BoundaryError> {
    value
        .get("index")
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n < MAX_BLOCKS)
        .ok_or_else(|| failure("invalid_model_response", "invalid content block index"))
}
impl StreamState {
    fn update(&mut self, value: &Value) -> Result<Option<String>, BoundaryError> {
        let obj = object(value)?;
        let kind = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| failure("invalid_model_response", "provider event has no type"))?;
        if self.stopped {
            return Err(failure(
                "invalid_model_response",
                "provider event after message stop",
            ));
        }
        self.bytes = self.bytes.saturating_add(value.to_string().len());
        if self.bytes > MAX_OUTPUT_BYTES {
            return Err(failure(
                "invalid_model_response",
                "provider output exceeds size limit",
            ));
        }
        match kind {
            "ping" => Ok(None),
            "message_start" => {
                if self.started {
                    return Err(failure("invalid_model_response", "duplicate message start"));
                }
                let message = obj
                    .get("message")
                    .ok_or_else(|| failure("invalid_model_response", "message start missing"))?;
                if message.get("role").and_then(Value::as_str) != Some("assistant")
                    || message
                        .get("content")
                        .and_then(Value::as_array)
                        .is_none_or(|v| !v.is_empty())
                {
                    return Err(failure("invalid_model_response", "invalid message start"));
                }
                if let Some(u) = message.get("usage") {
                    self.update_usage(u, true)?;
                }
                self.started = true;
                Ok(None)
            }
            "content_block_start" => {
                if !self.started || self.stop_reason.is_some() {
                    return Err(failure(
                        "invalid_model_response",
                        "invalid content block start",
                    ));
                }
                let idx = index(value)?;
                if idx != self.blocks.len() {
                    return Err(failure(
                        "invalid_model_response",
                        "content block indices are not contiguous",
                    ));
                }
                if self.blocks.values().any(|b| !b.stopped) {
                    return Err(failure(
                        "invalid_model_response",
                        "overlapping content blocks",
                    ));
                }
                let block = obj
                    .get("content_block")
                    .ok_or_else(|| failure("invalid_model_response", "content block missing"))?
                    .clone();
                let block_obj = object(&block)?;
                match block_obj.get("type").and_then(Value::as_str) {
                    Some("text") if block_obj.get("text").and_then(Value::as_str).is_some() => {}
                    Some("tool_use") if block_obj.get("input").is_some_and(Value::is_object) => {}
                    Some("server_tool_use") => validate_server_tool_use(block_obj)?,
                    Some("web_search_tool_result") => {
                        validate_web_search_tool_result(block_obj)?;
                    }
                    Some("thinking")
                        if block_obj.get("thinking").and_then(Value::as_str).is_some() => {}
                    Some("redacted_thinking") => {}
                    _ => {
                        return Err(failure(
                            "invalid_model_response",
                            "unsupported content block start",
                        ));
                    }
                }
                let initial_text = (block_obj.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| {
                        block_obj
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned()
                    })
                    .filter(|text| !text.is_empty());
                self.blocks.insert(
                    idx,
                    Block {
                        value: block,
                        ..Block::default()
                    },
                );
                Ok(initial_text)
            }
            "content_block_delta" => {
                let idx = index(value)?;
                let block = self
                    .blocks
                    .get_mut(&idx)
                    .filter(|b| !b.stopped)
                    .ok_or_else(|| {
                        failure(
                            "invalid_model_response",
                            "delta has no active content block",
                        )
                    })?;
                let delta = obj
                    .get("delta")
                    .ok_or_else(|| failure("invalid_model_response", "content delta missing"))?;
                let kind = delta.get("type").and_then(Value::as_str).ok_or_else(|| {
                    failure("invalid_model_response", "content delta type missing")
                })?;
                let block_kind = block
                    .value
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                // Citations arrive as their own delta on a text block. They are
                // kept on the raw block so the model can see the source URL and
                // title when the history is replayed.
                if (block_kind, kind) == ("text", "citations_delta") {
                    let citation = delta
                        .get("citation")
                        .filter(|value| value.is_object())
                        .ok_or_else(|| {
                            failure("invalid_model_response", "invalid citation delta")
                        })?;
                    let citations = block
                        .value
                        .as_object_mut()
                        .ok_or_else(|| failure("invalid_model_response", "invalid content block"))?
                        .entry("citations")
                        .or_insert_with(|| Value::Array(Vec::new()))
                        .as_array_mut()
                        .ok_or_else(|| failure("invalid_model_response", "invalid citations"))?;
                    if citations.len() >= MAX_CITATIONS {
                        return Err(failure(
                            "invalid_model_response",
                            "too many citations in a text block",
                        ));
                    }
                    citations.push(citation.clone());
                    return Ok(None);
                }
                let (field, delta_field) = match (block_kind, kind) {
                    ("text", "text_delta") => ("text", "text"),
                    ("thinking", "thinking_delta") => ("thinking", "thinking"),
                    ("thinking", "signature_delta") => ("signature", "signature"),
                    ("tool_use" | "server_tool_use", "input_json_delta") => ("", "partial_json"),
                    _ => {
                        return Err(failure(
                            "invalid_model_response",
                            "delta does not match its content block",
                        ));
                    }
                };
                let text = delta
                    .get(delta_field)
                    .and_then(Value::as_str)
                    .ok_or_else(|| failure("invalid_model_response", "invalid content delta"))?;
                if field.is_empty() {
                    block.arguments.push_str(text);
                } else {
                    let map = block.value.as_object_mut().ok_or_else(|| {
                        failure("invalid_model_response", "invalid content block")
                    })?;
                    match map
                        .entry(field)
                        .or_insert_with(|| Value::String(String::new()))
                    {
                        Value::String(accumulated) => accumulated.push_str(text),
                        _ => {
                            return Err(failure("invalid_model_response", "invalid content block"));
                        }
                    }
                }
                if kind == "text_delta" {
                    Ok(Some(text.into()))
                } else {
                    Ok(None)
                }
            }
            "content_block_stop" => {
                let block = self
                    .blocks
                    .get_mut(&index(value)?)
                    .filter(|b| !b.stopped)
                    .ok_or_else(|| {
                        failure("invalid_model_response", "content stop has no active block")
                    })?;
                if !block.arguments.is_empty() {
                    if block
                        .value
                        .get("input")
                        .and_then(Value::as_object)
                        .is_some_and(|m| !m.is_empty())
                    {
                        block.invalid_input = true;
                    } else if let Ok(input) = serde_json::from_str::<Value>(&block.arguments)
                        && input.is_object()
                    {
                        block.value["input"] = input;
                    } else {
                        block.invalid_input = true;
                    }
                }
                block.stopped = true;
                Ok(None)
            }
            "message_delta" => {
                if !self.started
                    || self.stop_reason.is_some()
                    || self.blocks.values().any(|b| !b.stopped)
                {
                    return Err(failure("invalid_model_response", "invalid message delta"));
                }
                let delta = obj
                    .get("delta")
                    .ok_or_else(|| failure("invalid_model_response", "message delta missing"))?;
                match delta.get("stop_reason") {
                    None | Some(Value::Null) => {}
                    Some(Value::String(reason)) => self.stop_reason = Some(reason.clone()),
                    _ => {
                        return Err(failure(
                            "invalid_model_response",
                            "invalid message stop reason",
                        ));
                    }
                }
                if let Some(u) = obj.get("usage") {
                    self.update_usage(u, false)?;
                }
                Ok(None)
            }
            "message_stop" => {
                if !self.started
                    || self.stop_reason.is_none()
                    || self.blocks.values().any(|b| !b.stopped)
                {
                    return Err(failure(
                        "incomplete_model_response",
                        "message ended before completion",
                    ));
                }
                self.stopped = true;
                Ok(None)
            }
            "error" => Err(failure(
                "provider_error",
                "provider reported a stream error",
            )),
            _ => Err(failure(
                "invalid_model_response",
                "unsupported provider stream event",
            )),
        }
    }
    fn update_usage(&mut self, value: &Value, initial: bool) -> Result<(), BoundaryError> {
        let obj = object(value)?;
        let input = token_count(obj, "input_tokens")?;
        let output = token_count(obj, "output_tokens")?;
        if output.is_none() || (initial && input.is_none()) {
            return Err(failure(
                "invalid_model_response",
                "provider usage is incomplete",
            ));
        }
        self.input_tokens = input.or(self.input_tokens);
        self.output_tokens = output;
        self.cache_creation_tokens =
            token_count(obj, "cache_creation_input_tokens")?.or(self.cache_creation_tokens);
        self.cache_read_tokens =
            token_count(obj, "cache_read_input_tokens")?.or(self.cache_read_tokens);
        total_input_tokens(
            self.input_tokens,
            self.cache_creation_tokens,
            self.cache_read_tokens,
        )?;
        Ok(())
    }
    fn finish(self, allow_truncated: bool) -> Result<(ParsedBlocks, Option<Usage>), BoundaryError> {
        if !self.stopped {
            return Err(failure(
                "incomplete_model_response",
                "provider stream ended without message stop",
            ));
        }
        let reason = self
            .stop_reason
            .ok_or_else(|| failure("incomplete_model_response", "message stop reason missing"))?;
        let invalid_input = self.blocks.values().any(|block| block.invalid_input);
        let blocks: Vec<Value> = self.blocks.into_values().map(|b| b.value).collect();
        let result = parse_blocks(&blocks, &reason, allow_truncated, invalid_input)?;
        let usage = match (self.input_tokens, self.output_tokens) {
            (Some(i), Some(o)) => Some(Usage {
                input_tokens: total_input_tokens(
                    Some(i),
                    self.cache_creation_tokens,
                    self.cache_read_tokens,
                )?,
                output_tokens: Some(o),
                cached_input_tokens: self.cache_read_tokens,
                estimated: false,
            }),
            _ => None,
        };
        Ok((result, usage))
    }
}
struct AnthropicStream {
    events: EventStream,
    state: StreamState,
    finished: bool,
    settings: ModelSettings,
    allow_truncated: bool,
}
impl ModelStream for AnthropicStream {
    fn next<'a>(&'a mut self, cancel: &'a dyn Cancellation) -> Operation<'a, Option<ModelUpdate>> {
        Box::pin(async move {
            if self.finished {
                return Ok(None);
            }
            match self.events.next(cancel).await? {
                None => {
                    self.finished = true;
                    let (parsed, usage) =
                        std::mem::take(&mut self.state).finish(self.allow_truncated)?;
                    Ok(Some(match parsed {
                        ParsedBlocks::Complete(items) => ModelUpdate::Finished { items, usage },
                        ParsedBlocks::Truncated(items) => {
                            ModelUpdate::OutputLimitTruncated { items, usage }
                        }
                        ParsedBlocks::Paused(items) => {
                            ModelUpdate::ServerToolPaused { items, usage }
                        }
                    }))
                }
                Some(event) if event.data == "[DONE]" => {
                    self.finished = true;
                    let (parsed, usage) =
                        std::mem::take(&mut self.state).finish(self.allow_truncated)?;
                    Ok(Some(match parsed {
                        ParsedBlocks::Complete(items) => ModelUpdate::Finished { items, usage },
                        ParsedBlocks::Truncated(items) => {
                            ModelUpdate::OutputLimitTruncated { items, usage }
                        }
                        ParsedBlocks::Paused(items) => {
                            ModelUpdate::ServerToolPaused { items, usage }
                        }
                    }))
                }
                Some(event) => {
                    let value: Value = serde_json::from_str(&event.data).map_err(|_| {
                        failure(
                            "invalid_model_response",
                            "provider returned malformed event JSON",
                        )
                    })?;
                    self.settings.observe_output_limit(&value);
                    let kind = value.get("type").and_then(Value::as_str).ok_or_else(|| {
                        failure("invalid_model_response", "provider event has no type")
                    })?;
                    if !event.event.is_empty() && event.event != "message" && event.event != kind {
                        return Err(failure(
                            "invalid_model_response",
                            "provider event type mismatch",
                        ));
                    }
                    let visible = self.state.update(&value)?;
                    let thinking = match kind {
                        "content_block_delta" if value["delta"]["type"] == "thinking_delta" => {
                            value["delta"]["thinking"].as_str()
                        }
                        "content_block_start" if value["content_block"]["type"] == "thinking" => {
                            value["content_block"]["thinking"].as_str()
                        }
                        _ => None,
                    };
                    Ok(Some(match thinking.filter(|text| !text.is_empty()) {
                        Some(text) => ModelUpdate::ThinkingDelta { text: text.into() },
                        None => visible.map_or(ModelUpdate::Progress, ModelUpdate::TextDelta),
                    }))
                }
            }
        })
    }
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn user_images_map_to_base64_blocks_and_other_media_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        let image = root.path().join("image.png");
        let audio = root.path().join("audio.mp3");
        std::fs::write(&image, b"png").unwrap();
        std::fs::write(&audio, b"mp3").unwrap();
        let image_text = format!("[Image 1](<{}>)", image.display());
        let messages = history(
            &[HistoryItem::UserText(image_text)],
            crate::config::MediaCapabilities {
                image: true,
                ..crate::config::MediaCapabilities::default()
            },
            &crate::media::MediaAttachments::default(),
            true,
        )
        .unwrap();
        assert_eq!(messages[0]["content"][1]["type"], "image");
        assert_eq!(messages[0]["content"][1]["source"]["type"], "base64");

        let audio_text = format!("[Audio 1](<{}>)", audio.display());
        assert_eq!(
            history(
                &[HistoryItem::UserText(audio_text)],
                crate::config::MediaCapabilities {
                    audio: true,
                    ..crate::config::MediaCapabilities::default()
                },
                &crate::media::MediaAttachments::default(),
                true,
            )
            .unwrap_err()
            .0
            .code,
            "unsupported_media"
        );
    }

    #[test]
    fn non_execution_requests_keep_media_markers_as_display_text() {
        let text = "[Image 1](<saya-media://media_0123456789abcdef0123456789abcdef_deadbeef>)";
        let messages = history(
            &[HistoryItem::UserText(text.into())],
            crate::config::MediaCapabilities {
                image: true,
                ..crate::config::MediaCapabilities::default()
            },
            &crate::media::MediaAttachments::default(),
            false,
        )
        .unwrap();
        assert_eq!(messages[0]["content"][0]["text"], "[Image 1]");
    }
}
