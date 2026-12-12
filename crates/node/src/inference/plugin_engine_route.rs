//! The routes a plugin's inference engine serves beyond generation.
//!
//! An engine that is not a text generator (a classifier, an embedder, a
//! decision engine) declares its routes twice: in its release manifest
//! (`engine_routes`, `enterprise_protocol::EngineRoutes`), which the operator
//! sees before installing, with the limits of each route; and at run time in
//! its inference service's `routes` (`plugin_services::EngineRoute`). A route
//! is served only while both declare it. The gateway lets a client call one:
//!
//! ```text
//! POST /v1/engines/:code/*path     {"model": "...", ...}
//! POST /v1/engines/:code/*path?model=...   (a media body: audio, image, video)
//! ```
//!
//! The node is the proxy of every call, and nothing passes unrecorded:
//!
//! - **Key scope.** An API key's `engine_scopes` must name the engine or the
//!   route (`*`, `<code>`, `<code>/<path>`). A logged-in panel user's short-lived
//!   chat token carries exact `<code>/<path>` scopes from installed manifests.
//!   Neither credential without the required scope reaches a route
//!   (`403 engine_scope_required`).
//!   A core route that hands its own contract to the engine (`/v1/turn` ->
//!   the engine's `turn`) is open to any inference credential, as the core
//!   route is, and skips this gate only ([`engine_route_for_core`]).
//! - **Routing.** The node reads the `model` and nothing else of the body,
//!   finds the machine that serves it, checks it is served by plugin `code`,
//!   and hands the body to that machine's engine at `POST /pom/route/<path>`.
//!   A machine that is not this one is reached through `POST
//!   /api/internal/plugins/:code/engine/route/*path` ([`internal_route`],
//!   signed), which checks the route against its own plugin, never the
//!   caller's word, and only on a machine that announces
//!   `engine/plugin-routes-v1`.
//! - **Limits.** The serving machine applies the route's manifest limits:
//!   body size, request media type, timeout.
//! - **The answer.** Its status is one of a short list, its `content-type`
//!   one the route declares in `produce` (never a type a browser runs), and
//!   the node sets every header itself (`nosniff`, a sandbox CSP, `no-store`).
//!   An error body is reduced to a short message.
//! - **Who calls.** The engine is told the caller (`x-pom-*` headers: role,
//!   key id, user id, gateway node, request id), so a plugin that charges can.
//! - **Usage.** The engine reports its usage in the route's unit (`gpu_ms`,
//!   `tokens` or a named unit of `work`) in `x_pom.usage`; the node measures
//!   the wall time and never records more GPU time than that.
//! - **Audit.** Every call is recorded with its input and its answer: JSON
//!   whole, SSE as its events, media with type, size, SHA-256 and content.
//!   A route that takes media and declares `log_input: false` keeps only the
//!   media's type, size and SHA-256.
//!
//! Charging is free by default: the quota check counts one request
//! (`quota::admit`, no prompt).

use crate::gateway::GatewayState;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use enterprise_protocol::EngineRouteSpec;
use futures::Stream;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Digest as _;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

/// The largest body a client may send to any engine route; each route's own
/// `max_body_kb` is enforced on the serving machine.
pub(crate) const MAX_ROUTE_BODY: usize =
    enterprise_protocol::engine_routes::MAX_ENGINE_ROUTE_BODY_KB as usize * 1024;
/// The largest envelope a gateway posts to the serving machine (the body in
/// base64 and the caller).
pub(crate) const MAX_ENVELOPE_BODY: usize = MAX_ROUTE_BODY / 3 * 4 + 64 * 1024;
/// The most of an answer the audit keeps, and the largest answer that is not
/// a stream.
const MAX_ANSWER: usize = 8 * 1024 * 1024;
/// The largest error body read from an engine before it is reduced.
const MAX_ERROR_BODY: usize = 64 * 1024;
/// The longest message of an engine error relayed to the client.
const MAX_ERROR_MESSAGE: usize = 300;
/// Statuses relayed as the engine gave them; any other becomes 502.
const RELAYED_STATUSES: [u16; 8] = [200, 400, 404, 409, 413, 422, 429, 503];
/// How many scopes one key may hold.
const MAX_SCOPES: usize = 64;

/// The response headers the serving machine adds for the gateway.
const ROUTE_USAGE_HEADER: &str = "x-pom-route-usage";
const ROUTE_LOG_INPUT_HEADER: &str = "x-pom-route-log-input";
/// A usage report for a media answer, from the engine.
const USAGE_HEADER: &str = "x-pom-usage";

fn error(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    hardened(
        (
            status,
            axum::Json(json!({"error": {
                "message": message.into(),
                "type": "invalid_request_error",
                "code": code,
            }})),
        )
            .into_response(),
    )
}

/// The headers every answer of an engine route carries, whoever wrote it.
fn hardened(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    headers.insert("cache-control", HeaderValue::from_static("no-store"));
    response
}

/// A media type without its parameters, lowercase.
fn media_of(value: Option<&str>) -> String {
    value
        .unwrap_or("application/json")
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
}

/// The scopes worth keeping: `*`, a plugin code, or `<code>/<path>`.
pub(crate) fn clean_scopes(scopes: &[String]) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for scope in scopes {
        let scope = scope.trim();
        let valid = scope == "*"
            || match scope.split_once('/') {
                Some((code, path)) => {
                    crate::plugin_engine::valid_code(code)
                        && enterprise_protocol::engine_routes::valid_engine_route_path(path)
                }
                None => crate::plugin_engine::valid_code(scope),
            };
        if valid && !kept.iter().any(|known| known == scope) && kept.len() < MAX_SCOPES {
            kept.push(scope.to_owned());
        }
    }
    kept
}

