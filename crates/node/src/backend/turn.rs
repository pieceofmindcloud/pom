//! One micro-turn of a full-duplex voice call (`POST /v1/turn`, the host
//! SDK's `llm.turn`): the conversation so far, the model either answers with a
//! few words or with its listen tag (`listen_prefix`, `<` by default).
//!
//! The caller does not pick an engine. The node finds what serves the model
//! (the one named, else the active one):
//!
//! - a plugin engine whose inference service declares a `turn` route gets
//!   the call there, with `model` filled in, through the engine route
//!   machinery (`plugin_engine_route::engine_route`: scopes, limits, audit);
//! - the built-in llama.cpp pipeline answers here: a blocking generation,
//!   thinking off, with a prefix probe on the last peer (`DecisionProbe::prefix`,
//!   the probability of every vocabulary token that starts with the prefix).
//!   When the answer starts with the prefix but that probability is below
//!   `listen_threshold`, the model did not mean to stay silent (the mass of
//!   speaking was split among many words): it is asked again with every such
//!   token banned (`DecisionProbe::ban_prefix`), so it has to speak;
//! - any other engine answers 409 `turn_unsupported`.
//!
//! The answer has the shape of the plugin engines' `turn` route: `text`,
//! `listen`, `p_listen`, `attempts`, `top`, token counts and `timings`.

use crate::auth::ApiKeyAuth;
use crate::gateway::{GatewayState, GenerationInput};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::time::Instant;

/// The route path every engine serves the micro-turn on.
pub(crate) const TURN_ROUTE: &str = "turn";
const DEFAULT_MAX_TOKENS: u32 = 16;
const MAX_MAX_TOKENS: u32 = 256;
const MAX_MESSAGES: usize = 512;
const MAX_PREFIX_BYTES: usize = 16;
const MAX_STOPS: usize = 8;

fn error(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(json!({"error": {
            "message": message.into(),
            "type": "invalid_request_error",
            "code": code,
        }})),
    )
        .into_response()
}

/// A request as the client sent it, checked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TurnRequest {
    pub model: Option<String>,
    pub messages: Vec<Value>,
    pub max_tokens: u32,
    pub stop: Vec<String>,
    pub listen_threshold: Option<f64>,
    pub listen_prefix: String,
}

pub(crate) fn parse_request(body: &Value) -> Result<TurnRequest, String> {
    if !body.is_object() {
        return Err("the request body is not a JSON object".into());
    }
    let model = match body.get("model") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if name.is_empty() => None,
        Some(Value::String(name)) => Some(name.clone()),
        Some(_) => return Err("model must be a string".into()),
    };
    let messages = match body.get("messages") {
        Some(Value::Array(messages)) if !messages.is_empty() && messages.len() <= MAX_MESSAGES => {
            messages.clone()
        }
        _ => {
            return Err(format!(
                "messages must be a list of 1 to {MAX_MESSAGES} messages"
            ))
        }
    };
    for message in &messages {
        let role = message.get("role").and_then(Value::as_str);
        if !matches!(role, Some("system" | "user" | "assistant")) {
            return Err("each message needs a role: system, user or assistant".into());
        }
        if !message.get("content").is_some_and(Value::is_string) {
            return Err("each message needs a text content".into());
        }
    }
    let max_tokens = match body.get("max_tokens") {
        None | Some(Value::Null) => DEFAULT_MAX_TOKENS,
        Some(value) => match value.as_u64() {
            Some(n) if (1..=u64::from(MAX_MAX_TOKENS)).contains(&n) => n as u32,
            _ => {
                return Err(format!(
                    "max_tokens must be an integer from 1 to {MAX_MAX_TOKENS}"
                ))
            }
        },
    };
    let stop = match body.get("stop") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(stop)) => vec![stop.clone()],
        Some(Value::Array(stops)) if stops.len() <= MAX_STOPS => stops
            .iter()
            .map(|stop| stop.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| "stop must be text or a list of texts".to_owned())?,
        Some(_) => {
            return Err(format!(
                "stop must be text or a list of up to {MAX_STOPS} texts"
            ))
        }
    };
    let listen_threshold = match body.get("listen_threshold") {
        None | Some(Value::Null) => None,
        Some(value) => match value.as_f64() {
            Some(t) if (0.0..=1.0).contains(&t) => Some(t),
            _ => return Err("listen_threshold must be a number from 0 to 1".into()),
        },
    };
    let listen_prefix = match body.get("listen_prefix") {
        None | Some(Value::Null) => "<".to_owned(),
        Some(Value::String(prefix))
            if !prefix.trim().is_empty() && prefix.len() <= MAX_PREFIX_BYTES =>
        {
            prefix.clone()
        }
        Some(_) => {
            return Err(format!(
                "listen_prefix must be a non-empty text of at most {MAX_PREFIX_BYTES} bytes"
            ))
        }
    };
    Ok(TurnRequest {
        model,
        messages,
        max_tokens,
        stop,
        listen_threshold,
        listen_prefix,
    })
}

