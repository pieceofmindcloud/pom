//! Anthropic Messages API surface — what Claude Code (and anything else built
//! on `ANTHROPIC_BASE_URL`) speaks, distinct from the OpenAI protocol already
//! served in [`crate::openai`].
//!
//! Same shape as that module: a protocol adapter, nothing more. It renders
//! `messages`/`system`/`tools` into the single prompt string the pipeline
//! already accepts, calls [`crate::gateway::generate_stream_with_stops`], and dresses
//! the result as Anthropic Messages API responses (SSE event names
//! included). No inference behaviour is changed or duplicated here — this
//! file and `openai.rs` both bottom out in the same generation path.
//!
//! **Tool calling is prompt-engineered and text-parsed, not protocol-level.**
//! This backend has no grammar-constrained decoding anywhere: the model's
//! chat template is applied exactly once, in `infer_server.rs`, via
//! llama.cpp's `llama_chat_apply_template`, which only takes `(role,
//! content)` string pairs — there is no `tools` parameter the way Python's
//! `transformers.apply_chat_template(messages, tools=...)` has one. So
//! `tools` are rendered into the system prompt as plain text
//! (`render_tools_block`), and the model's raw output is scanned
//! (`TagScanner`) for `<tool_call>{"name":...,"arguments":...}</tool_call>`
//! spans on the way back. That tag convention and its exact wording is not
//! invented — it's copied verbatim from `tokenizer.chat_template` in the
//! actually-deployed GGUF (Qwen's own Hermes-style function-calling
//! template), so the model sees text as close as possible to what it was
//! fine-tuned on. This has real, bounded failure modes a grammar-constrained
//! backend wouldn't: a malformed or nameless `<tool_call>` degrades to plain
//! text (see `parse_tool_call`) rather than failing the request or losing
//! the content. `tool_choice` remains parsed-and-ignored, while
//! `stop_sequences` is applied by the shared gateway matcher before output
//! reaches the SSE adapter.
//!
//! Endpoints: `POST /v1/messages` (`stream: true` → SSE),
//! `POST /v1/messages/count_tokens`.

use crate::auth::ApiKeyAuth;
use crate::gateway::{
    log_output_limit, GatewayState, GenEvent, GenSummary, GenerationInput, OutputTokenLimit,
    UNBOUNDED_MAX_TOKENS,
};
use crate::openai::{approx_tokens, cors_headers, preflight};
use crate::tool_call::{
    parse_output_truncated_with_tools, parse_output_with_tools, render_tool_call,
    render_tools_block, OutputPart, ScanEvent, TagScanner, ToolDef, ToolSignatures,
};
use axum::extract::DefaultBodyLimit;
use axum::{
    extract::State,
    http::StatusCode,
    response::{sse::Event, IntoResponse, Response, Sse},
    routing::post,
    Json, Router,
};
use futures::stream::Stream;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::VecDeque;
use std::convert::Infallible;
use tokio::sync::mpsc;
use tracing::info;

/// Tokens generated when the client does not ask for a limit - Anthropic's
/// real API makes `max_tokens` mandatory, but a lenient default costs
/// nothing and keeps a hand-rolled test request from 400ing.
pub fn routes() -> Router<GatewayState> {
    Router::new()
        .route(
            "/v1/messages",
            post(messages).layer(DefaultBodyLimit::max(crate::openai::PROMPT_BODY_LIMIT)),
        )
        .route(
            "/v1/messages/count_tokens",
            post(count_tokens).layer(DefaultBodyLimit::max(crate::openai::PROMPT_BODY_LIMIT)),
        )
        .route("/v1/messages", axum::routing::options(preflight))
        .route(
            "/v1/messages/count_tokens",
            axum::routing::options(preflight),
        )
}

// ── Message content ──────────────────────────────────────────────────────────

