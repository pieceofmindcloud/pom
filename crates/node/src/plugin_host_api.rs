//! The loopback API a running plugin calls back into its own node with.
//!
//! The node reaches a plugin through its `query`; until now nothing went the
//! other way. A plugin that takes part in the network needs a little of the
//! node: who this machine is, which machines are alive, a call to its own
//! plugin on another machine, and a signature by the node key over one kind
//! of statement. `host.configure` hands each plugin host its own secret:
//!
//! ```json
//! {"host_api": {"base_url": "http://127.0.0.1:8080/api/plugin-host", "token": "<hex>",
//!               "socket_path": "/data/.pom-host-api.sock"}}
//! ```
//!
//! `socket_path` (Unix only, absent when the node could not bind it) serves
//! the same routes over a Unix socket: a plugin whose sandbox gives it its own
//! network namespace cannot reach the node's loopback, but a socket on a path
//! crosses namespaces. Requests on it use `http://localhost` and the same token.
//!
//! Every route takes it in `x-pom-plugin-host-token`. The token names the
//! plugin, so a plugin only ever speaks as itself: a peer call reaches the
//! same `plugin_code` on the other machine, through the signed peer route
//! (`crate::plugin_services`), never another plugin.
//!
//! - `GET /api/plugin-host/node`: this node's `node_id`, name, Ed25519 public key
//!   (hex and `did:key`), its role in the trust chain and the principal's
//!   `node_id`.
//! - `GET /api/plugin-host/peers`: the live peers, with whether each is the
//!   principal or a visitor.
//! - `POST /api/plugin-host/peer`: `{node_id, op, params}` runs `peer.<op>` of
//!   this plugin on that machine and answers `{reply}`.
//! - `GET /api/plugin-host/catalog/images`: this node's image model files.
//! - `POST /api/plugin-host/catalog/refresh`: rescan this node's catalog.
//! - `GET /api/plugin-host/components` and
//!   `POST /api/plugin-host/component/:deploy_id/:component/:op`: the image
//!   model components of the network, and an op run on the machine serving one.
//! - `POST /api/plugin-host/image-job/begin` and `.../complete`: a ComfyUI
//!   generation on network components, checked against the image budget and
//!   recorded as one request.
//! - `GET /api/plugin-host/image-deployments`, `GET .../image-files`,
//!   `POST .../image-deploy` and `POST .../image-undeploy`: the image deploy
//!   screen's list, survey, deploy and undeploy, only on a principal or admin
//!   node (403 otherwise), with the node's own authority.
//! - `POST /api/plugin-host/gpu/lease`: `{gpu_ids: [String], active}` (1 to 16
//!   card ids as `gpu_identity.rs` writes them) reports the cards the caller
//!   uses; answers `{ok: true}`. A lease lives 30 s unless renewed (the plugin
//!   renews every 10 s) and `active: false` drops it at once.
//! - `POST /api/plugin-host/message`: `{target, type, payload}` delivers
//!   `plugin.message {id, from, type, payload}` to another plugin of this
//!   machine (its native backend and its screens); `from` is the caller's
//!   token. `404 not_installed`, `409 not_running`, payload at most 64 KiB.
//! - `POST /api/plugin-host/notify`: `{title, body?, level?}` shows a notice
//!   of the caller in the interface's bell and as a toast, like the screen's
//!   `notification.notify` with `scope: "local"`.
//!   With `actions: [{id, label}]` (1 to 3, `id` matching
//!   `^[a-z][a-z0-9_]{0,31}$`) and `expires_in_s?` (default 900) the notice is a
//!   confirmation: the bell shows the buttons, the first answer
//!   (`POST /api/ui/notifications/:id/answer`) wins and reaches this plugin as
//!   the native event `notification.answer {notice_id, action, by}`; with no
//!   answer in time it gets `action: "expired"`.
//! - `POST /api/plugin-host/event`: `{type, payload, notify?}` sends the event
//!   to the MCP sessions that opened this plugin (`notifications/message`,
//!   data `{plugin, type, payload}`) and answers `202`. With `notify` (the
//!   body of `notify` above) the operator is also notified, so the plugin
//!   decides per event whether a person hears of it; the answer then carries
//!   `{notice_id}`. A notify with `actions` also adds `notice: {id, actions,
//!   body}` to an object payload, so an MCP client can answer the same
//!   confirmation. Payload at most 64 KiB.
//! - `GET /api/plugin-host/tools`: the other plugins' MCP tools.
//! - `POST /api/plugin-host/tools/call`: `{name, arguments}` calls another
//!   plugin's MCP tool (`<code>.<tool>`) with this plugin as `caller_plugin`
//!   and answers `{content, is_error}`. Calling its own tools is `409`.
//! - `POST /api/plugin-host/sign`: `{statement}` is signed with the node key
//!   only when it is an external identity statement in which this node's
//!   `did:key` vouches for a key (see [`signable_statement`]). The node key
//!   also signs announces, control envelopes, grants and the pkarr record, so
//!   it never signs bytes it did not recognize.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::time::Duration;

use crate::gateway::GatewayState;

/// Header that carries the plugin's own secret from `host.configure`.
pub(crate) const HOST_API_TOKEN_HEADER: &str = "x-pom-plugin-host-token";
/// Path the routes hang under; `host.configure` hands it over as `base_url`.
pub(crate) const HOST_API_PREFIX: &str = "/api/plugin-host";
/// A peer call waits this long for the other machine's plugin.
const PEER_CALL_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest statement the node signs.
const MAX_STATEMENT: usize = 1024;
/// The external identity statements the node signs, by their fixed opening.
/// `{did}` is replaced by this node's `did:key`: the statement can only say
/// that this node vouches for something, never that another identity does.
/// Ghostly's WISP 300 binding statement, with WISP 311's `did` provider.
const IDENTITY_STATEMENTS: &[&str] =
    &["Ghostly identity proof v1: I control did:{did} and authorize the Ghostly key "];

/// The longest socket path used: `sockaddr_un.sun_path` holds 108 bytes,
/// NUL included, and some systems hold 104.
const MAX_SOCKET_PATH: usize = 100;

/// The socket this node serves `host_api` on, once bound.
static UNIX_SOCKET: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Where the `host_api` socket lives: `<project root>/.pom-host-api.sock`, or,
/// when that path is too long for a socket, a name in the temporary directory
/// derived from the project root (two nodes of one machine have distinct
/// roots, so distinct sockets).
pub(crate) fn socket_path_for(root: &std::path::Path) -> Option<std::path::PathBuf> {
    let beside = root.join(".pom-host-api.sock");
    if beside.as_os_str().len() <= MAX_SOCKET_PATH {
        return Some(beside);
    }
    use sha2::Digest;
    let digest = sha2::Sha256::digest(root.as_os_str().as_encoded_bytes());
    let short =
        std::env::temp_dir().join(format!("pom-host-api-{}.sock", &hex::encode(digest)[..16]));
    (short.as_os_str().len() <= MAX_SOCKET_PATH).then_some(short)
}

/// The bound socket, for `host.configure` (`host_api.socket_path`).
pub(crate) fn unix_socket() -> Option<&'static std::path::Path> {
    UNIX_SOCKET.get().map(std::path::PathBuf::as_path)
}

/// Serves [`routes`] on a Unix socket only the node's user may open (mode
/// 0600). The token check is the same as on loopback TCP. A socket left by a
/// previous run is replaced.
#[cfg(unix)]
pub(crate) fn spawn_unix_server(
    state: GatewayState,
    path: std::path::PathBuf,
) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::remove_file(&path);
    let listener = tokio::net::UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    let _ = UNIX_SOCKET.set(path.clone());
    let app = routes().with_state(state);
    tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(error) => {
                    tracing::warn!(%error, "host_api socket accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let service = hyper_util::service::TowerToHyperService::new(app.clone());
            tokio::spawn(async move {
                let io = hyper_util::rt::TokioIo::new(stream);
                let _ = hyper_util::server::conn::auto::Builder::new(
                    hyper_util::rt::TokioExecutor::new(),
                )
                .serve_connection(io, service)
                .await;
            });
        }
    });
    tracing::info!(socket = %path.display(), "host_api also served on a Unix socket");
    Ok(())
}