/// Whether `scopes` open route `path` of plugin `code`.
pub(crate) fn scope_allows(scopes: &[String], code: &str, path: &str) -> bool {
    scopes.iter().any(|scope| {
        scope == "*"
            || scope == code
            || scope
                .split_once('/')
                .is_some_and(|(scoped, route)| scoped == code && route == path)
    })
}

/// The installed manifest scopes a logged-in panel user's short-lived chat
/// token may use. The serving engine still rechecks the manifest and runtime
/// service, and all route limits, quota and audit handling below.
pub(crate) async fn panel_chat_scopes(state: &GatewayState) -> Vec<String> {
    let mut scopes = Vec::new();
    for plugin in state.plugins.installed_summaries().await {
        let Some(runtime) = state.plugins.runtime_for(&plugin.code) else {
            continue;
        };
        let Some(routes) = runtime.installed_engine_routes().await else {
            continue;
        };
        scopes.extend(
            routes
                .list
                .into_iter()
                .map(|route| format!("{}/{}", plugin.code, route.path)),
        );
    }
    clean_scopes(&scopes)
}

/// Whether plugin `code` declares `path` as a route of an inference service of
/// this machine, at run time.
pub(crate) async fn declares(state: &GatewayState, code: &str, path: &str) -> bool {
    crate::plugin_services::node_services(&state.plugins)
        .await
        .iter()
        .any(|service| {
            service.plugin_code == code
                && service.kind == "inference"
                && service.routes.iter().any(|route| route.path == path)
        })
}

/// The route as this machine's plugin declares it in its manifest and repeats
/// it in its running service; `None` when either does not.
async fn declared_route(state: &GatewayState, code: &str, path: &str) -> Option<EngineRouteSpec> {
    let spec = state.plugins.engine_route_spec(code, path).await?;
    declares(state, code, path).await.then_some(spec)
}

/// Who calls, as the engine is told.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Identity {
    pub role: String,
    pub key_id: String,
    #[serde(default)]
    pub user_id: Option<String>,
    pub gateway_node: String,
    pub request_id: String,
}

/// What a gateway posts to the machine that serves the model.
#[derive(Debug, Serialize, Deserialize)]
struct Envelope {
    content_type: String,
    body_b64: String,
    identity: Identity,
}

/// Posts a call to this machine's engine after checking it against the
/// route's declaration: the body, the media type, the timeout. The answer
/// comes back with the route's declaration, for the relay.
async fn call_engine(
    state: &GatewayState,
    code: &str,
    path: &str,
    media: &str,
    body: Vec<u8>,
    identity: &Identity,
) -> Result<(reqwest::Response, EngineRouteSpec), Response> {
    let Some(spec) = declared_route(state, code, path).await else {
        return Err(error(
            StatusCode::NOT_FOUND,
            "route_not_declared",
            format!("the engine of plugin '{code}' declares no route '{path}'"),
        ));
    };
    if body.len() > spec.max_body_kb as usize * 1024 {
        return Err(error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "body_too_large",
            format!("this route takes at most {} KiB", spec.max_body_kb),
        ));
    }
    if !spec.accept.iter().any(|accepted| accepted == media) {
        return Err(error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media",
            format!("this route takes {}", spec.accept.join(", ")),
        ));
    }
    // The gateway that took the request marked only its own runtime; without
    // this the serving node counts none of its work and unloads mid-session.
    state.runtime.note_request();
    let (port, token) = crate::plugin_engine::local_upstream(&state.plugins, code)
        .await
        .map_err(|message| {
            tracing::warn!(%code, %message, "engine route: the engine is not ready");
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "engine_unavailable",
                "the engine is not ready",
            )
        })?;
    let mut request = crate::plugin_engine::loopback_client()
        .post(format!("http://127.0.0.1:{port}/pom/route/{path}"))
        .bearer_auth(token)
        .timeout(Duration::from_secs(spec.timeout_s.into()))
        .header(reqwest::header::CONTENT_TYPE, media)
        .header("x-pom-caller-role", &identity.role)
        .header("x-pom-key-id", &identity.key_id)
        .header("x-pom-gateway-node", &identity.gateway_node)
        .header("x-pom-request-id", &identity.request_id);
    if let Some(user) = &identity.user_id {
        request = request.header("x-pom-user-id", user);
    }
    match request.body(body).send().await {
        Ok(response) => Ok((response, spec)),
        Err(failure) if failure.is_timeout() => Err(error(
            StatusCode::GATEWAY_TIMEOUT,
            "engine_timeout",
            "the engine did not answer in time",
        )),
        Err(failure) => {
            tracing::warn!(%code, %failure, "engine route: the engine did not answer");
            Err(error(
                StatusCode::SERVICE_UNAVAILABLE,
                "engine_unavailable",
                "the engine did not answer",
            ))
        }
    }
}

/// The engine's answer as the client may see it: a relayed status and a
/// declared media type, or an error that replaces it. An error body is read
/// (bounded) and reduced to its message.
async fn checked_answer(
    response: reqwest::Response,
    produce: &[String],
) -> Result<(StatusCode, String, reqwest::Response), Response> {
    let status = response.status().as_u16();
    let media = media_of(
        response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
    );
    if status != 200 {
        let code = if RELAYED_STATUSES.contains(&status) {
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY)
        } else {
            StatusCode::BAD_GATEWAY
        };
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .filter(|value| value.len() <= 8 && value.bytes().all(|byte| byte.is_ascii_digit()))
            .map(str::to_owned);
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        use futures::StreamExt as _;
        while let Some(Ok(chunk)) = stream.next().await {
            bytes.extend_from_slice(&chunk);
            if bytes.len() > MAX_ERROR_BODY {
                break;
            }
        }
        let message = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .and_then(|value| value["error"]["message"].as_str().map(str::to_owned))
            .map(|message| message.chars().take(MAX_ERROR_MESSAGE).collect::<String>())
            .unwrap_or_else(|| format!("the engine answered {status}"));
        let mut refused = error(code, "engine_error", message);
        if let Some(retry) = retry_after.filter(|_| matches!(status, 429 | 503)) {
            if let Ok(value) = HeaderValue::from_str(&retry) {
                refused.headers_mut().insert("retry-after", value);
            }
        }
        return Err(refused);
    }
    if !produce.iter().any(|declared| *declared == media) {
        tracing::warn!(%media, "engine route: the engine answered a type the route does not declare");
        return Err(error(
            StatusCode::BAD_GATEWAY,
            "engine_answer_refused",
            "the engine answered a type this route does not declare",
        ));
    }
    Ok((StatusCode::OK, media, response))
}