/// Whether a reply is the listen tag: it starts with the prefix, spaces aside.
pub(crate) fn is_listen(text: &str, prefix: &str) -> bool {
    text.trim_start().starts_with(prefix)
}

/// Whether the model must be asked again with the prefix banned.
pub(crate) fn needs_retry(text: &str, prefix: &str, p_listen: f64, threshold: Option<f64>) -> bool {
    threshold.is_some_and(|threshold| is_listen(text, prefix) && p_listen < threshold)
}

/// `POST /v1/turn`.
pub(crate) async fn turn(
    auth: ApiKeyAuth,
    State(state): State<GatewayState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let value: Value = match serde_json::from_slice(&body) {
        Ok(value) => value,
        Err(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                "invalid_json",
                "the request body is not JSON",
            )
        }
    };
    let request = match parse_request(&value) {
        Ok(request) => request,
        Err(message) => return error(StatusCode::BAD_REQUEST, "invalid_request", message),
    };
    let requested = match &request.model {
        Some(name) => name.clone(),
        None => state.active_model().await,
    };
    if requested.is_empty() {
        return error(
            StatusCode::NOT_FOUND,
            "no_model",
            "no model is being served on this network",
        );
    }
    let (model, head) = match crate::openai::resolve_model_and_head(&state, requested, None).await {
        Ok(resolved) => resolved,
        Err(refusal) => return refusal.response(),
    };
    let plan =
        match crate::gateway::resolve_plan_for_model_from_head(&state, &model, head.as_deref())
            .await
        {
            Ok(plan) => plan,
            Err(message) => return error(StatusCode::NOT_FOUND, "model_not_served", message),
        };
    if let Some(code) = crate::plugin_engine::plugin_of_plan(&plan) {
        if !crate::plugin_engine_route::declares(&state, &code, TURN_ROUTE).await {
            return error(
                StatusCode::CONFLICT,
                "turn_unsupported",
                format!(
                    "the model '{model}' is served by the engine of plugin '{code}', which has no micro-turn route"
                ),
            );
        }
        let mut forwarded = value;
        forwarded["model"] = json!(model);
        let Ok(forwarded) = serde_json::to_vec(&forwarded) else {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                "the request could not be packed",
            );
        };
        let mut headers = headers;
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("application/json"),
        );
        // `/v1/turn` is a core route any inference credential may call: the
        // engine's `turn` route is its implementation, not one more engine
        // route a key must be scoped for.
        return crate::plugin_engine_route::engine_route_for_core(
            auth,
            state,
            code,
            TURN_ROUTE.to_owned(),
            headers,
            Bytes::from(forwarded),
        )
        .await;
    }
    native_turn(auth, state, model, head, request).await
}