/// Every `host_api` route, served by the gateway on loopback and, on Unix, by
/// [`spawn_unix_server`] on the node's socket (the transport a plugin in its
/// own network namespace reaches the node by).
pub(crate) fn routes() -> axum::Router<GatewayState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/api/plugin-host/node", get(crate::plugin_host_api::node))
        .route("/api/plugin-host/peers", get(crate::plugin_host_api::peers))
        .route(
            "/api/plugin-host/plugins",
            get(crate::plugin_host_api::plugins),
        )
        .route(
            "/api/plugin-host/peer",
            post(crate::plugin_host_api::peer_call),
        )
        .route("/api/plugin-host/sign", post(crate::plugin_host_api::sign))
        .route(
            "/api/plugin-host/gpu/lease",
            post(crate::plugin_host_api::gpu_lease),
        )
        .route(
            "/api/plugin-host/message",
            post(crate::plugin_host_api::message),
        )
        .route(
            "/api/plugin-host/notify",
            post(crate::plugin_host_api::notify),
        )
        .route(
            "/api/plugin-host/event",
            post(crate::plugin_host_api::event),
        )
        .route(
            "/api/plugin-host/tools/call",
            post(crate::plugin_host_api::tools_call),
        )
        .route(
            "/api/plugin-host/tools",
            get(crate::plugin_host_api::tools_list),
        )
        .route(
            "/api/plugin-host/catalog/images",
            get(crate::plugin_host_api::catalog_images),
        )
        .route(
            "/api/plugin-host/catalog/refresh",
            post(crate::plugin_host_api::catalog_refresh),
        )
        .route(
            "/api/plugin-host/components",
            get(crate::plugin_host_api::components),
        )
        .route(
            "/api/plugin-host/image-deployments",
            get(crate::plugin_host_api::image_deployments),
        )
        .route(
            "/api/plugin-host/image-files",
            get(crate::plugin_host_api::image_files),
        )
        .route(
            "/api/plugin-host/image-deploy",
            post(crate::plugin_host_api::image_deploy),
        )
        .route(
            "/api/plugin-host/image-undeploy",
            post(crate::plugin_host_api::image_undeploy),
        )
        .route(
            "/api/plugin-host/image-job/begin",
            post(crate::plugin_host_api::image_job_begin),
        )
        .route(
            "/api/plugin-host/image-job/complete",
            post(crate::plugin_host_api::image_job_complete),
        )
        .route(
            "/api/plugin-host/component/:deploy_id/:component/:op",
            post(crate::plugin_host_api::component_call).layer(
                axum::extract::DefaultBodyLimit::max(crate::components::MAX_COMPONENT_BODY),
            ),
        )
}

fn refuse(status: StatusCode, error: &str) -> Response {
    (status, Json(json!({ "error": error }))).into_response()
}

/// The plugin the request speaks for, from its token.
fn caller_code(state: &GatewayState, headers: &HeaderMap) -> Result<String, Response> {
    let token = headers
        .get(HOST_API_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    state
        .plugins
        .code_for_host_api_token(token)
        .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "unknown plugin host token"))
}

/// `did:key` of an Ed25519 public key: multibase base58btc of the multicodec
/// prefix `0xed 0x01` and the key.
pub(crate) fn ed25519_did_key(public_key: &[u8; 32]) -> String {
    let mut bytes = Vec::with_capacity(34);
    bytes.extend_from_slice(&[0xed, 0x01]);
    bytes.extend_from_slice(public_key);
    format!("did:key:z{}", base58btc(&bytes))
}

fn base58btc(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let zeros = bytes.iter().take_while(|byte| **byte == 0).count();
    // Little-endian digits in base 58.
    let mut digits: Vec<u8> = Vec::with_capacity(bytes.len() * 2);
    for byte in &bytes[zeros..] {
        let mut carry = u32::from(*byte);
        for digit in &mut digits {
            carry += u32::from(*digit) << 8;
            *digit = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut encoded = String::with_capacity(zeros + digits.len());
    encoded.extend(std::iter::repeat('1').take(zeros));
    encoded.extend(
        digits
            .iter()
            .rev()
            .map(|digit| ALPHABET[*digit as usize] as char),
    );
    encoded
}

/// Whether the node signs `statement`: one line of printable ASCII, short, and
/// opening with one of [`IDENTITY_STATEMENTS`] for this node's own `did:key`.
/// None of the node's own signed messages is printable text that opens like
/// this, so a signature made here cannot stand for one of them.
pub(crate) fn signable_statement(statement: &str, did_key: &str) -> bool {
    statement.len() <= MAX_STATEMENT
        && statement.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
        && IDENTITY_STATEMENTS.iter().any(|opening| {
            let opening = opening.replace("{did}", did_key);
            statement.len() > opening.len() && statement.starts_with(&opening)
        })
}

fn node_public_key(state: &GatewayState) -> [u8; 32] {
    state.authority_signing_key.verifying_key().to_bytes()
}

/// `GET /api/plugin-host/node`.
pub(crate) async fn node(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    if let Err(response) = caller_code(&state, &headers) {
        return response;
    }
    let public_key = node_public_key(&state);
    let document = state.admin_trust.document();
    Json(json!({
        "node_id": state.network.node_id,
        "hostname": state.network.hostname(),
        "public_key": hex::encode(public_key),
        "did_key": ed25519_did_key(&public_key),
        "role": crate::plugin_services::local_role(&state).await,
        "principal_node_id": document.principal().node_id,
    }))
    .into_response()
}

/// `GET /api/plugin-host/catalog/images`: the image model files of this
/// node's whole-model folders. Read fresh on every call (headers are cached by
/// path, size and mtime), so a file a plugin just downloaded is in the answer.
pub(crate) async fn catalog_images(
    State(state): State<GatewayState>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = caller_code(&state, &headers) {
        return response;
    }
    let dirs = state.model_dirs().await;
    let files = tokio::task::spawn_blocking(move || {
        crate::image_catalog::discover_image_files(&crate::catalog::image_roots(&dirs))
    })
    .await
    .unwrap_or_default();
    Json(json!({ "image_files": files, "metadata_complete": true })).into_response()
}

/// `POST /api/plugin-host/catalog/refresh`: rescan the catalog now (after a
/// plugin wrote a model file), so the screens and the deploy survey see it
/// without waiting for the cache to turn stale.
pub(crate) async fn catalog_refresh(
    State(state): State<GatewayState>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = caller_code(&state, &headers) {
        return response;
    }
    crate::webui::invalidate_catalog(state.database.clone()).await;
    Json(json!({ "ok": true })).into_response()
}

/// The plugin's call, when this node may deploy: a plugin acts with the
/// node's own authority, so only a principal or admin node deploys.
async fn admin_caller(state: &GatewayState, headers: &HeaderMap) -> Result<String, Response> {
    let code = caller_code(state, headers)?;
    match crate::plugin_services::local_role(state).await {
        "principal" | "admin" => Ok(code),
        _ => Err((
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "only an admin node deploys" })),
        )
            .into_response()),
    }
}

/// `GET /api/plugin-host/image-deployments`: what the deploy screen lists.
pub(crate) async fn image_deployments(
    State(state): State<GatewayState>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = admin_caller(&state, &headers).await {
        return response;
    }
    Json(crate::components::image_deployments_view(&state).await).into_response()
}

/// `GET /api/plugin-host/image-files`: the network's image files per machine.
pub(crate) async fn image_files(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin_caller(&state, &headers).await {
        return response;
    }
    Json(crate::components::image_files_view(&state).await).into_response()
}

/// `POST /api/plugin-host/image-deploy`: the deploy screen's deploy.
pub(crate) async fn image_deploy(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(request): Json<crate::image_plan::DeployBody>,
) -> Response {
    if let Err(response) = admin_caller(&state, &headers).await {
        return response;
    }
    crate::components::deploy_response(&state, request).await
}

/// `POST /api/plugin-host/image-undeploy`: the deploy screen's undeploy.
pub(crate) async fn image_undeploy(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(request): Json<crate::components::ReleaseRequest>,
) -> Response {
    if let Err(response) = admin_caller(&state, &headers).await {
        return response;
    }
    Json(crate::components::undeploy_view(&state, &request.deploy_id).await).into_response()
}