/// A request that went in: what the audit needs to write it down when it ends,
/// whichever way it ends.
struct Call {
    state: GatewayState,
    begin: crate::reqlog::AuditRequest,
    started: Instant,
    media: String,
    body: Bytes,
}

impl Call {
    /// The request's input in the audit: JSON whole, media with its type,
    /// size and SHA-256, and its content unless the route keeps it out.
    fn record_input(&mut self, log_input: bool) {
        let details = &mut self.begin.request_details;
        if self.media == "application/json" {
            let text = String::from_utf8_lossy(&self.body).into_owned();
            details["input"] =
                serde_json::from_slice::<Value>(&self.body).unwrap_or(Value::String(text.clone()));
            self.begin.prompt = text;
        } else {
            details["input_media"] = media_record(&self.media, &self.body, log_input);
        }
        details["log_input"] = json!(log_input);
    }

    /// Ends the request with a refusal, and records it.
    fn reject(mut self, refusal: Response, reason: String) -> Response {
        self.record_input(true);
        let completion = crate::reqlog::AuditCompletion {
            completed_at: chrono::Utc::now().to_rfc3339(),
            result: None,
            telemetry: Some(json!({"kind": "engine_route", "refused": refusal.status().as_u16()})),
            timings: None,
            source: "none".into(),
            hops: Vec::new(),
            prompt_tokens: None,
            completion_tokens: None,
            duration_ms: Some(self.started.elapsed().as_millis() as u64),
            status: crate::reqlog::AuditStatus::Error,
            error: Some(reason),
        };
        crate::gateway::record_finished(&self.state, self.begin, completion);
        refusal
    }

    fn refuse(self, status: StatusCode, code: &str, message: String) -> Response {
        let refusal = error(status, code, message.clone());
        self.reject(refusal, message)
    }
}