/// `content` is a bare string on the simple path and an array of typed blocks
/// once tools, images, or prompt caching are involved. Claude Code always
/// sends the array form.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AnthropicContent {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentBlock {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub text: Option<String>,
    /// `tool_use` blocks.
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub input: Option<serde_json::Value>,
    /// `tool_result` blocks. Anthropic allows `content` to be a bare string
    /// or an array of blocks — Claude Code sends both, depending on the tool.
    #[serde(default)]
    pub content: Option<ToolResultContent>,
    #[serde(default)]
    pub is_error: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ToolResultContent {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

/// Render one content block back to the text form the model itself would
/// produce — `tool_use` as `<tool_call>...</tool_call>` (the exact shape the
/// model emits, so replayed history stays self-consistent with what it
/// wrote), `tool_result` as `<tool_response>...</tool_response>` (both tags
/// copied verbatim from the deployed GGUF's chat template — see the module
/// doc comment). Blocks this adapter can't render at all (image, thinking,
/// ...) contribute nothing, same as before tool support existed.
fn render_block(b: &ContentBlock) -> String {
    match b.kind.as_str() {
        "text" => b.text.clone().unwrap_or_default(),
        "tool_use" => render_tool_call(
            &b.name.clone().unwrap_or_default(),
            &b.input.clone().unwrap_or_else(|| json!({})),
        ),
        "tool_result" => {
            let inner = match &b.content {
                Some(ToolResultContent::Text(s)) => s.clone(),
                Some(ToolResultContent::Blocks(blocks)) => blocks
                    .iter()
                    .map(render_block)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n"),
                None => String::new(),
            };
            let prefix = if b.is_error.unwrap_or(false) {
                "Error: "
            } else {
                ""
            };
            format!("<tool_response>\n{prefix}{inner}\n</tool_response>")
        }
        _ => String::new(),
    }
}

impl AnthropicContent {
    fn as_text(&self) -> String {
        match self {
            AnthropicContent::Text(s) => s.clone(),
            AnthropicContent::Blocks(blocks) => blocks
                .iter()
                .map(render_block)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

/// The top-level `system` field: a bare string, or blocks (Claude Code sends
/// blocks, each carrying `cache_control` this backend has no use for).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SystemPrompt {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

impl SystemPrompt {
    fn as_text(&self) -> String {
        let text = match self {
            SystemPrompt::Text(s) => s.clone(),
            SystemPrompt::Blocks(blocks) => blocks
                .iter()
                .map(render_block)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
        };
        pin_billing_stamp(text)
    }
}

const BILLING_HEADER: &str = "x-anthropic-billing-header:";

/// Claude Code starts its system prompt with
/// `x-anthropic-billing-header: cc_version=2.1.170.bf4; cc_entrypoint=cli; cch=b145e;`.
/// `cch` changes on every request and the version's 4th part on every
/// session, so the prompt diverged at its first line and no turn reused the
/// prefix cache. Both stamps are pinned to `f`s, as llama.cpp and Strata do;
/// only a header at the very start, within its first 160 bytes, is touched.
fn pin_billing_stamp(system: String) -> String {
    if !system.starts_with(BILLING_HEADER) {
        return system;
    }
    let mut bytes = system.into_bytes();
    let head = &bytes[..bytes.len().min(160)];
    let field = |name: &[u8]| -> Option<(usize, usize)> {
        let start = head.windows(name.len()).position(|window| window == name)? + name.len();
        let end = start + bytes[start..].iter().position(|&byte| byte == b';')?;
        Some((start, end))
    };
    let mut pins = Vec::new();
    if let Some((start, end)) =
        field(b"cch=").filter(|(start, end)| end > start && end - start <= 16)
    {
        pins.push((start, end));
    }
    if let Some((start, end)) = field(b"cc_version=").filter(|(start, end)| end - start <= 64) {
        let tail = bytes[start..end]
            .iter()
            .enumerate()
            .filter(|(_, &byte)| byte == b'.')
            .nth(2)
            .map(|(dot, _)| start + dot + 1);
        if let Some(tail) = tail.filter(|tail| *tail < end) {
            pins.push((tail, end));
        }
    }
    for (start, end) in pins {
        // Only ASCII stamps: replacing bytes one for one keeps the text UTF-8.
        if bytes[start..end].is_ascii() {
            bytes[start..end].fill(b'f');
        }
    }
    String::from_utf8(bytes).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnthropicMessage {
    pub role: String,
    pub content: AnthropicContent,
}

// ── Requests ─────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize, Deserialize)]
pub struct MessagesRequest {
    #[serde(default)]
    pub model: Option<String>,
    pub messages: Vec<AnthropicMessage>,
    #[serde(default)]
    pub system: Option<SystemPrompt>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
    #[serde(default)]
    pub tools: Vec<ToolDef>,
    #[serde(default)]
    pub stop_sequences: Vec<String>,
    /// The conversation this turn belongs to, for a plugin engine's K/V sessions (see `plugin_session::session_of`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// `output_config`, where the task budget comes from. See [`OutputConfig`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_config: Option<OutputConfig>,
}

/// Anthropic's `output_config`, of which this node reads only `task_budget`.
/// Fields it does not implement (`effort`, `format`) are accepted and ignored
/// instead of failing the request - refusing a field the client sends for
/// another model protects nobody.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OutputConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_budget: Option<TaskBudget>,
}

/// Task budget: the mechanism the providers offer **in place of** overflowing
/// the cap.
///
/// It cuts nothing. What cuts is `max_tokens`, which is an enforced and
/// inviolable cap. The budget is **advisory**: the server injects into the
/// generation a countdown marker the model sees, so that it can organize
/// itself and finish gracefully within the limit instead of being cut off.
///
/// The shape is Anthropic's, verified against the live documentation on
/// 2026-08-29 (`platform.claude.com/docs/en/build-with-claude/task-budgets`):
/// `{"type": "tokens", "total": N, "remaining": M?}`, a minimum of 20.000 on
/// `total`, `remaining` optional and equal to `total` when absent. There it is
/// beta, behind the `task-budgets-2026-03-13` header. See
/// `docs/subsystems/http-api.md`.
///
/// **This node's limit, stated:** there the marker crosses the whole agentic
/// loop and updates itself on every turn; here it is injected once per
/// request, in the rendered prompt, with the `remaining` the request brought.
/// The node keeps no state between requests, so the one stitching the loop
/// together is the client - exactly the case Anthropic documents for
/// compaction, in which `remaining` is passed along on every request.
/// `x_pom.task_budget` returns what the turn spent for the client to decrement.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct TaskBudget {
    /// Always `"tokens"`. It is the union's discriminator, and only this
    /// variant exists today.
    #[serde(rename = "type")]
    pub kind: String,
    pub total: u32,
    /// The rest of the budget coming from a previous request. Absent means
    /// `total`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<u32>,
}

/// Minimum accepted on `total`, mirroring the providers'.
///
/// There it is per model and is 20.000 on every model that supports the
/// feature today; below that the API answers 400. A budget too small for the
/// task makes the model refuse or stop early, so refusing the request is
/// better than accepting a number that only gets in the way.
pub const TASK_BUDGET_MIN_TOTAL: u32 = 20_000;

impl TaskBudget {
    /// How much the marker announces on this request.
    pub fn remaining_now(&self) -> u32 {
        self.remaining.unwrap_or(self.total).min(self.total)
    }

    fn validation_error(&self) -> Option<String> {
        if self.kind != "tokens" {
            return Some(format!(
                "output_config.task_budget.type must be \"tokens\", not \"{}\"",
                self.kind
            ));
        }
        if self.total < TASK_BUDGET_MIN_TOTAL {
            return Some(format!(
                "output_config.task_budget.total ({}) is below the minimum of {TASK_BUDGET_MIN_TOTAL} tokens",
                self.total
            ));
        }
        if self.remaining.is_some_and(|r| r > self.total) {
            return Some(format!(
                "output_config.task_budget.remaining ({}) cannot be greater than total ({})",
                self.remaining.unwrap_or_default(),
                self.total
            ));
        }
        None
    }
}

/// The countdown marker the model sees.
///
/// **This text is our approximation, not the provider's marker.** The
/// documentation (`platform.claude.com/docs/en/build-with-claude/task-budgets`,
/// read on 2026-08-29) says the marker is injected server-side and that "the
/// countdown is visible only to the model" - the literal text is not published
/// anywhere, so there is nothing to mirror byte for byte. What is mirrored is
/// the contract, which is documented: the model sees how much is left and uses
/// that to organize itself, and the marker never cuts anything.
///
/// **Not verified:** whether a local model reacts to it. The test bench proves
/// the marker reaches the generation; whether the served model knows how to
/// use it is a cluster measurement, not something this function can assert.
pub fn task_budget_marker(budget: &TaskBudget) -> String {
    format!(
        "<task_budget>\nremaining_tokens: {}\ntotal_tokens: {}\n</task_budget>",
        budget.remaining_now(),
        budget.total
    )
}

fn default_max_tokens() -> u32 {
    UNBOUNDED_MAX_TOKENS
}

impl MessagesRequest {
    fn requested_max_tokens(&self) -> u32 {
        self.max_tokens.max(1)
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CountTokensRequest {
    pub messages: Vec<AnthropicMessage>,
    #[serde(default)]
    pub system: Option<SystemPrompt>,
    #[serde(default)]
    pub tools: Vec<ToolDef>,
}

// ── Prompt rendering ─────────────────────────────────────────────────────────

/// Flatten `system` + `tools` + `messages` into the single prompt string the
/// pipeline takes — same reasoning as `openai::render_prompt`: the first
/// peer already applies the model's chat template once, so a second one here
/// would nest inside it. A lone user message with no system prompt and no
/// tools passes through untouched.
/// Prefix cache key for an Anthropic conversation without a task budget.
///
/// Same reason and same shape as the OpenAI version - see
/// `crate::openai::conversation_cache_key`, which documents why the rendered
/// text does not work as a key. Requests with `task_budget` go through the
/// variant below so that the value that changes the prompt also invalidates
/// the cache.
pub fn conversation_cache_key(
    system: Option<&SystemPrompt>,
    messages: &[AnthropicMessage],
    tools: &[ToolDef],
) -> String {
    conversation_cache_key_with_budget(system, messages, tools, None)
}

/// Prefix cache key including the task budget, when there is one.
///
/// The budget segment comes before tools, system and messages. That way, a
/// request with a budget does not mistakenly reuse an entry without a budget
/// or with another `total`/`remaining`. The marker is injected at the end of
/// the prompt on every request, and the position follows Anthropic's
/// documented semantics: it does not match across requests and changing
/// `task_budget` invalidates the prompt cache.
pub fn conversation_cache_key_with_budget(
    system: Option<&SystemPrompt>,
    messages: &[AnthropicMessage],
    tools: &[ToolDef],
    task_budget: Option<&TaskBudget>,
) -> String {
    let mut key = String::new();
    if let Some(budget) = task_budget {
        key.push_str("task_budget\u{1f}");
        key.push_str(&budget.kind);
        key.push('\u{1f}');
        key.push_str(&budget.total.to_string());
        key.push('\u{1f}');
        match budget.remaining {
            Some(remaining) => {
                key.push_str("set\u{1f}");
                key.push_str(&remaining.to_string());
            }
            None => key.push_str("unset"),
        }
        key.push('\u{1e}');
    }
    for tool in tools {
        key.push_str("tool\u{1f}");
        key.push_str(&tool.name);
        key.push('\u{1f}');
        key.push_str(&tool.input_schema.to_string());
        key.push('\u{1e}');
    }
    if let Some(system) = system {
        key.push_str("system\u{1f}");
        key.push_str(&system.as_text());
        key.push('\u{1e}');
    }
    for message in messages
        .iter()
        .filter(|m| !m.content.as_text().trim().is_empty())
    {
        key.push_str(&message.role);
        key.push('\u{1f}');
        key.push_str(&message.content.as_text());
        key.push('\u{1e}');
    }
    key
}

/// The rendered prompt, without a task budget. See
/// [`render_prompt_with_budget`] - when there is a budget, the handler also
/// passes the same value to [`conversation_cache_key_with_budget`].
pub fn render_prompt(
    system: Option<&SystemPrompt>,
    messages: &[AnthropicMessage],
    tools: &[ToolDef],
) -> String {
    render_prompt_with_budget(system, messages, tools, None)
}

/// [`render_prompt`] with the task budget's countdown marker, when the request
/// brought one.
///
/// The marker goes in **after** the turns, as close as possible to the point
/// where the model starts writing: it is the last context it reads, and it is
/// where the countdown weighs the most. It is injected server-side and never
/// appears in the response - only the model sees it, as with the providers.
pub fn render_prompt_with_budget(
    system: Option<&SystemPrompt>,
    messages: &[AnthropicMessage],
    tools: &[ToolDef],
    task_budget: Option<&TaskBudget>,
) -> String {
    let non_empty: Vec<&AnthropicMessage> = messages
        .iter()
        .filter(|m| !m.content.as_text().trim().is_empty())
        .collect();

    let tools_block = render_tools_block(tools);
    let mut system_text = system.map(|s| s.as_text()).unwrap_or_default();
    if !tools_block.is_empty() {
        if !system_text.trim().is_empty() {
            system_text.push_str("\n\n");
        }
        system_text.push_str(&tools_block);
    }
    let system_text = system_text.trim();

    // Every turn is labelled, including the first - see
    // `crate::openai::render_prompt`, which documents why passing the lone
    // message through raw broke prefix reuse on the 1→2 transition.
    let mut out = String::new();
    if !system_text.is_empty() {
        out.push_str(system_text);
        out.push_str("\n\n");
    }

    let turns: Vec<String> = non_empty
        .iter()
        .map(|m| {
            let text = m.content.as_text();
            match m.role.as_str() {
                "assistant" => format!("Assistant: {text}"),
                _ => format!("User: {text}"),
            }
        })
        .collect();
    out.push_str(&turns.join("\n\n"));
    if let Some(budget) = task_budget {
        out.push_str("\n\n");
        out.push_str(&task_budget_marker(budget));
    }
    out
}

// ── Output shaping ───────────────────────────────────────────────────────────

/// Anthropic `content` blocks from parsed output, plus whether any tool call
/// was found (drives `stop_reason`). Always at least one block, matching the
/// pre-tool-calling response shape when there is nothing to say.
fn content_blocks(parts: &[OutputPart]) -> (Vec<serde_json::Value>, bool) {
    let mut blocks = Vec::new();
    let mut saw_tool_call = false;
    for p in parts {
        match p {
            OutputPart::Text(s) => blocks.push(json!({ "type": "text", "text": s })),
            OutputPart::ToolCall { name, arguments } => {
                saw_tool_call = true;
                blocks.push(json!({
                    "type": "tool_use",
                    "id": format!("toolu_{}", uuid::Uuid::new_v4().simple()),
                    "name": name,
                    "input": arguments,
                }));
            }
            // The call the cap cut off comes back as the last `tool_use` block,
            // with an incomplete `input` - that is what Anthropic returns, and
            // it is how the client detects the cut (last `tool_use` block with
            // `stop_reason: "max_tokens"`). `saw_tool_call` stays false: the
            // turn ended at the cap, not at the call.
            OutputPart::ToolCallTruncated(partial) => {
                blocks.push(json!({
                    "type": "tool_use",
                    "id": format!("toolu_{}", uuid::Uuid::new_v4().simple()),
                    "name": partial.name,
                    "input": partial.recovered,
                }));
            }
        }
    }
    if blocks.is_empty() {
        blocks.push(json!({ "type": "text", "text": "" }));
    }
    (blocks, saw_tool_call)
}

// ── Messages ─────────────────────────────────────────────────────────────────

async fn messages(
    auth: ApiKeyAuth,
    State(state): State<GatewayState>,
    Json(body): Json<serde_json::Value>,
) -> Response {
    // The body as the client sent it is the request's details: a plugin engine renders a request with tools from it
    // (`plugin_engine::chat_api`), and the typed request below drops what the flattened prompt does not use - the
    // tool_use ids, the tool_result tool_use_ids - and writes the blocks' absent fields as null.
    let req: MessagesRequest = match serde_json::from_value(body.clone()) {
        Ok(req) => req,
        Err(error) => {
            return error_response(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_request_error",
                &format!("Failed to deserialize the JSON body into the target type: {error}"),
            )
        }
    };
    if req.messages.is_empty() {
        return error_response(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "`messages` cannot be empty",
        );
    }
    let request_details = body;

    let (model, named_head) = match req.model.clone() {
        Some(m) if !m.is_empty() => {
            let hint = request_details
                .pointer("/x_pom/network")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            match crate::openai::resolve_model_and_head(&state, m, hint.as_deref()).await {
                Ok(resolved) => resolved,
                Err(refusal) => {
                    return error_response(refusal.status, "not_found_error", refusal.to_string())
                }
            }
        }
        _ => (state.active_model().await, None),
    };
    let task_budget = req
        .output_config
        .as_ref()
        .and_then(|cfg| cfg.task_budget.as_ref());
    if let Some(error) = task_budget.and_then(TaskBudget::validation_error) {
        return error_response(StatusCode::BAD_REQUEST, "invalid_request_error", error);
    }
    let prompt =
        render_prompt_with_budget(req.system.as_ref(), &req.messages, &req.tools, task_budget);
    // The key follows the marker's value: a different budget cannot reuse
    // KV produced for another prompt.
    let cache_key = match task_budget {
        Some(task_budget) => conversation_cache_key_with_budget(
            req.system.as_ref(),
            &req.messages,
            &req.tools,
            Some(task_budget),
        ),
        None => conversation_cache_key(req.system.as_ref(), &req.messages, &req.tools),
    };
    // The system part, which a new conversation of the same client shares. A
    // task budget changes the key's opening on every request, so it has none.
    let shared_prefix = match task_budget {
        Some(_) => crate::gateway::SharedPrefix::None,
        None => crate::gateway::SharedPrefix::offer(
            &prompt,
            &cache_key,
            &render_prompt(req.system.as_ref(), &[], &req.tools),
            &conversation_cache_key(req.system.as_ref(), &[], &req.tools),
        ),
    };
    let requested_max_tokens = req.requested_max_tokens();
    let stops = req.stop_sequences.clone();
    let input_tokens = approx_tokens(&prompt);
    let output_limit = state
        .request_output_limit_for_model(Some(&model), requested_max_tokens, &prompt)
        .await;
    log_output_limit("/v1/messages", output_limit);
    if let Some(error) = output_limit.rejection_reason() {
        let status = if output_limit.capacity_pending() {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::PAYLOAD_TOO_LARGE
        };
        return error_response(status, "invalid_request_error", error);
    }
    if let Some(denial) = crate::quota::admit(
        &state,
        auth.caller(),
        &prompt,
        input_tokens,
        &request_details,
    )
    .await
    {
        crate::gateway::record_rejected(
            &state,
            "/v1/messages",
            auth.into_caller(),
            model.clone(),
            prompt,
            request_details,
            denial.message.clone(),
        );
        return denial.decorate(error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limit_error",
            denial.message.clone(),
        ));
    }
    let budget = output_limit.budget();
    // What the client needs to decrement the next request's `remaining`. It
    // stays only in `x_pom`: Anthropic does not return the remaining budget in
    // `usage`, and copying its schema includes what it does **not** send.
    let task_budget_report = task_budget.map(|b| {
        json!({
            "total": b.total,
            "remaining_at_turn_start": b.remaining_now(),
        })
    });

    info!(
        "🤖 /v1/messages model={model} stream={} msgs={} tools={} prompt_len={}",
        req.stream,
        req.messages.len(),
        req.tools.len(),
        prompt.len()
    );

    let id = format!("msg_{}", uuid::Uuid::new_v4().simple());

    let inference_token = auth.token().to_string();
    let params = ResponseParams {
        preferred_head: named_head,
        state,
        caller: auth.into_caller(),
        inference_token,
        model,
        prompt,
        budget,
        id,
        input_tokens,
        stops,
        shared_prefix,
        cache_key: Some(cache_key),
        request_details,
        output_limit,
        task_budget_report,
        eager_tools: EagerTools::from(&req.tools),
        tools: ToolSignatures::of(&req.tools),
    };
    if req.stream {
        stream_response(params)
    } else {
        blocking_response(params).await
    }
}

async fn count_tokens(_auth: ApiKeyAuth, Json(req): Json<CountTokensRequest>) -> Response {
    let prompt = render_prompt(req.system.as_ref(), &req.messages, &req.tools);
    (
        cors_headers(),
        Json(json!({ "input_tokens": approx_tokens(&prompt) })),
    )
        .into_response()
}

/// `max_tokens` here is the request's **total**, not the cap of one leg of the
/// continuation loop: an exhausted leg is the middle of a response, not the
/// end of a turn. Same reasoning as `openai::finish_reason`, in Anthropic's
/// vocabulary: reaching the cap is a terminal stop and comes first, even with
/// a `tool_use` in the output - the call the cap caught open is incomplete,
/// and `max_tokens` is what tells the client to repeat the request with a
/// larger cap.
fn stop_reason(summary: &GenSummary, max_tokens: u32, saw_tool_call: bool) -> &'static str {
    if summary.tokens_generated >= max_tokens {
        "max_tokens"
    } else if saw_tool_call {
        "tool_use"
    } else if summary.finish_reason.as_deref() == Some("stop") {
        "stop_sequence"
    } else {
        "end_turn"
    }
}

/// Everything the two response forms - blocking and SSE - need to know.
///
/// Both receive exactly the same thing, so the list travels together instead
/// of being typed twice and growing on one side only.
struct ResponseParams {
    /// The head a `<deployment_name>@<node_id>` pinned.
    preferred_head: Option<String>,
    state: GatewayState,
    caller: crate::reqlog::Caller,
    inference_token: String,
    model: String,
    prompt: String,
    budget: crate::gateway::OutputBudget,
    id: String,
    input_tokens: u32,
    stops: Vec<String>,
    cache_key: Option<String>,
    /// The system part a new conversation shares (`gateway::SharedPrefix`).
    shared_prefix: crate::gateway::SharedPrefix,
    request_details: serde_json::Value,
    output_limit: OutputTokenLimit,
    /// `x_pom.task_budget`: the task budget the request brought, for the
    /// client to decrement on the next request. `None` when absent.
    task_budget_report: Option<serde_json::Value>,
    /// Which tools asked for `eager_input_streaming`. See [`EagerTools`].
    eager_tools: EagerTools,
    /// The declared tools, to attribute a call the model left nameless.
    tools: ToolSignatures,
}

async fn blocking_response(params: ResponseParams) -> Response {
    let ResponseParams {
        preferred_head: named_head,
        state,
        caller,
        inference_token,
        model,
        prompt,
        budget,
        id,
        input_tokens,
        stops,
        cache_key,
        shared_prefix,
        request_details,
        output_limit,
        // Without streaming there is no fragment to transmit: the blocking
        // response returns the complete arguments at once, always.
        eager_tools: _,
        task_budget_report,
        tools,
    } = params;
    match crate::gateway::generate_blocking_output_with_stops(
        "/v1/messages",
        caller,
        GenerationInput {
            shared_prefix,
            probe: None,
            trace_id: Some(id.clone()),
            state,
            inference_token,
            model: model.clone(),
            prompt,
            images: Vec::new(),
            chat_template: true,
            thinking_enabled: true,
            budget,
            stops,
            cache_key,
            preferred_head: named_head.clone(),
            request_details,
        },
    )
    .await
    {
        Ok((output, summary)) => {
            // Same rule as the OpenAI adapter: an exhausted cap with an open
            // call returns the call structured and incomplete, never raw
            // markup and never a discard.
            let truncated = summary.finish_reason.as_deref() == Some("length");
            let (parts, truncated_tool_call) = if truncated {
                parse_output_truncated_with_tools(&output.text, &tools)
            } else {
                (parse_output_with_tools(&output.text, &tools), false)
            };
            let (mut content, saw_tool_call) = content_blocks(&parts);
            if !output.reasoning.is_empty() {
                content.insert(
                    0,
                    json!({
                        "type": "thinking",
                        "thinking": output.reasoning,
                        "signature": "",
                    }),
                );
            }
            let reason = stop_reason(&summary, budget.total, saw_tool_call);
            (
                cors_headers(),
                Json(json!({
                    "id": id,
                    "type": "message",
                    "role": "assistant",
                    "model": model,
                    "content": content,
                    "stop_reason": reason,
                    "stop_sequence": summary.stop_sequence,
                    "usage": {
                        "input_tokens": input_tokens,
                        "output_tokens": summary.tokens_generated,
                        // How many prompt tokens the pipeline did not reprocess,
                        // measured on the side that executes. See
                        // `RequestTrace::cached_tokens`. The name follows
                        // Anthropic's cache read field.
                        "cache_read_input_tokens": summary
                            .trace
                            .as_ref()
                            .map(|trace| trace.cached_tokens)
                            .unwrap_or(0),
                    },
                    // Not part of the Anthropic schema; kept so the hop chain
                    // that proves distributed execution stays visible.
                    "x_pom": {
                        "source": summary.source,
                        "tokens_per_sec": summary.tokens_per_sec,
                        "duration_ms": summary.duration_ms,
                        "timings": summary.timings,
                        // A call cut in the middle is also a partial
                        // response - see `openai::blocking_response`.
                        "partial": summary.partial || truncated_tool_call,
                        "error": summary.error,
                        "finish_reason": summary.finish_reason,
                        "stop_sequence": summary.stop_sequence,
                        "trace": summary.trace,
                        "output_limits": output_limit,
                        // How many backend generations the response stitched.
                        // `1` is a single one - see `GenSummary::legs`.
                        "continuation_legs": summary.legs, "payment": summary.payment, "stamp": summary.stamp,
                        "truncated_tool_call": truncated_tool_call,
                        // Present only when the request brought a task
                        // budget. See `TaskBudget`.
                        "task_budget": task_budget_report,
                        // What this turn spent of the budget, for the client to
                        // decrement the next request's `remaining`.
                        "task_budget_spent_this_turn": summary.tokens_generated,
                    },
                })),
            )
                .into_response()
        }
        Err(e) => error_response(StatusCode::SERVICE_UNAVAILABLE, "api_error", e),
    }
}

fn stream_response(params: ResponseParams) -> Response {
    let ResponseParams {
        preferred_head: named_head,
        state,
        caller,
        inference_token,
        model,
        prompt,
        budget,
        id,
        input_tokens,
        stops,
        cache_key,
        shared_prefix,
        request_details,
        output_limit,
        task_budget_report,
        eager_tools,
        tools,
    } = params;
    let (tx, rx) = mpsc::channel::<GenEvent>(64);
    crate::gateway::spawn_logged_generation_with_stops(
        "/v1/messages",
        caller,
        GenerationInput {
            shared_prefix,
            probe: None,
            trace_id: Some(id.clone()),
            state,
            inference_token,
            model: model.clone(),
            prompt,
            images: Vec::new(),
            chat_template: true,
            thinking_enabled: true,
            budget,
            stops,
            cache_key,
            preferred_head: named_head.clone(),
            request_details,
        },
        tx,
    );

    let stream = sse_stream(
        rx,
        SseParams {
            id,
            model,
            max_tokens: budget.total,
            input_tokens,
            output_limit,
            task_budget_report,
            eager_tools,
            tools,
        },
    );
    (
        cors_headers(),
        Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default()),
    )
        .into_response()
}

/// Turns scanner events into `(event_name, payload)` SSE pairs, tracking
/// which content-block index is currently open (`text_open`) and the next
/// free index (`next_index`). Synchronous and free of any axum/SSE type so
/// it's directly unit-testable without a streaming harness.
///
/// Tool-call arguments are emitted as a single `input_json_delta` carrying
/// the whole JSON blob, not truly incrementally: unlike real Claude
/// generation, the tool's name is only known once the entire `<tool_call>`
/// tag closes (name and arguments arrive in the same JSON object here), so
/// there's nothing to stream *before* that point. The blob is small and the
/// wait is sub-second either way — an honest, deliberate trade-off, not a
/// missing feature.
/// The state of a tool call being transmitted - see
/// `openai::CallInProgress`, which does the same in the other vocabulary.
struct CallInProgress {
    body: String,
    streamer: crate::tool_call::CallArgsStreamer,
    /// The index of the `tool_use` block already open on the client, when open.
    index: Option<u32>,
}

/// Which tools of this request asked for fine-grained streaming.
///
/// `eager_input_streaming` is **per tool**, so the decision depends on which
/// of them the model called - and that is only known once the name comes out.
#[derive(Clone, Default)]
pub(crate) struct EagerTools(std::collections::HashSet<String>);

impl EagerTools {
    pub(crate) fn from(tools: &[ToolDef]) -> Self {
        Self(
            tools
                .iter()
                .filter(|t| t.streams_eagerly())
                .map(|t| t.name.clone())
                .collect(),
        )
    }

    fn contains(&self, name: &str) -> bool {
        self.0.contains(name)
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_scan_events(
    events: Vec<ScanEvent>,
    text_open: &mut Option<u32>,
    next_index: &mut u32,
    saw_tool_call: &mut bool,
    in_progress: &mut Option<CallInProgress>,
    eager_tools: &EagerTools,
    tools: &ToolSignatures,
    out: &mut Vec<(&'static str, serde_json::Value)>,
) {
    /// Opens the `tool_use` block: `input` goes empty, which is the documented
    /// placeholder - the real value arrives in the `input_json_delta` events.
    fn open_call(
        name: &str,
        text_open: &mut Option<u32>,
        next_index: &mut u32,
        call: &mut CallInProgress,
        out: &mut Vec<(&'static str, serde_json::Value)>,
    ) -> u32 {
        if let Some(idx) = call.index {
            return idx;
        }
        if let Some(idx) = text_open.take() {
            out.push((
                "content_block_stop",
                json!({ "type": "content_block_stop", "index": idx }),
            ));
        }
        let idx = *next_index;
        *next_index += 1;
        call.index = Some(idx);
        out.push((
            "content_block_start",
            json!({
                "type": "content_block_start",
                "index": idx,
                "content_block": {
                    "type": "tool_use",
                    "id": format!("toolu_{}", uuid::Uuid::new_v4().simple()),
                    "name": name,
                    "input": {},
                },
            }),
        ));
        idx
    }

    fn emit_fragment(idx: u32, text: String, out: &mut Vec<(&'static str, serde_json::Value)>) {
        out.push((
            "content_block_delta",
            json!({
                "type": "content_block_delta",
                "index": idx,
                "delta": { "type": "input_json_delta", "partial_json": text },
            }),
        ));
    }

    fn close_call(idx: u32, out: &mut Vec<(&'static str, serde_json::Value)>) {
        out.push((
            "content_block_stop",
            json!({ "type": "content_block_stop", "index": idx }),
        ));
    }

    for e in events {
        match e {
            ScanEvent::Text(s) if !s.is_empty() => {
                let idx = match *text_open {
                    Some(idx) => idx,
                    None => {
                        let idx = *next_index;
                        *next_index += 1;
                        out.push((
                            "content_block_start",
                            json!({
                                "type": "content_block_start",
                                "index": idx,
                                "content_block": { "type": "text", "text": "" },
                            }),
                        ));
                        *text_open = Some(idx);
                        idx
                    }
                };
                out.push((
                    "content_block_delta",
                    json!({
                        "type": "content_block_delta",
                        "index": idx,
                        "delta": { "type": "text_delta", "text": s },
                    }),
                ));
            }
            ScanEvent::Text(_) => {}
            ScanEvent::ToolCallOpen => {
                // The mode is only known once the name comes out:
                // `eager_input_streaming` is per tool. Until then, held back.
                *in_progress = Some(CallInProgress {
                    body: String::new(),
                    streamer: crate::tool_call::CallArgsStreamer::new(false, tools.clone()),
                    index: None,
                });
            }
            ScanEvent::ToolCallChunk(fragment) => {
                let Some(call) = in_progress.as_mut() else {
                    continue;
                };
                call.body.push_str(&fragment);
                let body = call.body.clone();
                let Some(name) = crate::tool_call::peek_call_name(&body) else {
                    continue;
                };
                // As soon as the name comes out, the tool's mode is applied. No
                // fragment has gone out yet, so switching here is safe.
                if call.index.is_none() && call.streamer.emitted_len() == 0 {
                    call.streamer = crate::tool_call::CallArgsStreamer::new(
                        eager_tools.contains(&name),
                        tools.clone(),
                    );
                }
                if let Some(delta) = call.streamer.advance(&body) {
                    let idx = open_call(&name, text_open, next_index, call, out);
                    emit_fragment(idx, delta, out);
                }
            }
            ScanEvent::ToolCallClose(Ok((name, arguments))) => {
                *saw_tool_call = true;
                let mut call = in_progress.take().unwrap_or_else(|| CallInProgress {
                    body: String::new(),
                    streamer: crate::tool_call::CallArgsStreamer::new(false, tools.clone()),
                    index: None,
                });
                let idx = open_call(&name, text_open, next_index, &mut call, out);
                if let Some(delta) = call.streamer.finish_complete(&call.body, &arguments) {
                    emit_fragment(idx, delta, out);
                }
                close_call(idx, out);
            }
            ScanEvent::ToolCallClose(Err(raw)) => {
                let call = in_progress.take();
                // See `openai::apply_scan_events_openai`: a call that has
                // already started going out does not turn back into text. It
                // closes with the `input` that does not parse, and the client
                // returns `INVALID_JSON`.
                if let Some(call) = call {
                    if let Some(idx) = call.index {
                        close_call(idx, out);
                        continue;
                    }
                }
                apply_scan_events(
                    vec![ScanEvent::Text(raw)],
                    text_open,
                    next_index,
                    saw_tool_call,
                    in_progress,
                    eager_tools,
                    tools,
                    out,
                );
            }
            // The call cut by the cap: same sequence of blocks, with the
            // unfinished `partial_json` - which is literally what Anthropic
            // transmits while the `input` is being written. `saw_tool_call`
            // stays false: the `message_delta` has to say `max_tokens`.
            ScanEvent::ToolCallTruncated(partial) => {
                let mut call = in_progress.take().unwrap_or_else(|| CallInProgress {
                    body: String::new(),
                    streamer: crate::tool_call::CallArgsStreamer::new(false, tools.clone()),
                    index: None,
                });
                let idx = open_call(&partial.name, text_open, next_index, &mut call, out);
                if let Some(delta) = call.streamer.finish_truncated(&partial.arguments) {
                    emit_fragment(idx, delta, out);
                }
                close_call(idx, out);
            }
        }
    }
}

/// Turn generation events into the Anthropic streaming event sequence:
/// `message_start` → `content_block_start` → text/tool_use blocks as the
/// model's output resolves (see `apply_scan_events`) → `message_delta`
/// (carries `stop_reason` and the final `output_tokens`) → `message_stop`. A
/// mid-stream failure emits a single `error` event instead of the trailer
/// and ends there, mirroring how the real API has no graceful way to fail a
/// stream already in progress.
struct SseParams {
    id: String,
    model: String,
    max_tokens: u32,
    input_tokens: u32,
    output_limit: OutputTokenLimit,
    task_budget_report: Option<serde_json::Value>,
    eager_tools: EagerTools,
    tools: ToolSignatures,
}

fn sse_stream(
    rx: mpsc::Receiver<GenEvent>,
    params: SseParams,
) -> impl Stream<Item = Result<Event, Infallible>> {
    let SseParams {
        id,
        model,
        max_tokens,
        input_tokens,
        output_limit,
        task_budget_report,
        eager_tools,
        tools,
    } = params;
    enum Phase {
        Opening,
        Streaming,
        Ended,
    }

    struct S {
        rx: mpsc::Receiver<GenEvent>,
        phase: Phase,
        id: String,
        model: String,
        max_tokens: u32,
        input_tokens: u32,
        output_limit: OutputTokenLimit,
        /// Holds events a single generator event expanded into (e.g. `Done`
        /// becomes several: content_block_stop, message_delta, message_stop).
        queue: VecDeque<Event>,
        scanner: TagScanner,
        /// The request's declared tools, for the argument streamer.
        tools: ToolSignatures,
        /// Index of the currently open text block, if any.
        text_open: Option<u32>,
        /// Index of the currently open thinking block, if any.
        thinking_open: Option<u32>,
        next_index: u32,
        saw_tool_call: bool,
        /// See `blocking_response`.
        task_budget_report: Option<serde_json::Value>,
        /// The call whose arguments are being transmitted right now.
        in_progress: Option<CallInProgress>,
        /// Which tools asked for `eager_input_streaming`.
        eager_tools: EagerTools,
    }

    fn ev(name: &'static str, data: serde_json::Value) -> Event {
        Event::default().event(name).data(data.to_string())
    }

    let state = S {
        rx,
        phase: Phase::Opening,
        id,
        model,
        max_tokens,
        input_tokens,
        output_limit,
        queue: VecDeque::new(),
        scanner: TagScanner::with_tools(tools.clone()),
        tools,
        text_open: None,
        thinking_open: None,
        next_index: 0,
        saw_tool_call: false,
        task_budget_report,
        in_progress: None,
        eager_tools,
    };

    futures::stream::unfold(state, |mut s| async move {
        loop {
            if let Some(e) = s.queue.pop_front() {
                return Some((Ok(e), s));
            }

            match s.phase {
                Phase::Ended => return None,
                Phase::Opening => {
                    s.phase = Phase::Streaming;
                    s.queue.push_back(ev(
                        "message_start",
                        json!({
                            "type": "message_start",
                            "message": {
                                "id": s.id,
                                "type": "message",
                                "role": "assistant",
                                "model": s.model,
                                "content": [],
                                "stop_reason": null,
                                "stop_sequence": null,
                                "usage": { "input_tokens": s.input_tokens, "output_tokens": 0 },
                            }
                        }),
                    ));
                    continue;
                }
                Phase::Streaming => match s.rx.recv().await {
                    Some(GenEvent::Token(text)) => {
                        if let Some(idx) = s.thinking_open.take() {
                            s.queue.push_back(ev(
                                "content_block_stop",
                                json!({ "type": "content_block_stop", "index": idx }),
                            ));
                        }
                        let events = s.scanner.feed(&text);
                        let mut pairs = Vec::new();
                        apply_scan_events(
                            events,
                            &mut s.text_open,
                            &mut s.next_index,
                            &mut s.saw_tool_call,
                            &mut s.in_progress,
                            &s.eager_tools,
                            &s.tools,
                            &mut pairs,
                        );
                        for (name, data) in pairs {
                            s.queue.push_back(ev(name, data));
                        }
                        continue;
                    }
                    Some(GenEvent::Reasoning(text)) => {
                        if let Some(idx) = s.text_open.take() {
                            s.queue.push_back(ev(
                                "content_block_stop",
                                json!({ "type": "content_block_stop", "index": idx }),
                            ));
                        }
                        let idx = match s.thinking_open {
                            Some(idx) => idx,
                            None => {
                                let idx = s.next_index;
                                s.next_index += 1;
                                s.thinking_open = Some(idx);
                                s.queue.push_back(ev(
                                    "content_block_start",
                                    json!({
                                        "type": "content_block_start",
                                        "index": idx,
                                        "content_block": {
                                            "type": "thinking",
                                            "thinking": "",
                                            "signature": "",
                                        },
                                    }),
                                ));
                                idx
                            }
                        };
                        s.queue.push_back(ev(
                            "content_block_delta",
                            json!({
                                "type": "content_block_delta",
                                "index": idx,
                                "delta": { "type": "thinking_delta", "thinking": text },
                            }),
                        ));
                        continue;
                    }
                    Some(GenEvent::Done(summary)) => {
                        if let Some(idx) = s.thinking_open.take() {
                            s.queue.push_back(ev(
                                "content_block_stop",
                                json!({ "type": "content_block_stop", "index": idx }),
                            ));
                        }
                        let scanner = std::mem::replace(&mut s.scanner, TagScanner::new());
                        let (finish_events, truncated_tool_call) =
                            if summary.finish_reason.as_deref() == Some("length") {
                                scanner.finish_truncated()
                            } else {
                                (scanner.finish(), false)
                            };
                        let mut pairs = Vec::new();
                        apply_scan_events(
                            finish_events,
                            &mut s.text_open,
                            &mut s.next_index,
                            &mut s.saw_tool_call,
                            &mut s.in_progress,
                            &s.eager_tools,
                            &s.tools,
                            &mut pairs,
                        );
                        for (name, data) in pairs {
                            s.queue.push_back(ev(name, data));
                        }
                        if let Some(idx) = s.text_open.take() {
                            s.queue.push_back(ev(
                                "content_block_stop",
                                json!({ "type": "content_block_stop", "index": idx }),
                            ));
                        }
                        let reason = stop_reason(&summary, s.max_tokens, s.saw_tool_call);
                        s.queue.push_back(ev(
                            "message_delta",
                            json!({
                                "type": "message_delta",
                                "delta": {
                                    "stop_reason": reason,
                                    "stop_sequence": summary.stop_sequence,
                                },
                                "usage": { "output_tokens": summary.tokens_generated },
                                "x_pom": {
                                    "source": summary.source,
                                    "tokens_per_sec": summary.tokens_per_sec,
                                    "duration_ms": summary.duration_ms,
                                    "timings": summary.timings,
                                    "partial": summary.partial || truncated_tool_call,
                                    "error": summary.error,
                                    "finish_reason": summary.finish_reason,
                                    "stop_sequence": summary.stop_sequence,
                                    "trace": summary.trace,
                                    "output_limits": s.output_limit,
                                    "continuation_legs": summary.legs, "payment": summary.payment, "stamp": summary.stamp,
                                    "truncated_tool_call": truncated_tool_call,
                                    "task_budget": s.task_budget_report,
                                    "task_budget_spent_this_turn":
                                        summary.tokens_generated,
                                },
                            }),
                        ));
                        // A peer failed after some text went out: the stream ends in an
                        // error, as Anthropic's does, so the cut is not read as end_turn.
                        if let Some(err) = &summary.error {
                            s.queue.push_back(ev(
                                "error",
                                json!({
                                    "type": "error",
                                    "error": { "type": "api_error", "message": err },
                                }),
                            ));
                        } else {
                            s.queue
                                .push_back(ev("message_stop", json!({ "type": "message_stop" })));
                        }
                        s.phase = Phase::Ended;
                        continue;
                    }
                    Some(
                        GenEvent::Failed(err) | GenEvent::FailedWithTelemetry { error: err, .. },
                    ) => {
                        s.phase = Phase::Ended;
                        return Some((
                            Ok(ev(
                                "error",
                                json!({
                                    "type": "error",
                                    "error": { "type": "api_error", "message": err },
                                }),
                            )),
                            s,
                        ));
                    }
                    None => {
                        // Client hung up or the generator dropped its sender
                        // without a terminal event; nothing more to say.
                        s.phase = Phase::Ended;
                        continue;
                    }
                },
            }
        }
    })
}

fn error_response(status: StatusCode, kind: &str, message: impl Into<String>) -> Response {
    (
        status,
        cors_headers(),
        Json(json!({
            "type": "error",
            "error": { "type": kind, "message": message.into() }
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: &str, text: &str) -> AnthropicMessage {
        AnthropicMessage {
            role: role.into(),
            content: AnthropicContent::Text(text.into()),
        }
    }

    // ── render_prompt ────────────────────────────────────────────────────────

    #[test]
    fn single_user_message_is_labelled_like_every_other_turn() {
        // See `crate::openai::render_prompt`: the label from the first turn on
        // is what makes a prompt an exact prefix of the next turn's prompt.
        assert_eq!(
            render_prompt(None, &[msg("user", "O que e inferencia distribuida?")], &[]),
            "User: O que e inferencia distribuida?"
        );
    }

    /// The property prefix reuse depends on, on the Anthropic path.
    #[test]
    fn every_extra_turn_only_appends_to_the_previous_prompt() {
        let turn1 = vec![msg("user", "1+1?")];
        let mut turn2 = turn1.clone();
        turn2.push(msg("assistant", "2"));
        turn2.push(msg("user", "e 2+2?"));

        let p1 = render_prompt(None, &turn1, &[]);
        let p2 = render_prompt(None, &turn2, &[]);
        assert!(p2.starts_with(&p1), "turn 2 does not continue turn 1");

        let k1 = conversation_cache_key(None, &turn1, &[]);
        let k2 = conversation_cache_key(None, &turn2, &[]);
        assert!(k2.starts_with(&k1));
    }

    #[test]
    fn changing_task_budget_invalidates_the_prefix_cache_key() {
        let messages = vec![msg("user", "planeje a tarefa")];
        let first = TaskBudget {
            kind: "tokens".into(),
            total: 20_000,
            remaining: None,
        };
        let second = TaskBudget {
            kind: "tokens".into(),
            total: 40_000,
            remaining: None,
        };
        let changed_remaining = TaskBudget {
            kind: "tokens".into(),
            total: 20_000,
            remaining: Some(19_999),
        };

        let first_key = conversation_cache_key_with_budget(None, &messages, &[], Some(&first));
        let second_key = conversation_cache_key_with_budget(None, &messages, &[], Some(&second));
        let changed_remaining_key =
            conversation_cache_key_with_budget(None, &messages, &[], Some(&changed_remaining));

        assert_ne!(first_key, second_key);
        assert_ne!(first_key, changed_remaining_key);
    }

    #[test]
    fn two_conversations_of_one_client_share_their_system_part() {
        let system: String = (0..800).map(|i| format!("rule {i}. ")).collect();
        let offer = |question: &str| {
            let req: MessagesRequest = serde_json::from_value(json!({
                "system": system,
                "tools": [{"name": "read", "input_schema": {"type": "object"}}],
                "messages": [{"role": "user", "content": question}]
            }))
            .unwrap();
            let prompt = render_prompt(req.system.as_ref(), &req.messages, &req.tools);
            let key = conversation_cache_key(req.system.as_ref(), &req.messages, &req.tools);
            let shared = crate::gateway::SharedPrefix::offer(
                &prompt,
                &key,
                &render_prompt(req.system.as_ref(), &[], &req.tools),
                &conversation_cache_key(req.system.as_ref(), &[], &req.tools),
            );
            let (root_prompt, root_key) = shared.root_of(&prompt, &key).expect("a system part");
            (root_prompt.to_string(), root_key.to_string())
        };
        let (first_prompt, first_key) = offer("zebra first");
        let (second_prompt, second_key) = offer("zebra again");
        assert_eq!(first_prompt, second_prompt);
        assert_eq!(first_key, second_key);
        // The system prompt and the tools, and nothing of the conversation.
        assert!(first_prompt.starts_with("rule 0.") && !first_prompt.contains("zebra"));
        assert!(first_key.contains("tool\u{1f}read") && !first_key.contains("zebra"));
        // A short system part is not worth pinning.
        assert_eq!(
            crate::gateway::SharedPrefix::offer(
                "sys\n\nUser: q",
                "sys\u{1e}user",
                "sys",
                "sys\u{1e}"
            ),
            crate::gateway::SharedPrefix::None
        );
    }

    #[test]
    fn claude_codes_billing_stamps_do_not_break_the_prefix() {
        let request = |version: &str, cch: &str| -> MessagesRequest {
            serde_json::from_value(json!({
                "system": [
                    {"type":"text","text":format!("x-anthropic-billing-header: cc_version=2.1.170.{version}; cc_entrypoint=cli; cch={cch};")},
                    {"type":"text","text":"You are Claude Code."}
                ],
                "messages": [{"role":"user","content":"hi"}]
            }))
            .unwrap()
        };
        let first = request("bf4", "b145e");
        let second = request("a07", "9c2d1");
        let render =
            |req: &MessagesRequest| render_prompt(req.system.as_ref(), &req.messages, &req.tools);
        let key = |req: &MessagesRequest| {
            conversation_cache_key(req.system.as_ref(), &req.messages, &req.tools)
        };
        assert_eq!(render(&first), render(&second));
        assert_eq!(key(&first), key(&second));
        assert!(render(&first).contains("cc_version=2.1.170.fff; cc_entrypoint=cli; cch=fffff;"));
        // A system prompt that only mentions the header elsewhere is untouched.
        let plain = "You are helpful. cch=12345;".to_string();
        assert_eq!(pin_billing_stamp(plain.clone()), plain);
    }

    #[test]
    fn system_prompt_leads_the_conversation() {
        let out = render_prompt(
            Some(&SystemPrompt::Text("Fale em portugues.".into())),
            &[msg("user", "Oi")],
            &[],
        );
        assert!(out.starts_with("Fale em portugues."));
        assert!(out.ends_with("User: Oi"));
    }

    #[test]
    fn multi_turn_conversation_is_labelled() {
        let out = render_prompt(
            None,
            &[
                msg("user", "1+1?"),
                msg("assistant", "2"),
                msg("user", "e 2+2?"),
            ],
            &[],
        );
        assert!(out.contains("User: 1+1?"));
        assert!(out.contains("Assistant: 2"));
        assert!(out.trim_end().ends_with("User: e 2+2?"));
    }

    #[test]
    fn no_tools_renders_identically_to_before_tool_support() {
        let out = render_prompt(
            Some(&SystemPrompt::Text("Fale em portugues.".into())),
            &[msg("user", "Oi")],
            &[],
        );
        assert_eq!(out, "Fale em portugues.\n\nUser: Oi");
    }

    #[test]
    fn content_blocks_are_rendered_in_order_including_tool_result() {
        let raw = r#"{"role":"user","content":[
            {"type":"text","text":"linha 1"},
            {"type":"tool_result","tool_use_id":"x","content":"resultado"},
            {"type":"text","text":"linha 2"}
        ]}"#;
        let m: AnthropicMessage = serde_json::from_str(raw).unwrap();
        let out = m.content.as_text();
        assert!(out.starts_with("linha 1"));
        assert!(out.contains("<tool_response>\nresultado\n</tool_response>"));
        assert!(out.ends_with("linha 2"));
    }

    #[test]
    fn parses_a_real_claude_code_style_request_with_tools() {
        let raw = r#"{
            "model": "claude-opus-4-5",
            "max_tokens": 1024,
            "system": [{"type":"text","text":"You are Claude Code.","cache_control":{"type":"ephemeral"}}],
            "messages": [{"role":"user","content":[{"type":"text","text":"oi"}]}],
            "tools": [{"name":"Bash","description":"Run a shell command","input_schema":{"type":"object","properties":{"command":{"type":"string"}}}}],
            "tool_choice": {"type":"auto"},
            "stream": true
        }"#;
        let req: MessagesRequest = serde_json::from_str(raw).unwrap();
        assert_eq!(req.max_tokens, 1024);
        assert!(req.stream);
        assert_eq!(req.tools.len(), 1);
        assert_eq!(req.tools[0].name, "Bash");
        let out = render_prompt(req.system.as_ref(), &req.messages, &req.tools);
        assert!(out.starts_with("You are Claude Code."));
        assert!(out.contains("<tools>"));
        assert!(out.contains("Bash"));
        assert!(out.ends_with("User: oi"));
    }

    #[test]
    fn render_prompt_round_trip_with_tool_use_and_tool_result() {
        let raw = r#"{
            "system": "You are Claude Code.",
            "tools": [{"name":"Bash","description":"Run a shell command","input_schema":{"type":"object","properties":{"command":{"type":"string"}}}}],
            "messages": [
                {"role":"user","content":"list files"},
                {"role":"assistant","content":[
                    {"type":"text","text":"Sure, let me check."},
                    {"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"ls"}}
                ]},
                {"role":"user","content":[
                    {"type":"tool_result","tool_use_id":"toolu_1","content":"file1.txt\nfile2.txt"}
                ]},
                {"role":"assistant","content":"Found two files."}
            ]
        }"#;
        let req: MessagesRequest = serde_json::from_str(raw).unwrap();
        let out = render_prompt(req.system.as_ref(), &req.messages, &req.tools);

        assert!(out.starts_with("You are Claude Code."));
        assert!(out.contains("<tools>"));
        assert!(out.contains("Bash"));

        // The tools block's own instructions also mention `<tool_call>`, so
        // the *real* rendered call (from the assistant turn) is the last
        // occurrence, not the first.
        let tool_call_pos = out.rfind("<tool_call>").expect("tool call rendered");
        let tool_response_pos = out.find("<tool_response>").expect("tool response rendered");
        let sure_pos = out.find("Sure, let me check.").unwrap();
        let found_pos = out.find("Found two files.").unwrap();
        assert!(sure_pos < tool_call_pos);
        assert!(tool_call_pos < tool_response_pos);
        assert!(tool_response_pos < found_pos);
        assert!(out.contains("file1.txt\nfile2.txt"));
    }

    #[test]
    fn tool_use_block_render_and_parse_are_symmetric() {
        let block = ContentBlock {
            kind: "tool_use".into(),
            text: None,
            name: Some("Read".into()),
            input: Some(json!({"file_path": "/tmp/x.txt"})),
            content: None,
            is_error: None,
        };
        let rendered = render_block(&block);
        let parts = crate::tool_call::parse_output(&rendered);
        assert_eq!(parts.len(), 1);
        match &parts[0] {
            OutputPart::ToolCall { name, arguments } => {
                assert_eq!(name, "Read");
                assert_eq!(arguments["file_path"], "/tmp/x.txt");
            }
            other => panic!("expected a tool call, got {other:?}"),
        }
    }

    #[test]
    fn max_tokens_has_no_artificial_upper_bound() {
        let mk = |json: &str| -> MessagesRequest { serde_json::from_str(json).unwrap() };
        assert_eq!(
            mk(r#"{"messages":[],"max_tokens":10}"#).requested_max_tokens(),
            10
        );
        assert_eq!(
            mk(r#"{"messages":[],"max_tokens":999999}"#).requested_max_tokens(),
            999999
        );
        assert_eq!(mk(r#"{"messages":[]}"#).max_tokens, UNBOUNDED_MAX_TOKENS);
    }

    #[test]
    fn stop_reason_reflects_the_limit_and_tool_calls() {
        let summary = |n: u32| GenSummary {
            payment: None,
            metering_bundle: None,
            stamp: None,
            source: "pipeline:a→b".into(),
            tokens_generated: n,
            reasoning_tokens: 0,
            tokens_per_sec: 1.0,
            duration_ms: 10,
            timings: crate::gateway::timing_metrics(10, 10, 10, 0, n),
            partial: false,
            error: None,
            finish_reason: None,
            stop_sequence: None,
            legs: 1,
            trace: None,
        };
        // Complete tool call within the budget remains tool_use.
        assert_eq!(stop_reason(&summary(5), 100, true), "tool_use");
        // Reaching the cap is a terminal stop and beats a call in the output:
        // the call the cap caught open is incomplete.
        assert_eq!(stop_reason(&summary(100), 100, true), "max_tokens");
        // Plain text cut by the budget reports max_tokens.
        assert_eq!(stop_reason(&summary(100), 100, false), "max_tokens");
        // Plain text ending before the budget uses the normal stop sequence.
        let mut stopped = summary(5);
        stopped.finish_reason = Some("stop".into());
        assert_eq!(stop_reason(&stopped, 100, false), "stop_sequence");
    }

    // ── content_blocks ───────────────────────────────────────────────────────

    #[test]
    fn content_blocks_builds_a_tool_use_block_with_a_toolu_prefixed_id() {
        let parts = vec![
            OutputPart::Text("ok, checking".into()),
            OutputPart::ToolCall {
                name: "Bash".into(),
                arguments: json!({"command": "ls"}),
            },
        ];
        let (blocks, saw_tool_call) = content_blocks(&parts);
        assert!(saw_tool_call);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[1]["type"], "tool_use");
        assert!(blocks[1]["id"].as_str().unwrap().starts_with("toolu_"));
        assert_eq!(blocks[1]["name"], "Bash");
    }

    #[test]
    fn content_blocks_defaults_to_one_empty_text_block_when_there_is_nothing() {
        let (blocks, saw_tool_call) = content_blocks(&[]);
        assert!(!saw_tool_call);
        assert_eq!(blocks, vec![json!({"type": "text", "text": ""})]);
    }

    // ── apply_scan_events ────────────────────────────────────────────────────

    #[test]
    fn apply_scan_events_streams_plain_text_at_the_current_index() {
        let mut text_open = Some(0u32);
        let mut next_index = 1u32;
        let mut saw_tool_call = false;
        let mut out = Vec::new();
        apply_scan_events(
            vec![ScanEvent::Text("hi".into())],
            &mut text_open,
            &mut next_index,
            &mut saw_tool_call,
            &mut None,
            &EagerTools::default(),
            &ToolSignatures::default(),
            &mut out,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, "content_block_delta");
        assert_eq!(out[0].1["index"], 0);
        assert_eq!(out[0].1["delta"]["text"], "hi");
        assert!(!saw_tool_call);
    }

    #[test]
    fn apply_scan_events_opens_a_tool_use_block_and_closes_the_text_block_first() {
        let mut text_open = Some(0u32);
        let mut next_index = 1u32;
        let mut saw_tool_call = false;
        let mut out = Vec::new();
        apply_scan_events(
            vec![ScanEvent::ToolCallClose(Ok((
                "Bash".into(),
                json!({"command": "ls"}),
            )))],
            &mut text_open,
            &mut next_index,
            &mut saw_tool_call,
            &mut None,
            &EagerTools::default(),
            &ToolSignatures::default(),
            &mut out,
        );
        assert!(saw_tool_call);
        let names: Vec<&str> = out.iter().map(|(n, _)| *n).collect();
        assert_eq!(
            names,
            vec![
                "content_block_stop",
                "content_block_start",
                "content_block_delta",
                "content_block_stop",
            ]
        );
        assert_eq!(out[0].1["index"], 0); // closed the open text block first
        assert_eq!(out[1].1["index"], 1); // new tool_use block at the next index
        assert_eq!(out[1].1["content_block"]["name"], "Bash");
        assert_eq!(text_open, None); // no text block left open
        assert_eq!(next_index, 2);
    }

    #[test]
    fn apply_scan_events_reopens_a_text_block_lazily_after_a_tool_call() {
        let mut text_open: Option<u32> = None; // as it is right after a successful tool call
        let mut next_index = 2u32;
        let mut saw_tool_call = true;
        let mut out = Vec::new();
        apply_scan_events(
            vec![ScanEvent::Text("done".into())],
            &mut text_open,
            &mut next_index,
            &mut saw_tool_call,
            &mut None,
            &EagerTools::default(),
            &ToolSignatures::default(),
            &mut out,
        );
        let names: Vec<&str> = out.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, vec!["content_block_start", "content_block_delta"]);
        assert_eq!(out[0].1["index"], 2);
        assert_eq!(text_open, Some(2));
        assert_eq!(next_index, 3);
    }

    #[test]
    fn apply_scan_events_falls_back_malformed_tool_call_into_the_open_text_block() {
        let mut text_open = Some(0u32);
        let mut next_index = 1u32;
        let mut saw_tool_call = false;
        let mut out = Vec::new();
        apply_scan_events(
            vec![ScanEvent::ToolCallClose(Err(
                "<tool_call>bad</tool_call>".into()
            ))],
            &mut text_open,
            &mut next_index,
            &mut saw_tool_call,
            &mut None,
            &EagerTools::default(),
            &ToolSignatures::default(),
            &mut out,
        );
        assert!(!saw_tool_call);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, "content_block_delta");
        assert_eq!(out[0].1["index"], 0); // same block, no index bump
        assert_eq!(out[0].1["delta"]["text"], "<tool_call>bad</tool_call>");
    }

    #[test]
    fn incomplete_tool_call_stays_text_and_does_not_mark_a_call_in_messages_stream() {
        let mut scanner = TagScanner::new();
        let mut text_open = Some(0u32);
        let mut next_index = 1u32;
        let mut saw_tool_call = false;
        let mut out = Vec::new();

        apply_scan_events(
            scanner.feed("<tool_call><function=write><parameter=content>\n<html>"),
            &mut text_open,
            &mut next_index,
            &mut saw_tool_call,
            &mut None,
            &EagerTools::default(),
            &ToolSignatures::default(),
            &mut out,
        );
        apply_scan_events(
            scanner.finish(),
            &mut text_open,
            &mut next_index,
            &mut saw_tool_call,
            &mut None,
            &EagerTools::default(),
            &ToolSignatures::default(),
            &mut out,
        );

        assert!(!saw_tool_call);
        assert_eq!(out.len(), 1);
        assert!(out[0].1["delta"]["text"]
            .as_str()
            .unwrap()
            .contains("<tool_call>"));
    }
}