/// The micro-turn on the built-in llama.cpp pipeline.
async fn native_turn(
    auth: ApiKeyAuth,
    state: GatewayState,
    model: String,
    head: Option<String>,
    request: TurnRequest,
) -> Response {
    let started = Instant::now();
    let messages: Vec<crate::openai::ChatMessage> =
        match serde_json::from_value(Value::Array(request.messages.clone())) {
            Ok(messages) => messages,
            Err(err) => return error(StatusCode::BAD_REQUEST, "invalid_request", err.to_string()),
        };
    let (prompt, _) = match crate::openai::render_prompt_with_images(&messages, &[]) {
        Ok(rendered) => rendered,
        Err(message) => return error(StatusCode::BAD_REQUEST, "invalid_request", message),
    };
    // The history only grows between ticks: this tick's prompt extends the
    // last one's, so the prefix cache keeps everything before the new turn.
    let cache_key = crate::openai::conversation_cache_key(&messages, &[]);
    let limit = state
        .request_output_limit_for_model(Some(&model), request.max_tokens, &prompt)
        .await;
    if let Some(message) = limit.rejection_reason() {
        let status = if limit.capacity_pending() {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::PAYLOAD_TOO_LARGE
        };
        return error(status, "output_limit", message);
    }
    let inference_token = auth.token().to_string();
    let caller = auth.into_caller();
    if let Some(denial) = crate::quota::admit(
        &state,
        &caller,
        &prompt,
        crate::openai::approx_tokens(&prompt),
        &json!({}),
    )
    .await
    {
        let message = denial.message.clone();
        return denial.decorate(error(StatusCode::TOO_MANY_REQUESTS, "quota", message));
    }

    let mut attempts = 0_u32;
    let mut first: Option<Value> = None;
    let mut prompt_tokens = 0_u32;
    let mut cached_tokens = 0_u32;
    let mut completion_tokens = 0_u32;
    let mut text: String;
    let mut p_listen = 0.0_f64;
    let mut ban = false;
    loop {
        attempts += 1;
        let result = crate::gateway::generate_blocking_with_stops(
            "/v1/turn",
            caller.clone(),
            GenerationInput {
                shared_prefix: Default::default(),
                trace_id: Some(format!("turn-{}", uuid::Uuid::new_v4().simple())),
                state: state.clone(),
                inference_token: inference_token.clone(),
                model: model.clone(),
                prompt: prompt.clone(),
                images: Vec::new(),
                chat_template: true,
                thinking_enabled: false,
                budget: limit.budget(),
                stops: request.stop.clone(),
                cache_key: Some(cache_key.clone()),
                preferred_head: head.clone(),
                request_details: json!({"type": "turn", "attempt": attempts, "ban_prefix": ban}),
                probe: Some(crate::prefill::DecisionProbe {
                    prefix: Some(request.listen_prefix.clone()),
                    ban_prefix: ban.then(|| request.listen_prefix.clone()),
                    ..Default::default()
                }),
            },
        )
        .await;
        let (answer, summary) = match result {
            Ok(answer) => answer,
            Err(message) => return error(StatusCode::BAD_GATEWAY, "generation_failed", message),
        };
        let trace = summary.trace.as_ref();
        let probe = trace.and_then(|trace| trace.probe.clone());
        let Some(mass) = probe
            .as_ref()
            .and_then(|probe| probe["prefix_mass"].as_f64())
        else {
            return error(
                StatusCode::BAD_GATEWAY,
                "probe_unsupported",
                "the last peer did not report the listen probability (update every node)",
            );
        };
        if ban
            && probe
                .as_ref()
                .and_then(|probe| probe["banned_tokens"].as_u64())
                .is_none()
        {
            return error(
                StatusCode::BAD_GATEWAY,
                "probe_unsupported",
                "the last peer did not apply the ban (update every node)",
            );
        }
        if let Some(trace) = trace {
            prompt_tokens = trace.input_tokens;
            cached_tokens = cached_tokens.max(trace.cached_tokens);
        }
        completion_tokens += summary.tokens_generated;
        if first.is_none() {
            first = probe;
            p_listen = mass;
        }
        text = answer;
        if !ban
            && needs_retry(
                &text,
                &request.listen_prefix,
                p_listen,
                request.listen_threshold,
            )
        {
            ban = true;
            continue;
        }
        break;
    }
    let listen = is_listen(&text, &request.listen_prefix);
    let total_ms = started.elapsed().as_millis() as u64;
    Json(json!({
        "model": model,
        "engine": "llama.cpp",
        "text": text,
        "listen": listen,
        "p_listen": p_listen,
        "attempts": attempts,
        "top": first.as_ref().map(|probe| probe["top"].clone()).unwrap_or_else(|| json!([])),
        "prompt_tokens": prompt_tokens,
        "cached_tokens": cached_tokens,
        "completion_tokens": completion_tokens,
        "timings": {"total_ms": total_ms},
    }))
    .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Value {
        json!({"messages": [{"role": "system", "content": "s"}, {"role": "user", "content": "<no voice>"}]})
    }

    #[test]
    fn a_request_takes_the_contract_defaults() {
        let request = parse_request(&base()).unwrap();
        assert_eq!(request.model, None);
        assert_eq!(request.max_tokens, DEFAULT_MAX_TOKENS);
        assert_eq!(request.listen_prefix, "<");
        assert_eq!(request.listen_threshold, None);
        assert!(request.stop.is_empty());
    }

    #[test]
    fn a_request_is_checked_field_by_field() {
        let mut body = base();
        body["model"] = json!("qwen");
        body["max_tokens"] = json!(8);
        body["stop"] = json!("\n");
        body["listen_threshold"] = json!(0.3);
        body["listen_prefix"] = json!("<l");
        let request = parse_request(&body).unwrap();
        assert_eq!(request.model.as_deref(), Some("qwen"));
        assert_eq!(request.max_tokens, 8);
        assert_eq!(request.stop, ["\n"]);
        assert_eq!(request.listen_threshold, Some(0.3));
        assert_eq!(request.listen_prefix, "<l");

        for (field, bad) in [
            ("messages", json!([])),
            ("messages", json!([{"role": "tool", "content": "x"}])),
            ("messages", json!([{"role": "user"}])),
            ("max_tokens", json!(0)),
            ("max_tokens", json!(257)),
            ("listen_threshold", json!(1.5)),
            ("listen_prefix", json!(" ")),
            ("stop", json!([1])),
            ("model", json!(3)),
        ] {
            let mut body = base();
            body[field] = bad;
            assert!(parse_request(&body).is_err(), "{field} accepted");
        }
        assert!(parse_request(&json!([])).is_err());
    }

    #[test]
    fn the_retry_follows_the_listen_probability() {
        // The video's case: the model wrote `<` while only 27% sure.
        assert!(needs_retry("<listen>", "<", 0.27, Some(0.3)));
        assert!(needs_retry("  <listen>", "<", 0.27, Some(0.3)));
        assert!(!needs_retry("<listen>", "<", 0.94, Some(0.3)));
        assert!(!needs_retry("That usually", "<", 0.1, Some(0.3)));
        assert!(!needs_retry("<listen>", "<", 0.1, None));
        assert!(is_listen(" <listen>", "<"));
        assert!(!is_listen("listen", "<"));
    }

    async fn post(state: &GatewayState, body: Value) -> Response {
        turn(
            ApiKeyAuth::for_test(crate::reqlog::Caller::operator()),
            State(state.clone()),
            HeaderMap::new(),
            Bytes::from(body.to_string()),
        )
        .await
    }

    fn serving(node_id: &str, model: &str, capabilities: &[&str]) -> crate::network::PeerInfo {
        let mut peer = crate::gateway::testkit::peer(node_id, node_id, 8080);
        peer.model = model.into();
        peer.deploy_id = "d-aaaaaaaa".into();
        peer.total_layers = 1;
        peer.start_layer = 0;
        peer.end_layer = 0;
        peer.inference_port = Some(9);
        peer.inference_frame_capabilities = capabilities.iter().map(|c| c.to_string()).collect();
        peer
    }

    #[tokio::test]
    async fn a_bad_request_is_refused_before_any_model_is_looked_up() {
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let response = post(&state, json!({"messages": []})).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["error"]["code"], "invalid_request");
    }

    #[tokio::test]
    async fn a_model_nobody_serves_is_not_found() {
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let mut body = base();
        body["model"] = json!("nao-existe");
        let response = post(&state, body).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn an_engine_without_a_turn_route_is_a_conflict_naming_it() {
        let peer = serving("gpu", "m", &["engine/plugin-v1:strata"]);
        let state = crate::gateway::testkit::state_with("eu", vec![peer]).await;
        let mut body = base();
        body["model"] = json!("m");
        let response = post(&state, body).await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["error"]["code"], "turn_unsupported");
        assert!(body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("strata"));
    }

    /// A deployment selector (`name@d-xxxxxxxx`, what the model resolution
    /// gives for a deployment) reaches the engine: matched whole against the
    /// peers it was `model_not_served` while the Chat served the same model.
    #[tokio::test]
    async fn a_deployment_selector_finds_its_engine() {
        let peer = serving("gpu", "m", &["engine/plugin-v1:strata"]);
        let state = crate::gateway::testkit::state_with("eu", vec![peer]).await;
        let mut body = base();
        body["model"] = json!("m@d-aaaaaaaa");
        let response = post(&state, body).await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["error"]["code"], "turn_unsupported");
    }
}