/// A media body in the audit: its type, size and SHA-256, and its content in
/// base64 when `keep`.
fn media_record(media: &str, bytes: &[u8], keep: bool) -> Value {
    let mut record = json!({
        "type": media,
        "bytes": bytes.len(),
        "sha256": hex::encode(sha2::Sha256::digest(bytes)),
    });
    if keep {
        record["base64"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
    }
    record
}

/// The usage an answer reports in the route's unit: from `x_pom.usage` of a
/// JSON answer or of the last SSE event that carries one, or from the
/// `x-pom-usage` header of a media answer.
fn reported_usage(media: &str, answer: &[u8], header: Option<&str>) -> Option<Value> {
    let usage = match media {
        "application/json" => serde_json::from_slice::<Value>(answer)
            .ok()
            .map(|value| value["x_pom"]["usage"].clone()),
        "text/event-stream" => sse_events(answer)
            .iter()
            .rev()
            .map(|event| event["x_pom"]["usage"].clone())
            .find(Value::is_object),
        _ => header.and_then(|text| serde_json::from_str::<Value>(text).ok()),
    }?;
    usage.is_object().then_some(usage)
}

/// The `data:` lines of an SSE answer, each as JSON when it parses.
fn sse_events(answer: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(answer)
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(str::trim)
        .filter(|data| !data.is_empty())
        .map(|data| serde_json::from_str(data).unwrap_or_else(|_| Value::String(data.to_owned())))
        .collect()
}

/// A non-negative number of a usage report.
fn usage_number(usage: &Value, key: &str) -> Option<f64> {
    usage[key]
        .as_f64()
        .filter(|value| value.is_finite() && *value >= 0.0)
}

/// The engine's answer on its way to the client. It counts and keeps what
/// passes, and writes the request to the audit when the stream ends or is
/// dropped.
struct Relayed {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    call: Option<Call>,
    node_id: String,
    code: String,
    media: String,
    usage: enterprise_protocol::RouteUsage,
    usage_header: Option<String>,
    log_input: bool,
    kept: Vec<u8>,
    truncated: bool,
    bytes_out: u64,
    finished: bool,
    failure: Option<String>,
    /// Counts the request on the serving machine's load until the stream ends.
    _load: crate::pipeline::LoadGuard,
}

impl Unpin for Relayed {}

impl Stream for Relayed {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        if this.finished {
            return Poll::Ready(None);
        }
        match this.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                this.bytes_out += chunk.len() as u64;
                let room = MAX_ANSWER.saturating_sub(this.kept.len());
                if chunk.len() > room {
                    this.truncated = true;
                    // Only a stream may outgrow what the audit keeps.
                    if this.media != "text/event-stream" {
                        this.failure = Some("the engine's answer is too large".into());
                        this.finished = true;
                        return Poll::Ready(Some(Err(std::io::Error::other(
                            "the engine's answer is too large",
                        ))));
                    }
                }
                this.kept.extend_from_slice(&chunk[..chunk.len().min(room)]);
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(Some(Err(failure))) => {
                this.failure = Some(format!("the engine's answer broke: {failure}"));
                this.finished = true;
                Poll::Ready(Some(Err(std::io::Error::other(
                    "the engine's answer broke",
                ))))
            }
            Poll::Ready(None) => {
                this.finished = true;
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for Relayed {
    fn drop(&mut self) {
        let Some(mut call) = self.call.take() else {
            return;
        };
        call.record_input(self.log_input);
        let (status, error) = match (&self.failure, self.finished) {
            (Some(failure), _) => (crate::reqlog::AuditStatus::Error, Some(failure.clone())),
            (None, false) => (
                crate::reqlog::AuditStatus::Abandoned,
                Some("the client disconnected before the end".to_owned()),
            ),
            (None, true) => (crate::reqlog::AuditStatus::Ok, None),
        };
        let wall_ms = call.started.elapsed().as_millis() as u64;
        let reported = reported_usage(&self.media, &self.kept, self.usage_header.as_deref());
        let mut usage = json!({});
        let (mut prompt_tokens, mut completion_tokens) = (None, None);
        if let Some(reported) = &reported {
            match self.usage.unit.as_str() {
                "gpu_ms" => {
                    if let Some(gpu) = usage_number(reported, "gpu_ms") {
                        // Never more GPU time than the call took.
                        usage["gpu_ms"] = json!((gpu as u64).min(wall_ms));
                    }
                }
                "tokens" => {
                    prompt_tokens = usage_number(reported, "input_tokens").map(|n| n as u32);
                    completion_tokens = usage_number(reported, "output_tokens").map(|n| n as u32);
                    usage["input_tokens"] = json!(prompt_tokens);
                    usage["output_tokens"] = json!(completion_tokens);
                }
                _ => usage["work"] = json!(usage_number(reported, "work")),
            }
        }
        let usage_reported = usage.as_object().is_some_and(|fields| {
            !fields.is_empty() && fields.values().all(|value| !value.is_null())
        });
        let result = match self.media.as_str() {
            "application/json" => String::from_utf8_lossy(&self.kept).into_owned(),
            "text/event-stream" => Value::Array(sse_events(&self.kept)).to_string(),
            media => media_record(media, &self.kept, true).to_string(),
        };
        let completion = crate::reqlog::AuditCompletion {
            completed_at: chrono::Utc::now().to_rfc3339(),
            result: Some(result),
            telemetry: Some(json!({
                "kind": "engine_route",
                "media": self.media,
                "bytes_in": call.body.len(),
                "bytes_out": self.bytes_out,
                "truncated": self.truncated,
                "node_id": self.node_id,
                "wall_ms": wall_ms,
                "usage_unit": self.usage.unit,
                "usage_name": self.usage.name,
                "usage": usage,
                "usage_reported": usage_reported,
            })),
            timings: None,
            source: format!("plugin/{}", self.code),
            hops: vec![self.node_id.clone()],
            prompt_tokens,
            completion_tokens,
            duration_ms: Some(wall_ms),
            status,
            error,
        };
        crate::gateway::record_finished(&call.state, call.begin, completion);
    }
}

/// `?model=` for a media body.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct ModelQuery {
    model: Option<String>,
}

/// `POST /v1/engines/:code/*path`.
pub(crate) async fn engine_route(
    auth: crate::auth::ApiKeyAuth,
    State(state): State<GatewayState>,
    Path((code, path)): Path<(String, String)>,
    Query(query): Query<ModelQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = path.trim_start_matches('/').to_owned();
    if !crate::plugin_engine::valid_code(&code) || !crate::plugin_services::valid_route_path(&path)
    {
        return error(
            StatusCode::NOT_FOUND,
            "unknown_route",
            "this engine route does not exist",
        );
    }
    let scopes = state
        .database
        .api_key_for_token(auth.token())
        .ok()
        .flatten()
        .map(|key| key.engine_scopes)
        .or_else(|| crate::user_session::chat_token_engine_scopes(auth.token()))
        .unwrap_or_default();
    if !scope_allows(&scopes, &code, &path) {
        return error(
            StatusCode::FORBIDDEN,
            "engine_scope_required",
            format!("this credential does not open the routes of engine '{code}'"),
        );
    }
    forward(auth, state, code, path, query, headers, body).await
}

/// The engine route past the key's scope: a core route that hands its own
/// contract to the engine serving the model (`/v1/turn` and the engine's
/// `turn` route) calls this, because any inference credential may call the
/// core route, as it may `/v1/chat/completions` on the same model. Every
/// other check (limits, media, routing, the engine's own declaration, the
/// audit) still applies.
pub(crate) async fn engine_route_for_core(
    auth: crate::auth::ApiKeyAuth,
    state: GatewayState,
    code: String,
    path: String,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    forward(
        auth,
        state,
        code,
        path,
        ModelQuery::default(),
        headers,
        body,
    )
    .await
}

async fn forward(
    auth: crate::auth::ApiKeyAuth,
    state: GatewayState,
    code: String,
    path: String,
    query: ModelQuery,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if body.len() > MAX_ROUTE_BODY {
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "body_too_large",
            "body too large",
        );
    }
    let media = media_of(
        headers
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok()),
    );
    if !enterprise_protocol::engine_routes::ACCEPTED_MEDIA.contains(&media.as_str()) {
        return error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media",
            "this media type is not taken by engine routes",
        );
    }
    let requested = if media == "application/json" {
        match serde_json::from_slice::<Value>(&body) {
            Ok(value) if value.is_object() => value["model"].as_str().map(str::to_owned),
            _ => {
                return error(
                    StatusCode::BAD_REQUEST,
                    "invalid_json",
                    "the request body is not a JSON object",
                )
            }
        }
    } else {
        query.model
    };
    let Some(requested) = requested.filter(|model| !model.is_empty()) else {
        return error(
            StatusCode::BAD_REQUEST,
            "model_required",
            "'model' is required",
        );
    };
    let (model, head) = match crate::openai::resolve_model_and_head(&state, requested, None).await {
        Ok(resolved) => resolved,
        Err(refusal) => return hardened(refusal.response()),
    };
    let caller = auth.into_caller();
    let request_id = uuid::Uuid::new_v4().simple().to_string();
    let identity = Identity {
        role: crate::plugin_services::local_role(&state).await.to_owned(),
        key_id: caller.key_id.clone(),
        user_id: caller.user_id.clone(),
        gateway_node: state.network.node_id.clone(),
        request_id: request_id.clone(),
    };
    let call = Call {
        state: state.clone(),
        begin: crate::reqlog::AuditRequest {
            id: request_id,
            received_at: chrono::Utc::now().to_rfc3339(),
            route: format!("/v1/engines/{code}/{path}"),
            model: model.clone(),
            caller: caller.clone(),
            entry_node_id: state.network.node_id.clone(),
            prompt: String::new(),
            request_details: json!({
                "kind": "engine_route",
                "plugin": code,
                "path": path,
                "content_type": media,
                "bytes_in": body.len(),
            }),
        },
        started: Instant::now(),
        media: media.clone(),
        body: body.clone(),
    };
    let plan =
        match crate::gateway::resolve_plan_for_model_from_head(&state, &model, head.as_deref())
            .await
        {
            Ok(plan) => plan,
            Err(message) => return call.refuse(StatusCode::NOT_FOUND, "model_not_served", message),
        };
    if crate::plugin_engine::plugin_of_plan(&plan).as_deref() != Some(code.as_str()) {
        return call.refuse(
            StatusCode::CONFLICT,
            "engine_mismatch",
            format!("the model '{model}' is not served by the engine of plugin '{code}'"),
        );
    }
    let Some(step) = plan.steps.last() else {
        return call.refuse(
            StatusCode::NOT_FOUND,
            "model_not_served",
            "empty plan".into(),
        );
    };
    if let Some(denial) =
        crate::quota::admit(&state, &caller, "", 0, &json!({"kind": "engine_route"})).await
    {
        let message = denial.message.clone();
        let refusal = denial.decorate(error(
            StatusCode::TOO_MANY_REQUESTS,
            "quota",
            message.clone(),
        ));
        return call.reject(refusal, message);
    }
    state.runtime.note_request();
    let node_id = step.node_id.clone();
    // In flight on the serving machine until the stream ends: the dashboard and the planner's queue read it.
    let load = state.loads.acquire(&node_id).await;
    if node_id == state.network.node_id {
        let (response, spec) =
            match call_engine(&state, &code, &path, &media, body.to_vec(), &identity).await {
                Ok(answer) => answer,
                Err(refusal) => {
                    let reason = format!("refused with {}", refusal.status());
                    return call.reject(refusal, reason);
                }
            };
        let (status, answer_media, response) = match checked_answer(response, &spec.produce).await {
            Ok(checked) => checked,
            Err(refusal) => {
                let reason = format!("the engine's answer was refused ({})", refusal.status());
                return call.reject(refusal, reason);
            }
        };
        let usage_header = header_text(response.headers(), USAGE_HEADER);
        let inner = Box::pin(crate::engine_telemetry::track(
            &code,
            response.bytes_stream(),
        ));
        return relay(
            status,
            answer_media,
            inner,
            call,
            node_id,
            code,
            spec.usage,
            usage_header,
            spec.log_input,
            load,
        );
    }
    // The machine that serves the model is another one: its own node checks the route and posts it.
    let Some(peer) = state
        .all_peers()
        .await
        .into_iter()
        .find(|peer| peer.node_id == node_id)
    else {
        return call.refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "engine_unavailable",
            "the machine serving this model is not reachable".into(),
        );
    };
    if !peer
        .inference_frame_capabilities
        .iter()
        .any(|cap| cap == crate::plugin_engine::ROUTES_CAPABILITY)
    {
        return call.refuse(
            StatusCode::CONFLICT,
            "engine_routes_unsupported",
            "the machine serving this model runs a POM that does not take engine routes".into(),
        );
    }
    let envelope = Envelope {
        content_type: media.clone(),
        body_b64: base64::engine::general_purpose::STANDARD.encode(&body),
        identity,
    };
    let Ok(envelope) = serde_json::to_vec(&envelope) else {
        return call.refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "envelope",
            "the request could not be packed".into(),
        );
    };
    let timeout = Duration::from_secs(
        u64::from(enterprise_protocol::engine_routes::MAX_ENGINE_ROUTE_TIMEOUT_S) + 30,
    );
    let response = match state
        .control_post_bytes(
            &peer,
            &format!("/api/internal/plugins/{code}/engine/route/{path}"),
            envelope,
            timeout,
        )
        .await
    {
        Ok(response) => response,
        Err(failure) => {
            tracing::warn!(%node_id, %failure, "engine route: the serving machine did not answer");
            return call.refuse(
                StatusCode::BAD_GATEWAY,
                "engine_unavailable",
                "the machine serving this model did not answer".into(),
            );
        }
    };
    // The serving machine already checked the answer against the route; check it again against what any route may
    // return, and read the route's unit and audit rule it sent.
    let produce: Vec<String> = enterprise_protocol::engine_routes::PRODUCED_MEDIA
        .iter()
        .map(|media| media.to_string())
        .collect();
    let usage = header_text(response.headers(), ROUTE_USAGE_HEADER)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let log_input =
        header_text(response.headers(), ROUTE_LOG_INPUT_HEADER).as_deref() != Some("false");
    let usage_header = header_text(response.headers(), USAGE_HEADER);
    let (status, answer_media, response) = match checked_answer(response, &produce).await {
        Ok(checked) => checked,
        Err(refusal) => {
            let reason = format!("the serving machine refused ({})", refusal.status());
            return call.reject(refusal, reason);
        }
    };
    relay(
        status,
        answer_media,
        Box::pin(response.bytes_stream()),
        call,
        node_id,
        code,
        usage,
        usage_header,
        log_input,
        load,
    )
}