/// `GET /api/plugin-host/components`: the image model components served on
/// the network now.
pub(crate) async fn components(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    if let Err(response) = caller_code(&state, &headers) {
        return response;
    }
    let components = crate::components::network_components(&state).await;
    Json(json!({ "components": components })).into_response()
}

/// `POST /api/plugin-host/component/:deploy_id/:component/:op`: run an op of
/// a network component on the machine that serves it; the body is opaque.
pub(crate) async fn component_call(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    axum::extract::Path((deploy_id, component, op)): axum::extract::Path<(String, String, String)>,
    body: axum::body::Bytes,
) -> Response {
    if let Err(response) = caller_code(&state, &headers) {
        return response;
    }
    let job = headers
        .get("x-pom-job")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let network = crate::components::components_for_call(&state, &deploy_id, &component).await;
    let forward = crate::components::live_forward(state.clone());
    let bytes_in = body.len() as u64;
    let started = std::time::Instant::now();
    // The RTT the Flow map shows, measured from this node; this node is 0.
    let measured = state.network.rtts.fresh_snapshot();
    let local = state.network.node_id.clone();
    let rtt_ms = move |node_id: &str| {
        if node_id == local {
            return Some(0.0);
        }
        measured
            .iter()
            .find(|m| m.target_node_id == node_id)
            .map(|m| m.rtt_ms)
    };
    let (status, bytes, target) = crate::components::call_component(
        &network,
        &deploy_id,
        &component,
        &op,
        body.to_vec(),
        job.clone(),
        &forward,
        &rtt_ms,
    )
    .await;
    // The generation's telemetry: which machine ran what, for how long.
    if let (Some(job), Some(target)) = (job, target) {
        crate::components::image_jobs().record(
            &job,
            crate::components::JobCall {
                component: target.component,
                deploy_id: target.deploy_id,
                name: target.name,
                node_id: target.node_id,
                hostname: target.hostname,
                ms: started.elapsed().as_millis() as u64,
                bytes_in,
                bytes_out: bytes.len() as u64,
            },
        );
    }
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
        [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
        bytes,
    )
        .into_response()
}

#[derive(serde::Deserialize)]
pub(crate) struct ImageJobBegin {
    job_id: String,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    details: Value,
}

/// `POST /api/plugin-host/image-job/begin`: a ComfyUI generation that uses
/// network components starts. The image budget is checked first: a refusal is
/// 429 and recorded like a refused `/v1` request; otherwise one audit record
/// opens for the whole generation.
pub(crate) async fn image_job_begin(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(request): Json<ImageJobBegin>,
) -> Response {
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    if request.job_id.is_empty() || request.job_id.len() > 128 {
        return refuse(StatusCode::BAD_REQUEST, "invalid job id");
    }
    crate::components::spawn_job_sweeper(state.clone());
    let jobs = crate::components::image_jobs();
    let caller = crate::components::image_caller(&state, &code);
    let mut details = if request.details.is_object() {
        request.details.clone()
    } else {
        json!({})
    };
    details["kind"] = json!("image");
    if details.get("images").and_then(Value::as_u64).is_none() {
        details["images"] = json!(1);
    }
    let denial = if jobs.is_open(&request.job_id) {
        None
    } else {
        let tokens = (request.prompt.len() / 4) as u32;
        crate::quota::admit(&state, &caller, &request.prompt, tokens, &details).await
    };
    let images = details["images"].as_u64().unwrap_or(1);
    match jobs.begin(&request.job_id, denial, std::time::Instant::now(), images) {
        Ok(audit_id) => {
            state.audit.begin(crate::reqlog::AuditRequest {
                id: audit_id.clone(),
                received_at: chrono::Utc::now().to_rfc3339(),
                route: "/imagestudio/image".into(),
                model: request.model,
                caller,
                entry_node_id: state.network.node_id.clone(),
                prompt: request.prompt,
                request_details: details,
            });
            Json(json!({ "ok": true })).into_response()
        }
        Err(denial) => {
            crate::gateway::record_rejected(
                &state,
                "/imagestudio/image",
                caller,
                request.model,
                request.prompt,
                details,
                denial.message.clone(),
            );
            denial.decorate(
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({ "error": denial.message, "retry_after_secs": denial.retry_after_secs })),
                )
                    .into_response(),
            )
        }
    }
}

#[derive(serde::Deserialize)]
pub(crate) struct ImageJobComplete {
    job_id: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    images: u64,
    width: Option<u64>,
    height: Option<u64>,
    steps: Option<u64>,
}

/// `POST /api/plugin-host/image-job/complete`: the generation ended.
pub(crate) async fn image_job_complete(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(request): Json<ImageJobComplete>,
) -> Response {
    if let Err(response) = caller_code(&state, &headers) {
        return response;
    }
    let Some(job) = crate::components::image_jobs().take(&request.job_id) else {
        return refuse(StatusCode::NOT_FOUND, "unknown generation");
    };
    let status = match request.status.as_str() {
        "ok" => crate::reqlog::AuditStatus::Ok,
        "interrupted" => crate::reqlog::AuditStatus::Incomplete,
        _ => crate::reqlog::AuditStatus::Error,
    };
    crate::components::complete_image_job(
        &state,
        job,
        status,
        request.error,
        request.images,
        request.width,
        request.height,
        request.steps,
    );
    Json(json!({ "ok": true })).into_response()
}

/// `GET /api/plugin-host/peers`.
pub(crate) async fn peers(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    if let Err(response) = caller_code(&state, &headers) {
        return response;
    }
    let principal = state.admin_trust.document().principal().node_id;
    let peers: Vec<Value> = state
        .network
        .alive_peers()
        .await
        .into_iter()
        .filter(|peer| peer.node_id != state.network.node_id)
        .map(|peer| {
            json!({
                "node_id": peer.node_id,
                "hostname": peer.hostname,
                "principal": peer.node_id == principal,
                "visitor": crate::gateway::peer_is_visitor(&state, &peer),
            })
        })
        .collect();
    Json(json!({ "peers": peers })).into_response()
}

/// `GET /api/plugin-host/plugins`: the plugins installed on this machine,
/// the caller included, so a plugin can offer what depends on another one.
pub(crate) async fn plugins(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    if let Err(response) = caller_code(&state, &headers) {
        return response;
    }
    Json(json!({ "plugins": state.plugins.installed_summaries().await })).into_response()
}

/// `POST /api/plugin-host/peer`.
pub(crate) async fn peer_call(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    let (Some(node_id), Some(op)) = (body["node_id"].as_str(), body["op"].as_str()) else {
        return refuse(StatusCode::BAD_REQUEST, "node_id and op are required");
    };
    if !crate::plugin_services::valid_peer_op(op) {
        return refuse(StatusCode::BAD_REQUEST, "invalid operation");
    }
    let params = body.get("params").cloned().unwrap_or(Value::Null);
    if serde_json::to_vec(&params).map_or(true, |bytes| {
        bytes.len() > crate::plugin_services::MAX_PEER_BODY
    }) {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "params too large");
    }
    let reply = if node_id == state.network.node_id && crate::metering::is_node_op(&code, op) {
        // The ledger asking its own node (`crate::metering::node_op`).
        let role = crate::plugin_services::local_role(&state).await;
        let mut params = params.clone();
        if let Some(object) = params.as_object_mut() {
            object.insert("local".into(), serde_json::Value::Bool(true));
        } else {
            params = json!({ "local": true });
        }
        Some(
            match crate::metering::node_op(&state, role, op, &params).await {
                Ok(reply) => reply,
                Err(error) => json!({ "error": error }),
            },
        )
    } else if node_id == state.network.node_id {
        let caller = json!({
            "node_id": state.network.node_id,
            "head": false,
            "local": true,
            "role": crate::plugin_services::local_role(&state).await,
        });
        state
            .plugins
            .query_audit(
                &code,
                &format!("peer.{op}"),
                json!({ "params": params, "caller": caller }),
            )
            .await
    } else {
        let Some(peer) = state
            .network
            .alive_peers()
            .await
            .into_iter()
            .find(|peer| peer.node_id == node_id)
        else {
            return refuse(StatusCode::NOT_FOUND, "the node is not a live peer");
        };
        let path = format!("/api/internal/plugins/{code}/peer/{op}");
        match state
            .control_post_json_routed(&peer, &path, &params, PEER_CALL_TIMEOUT)
            .await
        {
            Ok(response) if response.status().is_success() => response.json().await.ok(),
            _ => None,
        }
    };
    match reply {
        Some(reply) => Json(json!({ "reply": reply })).into_response(),
        None => refuse(
            StatusCode::BAD_GATEWAY,
            "plugin unavailable or the operation was refused",
        ),
    }
}