fn header_text(headers: &reqwest::header::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .filter(|text| text.len() <= 1024)
        .map(str::to_owned)
}

/// The checked answer as the client's: its status and media type, its body
/// streamed and kept for the audit, the node's own headers.
#[allow(clippy::too_many_arguments)]
fn relay(
    status: StatusCode,
    media: String,
    inner: Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
    call: Call,
    node_id: String,
    code: String,
    usage: enterprise_protocol::RouteUsage,
    usage_header: Option<String>,
    log_input: bool,
    load: crate::pipeline::LoadGuard,
) -> Response {
    let content_type = media.clone();
    let stream = Relayed {
        inner,
        call: Some(call),
        node_id,
        code,
        media,
        usage,
        usage_header,
        log_input,
        kept: Vec::new(),
        truncated: false,
        bytes_out: 0,
        finished: false,
        failure: None,
        _load: load,
    };
    let response = Response::builder()
        .status(status)
        .header(axum::http::header::CONTENT_TYPE, content_type)
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| {
            error(
                StatusCode::BAD_GATEWAY,
                "stream",
                "the engine's answer could not be relayed",
            )
        });
    hardened(response)
}

/// `POST /api/internal/plugins/:code/engine/route/*path`: a gateway of this network posts a route of this node's
/// plugin engine (`engine_route`, on another machine). Only a signed call from a live peer gets through; this node
/// is the one that knows what its plugin declares, so it checks the route itself, tells the engine who calls (the
/// role from the trust chain, not the gateway's word), and sends back the checked answer with the route's unit and
/// audit rule. The gateway audits the request.
pub(crate) async fn internal_route(
    auth: crate::auth::InternalNodeAuth,
    State(state): State<GatewayState>,
    Path((code, path)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    if let Err(response) = crate::plugin_engine::check_peer_call(&auth, &state, &code).await {
        return hardened(response);
    }
    let path = path.trim_start_matches('/');
    if !crate::plugin_services::valid_route_path(path) {
        return error(
            StatusCode::NOT_FOUND,
            "route_not_declared",
            "this engine route does not exist",
        );
    }
    let Ok(envelope) = serde_json::from_slice::<Envelope>(&body) else {
        return error(
            StatusCode::BAD_REQUEST,
            "invalid_envelope",
            "the request is not an engine route envelope",
        );
    };
    let Ok(payload) = base64::engine::general_purpose::STANDARD.decode(&envelope.body_b64) else {
        return error(
            StatusCode::BAD_REQUEST,
            "invalid_envelope",
            "the request body is not base64",
        );
    };
    let mut identity = envelope.identity;
    // The role is this node's to prove.
    if let Some(principal) = auth.principal() {
        let peer = state
            .network
            .alive_peers()
            .await
            .into_iter()
            .find(|peer| peer.node_id == principal.node_id);
        identity.role = match peer {
            Some(peer) => crate::plugin_services::caller_role(&state, principal, &peer).to_owned(),
            None => "member".to_owned(),
        };
        identity.gateway_node = principal.node_id.clone();
    }
    let media = media_of(Some(&envelope.content_type));
    let (response, spec) = match call_engine(&state, &code, path, &media, payload, &identity).await
    {
        Ok(answer) => answer,
        Err(refusal) => return refusal,
    };
    let (status, answer_media, response) = match checked_answer(response, &spec.produce).await {
        Ok(checked) => checked,
        Err(refusal) => return refusal,
    };
    let usage_header = header_text(response.headers(), USAGE_HEADER);
    let stream = crate::engine_telemetry::track(&code, response.bytes_stream());
    let mut builder = Response::builder()
        .status(status)
        .header(axum::http::header::CONTENT_TYPE, answer_media)
        .header(
            ROUTE_LOG_INPUT_HEADER,
            if spec.log_input { "true" } else { "false" },
        );
    if let Ok(usage) = serde_json::to_string(&spec.usage) {
        builder = builder.header(ROUTE_USAGE_HEADER, usage);
    }
    if let Some(usage) = usage_header {
        builder = builder.header(USAGE_HEADER, usage);
    }
    hardened(builder.body(Body::from_stream(stream)).unwrap_or_else(|_| {
        error(
            StatusCode::BAD_GATEWAY,
            "stream",
            "the engine's answer could not be relayed",
        )
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::ApiKeyAuth;
    use crate::gateway::testkit;

    /// A key that opens every engine route, stored as the test credential.
    fn open_key(state: &GatewayState, scopes: &[&str]) {
        let key = crate::config::ApiKey {
            id: "k-engine".into(),
            key_hash: crate::auth::api_key_hash("test-api-key"),
            key_hint: String::new(),
            label: "engine".into(),
            node_id: state.network.node_id.clone(),
            origin_node_id: state.network.node_id.clone(),
            active: true,
            created_at: chrono::Utc::now().to_rfc3339(),
            user_id: String::new(),
            plugin_tools: false,
            engine_scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
        };
        state.database.insert_api_key(&key).unwrap();
    }

    async fn call_as(
        state: &GatewayState,
        code: &str,
        path: &str,
        content_type: &str,
        body: &'static [u8],
    ) -> Response {
        call_with_auth(
            state,
            code,
            path,
            content_type,
            body,
            ApiKeyAuth::for_test(crate::reqlog::Caller::operator()),
        )
        .await
    }

    async fn call_with_auth(
        state: &GatewayState,
        code: &str,
        path: &str,
        content_type: &str,
        body: &'static [u8],
        auth: ApiKeyAuth,
    ) -> Response {
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_str(content_type).unwrap(),
        );
        engine_route(
            auth,
            State(state.clone()),
            Path((code.to_owned(), path.to_owned())),
            Query(ModelQuery::default()),
            headers,
            Bytes::from_static(body),
        )
        .await
    }

    async fn call(state: &GatewayState, code: &str, path: &str, body: &'static str) -> Response {
        call_as(state, code, path, "application/json", body.as_bytes()).await
    }

    async fn open_state(peers: Vec<crate::network::PeerInfo>) -> GatewayState {
        let state = testkit::state_with("eu", peers).await;
        open_key(&state, &["*"]);
        state
    }

    fn serving(node_id: &str, model: &str, capabilities: &[&str]) -> crate::network::PeerInfo {
        let mut peer = testkit::peer(node_id, node_id, 8080);
        peer.model = model.into();
        peer.deploy_id = "d-aaaaaaaa".into();
        peer.total_layers = 1;
        peer.start_layer = 0;
        peer.end_layer = 0;
        peer.inference_port = Some(9);
        peer.inference_frame_capabilities = capabilities.iter().map(|c| c.to_string()).collect();
        peer
    }

    #[test]
    fn scopes_open_an_engine_or_one_route() {
        let scopes = clean_scopes(&[
            "s1s2/decide".into(),
            "Bad Code".into(),
            "x/../y".into(),
            "s1s2/decide".into(),
        ]);
        assert_eq!(scopes, vec!["s1s2/decide"]);
        assert!(scope_allows(&scopes, "s1s2", "decide"));
        assert!(!scope_allows(&scopes, "s1s2", "readout"));
        assert!(scope_allows(&["s1s2".into()], "s1s2", "readout"));
        assert!(scope_allows(&["*".into()], "any", "thing"));
        assert!(!scope_allows(&[], "s1s2", "decide"));
    }

    #[tokio::test]
    async fn a_key_without_the_engine_scope_is_refused() {
        let state = testkit::state_with("eu", vec![]).await;
        let response = call(&state, "s1s2", "decide", r#"{"model":"m"}"#).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(response.headers()["x-content-type-options"], "nosniff");
        let body = testkit::body_of(response).await;
        assert_eq!(body["error"]["code"], "engine_scope_required");
        open_key(&state, &["other"]);
        let response = call(&state, "s1s2", "decide", r#"{"model":"m"}"#).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn a_panel_chat_token_without_a_route_scope_is_refused() {
        let state = testkit::state_with("eu", vec![]).await;
        let user = crate::user_session::UserIdentity {
            user_id: "user-1".into(),
            label: "Panel user".into(),
            email: None,
            provider: "test".into(),
            plugin: "test".into(),
        };
        let token = crate::user_session::issue_chat_token_for_test(&user, vec![]);
        let auth = ApiKeyAuth::for_test_token(crate::user_session::caller_for(&user), &token);
        let response = call_with_auth(
            &state,
            "basalt",
            "turn",
            "application/json",
            br#"{"model":"not-served"}"#,
            auth,
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            testkit::body_of(response).await["error"]["code"],
            "engine_scope_required"
        );
    }

    #[tokio::test]
    async fn a_scoped_live_panel_chat_token_passes_the_engine_scope_gate() {
        let state = testkit::state_with("eu", vec![]).await;
        let user = crate::user_session::UserIdentity {
            user_id: "user-1".into(),
            label: "Panel user".into(),
            email: None,
            provider: "test".into(),
            plugin: "test".into(),
        };
        let token =
            crate::user_session::issue_chat_token_for_test(&user, vec!["basalt/turn".into()]);
        let auth = ApiKeyAuth::for_test_token(crate::user_session::caller_for(&user), &token);
        let response = call_with_auth(
            &state,
            "basalt",
            "turn",
            "application/json",
            br#"{"model":"not-served"}"#,
            auth,
        )
        .await;
        assert_ne!(response.status(), StatusCode::FORBIDDEN);
        let body = testkit::body_of(response).await;
        assert_ne!(body["error"]["code"], "engine_scope_required");

        let token =
            crate::user_session::issue_chat_token_for_test(&user, vec!["basalt/turn".into()]);
        let auth = ApiKeyAuth::for_test_token(crate::user_session::caller_for(&user), &token);
        let response = call_with_auth(
            &state,
            "basalt",
            "other",
            "application/json",
            br#"{"model":"not-served"}"#,
            auth,
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    /// `/v1/turn` hands its contract to the engine's `turn` route: a
    /// credential with no engine scope, refused at `/v1/engines/basalt/turn`,
    /// still reaches the routing through the core route.
    #[tokio::test]
    async fn a_core_route_skips_only_the_scope_gate() {
        let state = testkit::state_with("eu", vec![]).await;
        let body = br#"{"model":"not-served"}"#;
        let response = call_as(&state, "basalt", "turn", "application/json", body).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        let response = engine_route_for_core(
            ApiKeyAuth::for_test(crate::reqlog::Caller::operator()),
            state.clone(),
            "basalt".into(),
            "turn".into(),
            headers,
            Bytes::from_static(body),
        )
        .await;
        let body = testkit::body_of(response).await;
        assert_ne!(body["error"]["code"], "engine_scope_required");
        assert_eq!(body["error"]["code"], "model_not_found");
    }

    #[tokio::test]
    async fn a_path_that_is_not_a_route_is_not_found() {
        let state = open_state(vec![]).await;
        for path in ["", "../x", "a//b", "A", "a/./b"] {
            let response = call(&state, "s1s2", path, r#"{"model":"m"}"#).await;
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{path:?}");
        }
        let response = call(&state, "Not A Code", "decide", r#"{"model":"m"}"#).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_body_needs_a_model() {
        let state = open_state(vec![]).await;
        for body in [r#"{}"#, r#"{"model":""}"#, r#"{"model":3}"#, "not json"] {
            let response = call(&state, "s1s2", "decide", body).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
        }
        // a media body names the model in the query
        let response = call_as(&state, "s1s2", "hear", "audio/wav", b"RIFF").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_media_type_no_route_takes_is_refused() {
        let state = open_state(vec![]).await;
        let response = call_as(&state, "s1s2", "decide", "text/html", b"<p>").await;
        assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    #[tokio::test]
    async fn a_model_nobody_serves_is_not_found() {
        let state = open_state(vec![]).await;
        let response = call(&state, "s1s2", "decide", r#"{"model":"nao-existe"}"#).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = testkit::body_of(response).await;
        assert!(body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("nao-existe"));
    }

    #[tokio::test]
    async fn a_model_another_engine_serves_is_a_conflict() {
        let peer = serving("gpu", "qwen3:8b", &[crate::pipeline::CAP_FRAME_BATCH]);
        let state = open_state(vec![peer]).await;
        let response = call(&state, "s1s2", "decide", r#"{"model":"qwen3:8b"}"#).await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        // the engine of another plugin is no better
        let other = serving("gpu2", "m2", &["engine/plugin-v1:strata"]);
        let state = open_state(vec![other]).await;
        let response = call(&state, "s1s2", "decide", r#"{"model":"m2"}"#).await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn a_machine_that_cannot_take_routes_is_not_called() {
        // a peer that serves the model with the engine but does not announce `engine/plugin-routes-v1`
        let peer = serving("gpu", "m", &["engine/plugin-v1:s1s2"]);
        let state = open_state(vec![peer]).await;
        let response = call(&state, "s1s2", "decide", r#"{"model":"m"}"#).await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = testkit::body_of(response).await;
        assert_eq!(body["error"]["code"], "engine_routes_unsupported");
    }

    #[tokio::test]
    async fn a_peer_call_without_a_signature_is_refused() {
        let state = testkit::state_with("eu", vec![]).await;
        let response = internal_route(
            crate::auth::InternalNodeAuth { principal: None },
            State(state),
            Path(("s1s2".into(), "decide".into())),
            Bytes::from_static(b"{}"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[test]
    fn usage_is_read_from_the_answer() {
        let json = br#"{"answer":"A","x_pom":{"usage":{"gpu_ms":12}}}"#;
        assert_eq!(
            reported_usage("application/json", json, None).unwrap()["gpu_ms"],
            12
        );
        let sse = b"data: {\"delta\":\"a\"}\n\ndata: {\"x_pom\":{\"usage\":{\"work\":3}}}\n\ndata: [DONE]\n\n";
        assert_eq!(
            reported_usage("text/event-stream", sse, None).unwrap()["work"],
            3
        );
        assert_eq!(
            reported_usage("audio/wav", b"RIFF", Some(r#"{"gpu_ms":5}"#)).unwrap()["gpu_ms"],
            5
        );
        assert!(reported_usage("application/json", b"{}", None).is_none());
        assert_eq!(sse_events(sse).len(), 3);
    }

    #[test]
    fn a_kept_media_carries_its_hash_and_maybe_its_content() {
        let kept = media_record("audio/wav", b"abc", true);
        assert_eq!(kept["bytes"], 3);
        assert_eq!(
            kept["sha256"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(kept["base64"], "YWJj");
        assert!(media_record("audio/wav", b"abc", false)
            .get("base64")
            .is_none());
    }

    #[test]
    fn media_types_lose_their_parameters() {
        assert_eq!(
            media_of(Some("Application/JSON; charset=utf-8")),
            "application/json"
        );
        assert_eq!(media_of(None), "application/json");
    }

    fn engine_answer(status: u16, content_type: &str, body: &'static str) -> reqwest::Response {
        reqwest::Response::from(
            axum::http::Response::builder()
                .status(status)
                .header("content-type", content_type)
                .header("retry-after", "7")
                .body(body)
                .unwrap(),
        )
    }

    #[tokio::test]
    async fn an_answer_is_relayed_only_as_the_route_declares() {
        let json = vec!["application/json".to_string()];
        let (status, media, _) = checked_answer(
            engine_answer(200, "application/json; charset=utf-8", "{}"),
            &json,
        )
        .await
        .unwrap();
        assert_eq!(
            (status, media.as_str()),
            (StatusCode::OK, "application/json")
        );
        // active content never reaches the panel's origin
        let refused = checked_answer(engine_answer(200, "text/html", "<script>"), &json)
            .await
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(refused.headers()["content-type"], "application/json");
        assert_eq!(refused.headers()["x-content-type-options"], "nosniff");
    }

    #[tokio::test]
    async fn an_engine_error_is_reduced_to_its_message() {
        let json = vec!["application/json".to_string()];
        let refused = checked_answer(
            engine_answer(
                422,
                "application/json",
                r#"{"error":{"message":"bad question","trace":"/home/x/secret"}}"#,
            ),
            &json,
        )
        .await
        .unwrap_err();
        assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = testkit::body_of(refused).await;
        assert_eq!(body["error"]["message"], "bad question");
        assert!(body["error"].get("trace").is_none());
        // a status off the list is a bad gateway, and an HTML error page says nothing
        let refused = checked_answer(engine_answer(418, "text/html", "<h1>teapot</h1>"), &json)
            .await
            .unwrap_err();
        assert_eq!(refused.status(), StatusCode::BAD_GATEWAY);
        let body = testkit::body_of(refused).await;
        assert_eq!(body["error"]["message"], "the engine answered 418");
        // a busy engine keeps its retry-after
        let refused = checked_answer(engine_answer(503, "application/json", "{}"), &json)
            .await
            .unwrap_err();
        assert_eq!(refused.headers()["retry-after"], "7");
    }
}