fn message_refusal(error: crate::plugins::PluginMessageError) -> Response {
    use crate::plugins::PluginMessageError;
    match error {
        PluginMessageError::Invalid => refuse(StatusCode::BAD_REQUEST, "invalid"),
        PluginMessageError::TooLarge => refuse(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large"),
        PluginMessageError::NotInstalled => refuse(StatusCode::NOT_FOUND, "not_installed"),
        PluginMessageError::NotRunning => refuse(StatusCode::CONFLICT, "not_running"),
    }
}

/// `POST /api/plugin-host/message`.
pub(crate) async fn message(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    let (Some(target), Some(message_type)) = (body["target"].as_str(), body["type"].as_str())
    else {
        return refuse(StatusCode::BAD_REQUEST, "target and type are required");
    };
    let payload = body.get("payload").cloned().unwrap_or(Value::Null);
    crate::trace::record(
        &format!("plugin:{code}"),
        "plugin.message",
        "",
        &format!("{message_type} -> {target}"),
        json!({ "target": target, "type": message_type, "payload": payload }),
    );
    match state
        .plugins
        .send_plugin_message(&code, target, message_type, payload)
        .await
    {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(error) => message_refusal(error),
    }
}

/// Raises the notice described by a `notify` body (`{title, body?, level?,
/// actions?, expires_in_s?}`) as `code`; answers its id.
fn raise_notice(state: &GatewayState, code: &str, body: &Value) -> Result<String, Response> {
    let Some(title) = body["title"].as_str() else {
        return Err(refuse(StatusCode::BAD_REQUEST, "title is required"));
    };
    let level = body["level"].as_str().unwrap_or("info");
    let actions: Vec<crate::plugins::NoticeAction> = match body.get("actions") {
        None | Some(Value::Null) => Vec::new(),
        Some(value) => match serde_json::from_value(value.clone()) {
            Ok(actions) => actions,
            Err(_) => return Err(refuse(StatusCode::BAD_REQUEST, "invalid actions")),
        },
    };
    if body.get("actions").is_some_and(|value| !value.is_null()) && actions.is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "invalid actions"));
    }
    let expires_in_s = match body.get("expires_in_s") {
        None | Some(Value::Null) => crate::plugins::DEFAULT_CONFIRM_EXPIRY_S,
        Some(value) => match value.as_u64() {
            Some(seconds) => seconds,
            None => return Err(refuse(StatusCode::BAD_REQUEST, "invalid expires_in_s")),
        },
    };
    state
        .plugins
        .plugin_confirm(
            code,
            title,
            body["body"].as_str(),
            level,
            &actions,
            expires_in_s,
        )
        .map_err(message_refusal)
}

/// `POST /api/plugin-host/notify`.
pub(crate) async fn notify(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    match raise_notice(&state, &code, &body) {
        Ok(id) => Json(json!({ "id": id })).into_response(),
        Err(response) => response,
    }
}

/// An object payload with `notice: {id, actions, body}` added when the
/// event's notice is a confirmation (it has `actions`); any other payload as is.
fn with_notice(mut payload: Value, id: &str, notify: &Value) -> Value {
    if let (Some(actions), Value::Object(fields)) = (
        notify.get("actions").filter(|actions| actions.is_array()),
        &mut payload,
    ) {
        fields.insert(
            "notice".into(),
            json!({ "id": id, "actions": actions, "body": notify.get("body") }),
        );
    }
    payload
}

/// `POST /api/plugin-host/event`.
pub(crate) async fn event(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    let Some(kind) = body["type"].as_str().filter(|kind| {
        !kind.is_empty()
            && kind.len() <= 64
            && kind
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    }) else {
        return refuse(StatusCode::BAD_REQUEST, "type is required");
    };
    let payload = body.get("payload").cloned().unwrap_or(Value::Null);
    if serde_json::to_vec(&payload).map_or(true, |bytes| {
        bytes.len() > crate::plugins::MAX_PLUGIN_MESSAGE_BYTES
    }) {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "payload_too_large");
    }
    // The notice is checked before anything is sent: a bad one refuses the event.
    let notice_id = match body.get("notify") {
        None | Some(Value::Null) => None,
        Some(notify) => match raise_notice(&state, &code, notify) {
            Ok(id) => Some(id),
            Err(response) => return response,
        },
    };
    // A confirmation (a notice with buttons) travels with the event, so an MCP
    // client such as the Chat can offer the same buttons and answer the
    // notice (`POST /api/ui/notifications/:id/answer`) where the person is.
    let payload = match notice_id.as_ref() {
        Some(id) => with_notice(payload, id, &body["notify"]),
        None => payload,
    };
    let reached = state.mcp.publish(&code, kind, payload.clone());
    crate::trace::record(
        &format!("plugin:{code}"),
        "plugin.event",
        "",
        &format!("{kind} -> {} Chat session(s)", reached.len()),
        json!({ "type": kind, "payload": payload, "mcp_sessions": reached }),
    );
    let answer = match notice_id {
        Some(id) => json!({ "notice_id": id }),
        None => json!({}),
    };
    (StatusCode::ACCEPTED, Json(answer)).into_response()
}

/// `GET /api/plugin-host/tools`: the other active plugins' MCP tools, so a
/// plugin offers them as targets (`{groups: [{code, summary, tools: [{name,
/// description, input_schema, destructive}]}]}`); the caller's own are left out.
pub(crate) async fn tools_list(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    let groups: Vec<Value> = crate::plugin_tools::all_groups(&state)
        .await
        .into_iter()
        .filter(|group| group.code != code)
        .map(|group| json!({"code": group.code, "summary": group.summary, "tools": group.tools}))
        .collect();
    Json(json!({ "groups": groups })).into_response()
}

/// `POST /api/plugin-host/tools/call`.
pub(crate) async fn tools_call(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    use crate::plugin_tools::{Caller, ToolError};
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    let Some(name) = body["name"].as_str() else {
        return refuse(StatusCode::BAD_REQUEST, "name is required");
    };
    if name.split_once('.').map(|(target, _)| target) == Some(code.as_str()) {
        return refuse(
            StatusCode::CONFLICT,
            "a plugin calls its own tools directly, not through the node",
        );
    }
    let arguments = body
        .get("arguments")
        .cloned()
        .filter(|value| !value.is_null())
        .unwrap_or_else(|| json!({}));
    let profile = state.auth.read().await.profile.to_string();
    let caller = Caller {
        profile,
        plugin: Some(code),
    };
    match crate::plugin_tools::call(&state, name, arguments, caller).await {
        Ok(output) => {
            Json(json!({ "content": output.content, "is_error": output.is_error })).into_response()
        }
        Err(ToolError::NotFound) => refuse(StatusCode::NOT_FOUND, "no such tool"),
        Err(ToolError::NotRunning) => refuse(StatusCode::CONFLICT, "not_running"),
        Err(ToolError::Timeout) => refuse(StatusCode::GATEWAY_TIMEOUT, "the tool timed out"),
        Err(ToolError::Failed(error)) => refuse(StatusCode::BAD_GATEWAY, &error),
    }
}

/// `POST /api/plugin-host/sign`.
pub(crate) async fn sign(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    use ed25519_dalek::Signer;
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    let public_key = node_public_key(&state);
    let did_key = ed25519_did_key(&public_key);
    let Some(statement) = body["statement"].as_str() else {
        return refuse(StatusCode::BAD_REQUEST, "statement is required");
    };
    if !signable_statement(statement, &did_key) {
        return refuse(
            StatusCode::FORBIDDEN,
            "the node signs only an identity statement for its own did:key",
        );
    }
    let signature = state.authority_signing_key.sign(statement.as_bytes());
    tracing::info!(plugin_code = %code, "node key signed an identity statement for a plugin");
    Json(json!({
        "signature": hex::encode(signature.to_bytes()),
        "public_key": hex::encode(public_key),
        "did_key": did_key,
    }))
    .into_response()
}

/// `POST /api/plugin-host/gpu/lease`.
pub(crate) async fn gpu_lease(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let code = match caller_code(&state, &headers) {
        Ok(code) => code,
        Err(response) => return response,
    };
    let ids: Vec<String> = body["gpu_ids"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let listed = body["gpu_ids"].as_array().map_or(0, Vec::len);
    if ids.is_empty()
        || listed != ids.len()
        || ids.len() > 16
        || ids.iter().any(|id| id.is_empty() || id.len() > 128)
    {
        return refuse(
            StatusCode::BAD_REQUEST,
            "gpu_ids needs 1 to 16 card ids of 1 to 128 bytes",
        );
    }
    let Some(active) = body["active"].as_bool() else {
        return refuse(StatusCode::BAD_REQUEST, "active must be a boolean");
    };
    crate::gpu_arbiter::set_lease(&code, ids, active, std::time::Instant::now());
    Json(json!({"ok": true})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A node whose plugin manager knows `ghostly`, and that plugin's token.
    async fn state_with_plugin() -> (GatewayState, String) {
        let mut state = crate::gateway::testkit::state_with("node", vec![]).await;
        let service = Arc::new(crate::plugins::tests_support::MockLicenseService::new());
        state.plugins = crate::plugins::PluginManager::test_manager(&["ghostly"], service);
        let token = state.plugins.host_api_token_for_test("ghostly");
        (state, token)
    }

    fn headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(HOST_API_TOKEN_HEADER, token.parse().unwrap());
        headers
    }

    #[tokio::test]
    async fn every_route_needs_the_plugin_token() {
        let (state, token) = state_with_plugin().await;
        assert_eq!(
            state.plugins.code_for_host_api_token(&token).as_deref(),
            Some("ghostly")
        );
        assert!(state.plugins.code_for_host_api_token("").is_none());
        for headers in [HeaderMap::new(), headers("not-the-token")] {
            let response = node(State(state.clone()), headers.clone()).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            let response = sign(
                State(state.clone()),
                headers,
                Json(json!({"statement": "x"})),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        for headers in [HeaderMap::new(), headers("not-the-token")] {
            let response = catalog_images(State(state.clone()), headers.clone()).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            let response = catalog_refresh(State(state.clone()), headers.clone()).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            let response = components(State(state.clone()), headers.clone()).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            let response = image_job_complete(
                State(state.clone()),
                headers.clone(),
                Json(serde_json::from_value(json!({"job_id": "p"})).unwrap()),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            let response = component_call(
                State(state.clone()),
                headers,
                axum::extract::Path(("img-1".to_owned(), "vae".to_owned(), "decode".to_owned())),
                axum::body::Bytes::new(),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
        let response = node(State(state.clone()), headers(&token)).await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn lease_route_needs_the_plugin_token() {
        let (state, _) = state_with_plugin().await;
        for h in [HeaderMap::new(), headers("not-the-token")] {
            let response = gpu_lease(
                State(state.clone()),
                h,
                Json(json!({"gpu_ids": ["GPU-x"], "active": true})),
            )
            .await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn lease_route_records_cards() {
        let (state, token) = state_with_plugin().await;
        let call = |body: Value| gpu_lease(State(state.clone()), headers(&token), Json(body));
        let ok = call(json!({"gpu_ids": ["GPU-route"], "active": true})).await;
        assert_eq!(ok.status(), StatusCode::OK);
        assert_eq!(crate::gateway::testkit::body_of(ok).await["ok"], true);
        assert!(crate::gpu_arbiter::leased_cards(std::time::Instant::now()).contains("GPU-route"));
        let off = call(json!({"gpu_ids": ["GPU-route"], "active": false})).await;
        assert_eq!(off.status(), StatusCode::OK);
        assert!(!crate::gpu_arbiter::leased_cards(std::time::Instant::now()).contains("GPU-route"));
        for bad in [
            json!({"gpu_ids": ["GPU-route"]}),
            json!({"gpu_ids": ["GPU-route"], "active": "yes"}),
            json!({"gpu_ids": [""], "active": true}),
            json!({"gpu_ids": ["x".repeat(129)], "active": true}),
        ] {
            assert_eq!(call(bad).await.status(), StatusCode::BAD_REQUEST);
        }
        let empty = call(json!({"gpu_ids": [], "active": true})).await;
        assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
        let many: Vec<String> = (0..17).map(|i| format!("GPU-{i}")).collect();
        let over = call(json!({"gpu_ids": many, "active": true})).await;
        assert_eq!(over.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn plugins_lists_installed_plugins_to_a_plugin_only() {
        let (state, token) = state_with_plugin().await;
        let response = plugins(State(state.clone()), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let response = plugins(State(state.clone()), headers(&token)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = crate::gateway::testkit::body_of(response).await;
        assert!(body["plugins"].is_array());
        for entry in body["plugins"].as_array().unwrap() {
            let keys: Vec<&String> = entry.as_object().unwrap().keys().collect();
            assert_eq!(keys, ["code", "lifecycle", "running", "version"]);
        }
    }

    #[test]
    fn the_socket_sits_beside_the_node_unless_the_path_is_too_long() {
        let short = std::path::Path::new("/data");
        assert_eq!(
            socket_path_for(short).unwrap(),
            std::path::Path::new("/data/.pom-host-api.sock")
        );
        let long_a = std::path::PathBuf::from(format!("/{}", "a".repeat(120)));
        let long_b = std::path::PathBuf::from(format!("/{}", "b".repeat(120)));
        let a = socket_path_for(&long_a).unwrap();
        assert!(a.starts_with(std::env::temp_dir()), "{}", a.display());
        assert!(a.as_os_str().len() <= MAX_SOCKET_PATH);
        assert_eq!(
            socket_path_for(&long_a),
            Some(a.clone()),
            "stable across restarts"
        );
        assert_ne!(socket_path_for(&long_b), Some(a), "two nodes, two sockets");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_unix_socket_serves_the_same_routes_with_the_same_token() {
        use std::os::unix::fs::PermissionsExt;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (state, token) = state_with_plugin().await;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("h.sock");
        std::fs::write(&path, b"stale").unwrap();
        spawn_unix_server(state, path.clone()).expect("bind over a stale file");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "only the node's user opens it");

        let call = |token: Option<String>| {
            let path = path.clone();
            async move {
                let mut stream = tokio::net::UnixStream::connect(&path).await.unwrap();
                let header = token
                    .map(|token| format!("{HOST_API_TOKEN_HEADER}: {token}\r\n"))
                    .unwrap_or_default();
                let request = format!(
                    "GET /api/plugin-host/plugins HTTP/1.1\r\nhost: localhost\r\n{header}connection: close\r\n\r\n"
                );
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut response = String::new();
                stream.read_to_string(&mut response).await.unwrap();
                response
            }
        };
        let refused = call(None).await;
        assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");
        let answered = call(Some(token)).await;
        assert!(answered.starts_with("HTTP/1.1 200"), "{answered}");
        assert!(answered.contains("\"plugins\""), "{answered}");
    }

    #[tokio::test]
    async fn a_message_speaks_as_the_token_and_refuses_what_cannot_arrive() {
        let (state, token) = state_with_plugin().await;
        let send =
            |headers: HeaderMap, body: Value| message(State(state.clone()), headers, Json(body));
        let response = send(
            HeaderMap::new(),
            json!({"target": "ghostly", "type": "ping"}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        for body in [
            json!({"type": "ping"}),
            json!({"target": "ghostly"}),
            json!({"target": "Not A Code", "type": "ping"}),
            json!({"target": "ghostly", "type": "-bad"}),
            json!({"target": "ghostly", "type": "has space"}),
        ] {
            let response = send(headers(&token), body.clone()).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
        }
        let big = "x".repeat(crate::plugins::MAX_PLUGIN_MESSAGE_BYTES + 1);
        let response = send(
            headers(&token),
            json!({"target": "ghostly", "type": "ping", "payload": big}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let response = send(headers(&token), json!({"target": "nobody", "type": "ping"})).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["error"], "not_installed");
        // Known to this node but not installed and running.
        let response = send(
            headers(&token),
            json!({"target": "ghostly", "type": "ping"}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_notice_from_the_plugin_process_reaches_the_interface_as_itself() {
        let (state, token) = state_with_plugin().await;
        let response = notify(
            State(state.clone()),
            HeaderMap::new(),
            Json(json!({"title": "x"})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        for body in [
            json!({}),
            json!({"title": "  "}),
            json!({"title": "x", "level": "loud"}),
        ] {
            let response = notify(State(state.clone()), headers(&token), Json(body.clone())).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
        }
        let (before, _) = state.plugins.events_after(None);
        let response = notify(
            State(state.clone()),
            headers(&token),
            Json(json!({"title": "Index ready", "body": "42 files", "level": "success", "plugin_code": "forged"})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let (_, events) = state.plugins.events_after(Some(before));
        let [(_, event)] = events.as_slice() else {
            panic!("one event: {events:?}")
        };
        assert_eq!(event["type"], "plugin.notice");
        assert_eq!(event["target"], "ghostly");
        assert_eq!(
            event["payload"]["plugin_code"], "ghostly",
            "the token names the sender"
        );
        assert_eq!(event["payload"]["title"], "Index ready");
        assert_eq!(event["payload"]["body"], "42 files");
        assert_eq!(event["payload"]["level"], "success");
    }

    /// A node running the plugins `chat` (with tools, on the fake host) and
    /// `idle` (installed nowhere), and the token of each.
    struct HostFixture {
        state: GatewayState,
        chat: Arc<crate::plugins::PluginRuntime>,
        chat_token: String,
        idle_token: String,
        log: std::path::PathBuf,
        _directory: tempfile::TempDir,
        _environment: crate::plugins::tests::RestoreEnvironment,
    }

    async fn host_fixture() -> HostFixture {
        let directory = tempfile::tempdir().expect("tempdir");
        let (manager, chat, environment) =
            crate::plugins::tests::plugin_tools_manager(&directory).await;
        crate::plugins::tests::plugin_tools_install(&chat).await;
        let mut state = crate::gateway::testkit::state_with("n1", vec![]).await;
        state.plugins = manager;
        HostFixture {
            chat_token: state.plugins.host_api_token_for_test("chat"),
            idle_token: state.plugins.host_api_token_for_test("idle"),
            state,
            chat,
            log: directory.path().join("host.log"),
            _directory: directory,
            _environment: environment,
        }
    }

    impl HostFixture {
        /// The `notification.answer` events the plugin's native backend got.
        fn answers(&self) -> Vec<Value> {
            std::fs::read_to_string(&self.log)
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.strip_prefix("query "))
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .filter(|query| query["operation"] == "host.event")
                .map(|query| query["event"].clone())
                .filter(|event| event["type"] == "notification.answer")
                .map(|event| event["payload"].clone())
                .collect()
        }
    }

    const MCP_KEY: &str = "pom-host-api-test-key";

    /// Records the `notifications/message` data an MCP client got.
    #[derive(Clone, Default)]
    struct Messages(Arc<std::sync::Mutex<Vec<Value>>>);

    impl rmcp::ClientHandler for Messages {
        fn get_info(&self) -> rmcp::model::ClientConfig {
            rmcp::model::ClientConfig::default()
        }

        #[allow(deprecated)]
        async fn on_logging_message(
            &self,
            params: rmcp::model::LoggingMessageNotificationParam,
            _context: rmcp::service::NotificationContext<rmcp::RoleClient>,
        ) {
            self.0.lock().unwrap().push(params.data);
        }
    }

    async fn serve_mcp(state: &GatewayState) -> String {
        let api_key = crate::config::ApiKey {
            id: "host-api-mcp".into(),
            key_hash: crate::auth::api_key_hash(MCP_KEY),
            key_hint: String::new(),
            label: "mcp".into(),
            node_id: "n1".into(),
            origin_node_id: "n1".into(),
            active: true,
            created_at: String::new(),
            user_id: String::new(),
            plugin_tools: true,
            engine_scopes: Vec::new(),
        };
        state.database.insert_api_key(&api_key).unwrap();
        state.auth.write().await.api_keys.push(api_key);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = crate::mcp::routes().with_state(state.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    async fn mcp_client(
        base: &str,
        query: &str,
    ) -> (
        rmcp::service::RunningService<rmcp::RoleClient, Messages>,
        Messages,
    ) {
        use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
        use rmcp::ServiceExt;
        let messages = Messages::default();
        let transport = rmcp::transport::StreamableHttpClientTransport::from_config(
            StreamableHttpClientTransportConfig::with_uri(format!("{base}/mcp{query}"))
                .auth_header(MCP_KEY),
        );
        let client = messages.clone().serve(transport).await.expect("connect");
        // A tools/list round trip: the session is fully set up before events.
        client.list_tools(None).await.expect("tools/list");
        (client, messages)
    }

    #[tokio::test]
    async fn an_event_reaches_sessions_that_opened_the_plugin_only() {
        let _serial = crate::plugins::tests::REAL_HOST.lock().await;
        let fixture = host_fixture().await;
        let base = serve_mcp(&fixture.state).await;
        let (_opened, opened_messages) = mcp_client(&base, "?plugins=chat").await;
        let (_other, other_messages) = mcp_client(&base, "").await;
        let response = event(
            State(fixture.state.clone()),
            headers(&fixture.chat_token),
            Json(json!({"type": "message.received", "payload": {"from": "ana"}})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let expected =
            json!({"plugin": "chat", "type": "message.received", "payload": {"from": "ana"}});
        tokio::time::timeout(Duration::from_secs(10), async {
            while opened_messages.0.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the event reached the session");
        assert_eq!(*opened_messages.0.lock().unwrap(), vec![expected]);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(other_messages.0.lock().unwrap().is_empty());
        crate::plugins::tests::plugin_tools_uninstall(&fixture.chat).await;
    }

    #[tokio::test]
    async fn an_event_over_64_kib_is_413() {
        let (state, token) = state_with_plugin().await;
        let big = "x".repeat(crate::plugins::MAX_PLUGIN_MESSAGE_BYTES + 1);
        let response = event(
            State(state.clone()),
            headers(&token),
            Json(json!({"type": "big", "payload": big})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        let response = event(State(state), HeaderMap::new(), Json(json!({"type": "x"}))).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn an_event_with_notify_also_reaches_the_notification_center() {
        let (state, token) = state_with_plugin().await;
        let (before, _) = state.plugins.events_after(None);
        let response = event(
            State(state.clone()),
            headers(&token),
            Json(json!({"type": "message.received", "payload": {},
                        "notify": {"title": "New message", "body": "from ana", "level": "info"}})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let body = crate::gateway::testkit::body_of(response).await;
        let notice_id = body["notice_id"].as_str().expect("notice id").to_owned();
        let (_, events) = state.plugins.events_after(Some(before));
        let [(_, notice)] = events.as_slice() else {
            panic!("one event: {events:?}")
        };
        assert_eq!(notice["type"], "plugin.notice");
        assert_eq!(notice["payload"]["message_id"], notice_id);
        assert_eq!(notice["payload"]["plugin_code"], "ghostly");
        assert_eq!(notice["payload"]["title"], "New message");
    }

    #[tokio::test]
    async fn an_event_without_notify_does_not() {
        let (state, token) = state_with_plugin().await;
        let (before, _) = state.plugins.events_after(None);
        let response = event(
            State(state.clone()),
            headers(&token),
            Json(json!({"type": "message.received", "payload": {}})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let (_, events) = state.plugins.events_after(Some(before));
        assert!(events.is_empty(), "{events:?}");
        // A bad notice refuses the whole event.
        let response = event(
            State(state.clone()),
            headers(&token),
            Json(json!({"type": "x", "notify": {"title": "t", "actions": [{"id": "Bad", "label": "x"}]}})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_plugin_calls_another_plugins_tool() {
        let _serial = crate::plugins::tests::REAL_HOST.lock().await;
        let fixture = host_fixture().await;
        let response = tools_call(
            State(fixture.state.clone()),
            headers(&fixture.idle_token),
            Json(json!({"name": "chat.send_message", "arguments": {"to": "ana"}})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["is_error"], false);
        let echoed: Value =
            serde_json::from_str(body["content"][0]["text"].as_str().expect("text")).unwrap();
        assert_eq!(echoed["operation"], "rpc.tools.call");
        assert_eq!(echoed["caller_plugin"], "idle");
        assert_eq!(echoed["params"]["arguments"], json!({"to": "ana"}));
        let missing = tools_call(
            State(fixture.state.clone()),
            headers(&fixture.idle_token),
            Json(json!({"name": "chat.nope"})),
        )
        .await;
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);
        crate::plugins::tests::plugin_tools_uninstall(&fixture.chat).await;
    }

    #[tokio::test]
    async fn a_plugin_cannot_call_its_own_tools_through_host_api() {
        let _serial = crate::plugins::tests::REAL_HOST.lock().await;
        let fixture = host_fixture().await;
        let response = tools_call(
            State(fixture.state.clone()),
            headers(&fixture.chat_token),
            Json(json!({"name": "chat.send_message", "arguments": {}})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        crate::plugins::tests::plugin_tools_uninstall(&fixture.chat).await;
    }

    /// What the panel's own `fetch` carries in local mode.
    fn panel_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("sec-fetch-site", "same-origin".parse().unwrap());
        headers.insert("host", "127.0.0.1:8080".parse().unwrap());
        headers.insert("origin", "http://127.0.0.1:8080".parse().unwrap());
        headers
    }

    async fn answer(state: &GatewayState, id: &str, action: &str) -> StatusCode {
        answer_as(
            state,
            Some(crate::user_session::SessionPrincipal::Operator),
            panel_headers(),
            id,
            action,
        )
        .await
    }

    async fn answer_as(
        state: &GatewayState,
        principal: Option<crate::user_session::SessionPrincipal>,
        headers: HeaderMap,
        id: &str,
        action: &str,
    ) -> StatusCode {
        crate::plugins::answer_plugin_notice(
            principal.map(axum::Extension),
            headers,
            State(state.clone()),
            axum::extract::Path(id.to_owned()),
            Json(crate::plugins::NoticeAnswerBody {
                action: Some(action.to_owned()),
                actions: Vec::new(),
                text: None,
            }),
        )
        .await
        .status()
    }

    /// A confirmation of `ghostly` (no host runs), and its id.
    async fn open_confirmation(state: &GatewayState, token: &str) -> String {
        let response = notify(
            State(state.clone()),
            headers(token),
            Json(json!({"title": "Approve?", "actions": [{"id": "approve", "label": "Approve"}]})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        crate::gateway::testkit::body_of(response).await["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[tokio::test]
    async fn the_connection_key_cannot_answer_a_confirmation() {
        let (state, token) = state_with_plugin().await;
        let id = open_confirmation(&state, &token).await;
        let key = state.auth.read().await.connection_key.clone();
        let mut with_key = HeaderMap::new();
        with_key.insert("authorization", format!("Bearer {key}").parse().unwrap());
        assert_eq!(
            answer_as(&state, None, with_key.clone(), &id, "approve").await,
            StatusCode::FORBIDDEN
        );
        with_key.insert(
            crate::auth::INTERNAL_NODE_REQUEST_HEADER,
            "1".parse().unwrap(),
        );
        assert_eq!(
            answer_as(
                &state,
                Some(crate::user_session::SessionPrincipal::Operator),
                with_key,
                &id,
                "approve"
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn a_loopback_request_without_the_panel_markers_cannot_answer() {
        let (state, token) = state_with_plugin().await;
        let id = open_confirmation(&state, &token).await;
        let operator = || Some(crate::user_session::SessionPrincipal::Operator);
        // Local mode: the gate made it the operator, but nothing shows the panel.
        assert_eq!(
            answer_as(&state, operator(), HeaderMap::new(), &id, "approve").await,
            StatusCode::FORBIDDEN
        );
        let mut cross = panel_headers();
        cross.insert("origin", "http://evil.example".parse().unwrap());
        assert_eq!(
            answer_as(&state, operator(), cross, &id, "approve").await,
            StatusCode::FORBIDDEN
        );
        let mut plugin = panel_headers();
        plugin.insert(HOST_API_TOKEN_HEADER, token.parse().unwrap());
        assert_eq!(
            answer_as(&state, operator(), plugin, &id, "approve").await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(answer(&state, &id, "approve").await, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_peer_signed_request_cannot_answer() {
        let (state, token) = state_with_plugin().await;
        let id = open_confirmation(&state, &token).await;
        let mut signed = HeaderMap::new();
        signed.insert(
            crate::auth::CONTROL_SIGNATURE_HEADER,
            "envelope".parse().unwrap(),
        );
        assert_eq!(
            answer_as(
                &state,
                Some(crate::user_session::SessionPrincipal::Operator),
                signed.clone(),
                &id,
                "approve"
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            answer_as(&state, None, signed, &id, "approve").await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn the_operator_session_answers() {
        let (state, token) = state_with_plugin().await;
        let id = open_confirmation(&state, &token).await;
        let (before, _) = state.plugins.events_after(None);
        assert_eq!(answer(&state, &id, "approve").await, StatusCode::OK);
        let (_, events) = state.plugins.events_after(Some(before));
        let [(_, event)] = events.as_slice() else {
            panic!("one event: {events:?}")
        };
        assert_eq!(event["type"], "notification.answer");
        assert_eq!(event["target"], "ghostly");
        assert_eq!(
            event["payload"],
            json!({"notice_id": id, "action": "approve", "by": "operator"})
        );
    }

    #[tokio::test]
    async fn confirmations_open_at_a_restart_reach_the_plugin_as_expired() {
        let _serial = crate::plugins::tests::REAL_HOST.lock().await;
        let fixture = host_fixture().await;
        let response = notify(
            State(fixture.state.clone()),
            headers(&fixture.chat_token),
            Json(json!({"title": "Approve?", "actions": [{"id": "approve", "label": "Approve"}]})),
        )
        .await;
        let id = crate::gateway::testkit::body_of(response).await["id"]
            .as_str()
            .unwrap()
            .to_owned();
        crate::plugins::tests::plugin_tools_uninstall(&fixture.chat).await;
        // The node restarts: a new manager over the same database.
        let (manager, chat) = crate::plugins::tests::plugin_tools_restart(&fixture._directory);
        assert!(fixture.answers().is_empty());
        crate::plugins::tests::plugin_tools_install(&chat).await;
        let answers = wait_answers(&fixture, 1).await;
        assert_eq!(
            answers,
            vec![json!({"notice_id": id, "action": "expired", "by": null})]
        );
        drop(manager);
        crate::plugins::tests::plugin_tools_uninstall(&chat).await;
    }

    async fn wait_answers(fixture: &HostFixture, count: usize) -> Vec<Value> {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let answers = fixture.answers();
                if answers.len() >= count {
                    return answers;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("notification.answer reached the plugin")
    }

    #[tokio::test]
    async fn answering_a_confirmation_delivers_notification_answer_once() {
        let _serial = crate::plugins::tests::REAL_HOST.lock().await;
        let fixture = host_fixture().await;
        let response = event(
            State(fixture.state.clone()),
            headers(&fixture.chat_token),
            Json(json!({"type": "send.pending", "payload": {}, "notify": {
                "title": "Send the reply?",
                "actions": [{"id": "send", "label": "Send"}, {"id": "discard", "label": "Discard"}]}})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let body = crate::gateway::testkit::body_of(response).await;
        let id = body["notice_id"].as_str().expect("notice id").to_owned();
        assert_eq!(
            answer(&fixture.state, &id, "nope").await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            answer(&fixture.state, "unknown", "send").await,
            StatusCode::NOT_FOUND
        );
        assert_eq!(answer(&fixture.state, &id, "send").await, StatusCode::OK);
        assert_eq!(
            answer(&fixture.state, &id, "discard").await,
            StatusCode::CONFLICT
        );
        let answers = wait_answers(&fixture, 1).await;
        assert_eq!(
            answers,
            vec![json!({"notice_id": id, "action": "send", "by": "operator"})]
        );
        crate::plugins::tests::plugin_tools_uninstall(&fixture.chat).await;
    }

    #[tokio::test]
    async fn an_expired_confirmation_delivers_expired() {
        let _serial = crate::plugins::tests::REAL_HOST.lock().await;
        let fixture = host_fixture().await;
        let response = notify(
            State(fixture.state.clone()),
            headers(&fixture.chat_token),
            Json(json!({"title": "Approve?", "expires_in_s": 1,
                        "actions": [{"id": "approve", "label": "Approve"}]})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = crate::gateway::testkit::body_of(response).await;
        let id = body["id"].as_str().expect("id").to_owned();
        let answers = wait_answers(&fixture, 1).await;
        assert_eq!(answers[0]["notice_id"], id.as_str());
        assert_eq!(answers[0]["action"], "expired");
        assert_eq!(
            answer(&fixture.state, &id, "approve").await,
            StatusCode::CONFLICT
        );
        crate::plugins::tests::plugin_tools_uninstall(&fixture.chat).await;
    }

    async fn with_profile(state: &GatewayState, profile: crate::profile::NodeProfile) {
        state.auth.write().await.profile = profile;
    }

    #[tokio::test]
    async fn a_non_admin_node_cannot_deploy_from_a_plugin() {
        let (state, token) = state_with_plugin().await;
        with_profile(&state, crate::profile::NodeProfile::Worker).await;
        assert_eq!(crate::plugin_services::local_role(&state).await, "member");
        let request = || {
            Json(
                serde_json::from_value(json!({"name": "Z", "components": [
                    {"component": "vae", "node_id": "n", "path": "/m/ae.safetensors"}
                ]}))
                .unwrap(),
            )
        };
        let responses = [
            image_deployments(State(state.clone()), headers(&token)).await,
            image_files(State(state.clone()), headers(&token)).await,
            image_deploy(State(state.clone()), headers(&token), request()).await,
            image_undeploy(
                State(state.clone()),
                headers(&token),
                Json(serde_json::from_value(json!({"deploy_id": "img-1"})).unwrap()),
            )
            .await,
        ];
        for response in responses {
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            let body = crate::gateway::testkit::body_of(response).await;
            assert_eq!(body["error"], "only an admin node deploys");
        }
        // Without the plugin token nothing answers at all.
        let response = image_deployments(State(state.clone()), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_plugin_on_an_admin_node_deploys() {
        let (state, token) = state_with_plugin().await;
        with_profile(&state, crate::profile::NodeProfile::Admin).await;
        assert_eq!(
            crate::plugin_services::local_role(&state).await,
            "principal"
        );
        let response = image_deployments(State(state.clone()), headers(&token)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["deployments"], json!([]));
        let response = image_files(State(state.clone()), headers(&token)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = crate::gateway::testkit::body_of(response).await;
        assert!(body["machines"].is_array(), "{body}");
        // The deploy itself runs: its own checks answer, not the role gate.
        let response = image_deploy(
            State(state.clone()),
            headers(&token),
            Json(
                serde_json::from_value(json!({"name": "Z", "components": [
                    {"component": "vae", "node_id": "elsewhere", "path": "/m/ae.safetensors"}
                ]}))
                .unwrap(),
            ),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["error"], "elsewhere is not on the network");
        let response = image_undeploy(
            State(state),
            headers(&token),
            Json(serde_json::from_value(json!({"deploy_id": "img-unknown"})).unwrap()),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_image_catalog_lists_the_node_files() {
        let (state, token) = state_with_plugin().await;
        let models = tempfile::tempdir().unwrap();
        crate::image_catalog::write_test_safetensors(
            models.path(),
            "pub/repo/ae.safetensors",
            &crate::image_catalog::test_fixture("flux_ae_vae"),
        );
        state.auth.write().await.model_dirs =
            Some(vec![models.path().to_string_lossy().into_owned()]);
        let response = catalog_images(State(state.clone()), headers(&token)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = crate::gateway::testkit::body_of(response).await;
        assert_eq!(body["image_files"][0]["name"], "pub/repo/ae.safetensors");
        assert_eq!(body["image_files"][0]["category"], "vae");
        let response = catalog_refresh(State(state), headers(&token)).await;
        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn the_node_signs_only_its_own_identity_statement() {
        use ed25519_dalek::Verifier;
        let (state, token) = state_with_plugin().await;
        let public_key = node_public_key(&state);
        let did = ed25519_did_key(&public_key);
        let statement = format!(
            "Ghostly identity proof v1: I control did:{did} and authorize the Ghostly key k \
             to present it to contacts I choose. Nonce: n"
        );
        let refused = sign(
            State(state.clone()),
            headers(&token),
            Json(json!({"statement": statement.replace(&did, "did:key:z6Mkother")})),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);

        let response = sign(
            State(state.clone()),
            headers(&token),
            Json(json!({"statement": statement})),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        let signature: [u8; 64] = hex::decode(body["signature"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        ed25519_dalek::VerifyingKey::from_bytes(&public_key)
            .unwrap()
            .verify(
                statement.as_bytes(),
                &ed25519_dalek::Signature::from_bytes(&signature),
            )
            .expect("the node key signed the statement");
        assert_eq!(body["did_key"], did);
    }

    #[test]
    fn did_key_matches_the_w3c_ed25519_vector() {
        // did:key test vector of the W3C CCG did:key spec (Ed25519 2020).
        let public_key: [u8; 32] =
            hex::decode("2e6fcce36701dc791488e0d0b1745cc1e33a4c1c9fcc41c63bd343dbbe0970e6")
                .unwrap()
                .try_into()
                .unwrap();
        assert_eq!(
            ed25519_did_key(&public_key),
            "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK"
        );
    }

    #[test]
    fn base58_keeps_leading_zeros() {
        assert_eq!(base58btc(&[0, 0, 1]), "112");
        assert_eq!(base58btc(&[]), "");
    }

    #[test]
    fn only_an_identity_statement_for_this_node_is_signable() {
        let did = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";
        let statement = format!(
            "Ghostly identity proof v1: I control did:{did} and authorize the Ghostly key \
             ybndrfg8ejkmcpqxot1uwisza345h769ybndrfg8ejkmcpqxot1u to present it to contacts I \
             choose, from 2026-10-19T00:00:00Z until 2027-10-19T00:00:00Z. Nonce: AAAAAAAAAAAAAAAAAAAAAA"
        );
        assert!(signable_statement(&statement, did));
        // Another identity, another provider, nothing after the opening.
        let other = statement.replace("z6Mkha", "z6Mkhb");
        assert!(!signable_statement(&other, did));
        assert!(!signable_statement(
            &statement.replace("did:did:", "ssh:did:"),
            did
        ));
        let opening = IDENTITY_STATEMENTS[0].replace("{did}", did);
        assert!(!signable_statement(&opening, did));
        // One line of printable ASCII, and short.
        assert!(!signable_statement(&format!("{statement}\n"), did));
        assert!(!signable_statement(&format!("{statement}é"), did));
        assert!(!signable_statement(
            &format!("{statement}{}", "x".repeat(MAX_STATEMENT)),
            did
        ));
        // Bytes the node signs for itself never qualify.
        assert!(!signable_statement("{\"node_id\":\"abc\"}", did));
    }

    #[test]
    fn a_confirmation_travels_with_its_event() {
        let notify = json!({"title": "pi asks", "body": "Sim ou nao?", "actions": [{"id": "opt_1", "label": "Sim"}]});
        let payload = with_notice(json!({"agent": "pi-2"}), "n1", &notify);
        assert_eq!(payload["agent"], "pi-2");
        assert_eq!(payload["notice"]["id"], "n1");
        assert_eq!(payload["notice"]["actions"][0]["label"], "Sim");
        assert_eq!(payload["notice"]["body"], "Sim ou nao?");
        let plain = with_notice(json!({"agent": "pi-2"}), "n2", &json!({"title": "done"}));
        assert!(plain.get("notice").is_none());
        assert_eq!(with_notice(json!("text"), "n3", &notify), json!("text"));
    }
}
