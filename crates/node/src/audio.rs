//! Speech to text: audio models (whisper `ggml-*.bin`) that a plugin's
//! service of kind `audio` serves (`pom-plugin-whisper.cpp`, the `audio.*`
//! contract), apart from the LLM runtime and the image components.
//!
//! - The catalog: a machine's whisper files, found by their header (magic
//!   `ggml` + whisper hparams), never by name (`GET /api/ui/audio/files`).
//! - A node's assignments (`served_audio` in `pom.db`): `POST
//!   /api/ui/audio/apply|release` hand them to the plugin (`audio.serve`,
//!   `audio.release`) and the node serves them again after a restart.
//! - Deployments (`audio_deployments`, kept by the admin that deployed):
//!   `POST /api/ui/audio-deploy`, `GET /api/ui/audio-deployments`,
//!   `POST /api/ui/audio-undeploy`. One replica per machine, no stages.
//! - Calls: `POST /v1/audio/transcriptions|translations` (OpenAI multipart)
//!   and `POST /api/ui/chat/transcribe` (the Chat's raw audio body) pick the
//!   ready replica with the fewest calls in flight; another machine is reached
//!   through the signed `POST /api/internal/plugins/:code/audio/transcribe`,
//!   which runs the plugin's loopback bridge (`POST /pom/transcribe`).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::gateway::GatewayState;

/// The plugin that serves audio models today. The service carries its own
/// code, so another plugin could join later.
pub(crate) const AUDIO_PLUGIN: &str = "whisper";
/// The largest audio file accepted (the bridge takes up to 64 MiB).
pub(crate) const MAX_AUDIO_BYTES: usize = 25 * 1024 * 1024;
/// The body limit of the routes that carry audio (multipart overhead, framing).
pub(crate) const MAX_AUDIO_BODY: usize = MAX_AUDIO_BYTES + 1024 * 1024;
const ASSIGNMENTS_KEY: &str = "served_audio";
const DEPLOYMENTS_KEY: &str = "audio_deployments";
const TRANSCRIBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15 * 60);
const INTERNAL_PATH: &str = "/api/internal/plugins/whisper/audio/transcribe";

// ── The catalog ──────────────────────────────────────────────────────────────

/// What the header of a whisper model says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct WhisperInfo {
    pub n_audio_state: u32,
    pub n_audio_layer: u32,
    pub n_text_layer: u32,
    pub n_mels: u32,
    pub multilingual: bool,
    /// tiny, base, small, medium, large (from `n_audio_state`), else `unknown`.
    pub size: String,
}

/// Reads the whisper hparams after the `ggml` magic: n_vocab, n_audio_ctx,
/// n_audio_state, n_audio_head, n_audio_layer, n_text_ctx, n_text_state,
/// n_text_head, n_text_layer, n_mels, ftype (11 little-endian i32).
pub(crate) fn whisper_header(bytes: &[u8]) -> Option<WhisperInfo> {
    if bytes.len() < 48 || u32::from_le_bytes(bytes[0..4].try_into().ok()?) != 0x6767_6d6c {
        return None;
    }
    let field = |i: usize| -> u32 {
        let at = 4 + i * 4;
        i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap_or_default()).max(0) as u32
    };
    let (n_vocab, n_audio_ctx, n_audio_state) = (field(0), field(1), field(2));
    let (n_audio_layer, n_text_layer, n_mels) = (field(4), field(8), field(9));
    // Every whisper model has a 30 s window (1500 frames) and 80 or 128 mels.
    if n_audio_ctx != 1500 || !(n_mels == 80 || n_mels == 128) || n_vocab < 51_000 {
        return None;
    }
    let size = match n_audio_state {
        384 => "tiny",
        512 => "base",
        768 => "small",
        1024 => "medium",
        1280 => "large",
        _ => "unknown",
    };
    Some(WhisperInfo {
        n_audio_state,
        n_audio_layer,
        n_text_layer,
        n_mels,
        multilingual: n_vocab >= 51_865,
        size: size.to_owned(),
    })
}

/// One whisper model file of this machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AudioFile {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub whisper: WhisperInfo,
}

/// The whisper files under the model folders (`.bin`, read to depth 4).
pub(crate) fn discover_audio_files(roots: &[std::path::PathBuf]) -> Vec<AudioFile> {
    fn walk(dir: &std::path::Path, depth: usize, out: &mut Vec<AudioFile>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                if depth > 0 && !entry.file_name().to_string_lossy().starts_with('.') {
                    walk(&path, depth - 1, out);
                }
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("bin") || meta.len() < 1024 {
                continue;
            }
            let mut head = [0u8; 48];
            let read = std::fs::File::open(&path)
                .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head));
            if read.is_err() {
                continue;
            }
            if let Some(whisper) = whisper_header(&head) {
                out.push(AudioFile {
                    path: path.to_string_lossy().into_owned(),
                    name: entry.file_name().to_string_lossy().into_owned(),
                    size_bytes: meta.len(),
                    whisper,
                });
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        walk(root, 4, &mut out);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.path.cmp(&b.path)));
    out.dedup_by(|a, b| a.path == b.path);
    out
}

pub(crate) async fn local_audio_files(state: &GatewayState) -> Vec<AudioFile> {
    let dirs = state.model_dirs().await;
    tokio::task::spawn_blocking(move || discover_audio_files(&dirs))
        .await
        .unwrap_or_default()
}

/// `GET /api/ui/audio/files`: this machine's whisper files and whether it
/// runs an audio service.
pub(crate) async fn files_route(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
) -> axum::Json<Value> {
    let files = local_audio_files(&state).await;
    let services = crate::plugin_services::node_services(&state.plugins).await;
    let service = services.iter().find(|s| s.kind == "audio");
    axum::Json(json!({
        "audio_files": files,
        "service_status": service.map(|s| s.status.clone()),
        // What the deploy form offers as this machine's devices.
        "gpus": crate::plugin_engine::node_gpus().await.1,
    }))
}

// ── This node's assignments ──────────────────────────────────────────────────

/// One audio model this node was asked to serve, as stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AudioAssignment {
    pub deploy_id: String,
    pub name: String,
    pub path: String,
    #[serde(default = "default_plugin")]
    pub plugin_code: String,
    #[serde(default)]
    pub settings: Value,
    /// Where it runs: `cpu`, `gpu:<index>` (the node's GPU index), or absent
    /// for the plugin's own pick (what earlier records mean).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

/// A device a whisper model runs on. whisper.cpp uses one GPU at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Device {
    Cpu,
    Gpu(u32),
}

impl Device {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text == "cpu" {
            return Some(Self::Cpu);
        }
        text.strip_prefix("gpu:")?.parse().ok().map(Self::Gpu)
    }
}

fn default_plugin() -> String {
    AUDIO_PLUGIN.to_owned()
}

pub(crate) fn valid_deploy_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

pub(crate) fn load_assignments(db: &crate::db::PomDb) -> Vec<AudioAssignment> {
    db.local_setting_json(ASSIGNMENTS_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_assignments(db: &crate::db::PomDb, list: &[AudioAssignment]) {
    if let Err(error) = db.save_local_setting(ASSIGNMENTS_KEY, list) {
        tracing::warn!(%error, "could not store the served audio models");
    }
}

/// What `audio.serve` receives. `node_gpus` is this node's (`plugin_engine::node_gpus`): a `gpu:<index>` device
/// sends only that GPU, `cpu` sends none and `use_gpu: false`, no device leaves the plugin its own pick.
fn serve_payload(assignment: &AudioAssignment, node_gpus: (Vec<u32>, Vec<Value>)) -> Value {
    let mut settings = if assignment.settings.is_object() {
        assignment.settings.clone()
    } else {
        json!({})
    };
    let (gpus, gpu_devices) = match assignment.device.as_deref().and_then(Device::parse) {
        Some(Device::Gpu(index)) => crate::plugin_engine::chosen_gpus(
            node_gpus,
            Some(crate::config::GpuSet::from_indices([index])),
        ),
        Some(Device::Cpu) => {
            settings["use_gpu"] = json!(false);
            (Vec::new(), Vec::new())
        }
        None => (Vec::new(), Vec::new()),
    };
    json!({
        "deploy_id": assignment.deploy_id,
        "name": assignment.name,
        "model_path": assignment.path,
        "gpus": gpus,
        "gpu_devices": gpu_devices,
        "settings": settings,
    })
}

type Refusal = (axum::http::StatusCode, String);

/// Serve one audio model here: the path must be one of this node's whisper
/// files, the plugin must accept it, and only then it is stored.
pub(crate) async fn apply_assignment(
    db: &crate::db::PomDb,
    catalog: &[String],
    call: &crate::components::PluginCall,
    assignment: AudioAssignment,
    node_gpus: (Vec<u32>, Vec<Value>),
) -> Result<(), Refusal> {
    use axum::http::StatusCode;
    if !valid_deploy_id(&assignment.deploy_id) {
        return Err((StatusCode::BAD_REQUEST, "invalid deploy_id".into()));
    }
    if let Some(device) = assignment.device.as_deref() {
        match Device::parse(device) {
            None => return Err((StatusCode::BAD_REQUEST, format!("invalid device {device}"))),
            Some(Device::Gpu(index)) if !has_gpu(&node_gpus.1, index) => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    format!("this machine has no GPU {index}"),
                ))
            }
            Some(_) => {}
        }
    }
    if !catalog.contains(&assignment.path) {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("{} is not a whisper model of this machine", assignment.path),
        ));
    }
    call(
        assignment.plugin_code.clone(),
        "audio.serve".into(),
        serve_payload(&assignment, node_gpus),
    )
    .await
    .map_err(|error| (StatusCode::BAD_GATEWAY, error))?;
    let mut list = load_assignments(db);
    list.retain(|kept| kept.deploy_id != assignment.deploy_id);
    list.push(assignment);
    save_assignments(db, &list);
    Ok(())
}

pub(crate) async fn release_assignment(
    db: &crate::db::PomDb,
    call: &crate::components::PluginCall,
    deploy_id: &str,
) {
    let mut list = load_assignments(db);
    let codes: std::collections::BTreeSet<String> = list
        .iter()
        .filter(|a| a.deploy_id == deploy_id)
        .map(|a| a.plugin_code.clone())
        .collect();
    list.retain(|a| a.deploy_id != deploy_id);
    save_assignments(db, &list);
    for code in codes {
        if let Err(error) = call(
            code.clone(),
            "audio.release".into(),
            json!({ "deploy_id": deploy_id }),
        )
        .await
        {
            tracing::warn!(plugin = %code, %error, deploy_id, "audio release");
        }
    }
}

/// Whether `devices` (a node's `gpu_devices`) has the GPU of that index.
pub(crate) fn has_gpu(devices: &[Value], index: u32) -> bool {
    devices
        .iter()
        .any(|device| device["index"].as_u64() == Some(u64::from(index)))
}

/// Serve again what this node served before (`audio.serve` is idempotent).
pub(crate) async fn restore(db: &crate::db::PomDb, call: &crate::components::PluginCall) {
    let node_gpus = crate::plugin_engine::node_gpus().await;
    for assignment in load_assignments(db) {
        if let Err(error) = call(
            assignment.plugin_code.clone(),
            "audio.serve".into(),
            serve_payload(&assignment, node_gpus.clone()),
        )
        .await
        {
            tracing::warn!(deploy_id = %assignment.deploy_id, %error, "could not serve the audio model again");
        }
    }
}

/// `POST /api/ui/audio/apply`.
pub(crate) async fn apply_route(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    axum::Json(assignment): axum::Json<AudioAssignment>,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let catalog: Vec<String> = local_audio_files(&state)
        .await
        .into_iter()
        .map(|f| f.path)
        .collect();
    let call = crate::components::live_plugins(std::sync::Arc::clone(&state.plugins));
    let node_gpus = crate::plugin_engine::node_gpus().await;
    match apply_assignment(&state.database, &catalog, &call, assignment, node_gpus).await {
        Ok(()) => {
            crate::plugin_services::invalidate_services();
            axum::Json(json!({ "ok": true })).into_response()
        }
        Err((status, error)) => (status, axum::Json(json!({ "error": error }))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct ReleaseRequest {
    pub deploy_id: String,
}

/// `POST /api/ui/audio/release`.
pub(crate) async fn release_route(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    axum::Json(request): axum::Json<ReleaseRequest>,
) -> axum::Json<Value> {
    let call = crate::components::live_plugins(std::sync::Arc::clone(&state.plugins));
    release_assignment(&state.database, &call, &request.deploy_id).await;
    crate::plugin_services::invalidate_services();
    axum::Json(json!({ "ok": true }))
}

// ── Deployments (the node an admin deploys from) ─────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AudioReplica {
    pub node_id: String,
    #[serde(default)]
    pub hostname: String,
    pub path: String,
    /// `cpu` or `gpu:<index>`; absent: the plugin's pick (see `AudioAssignment::device`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AudioDeployment {
    pub deploy_id: String,
    pub name: String,
    pub file: crate::image_records::FileIdentity,
    pub replicas: Vec<AudioReplica>,
    #[serde(default)]
    pub settings: Value,
    pub created_at: String,
    #[serde(default)]
    pub created_by: String,
}

pub(crate) fn load_deployments(db: &crate::db::PomDb) -> Vec<AudioDeployment> {
    db.local_setting_json(DEPLOYMENTS_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_deployments(db: &crate::db::PomDb, list: &[AudioDeployment]) {
    if let Err(error) = db.save_local_setting(DEPLOYMENTS_KEY, list) {
        tracing::warn!(%error, "could not store the audio deployments");
    }
}

/// What the deploy knows of one machine.
#[derive(Debug, Clone, Default)]
pub(crate) struct AudioMachine {
    pub node_id: String,
    pub hostname: String,
    pub files: Vec<AudioFile>,
    pub service_status: Option<String>,
    /// The machine's GPUs as `plugin_engine::node_gpus` lists them (`index`, `vendor`, `name`, `vram_total_mb`).
    pub gpus: Vec<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct DeployRequest {
    pub name: String,
    /// The file name; with `size_bytes`, its identity across machines.
    pub file: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    /// The machines to serve it; empty takes every machine that holds the
    /// file and runs an audio service.
    #[serde(default)]
    pub node_ids: Vec<String>,
    #[serde(default)]
    pub settings: Value,
    /// Per machine (node id), where it runs: `cpu` or `gpu:<index>`. A machine
    /// left out gets the plugin's own pick.
    #[serde(default)]
    pub devices: std::collections::BTreeMap<String, String>,
}

/// The machines a deploy goes to, with the path of the file on each, or the
/// reason it cannot go.
pub(crate) fn plan(
    request: &DeployRequest,
    machines: &[AudioMachine],
) -> Result<Vec<AudioReplica>, String> {
    let name = request.name.trim();
    if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
        return Err("a deployment needs a name of up to 64 characters".into());
    }
    fn holds<'m>(request: &DeployRequest, machine: &'m AudioMachine) -> Option<&'m AudioFile> {
        machine.files.iter().find(|f| {
            f.name == request.file && request.size_bytes.is_none_or(|size| size == f.size_bytes)
        })
    }
    let mut replicas = Vec::new();
    let mut problems = Vec::new();
    for machine in machines {
        let named = request.node_ids.contains(&machine.node_id);
        if !request.node_ids.is_empty() && !named {
            continue;
        }
        let Some(file) = holds(request, machine) else {
            if named {
                problems.push(format!(
                    "{} does not hold {}",
                    machine.hostname, request.file
                ));
            }
            continue;
        };
        let device = request.devices.get(&machine.node_id).cloned();
        match device.as_deref().map(|text| (text, Device::parse(text))) {
            Some((text, None)) => {
                problems.push(format!("{}: invalid device {text}", machine.hostname));
                continue;
            }
            Some((_, Some(Device::Gpu(index)))) if !has_gpu(&machine.gpus, index) => {
                problems.push(format!("{} has no GPU {index}", machine.hostname));
                continue;
            }
            _ => {}
        }
        match machine.service_status.as_deref() {
            Some(status) if status != "error" => replicas.push(AudioReplica {
                node_id: machine.node_id.clone(),
                hostname: machine.hostname.clone(),
                path: file.path.clone(),
                device,
            }),
            Some(_) => problems.push(format!(
                "{}: the audio service is in error",
                machine.hostname
            )),
            None if named => problems.push(format!(
                "{} does not run the Whisper plugin",
                machine.hostname
            )),
            None => {}
        }
    }
    for node_id in &request.node_ids {
        if !machines.iter().any(|m| &m.node_id == node_id) {
            problems.push(format!("machine {node_id} is not on the network"));
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    if replicas.is_empty() {
        return Err(format!(
            "no machine holds {} and runs the Whisper plugin",
            request.file
        ));
    }
    Ok(replicas)
}

pub(crate) async fn survey(state: &GatewayState) -> Vec<AudioMachine> {
    let peers = state.all_peers().await;
    let lookups = peers.into_iter().map(|peer| async move {
        let response = state
            .control_get(
                &peer,
                "/api/ui/audio/files",
                std::time::Duration::from_secs(16),
            )
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let body: Value = response.json().await.ok()?;
        Some(AudioMachine {
            node_id: peer.node_id.clone(),
            hostname: peer.hostname.clone(),
            files: serde_json::from_value(body["audio_files"].clone()).unwrap_or_default(),
            service_status: body["service_status"].as_str().map(str::to_owned),
            gpus: body["gpus"].as_array().cloned().unwrap_or_default(),
        })
    });
    futures::future::join_all(lookups)
        .await
        .into_iter()
        .flatten()
        .collect()
}

/// Apply `replicas`; the ones that answer are recorded. Nothing answered: an
/// error and no record.
pub(crate) async fn deploy(
    db: &crate::db::PomDb,
    call: &crate::components::TargetCall,
    request: &DeployRequest,
    replicas: Vec<AudioReplica>,
    by: &str,
) -> Result<(String, Vec<Value>), String> {
    let deploy_id = format!("aud-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let mut served = Vec::new();
    let mut failed = Vec::new();
    for replica in replicas {
        let body = json!({
            "deploy_id": deploy_id, "name": request.name.trim(), "path": replica.path,
            "plugin_code": AUDIO_PLUGIN, "settings": request.settings,
            "device": replica.device,
        });
        match call(replica.node_id.clone(), "/api/ui/audio/apply", body).await {
            Ok(()) => served.push(replica),
            Err(error) => failed.push(
                json!({"node_id": replica.node_id, "hostname": replica.hostname, "error": error}),
            ),
        }
    }
    if served.is_empty() {
        let reasons: Vec<String> = failed
            .iter()
            .map(|f| {
                format!(
                    "{}: {}",
                    f["hostname"].as_str().unwrap_or(""),
                    f["error"].as_str().unwrap_or("")
                )
            })
            .collect();
        return Err(format!("no machine could serve it: {}", reasons.join("; ")));
    }
    let size_bytes = request.size_bytes.unwrap_or(0);
    let mut list = load_deployments(db);
    list.push(AudioDeployment {
        deploy_id: deploy_id.clone(),
        name: request.name.trim().to_owned(),
        file: crate::image_records::FileIdentity {
            name: request.file.clone(),
            size_bytes,
        },
        replicas: served,
        settings: request.settings.clone(),
        created_at: chrono::Utc::now().to_rfc3339(),
        created_by: by.to_owned(),
    });
    save_deployments(db, &list);
    Ok((deploy_id, failed))
}

/// `POST /api/ui/audio-deploy`: `{deploy_id, failed}`.
pub(crate) async fn deploy_route(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    axum::Json(request): axum::Json<DeployRequest>,
) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    let machines = survey(&state).await;
    let replicas = match plan(&request, &machines) {
        Ok(replicas) => replicas,
        Err(error) => {
            return (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({ "error": error })),
            )
                .into_response()
        }
    };
    let call = crate::components::live_targets(state.clone());
    let by = state.network.node_id.clone();
    match deploy(&state.database, &call, &request, replicas, &by).await {
        Ok((deploy_id, failed)) => {
            axum::Json(json!({ "deploy_id": deploy_id, "failed": failed })).into_response()
        }
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            axum::Json(json!({ "error": error })),
        )
            .into_response(),
    }
}

/// Undeploy: every machine the record names or that serves it is asked to
/// release; the record goes, keeping only the machines that did not answer.
pub(crate) async fn undeploy(
    db: &crate::db::PomDb,
    call: &crate::components::TargetCall,
    deploy_id: &str,
    served: &[NetworkAudio],
) -> Vec<Value> {
    let list = load_deployments(db);
    let record = list.iter().find(|d| d.deploy_id == deploy_id).cloned();
    let mut nodes: Vec<String> = record
        .iter()
        .flat_map(|r| r.replicas.iter().map(|x| x.node_id.clone()))
        .collect();
    for model in served.iter().filter(|m| m.deploy_id == deploy_id) {
        if !nodes.contains(&model.node_id) {
            nodes.push(model.node_id.clone());
        }
    }
    let mut released = Vec::new();
    let mut silent = Vec::new();
    for node_id in nodes {
        let result = call(
            node_id.clone(),
            "/api/ui/audio/release",
            json!({ "deploy_id": deploy_id }),
        )
        .await;
        if result.is_err() {
            silent.push(node_id.clone());
        }
        released.push(json!({"node_id": node_id, "ok": result.is_ok(), "error": result.err()}));
    }
    let mut list: Vec<AudioDeployment> = list
        .into_iter()
        .filter(|d| d.deploy_id != deploy_id)
        .collect();
    if let Some(mut record) = record {
        record.replicas.retain(|r| silent.contains(&r.node_id));
        if !record.replicas.is_empty() {
            list.push(record);
        }
    }
    save_deployments(db, &list);
    released
}

/// `POST /api/ui/audio-undeploy`.
pub(crate) async fn undeploy_route(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    axum::Json(request): axum::Json<ReleaseRequest>,
) -> axum::Json<Value> {
    let call = crate::components::live_targets(state.clone());
    let served = network_audio(&state).await;
    let released = undeploy(&state.database, &call, &request.deploy_id, &served).await;
    axum::Json(json!({ "released": released }))
}

/// The audio deployments: every one recorded here or served somewhere, with
/// each replica's state (`missing` for a recorded one no service lists).
pub(crate) fn view_of(records: &[AudioDeployment], served: &[NetworkAudio]) -> Vec<Value> {
    let mut ids: Vec<String> = records.iter().map(|r| r.deploy_id.clone()).collect();
    for model in served {
        if !ids.contains(&model.deploy_id) {
            ids.push(model.deploy_id.clone());
        }
    }
    let mut views: Vec<Value> = ids
        .into_iter()
        .map(|deploy_id| {
            let record = records.iter().find(|r| r.deploy_id == deploy_id);
            let live: Vec<&NetworkAudio> = served.iter().filter(|m| m.deploy_id == deploy_id).collect();
            let mut replicas: Vec<Value> = Vec::new();
            let mut seen: Vec<String> = Vec::new();
            for replica in record.map(|r| r.replicas.as_slice()).unwrap_or_default() {
                let found = live.iter().find(|m| m.node_id == replica.node_id);
                seen.push(replica.node_id.clone());
                replicas.push(json!({
                    "node_id": replica.node_id,
                    "hostname": found.map(|m| m.hostname.clone()).unwrap_or_else(|| replica.hostname.clone()),
                    "status": found.map(|m| m.status.clone()).unwrap_or_else(|| "missing".into()),
                    "in_flight": found.map(|m| m.in_flight),
                    "device": replica.device,
                }));
            }
            for model in live.iter().filter(|m| !seen.contains(&m.node_id)) {
                replicas.push(json!({
                    "node_id": model.node_id, "hostname": model.hostname,
                    "status": model.status, "in_flight": model.in_flight,
                }));
            }
            let name = record
                .map(|r| r.name.clone())
                .or_else(|| live.first().map(|m| m.name.clone()))
                .unwrap_or_default();
            let file = record
                .map(|r| r.file.name.clone())
                .or_else(|| live.first().map(|m| m.file.clone()))
                .unwrap_or_default();
            json!({
                "deploy_id": deploy_id,
                "name": name,
                "file": file,
                "recorded": record.is_some(),
                "created_at": record.map(|r| r.created_at.clone()),
                "serving": replicas.iter().any(|r| r["status"] == "ready"),
                "replicas": replicas,
            })
        })
        .collect();
    views.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    views
}

/// `GET /api/ui/audio-deployments`.
pub(crate) async fn deployments_route(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
) -> axum::Json<Value> {
    let served = network_audio(&state).await;
    let records = load_deployments(&state.database);
    axum::Json(json!({ "deployments": view_of(&records, &served) }))
}

/// `GET /api/ui/audio-machines`: the network's whisper files per machine, for
/// the deploy form.
pub(crate) async fn machines_route(
    _auth: crate::auth::ConnectionAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
) -> axum::Json<Value> {
    let machines: Vec<Value> = survey(&state)
        .await
        .into_iter()
        .map(|m| {
            json!({
                "node_id": m.node_id, "hostname": m.hostname,
                "audio_files": m.files, "service_status": m.service_status,
                "gpus": m.gpus,
            })
        })
        .collect();
    axum::Json(json!({ "machines": machines }))
}

// ── The network's audio models ───────────────────────────────────────────────

/// An audio model served somewhere on the network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct NetworkAudio {
    pub deploy_id: String,
    pub name: String,
    pub file: String,
    pub status: String,
    pub node_id: String,
    pub hostname: String,
    pub plugin_code: String,
    pub in_flight: u32,
}

/// The models the audio services of one machine serve (`audio_models` of
/// the published service).
pub(crate) fn models_of(node_id: &str, hostname: &str, services: &[Value]) -> Vec<NetworkAudio> {
    services
        .iter()
        .filter(|service| service["kind"] == "audio")
        .flat_map(|service| {
            let code = service["plugin_code"]
                .as_str()
                .unwrap_or(AUDIO_PLUGIN)
                .to_owned();
            service["audio_models"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(move |m| {
                    Some(NetworkAudio {
                        deploy_id: m["deploy_id"].as_str()?.to_owned(),
                        name: m["name"].as_str().unwrap_or_default().to_owned(),
                        file: m["file"].as_str().unwrap_or_default().to_owned(),
                        status: m["state"].as_str().unwrap_or("loading").to_owned(),
                        node_id: node_id.to_owned(),
                        hostname: hostname.to_owned(),
                        plugin_code: code.clone(),
                        in_flight: m["in_flight"].as_u64().unwrap_or(0) as u32,
                    })
                })
        })
        .collect()
}

pub(crate) async fn network_audio(state: &GatewayState) -> Vec<NetworkAudio> {
    let mut machines = vec![(state.network.node_id.clone(), state.network.hostname())];
    for peer in state.network.alive_peers().await {
        if peer.node_id != state.network.node_id {
            machines.push((peer.node_id.clone(), peer.hostname.clone()));
        }
    }
    let lookups = machines.into_iter().map(|(node_id, hostname)| async move {
        let services = crate::plugin_engine::services_of(state, &node_id)
            .await
            .unwrap_or_default();
        models_of(&node_id, &hostname, &services)
    });
    futures::future::join_all(lookups)
        .await
        .into_iter()
        .flatten()
        .collect()
}

/// The ready replicas of the model a client names (a deployment's name or
/// its id), the fewest calls in flight first, this node before the others on
/// a tie.
/// OpenAI's own model names, for clients that cannot pick one of this
/// network's (Hermes Agent's `stt.openai.model` default): any ready audio
/// model serves them, unless a deployment carries that very name.
pub(crate) const ANY_AUDIO_MODEL: [&str; 3] =
    ["whisper-1", "gpt-4o-transcribe", "gpt-4o-mini-transcribe"];

pub(crate) fn replicas_for(network: &[NetworkAudio], model: &str, here: &str) -> Vec<NetworkAudio> {
    let named =
        |m: &&NetworkAudio| m.status == "ready" && (m.name == model || m.deploy_id == model);
    let any = ANY_AUDIO_MODEL.contains(&model) && !network.iter().any(|m| named(&m));
    let mut list: Vec<NetworkAudio> = network
        .iter()
        .filter(|m| if any { m.status == "ready" } else { named(m) })
        .cloned()
        .collect();
    list.sort_by(|a, b| {
        a.in_flight
            .cmp(&b.in_flight)
            .then((a.node_id != here).cmp(&(b.node_id != here)))
            .then(a.node_id.cmp(&b.node_id))
    });
    list
}

// ── Transcription ────────────────────────────────────────────────────────────

/// The options of one transcription (the bridge's query).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Options {
    #[serde(default)]
    pub deploy_id: String,
    /// `transcribe` or `translate`.
    #[serde(default)]
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    /// `segment` or `word`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<String>,
}

impl Options {
    fn query(&self) -> Vec<(&'static str, String)> {
        let mut q = vec![
            ("deploy_id", self.deploy_id.clone()),
            (
                "task",
                if self.task.is_empty() {
                    "transcribe".into()
                } else {
                    self.task.clone()
                },
            ),
            (
                "language",
                self.language.clone().unwrap_or_else(|| "auto".into()),
            ),
        ];
        if let Some(prompt) = &self.prompt {
            q.push(("prompt", prompt.clone()));
        }
        if let Some(t) = self.temperature {
            q.push(("temperature", t.to_string()));
        }
        if let Some(ts) = &self.timestamps {
            q.push(("timestamps", ts.clone()));
        }
        q
    }
}

/// The finished transcription, read from the bridge's NDJSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub(crate) struct Transcript {
    pub task: String,
    pub language: String,
    pub duration: f64,
    pub text: String,
    pub segments: Vec<Value>,
    pub words: Vec<Value>,
}

pub(crate) fn read_ndjson(body: &[u8]) -> Result<Transcript, String> {
    let mut transcript = Transcript::default();
    let mut done = false;
    for line in body
        .split(|b| *b == b'\n')
        .filter(|l| !l.iter().all(u8::is_ascii_whitespace))
    {
        let value: Value =
            serde_json::from_slice(line).map_err(|e| format!("bad line from the plugin: {e}"))?;
        if let Some(error) = value.get("error") {
            return Err(error
                .as_str()
                .unwrap_or("the transcription failed")
                .to_owned());
        }
        if let Some(seg) = value.get("seg") {
            if let Some(words) = seg["words"].as_array() {
                transcript.words.extend(words.iter().cloned());
            }
            transcript.segments.push(seg.clone());
        }
        if let Some(d) = value.get("done") {
            transcript.task = d["task"].as_str().unwrap_or("transcribe").to_owned();
            transcript.language = d["language"].as_str().unwrap_or_default().to_owned();
            transcript.duration = d["duration"].as_f64().unwrap_or(0.0);
            transcript.text = d["text"].as_str().unwrap_or_default().trim().to_owned();
            done = true;
        }
    }
    if !done {
        return Err("the plugin ended without a result".into());
    }
    Ok(transcript)
}

/// The internal call's body: a u32 LE length, the options JSON, the audio.
pub(crate) fn frame(options: &Options, audio: &[u8]) -> Vec<u8> {
    let head = serde_json::to_vec(options).unwrap_or_default();
    let mut out = Vec::with_capacity(4 + head.len() + audio.len());
    out.extend_from_slice(&(head.len() as u32).to_le_bytes());
    out.extend_from_slice(&head);
    out.extend_from_slice(audio);
    out
}

pub(crate) fn unframe(body: &[u8]) -> Option<(Options, &[u8])> {
    let len = u32::from_le_bytes(body.get(0..4)?.try_into().ok()?) as usize;
    if len > 64 * 1024 {
        return None;
    }
    let head = body.get(4..4 + len)?;
    Some((serde_json::from_slice(head).ok()?, &body[4 + len..]))
}

/// Runs a transcription on this node's plugin bridge: NDJSON bytes, or why not.
async fn transcribe_local(
    state: &GatewayState,
    code: &str,
    options: &Options,
    audio: Vec<u8>,
) -> Result<(u16, Vec<u8>), String> {
    let upstream = state
        .plugins
        .query_audit(
            code,
            "audio.upstream",
            json!({ "deploy_id": options.deploy_id }),
        )
        .await
        .ok_or_else(|| format!("the plugin '{code}' did not answer"))?;
    if upstream["status"] != "ready" {
        return Err(upstream["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "the model is {}",
                    upstream["status"].as_str().unwrap_or("not ready")
                )
            }));
    }
    let port = upstream["port"].as_u64().ok_or("the plugin gave no port")?;
    let token = upstream["token"].as_str().unwrap_or_default();
    let response = state
        .peer_http
        .plain()
        .post(format!("http://127.0.0.1:{port}/pom/transcribe"))
        .query(&options.query())
        .bearer_auth(token)
        .body(audio)
        .timeout(TRANSCRIBE_TIMEOUT)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let bytes = response.bytes().await.map_err(|e| e.to_string())?;
    Ok((status, bytes.to_vec()))
}

/// One transcription on the network: the replicas of `model`, best first; a
/// transport failure or a 5xx moves on, a 4xx is the plugin's answer.
pub(crate) async fn transcribe(
    state: &GatewayState,
    model: &str,
    mut options: Options,
    audio: Vec<u8>,
) -> Result<Transcript, (u16, String)> {
    if audio.is_empty() {
        return Err((400, "the audio file is empty".into()));
    }
    if audio.len() > MAX_AUDIO_BYTES {
        return Err((
            413,
            format!(
                "the audio file is larger than {} MiB",
                MAX_AUDIO_BYTES >> 20
            ),
        ));
    }
    let network = network_audio(state).await;
    let order = replicas_for(&network, model, &state.network.node_id);
    if order.is_empty() {
        return Err((404, format!("no machine serves the audio model {model:?}")));
    }
    let started = std::time::Instant::now();
    let mut failures = Vec::new();
    for target in order {
        options.deploy_id = target.deploy_id.clone();
        let result = if target.node_id == state.network.node_id {
            transcribe_local(state, &target.plugin_code, &options, audio.clone()).await
        } else {
            let peer = state
                .all_peers()
                .await
                .into_iter()
                .find(|p| p.node_id == target.node_id);
            match peer {
                None => Err("the machine left the network".into()),
                Some(peer) => match state
                    .control_post_bytes(
                        &peer,
                        INTERNAL_PATH,
                        frame(&options, &audio),
                        TRANSCRIBE_TIMEOUT,
                    )
                    .await
                {
                    Ok(response) => {
                        let status = response.status().as_u16();
                        response
                            .bytes()
                            .await
                            .map(|b| (status, b.to_vec()))
                            .map_err(|e| e.to_string())
                    }
                    Err(error) => Err(error.to_string()),
                },
            }
        };
        match result {
            Ok((status, bytes)) if status < 300 => {
                let transcript = read_ndjson(&bytes).map_err(|e| (502, e))?;
                tracing::info!(model, machine = %target.hostname, audio_s = transcript.duration,
                    ms = started.elapsed().as_millis() as u64, "audio transcription");
                return Ok(transcript);
            }
            Ok((status, bytes)) if status < 500 => {
                let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                let message = body["error"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| String::from_utf8_lossy(&bytes).trim().to_owned());
                return Err((status, message));
            }
            Ok((status, _)) => failures.push(format!("{}: {status}", target.hostname)),
            Err(error) => failures.push(format!("{}: {error}", target.hostname)),
        }
    }
    Err((502, format!("no machine answered: {}", failures.join("; "))))
}

/// `POST /api/internal/plugins/whisper/audio/transcribe`: a live member asks
/// this node to transcribe on a model it serves.
pub(crate) async fn internal_route(
    auth: crate::auth::InternalNodeAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    let refuse = |status: StatusCode, message: String| {
        (status, axum::Json(json!({ "error": message }))).into_response()
    };
    let Some(principal) = auth.principal() else {
        return refuse(
            StatusCode::FORBIDDEN,
            "a signed peer call is required".into(),
        );
    };
    if !state
        .network
        .alive_peers()
        .await
        .iter()
        .any(|p| p.node_id == principal.node_id)
    {
        return refuse(
            StatusCode::FORBIDDEN,
            "the caller is not a live peer".into(),
        );
    }
    let Some((options, audio)) = unframe(&body) else {
        return refuse(
            StatusCode::BAD_REQUEST,
            "malformed transcription call".into(),
        );
    };
    let Some(assignment) = load_assignments(&state.database)
        .into_iter()
        .find(|a| a.deploy_id == options.deploy_id)
    else {
        return refuse(
            StatusCode::NOT_FOUND,
            format!("this machine does not serve {}", options.deploy_id),
        );
    };
    match transcribe_local(&state, &assignment.plugin_code, &options, audio.to_vec()).await {
        Ok((status, bytes)) => (
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            [(axum::http::header::CONTENT_TYPE, "application/x-ndjson")],
            bytes,
        )
            .into_response(),
        Err(error) => refuse(StatusCode::BAD_GATEWAY, error),
    }
}

// ── The OpenAI routes ────────────────────────────────────────────────────────

/// One part of a `multipart/form-data` body.
#[derive(Debug, PartialEq)]
pub(crate) struct Part<'a> {
    pub name: String,
    pub filename: Option<String>,
    pub data: &'a [u8],
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

/// Splits a `multipart/form-data` body by the boundary of its content type.
pub(crate) fn parse_multipart<'a>(
    content_type: &str,
    body: &'a [u8],
) -> Result<Vec<Part<'a>>, String> {
    let boundary = content_type
        .split(';')
        .filter_map(|p| p.trim().strip_prefix("boundary="))
        .next()
        .map(|b| b.trim_matches('"'))
        .filter(|b| !b.is_empty() && b.len() <= 200)
        .ok_or("the body must be multipart/form-data with a boundary")?;
    let delimiter = format!("--{boundary}").into_bytes();
    let mut parts = Vec::new();
    let mut at = find(body, &delimiter, 0).ok_or("no multipart boundary in the body")?;
    loop {
        at += delimiter.len();
        if body.get(at..at + 2) == Some(b"--") {
            break;
        }
        let headers_start = at + 2; // CRLF after the delimiter
        let headers_end =
            find(body, b"\r\n\r\n", headers_start).ok_or("a multipart part has no headers")?;
        let headers = String::from_utf8_lossy(&body[headers_start..headers_end]).into_owned();
        let data_start = headers_end + 4;
        let mut closing = b"\r\n".to_vec();
        closing.extend_from_slice(&delimiter);
        let next = find(body, &closing, data_start).ok_or("a multipart part is not closed")?;
        let disposition = headers
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("content-disposition"))
            .unwrap_or_default();
        let attr = |key: &str| {
            disposition.split(';').map(str::trim).find_map(|p| {
                p.strip_prefix(&format!("{key}="))
                    .map(|v| v.trim_matches('"').to_owned())
            })
        };
        if let Some(name) = attr("name") {
            parts.push(Part {
                name,
                filename: attr("filename"),
                data: &body[data_start..next],
            });
        }
        at = next + 2;
    }
    Ok(parts)
}

fn timestamp(seconds: f64, comma: bool) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    let (h, m, s, ms) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    format!(
        "{h:02}:{m:02}:{s:02}{}{ms:03}",
        if comma { ',' } else { '.' }
    )
}

/// The answer in the format the client asked (`response_format`).
pub(crate) fn render(
    transcript: &Transcript,
    format: &str,
) -> Result<(&'static str, String), String> {
    let cues = || {
        transcript.segments.iter().map(|s| {
            (
                s["start"].as_f64().unwrap_or(0.0),
                s["end"].as_f64().unwrap_or(0.0),
                s["text"].as_str().unwrap_or_default().trim().to_owned(),
            )
        })
    };
    Ok(match format {
        "" | "json" => (
            "application/json",
            json!({ "text": transcript.text }).to_string(),
        ),
        "text" => (
            "text/plain; charset=utf-8",
            format!("{}\n", transcript.text),
        ),
        "srt" => {
            let mut out = String::new();
            for (i, (start, end, text)) in cues().enumerate() {
                out.push_str(&format!(
                    "{}\n{} --> {}\n{}\n\n",
                    i + 1,
                    timestamp(start, true),
                    timestamp(end, true),
                    text
                ));
            }
            ("text/plain; charset=utf-8", out)
        }
        "vtt" => {
            let mut out = String::from("WEBVTT\n\n");
            for (start, end, text) in cues() {
                out.push_str(&format!(
                    "{} --> {}\n{}\n\n",
                    timestamp(start, false),
                    timestamp(end, false),
                    text
                ));
            }
            ("text/vtt; charset=utf-8", out)
        }
        "verbose_json" => {
            let segments: Vec<Value> = transcript
                .segments
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    json!({
                        "id": s["id"].as_u64().unwrap_or(i as u64),
                        "start": s["start"], "end": s["end"], "text": s["text"],
                    })
                })
                .collect();
            let mut body = json!({
                "task": transcript.task, "language": transcript.language,
                "duration": transcript.duration, "text": transcript.text, "segments": segments,
            });
            if !transcript.words.is_empty() {
                body["words"] = Value::Array(transcript.words.clone());
            }
            ("application/json", body.to_string())
        }
        other => {
            return Err(format!(
                "unknown response_format {other}: json, text, srt, vtt or verbose_json"
            ))
        }
    })
}

fn openai_error(status: u16, message: &str) -> axum::response::Response {
    use axum::response::IntoResponse;
    let kind = if status < 500 {
        "invalid_request_error"
    } else {
        "server_error"
    };
    (
        axum::http::StatusCode::from_u16(status).unwrap_or(axum::http::StatusCode::BAD_GATEWAY),
        axum::Json(json!({ "error": { "message": message, "type": kind } })),
    )
        .into_response()
}

async fn openai_route(
    state: GatewayState,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
    task: &str,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let parts = match parse_multipart(content_type, &body) {
        Ok(parts) => parts,
        Err(error) => return openai_error(400, &error),
    };
    let text = |name: &str| {
        parts
            .iter()
            .find(|p| p.name == name && p.filename.is_none())
            .map(|p| String::from_utf8_lossy(p.data).trim().to_owned())
            .filter(|v| !v.is_empty())
    };
    let Some(file) = parts.iter().find(|p| p.name == "file") else {
        return openai_error(400, "the request has no file");
    };
    let Some(model) = text("model") else {
        return openai_error(400, "the request names no model");
    };
    let temperature = match text("temperature").map(|t| t.parse::<f64>()) {
        None => None,
        Some(Ok(t)) => Some(t.clamp(0.0, 1.0)),
        Some(Err(_)) => return openai_error(400, "temperature must be a number"),
    };
    let words = parts
        .iter()
        .any(|p| p.name.starts_with("timestamp_granularities") && p.data == b"word");
    let format = text("response_format").unwrap_or_else(|| "json".into());
    if render(&Transcript::default(), &format).is_err() {
        return openai_error(400, &format!("unknown response_format {format}"));
    }
    let options = Options {
        deploy_id: String::new(),
        task: task.to_owned(),
        language: if task == "translate" {
            None
        } else {
            text("language")
        },
        prompt: text("prompt"),
        temperature,
        timestamps: words.then(|| "word".to_owned()),
    };
    match transcribe(&state, &model, options, file.data.to_vec()).await {
        Ok(transcript) => match render(&transcript, &format) {
            Ok((kind, body)) => ([(axum::http::header::CONTENT_TYPE, kind)], body).into_response(),
            Err(error) => openai_error(400, &error),
        },
        Err((status, message)) => openai_error(status, &message),
    }
}

/// `POST /v1/audio/transcriptions`.
pub(crate) async fn transcriptions_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    openai_route(state, headers, body, "transcribe").await
}

/// `POST /v1/audio/translations` (to English).
pub(crate) async fn translations_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::response::Response {
    openai_route(state, headers, body, "translate").await
}

/// `GET /v1/audio/models`: the audio models a client may name.
pub(crate) async fn models_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
) -> axum::Json<Value> {
    let mut names: Vec<String> = network_audio(&state)
        .await
        .into_iter()
        .filter(|m| m.status == "ready")
        .map(|m| m.name)
        .collect();
    names.sort();
    names.dedup();
    let data: Vec<Value> = names
        .into_iter()
        .map(|id| json!({ "id": id, "object": "model", "owned_by": "pom", "type": "audio" }))
        .collect();
    axum::Json(json!({ "object": "list", "data": data }))
}

pub(crate) fn routes() -> axum::Router<GatewayState> {
    use axum::routing::{get, post};
    let limit = || axum::extract::DefaultBodyLimit::max(MAX_AUDIO_BODY);
    axum::Router::new()
        .route(
            "/v1/audio/transcriptions",
            post(transcriptions_route).layer(limit()),
        )
        .route(
            "/v1/audio/translations",
            post(translations_route).layer(limit()),
        )
        .route("/v1/audio/models", get(models_route))
}

// ── The Chat ─────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub(crate) struct ChatQuery {
    pub model: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
}

/// `POST /api/ui/chat/transcribe?model=&language=`: the Chat's attached or
/// recorded audio (the raw file as the body) -> `{text, language, duration}`.
pub(crate) async fn chat_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    axum::extract::Query(query): axum::extract::Query<ChatQuery>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let options = Options {
        task: query
            .task
            .filter(|t| t == "translate")
            .unwrap_or_else(|| "transcribe".into()),
        language: query.language.filter(|l| !l.is_empty()),
        ..Options::default()
    };
    match transcribe(&state, &query.model, options, body.to_vec()).await {
        Ok(t) => {
            axum::Json(json!({ "text": t.text, "language": t.language, "duration": t.duration }))
                .into_response()
        }
        Err((status, message)) => (
            axum::http::StatusCode::from_u16(status).unwrap_or(axum::http::StatusCode::BAD_GATEWAY),
            axum::Json(json!({ "error": message })),
        )
            .into_response(),
    }
}

/// `GET /api/ui/chat/audio-models`: the ready audio models, for the Chat.
pub(crate) async fn chat_models_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
) -> axum::Json<Value> {
    let mut names: Vec<String> = network_audio(&state)
        .await
        .into_iter()
        .filter(|m| m.status == "ready")
        .map(|m| m.name)
        .collect();
    names.sort();
    names.dedup();
    axum::Json(json!({ "models": names }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(n_vocab: i32, n_state: i32, n_mels: i32) -> Vec<u8> {
        let mut bytes = 0x6767_6d6cu32.to_le_bytes().to_vec();
        for value in [n_vocab, 1500, n_state, 6, 4, 448, n_state, 6, 4, n_mels, 1] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn a_whisper_header_is_recognised_and_others_are_not() {
        let info = whisper_header(&header(51865, 512, 80)).unwrap();
        assert_eq!(info.size, "base");
        assert!(info.multilingual);
        assert!(
            !whisper_header(&header(51864, 384, 80))
                .unwrap()
                .multilingual
        );
        assert_eq!(
            whisper_header(&header(51866, 1280, 128)).unwrap().size,
            "large"
        );
        assert!(whisper_header(&header(51865, 512, 40)).is_none());
        assert!(whisper_header(b"GGUF\x03\0\0\0").is_none());
        let mut gguf = header(51865, 512, 80);
        gguf[0..4].copy_from_slice(b"GGUF");
        assert!(whisper_header(&gguf).is_none());
    }

    #[test]
    fn the_catalog_finds_whisper_files_by_header_not_name() {
        let dir = tempfile::tempdir().unwrap();
        let mut real = header(51865, 512, 80);
        real.resize(4096, 0);
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/anything.bin"), &real).unwrap();
        std::fs::write(dir.path().join("ggml-fake.bin"), vec![0u8; 4096]).unwrap();
        std::fs::write(dir.path().join("model.gguf"), &real).unwrap();
        let files = discover_audio_files(&[dir.path().to_path_buf()]);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "anything.bin");
        assert_eq!(files[0].size_bytes, 4096);
    }

    fn machine(node: &str, file: Option<&str>, status: Option<&str>) -> AudioMachine {
        AudioMachine {
            node_id: node.into(),
            hostname: format!("host-{node}"),
            files: file
                .map(|name| {
                    vec![AudioFile {
                        path: format!("/m/{name}"),
                        name: name.into(),
                        size_bytes: 10,
                        whisper: whisper_header(&header(51865, 512, 80)).unwrap(),
                    }]
                })
                .unwrap_or_default(),
            service_status: status.map(str::to_owned),
            gpus: vec![json!({"index": 0, "vendor": "nvidia", "ordinal": 0, "name": "G0"})],
        }
    }

    fn request(nodes: &[&str]) -> DeployRequest {
        DeployRequest {
            name: "Whisper base".into(),
            file: "ggml-base.bin".into(),
            size_bytes: Some(10),
            node_ids: nodes.iter().map(|n| (*n).to_owned()).collect(),
            settings: Value::Null,
            devices: Default::default(),
        }
    }

    #[test]
    fn the_plan_takes_the_machines_that_hold_the_file_and_run_the_plugin() {
        let machines = vec![
            machine("a", Some("ggml-base.bin"), Some("ready")),
            machine("b", Some("ggml-base.bin"), None),
            machine("c", None, Some("ready")),
        ];
        let replicas = plan(&request(&[]), &machines).unwrap();
        assert_eq!(replicas.len(), 1);
        assert_eq!(replicas[0].path, "/m/ggml-base.bin");
        assert!(plan(&request(&["b"]), &machines)
            .unwrap_err()
            .contains("Whisper plugin"));
        assert!(plan(&request(&["c"]), &machines)
            .unwrap_err()
            .contains("does not hold"));
        assert!(plan(&request(&["z"]), &machines)
            .unwrap_err()
            .contains("not on the network"));
        let mut other_size = request(&[]);
        other_size.size_bytes = Some(11);
        assert!(plan(&other_size, &machines).is_err());
        let mut nameless = request(&[]);
        nameless.name = " ".into();
        assert!(plan(&nameless, &machines).is_err());
    }

    fn recording(
        fail: Option<&'static str>,
    ) -> (
        crate::components::PluginCall,
        std::sync::Arc<std::sync::Mutex<Vec<(String, Value)>>>,
    ) {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = std::sync::Arc::clone(&seen);
        let call: crate::components::PluginCall =
            std::sync::Arc::new(move |_code, op: String, payload| {
                log.lock().unwrap().push((op, payload));
                Box::pin(async move { fail.map_or(Ok(()), |e| Err(e.to_owned())) })
            });
        (call, seen)
    }

    fn db() -> (tempfile::TempDir, crate::db::PomDb) {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::PomDb::open(dir.path().join("pom.db")).unwrap();
        (dir, db)
    }

    fn assignment(path: &str) -> AudioAssignment {
        AudioAssignment {
            deploy_id: "aud-1".into(),
            name: "W".into(),
            path: path.into(),
            plugin_code: AUDIO_PLUGIN.into(),
            settings: json!({"threads": 8}),
            device: None,
        }
    }

    /// Two NVIDIA cards, as `plugin_engine::node_gpus` lists them.
    fn two_gpus() -> (Vec<u32>, Vec<Value>) {
        (
            vec![0, 1],
            vec![
                json!({"index": 0, "vendor": "nvidia", "ordinal": 0}),
                json!({"index": 1, "vendor": "nvidia", "ordinal": 1}),
            ],
        )
    }

    #[test]
    fn the_device_chooses_what_the_plugin_receives() {
        let mut on_gpu = assignment("/m/a.bin");
        on_gpu.device = Some("gpu:1".into());
        let payload = serve_payload(&on_gpu, two_gpus());
        assert_eq!(payload["gpus"], json!([1]));
        assert_eq!(payload["gpu_devices"][0]["ordinal"], 1);
        assert!(payload["settings"].get("use_gpu").is_none());

        let mut on_cpu = assignment("/m/a.bin");
        on_cpu.device = Some("cpu".into());
        let payload = serve_payload(&on_cpu, two_gpus());
        assert_eq!(payload["gpus"], json!([]));
        assert_eq!(payload["settings"]["use_gpu"], false);
        assert_eq!(payload["settings"]["threads"], 8);

        let payload = serve_payload(&assignment("/m/a.bin"), two_gpus());
        assert_eq!(payload["gpus"], json!([]));
        assert!(payload["settings"].get("use_gpu").is_none());
    }

    #[tokio::test]
    async fn a_gpu_the_machine_lacks_or_an_unknown_device_is_refused() {
        let (_dir, db) = db();
        let (call, seen) = recording(None);
        let catalog = vec!["/m/a.bin".to_owned()];
        for device in ["gpu:2", "tpu"] {
            let mut a = assignment("/m/a.bin");
            a.device = Some(device.into());
            assert!(apply_assignment(&db, &catalog, &call, a, two_gpus())
                .await
                .is_err());
        }
        assert!(seen.lock().unwrap().is_empty());
    }

    #[test]
    fn the_plan_carries_each_machine_device_and_refuses_a_missing_gpu() {
        let machines = vec![machine("a", Some("ggml-base.bin"), Some("ready"))];
        let mut on_cpu = request(&["a"]);
        on_cpu.devices.insert("a".into(), "cpu".into());
        assert_eq!(
            plan(&on_cpu, &machines).unwrap()[0].device.as_deref(),
            Some("cpu")
        );
        let mut missing = request(&["a"]);
        missing.devices.insert("a".into(), "gpu:3".into());
        assert!(plan(&missing, &machines).unwrap_err().contains("no GPU 3"));
    }

    #[tokio::test]
    async fn an_assignment_is_served_stored_restored_and_released() {
        let (_dir, db) = db();
        let (call, seen) = recording(None);
        let catalog = vec!["/m/ggml-base.bin".to_owned()];
        apply_assignment(
            &db,
            &catalog,
            &call,
            assignment("/m/ggml-base.bin"),
            two_gpus(),
        )
        .await
        .unwrap();
        assert_eq!(load_assignments(&db).len(), 1);
        {
            let seen = seen.lock().unwrap();
            assert_eq!(seen[0].0, "audio.serve");
            assert_eq!(seen[0].1["model_path"], "/m/ggml-base.bin");
            assert_eq!(seen[0].1["settings"]["threads"], 8);
        }
        restore(&db, &call).await;
        release_assignment(&db, &call, "aud-1").await;
        assert!(load_assignments(&db).is_empty());
        let seen = seen.lock().unwrap();
        assert_eq!(seen[1].0, "audio.serve");
        assert_eq!(seen[2].0, "audio.release");
    }

    #[tokio::test]
    async fn a_file_outside_the_catalog_or_a_plugin_refusal_stores_nothing() {
        let (_dir, db) = db();
        let (call, seen) = recording(None);
        assert!(
            apply_assignment(&db, &[], &call, assignment("/etc/passwd"), two_gpus())
                .await
                .is_err()
        );
        assert!(seen.lock().unwrap().is_empty());
        let (refusing, _) = recording(Some("no runtime"));
        let catalog = vec!["/m/a.bin".to_owned()];
        let error = apply_assignment(&db, &catalog, &refusing, assignment("/m/a.bin"), two_gpus())
            .await
            .unwrap_err();
        assert_eq!(error.1, "no runtime");
        assert!(load_assignments(&db).is_empty());
    }

    #[tokio::test]
    async fn deploy_records_the_machines_that_answered_and_undeploy_forgets_them() {
        let (_dir, db) = db();
        let target: crate::components::TargetCall =
            std::sync::Arc::new(|node: String, _path, _body| {
                Box::pin(async move {
                    if node == "b" {
                        Err("down".to_owned())
                    } else {
                        Ok(())
                    }
                })
            });
        let replicas = vec![
            AudioReplica {
                node_id: "a".into(),
                hostname: "A".into(),
                path: "/m/x.bin".into(),
                device: None,
            },
            AudioReplica {
                node_id: "b".into(),
                hostname: "B".into(),
                path: "/m/x.bin".into(),
                device: None,
            },
        ];
        let (id, failed) = deploy(&db, &target, &request(&[]), replicas, "me")
            .await
            .unwrap();
        assert_eq!(failed.len(), 1);
        let list = load_deployments(&db);
        assert_eq!(list[0].replicas.len(), 1);
        let view = view_of(&list, &[]);
        assert_eq!(view[0]["replicas"][0]["status"], "missing");
        let released = undeploy(&db, &target, &id, &[]).await;
        assert_eq!(released.len(), 1);
        assert!(load_deployments(&db).is_empty());
    }

    fn served(node: &str, state: &str, in_flight: u32) -> NetworkAudio {
        NetworkAudio {
            deploy_id: "aud-1".into(),
            name: "W".into(),
            file: "x.bin".into(),
            status: state.into(),
            node_id: node.into(),
            hostname: node.into(),
            plugin_code: AUDIO_PLUGIN.into(),
            in_flight,
        }
    }

    #[test]
    fn replicas_are_ready_ones_least_busy_first_and_this_node_on_a_tie() {
        let network = vec![
            served("a", "ready", 2),
            served("b", "ready", 0),
            served("c", "loading", 0),
            served("me", "ready", 0),
        ];
        let order: Vec<String> = replicas_for(&network, "W", "me")
            .into_iter()
            .map(|m| m.node_id)
            .collect();
        assert_eq!(order, ["me", "b", "a"]);
        assert_eq!(replicas_for(&network, "aud-1", "me").len(), 3);
        assert!(replicas_for(&network, "other", "me").is_empty());
        // OpenAI's own names take any ready model, unless one carries the name.
        assert_eq!(replicas_for(&network, "whisper-1", "me").len(), 3);
        let mut named = served("b", "ready", 0);
        named.name = "whisper-1".into();
        let with_name = vec![served("a", "ready", 0), named];
        let order: Vec<String> = replicas_for(&with_name, "whisper-1", "me")
            .into_iter()
            .map(|m| m.node_id)
            .collect();
        assert_eq!(order, ["b"]);
    }

    #[test]
    fn the_service_models_are_read_from_the_published_services() {
        let services = vec![
            json!({"kind": "audio", "plugin_code": "whisper", "audio_models": [
            {"deploy_id": "aud-1", "name": "W", "file": "x.bin", "state": "ready", "in_flight": 1},
            {"name": "no id"}]}),
            json!({"kind": "image", "audio_models": [{"deploy_id": "z"}]}),
        ];
        let models = models_of("n", "h", &services);
        assert_eq!(
            models,
            vec![NetworkAudio {
                in_flight: 1,
                ..served("n", "ready", 0)
            }
            .with_host("h")]
        );
    }

    impl NetworkAudio {
        fn with_host(mut self, host: &str) -> Self {
            self.hostname = host.into();
            self
        }
    }

    #[test]
    fn the_internal_frame_round_trips() {
        let options = Options {
            deploy_id: "aud-1".into(),
            task: "translate".into(),
            language: Some("pt".into()),
            ..Options::default()
        };
        let framed = frame(&options, b"RIFFdata");
        let (back, audio) = unframe(&framed).unwrap();
        assert_eq!(back, options);
        assert_eq!(audio, b"RIFFdata");
        assert!(unframe(b"\xff\xff\xff\xff").is_none());
    }

    #[test]
    fn the_ndjson_is_read_and_an_error_line_fails() {
        let body = b"{\"seg\":{\"id\":0,\"start\":0.0,\"end\":1.5,\"text\":\" Ola.\",\"words\":[{\"word\":\" Ola.\"}]}}\n{\"done\":{\"task\":\"transcribe\",\"language\":\"pt\",\"duration\":1.5,\"text\":\" Ola.\",\"timings\":{\"total_ms\":9}}}\n";
        let t = read_ndjson(body).unwrap();
        assert_eq!(
            (t.text.as_str(), t.language.as_str(), t.duration),
            ("Ola.", "pt", 1.5)
        );
        assert_eq!(t.words.len(), 1);
        assert_eq!(read_ndjson(b"{\"error\":\"boom\"}\n").unwrap_err(), "boom");
        assert!(read_ndjson(b"{\"seg\":{}}\n").is_err());
    }

    #[test]
    fn every_response_format_renders() {
        let t = Transcript {
            task: "transcribe".into(),
            language: "en".into(),
            duration: 3.25,
            text: "Hi there.".into(),
            segments: vec![
                json!({"id": 0, "start": 0.0, "end": 1.2, "text": " Hi"}),
                json!({"id": 1, "start": 61.5, "end": 3723.004, "text": " there."}),
            ],
            words: vec![],
        };
        assert_eq!(render(&t, "json").unwrap().1, r#"{"text":"Hi there."}"#);
        assert_eq!(render(&t, "text").unwrap().1, "Hi there.\n");
        let srt = render(&t, "srt").unwrap().1;
        assert!(srt.starts_with(
            "1\n00:00:00,000 --> 00:00:01,200\nHi\n\n2\n00:01:01,500 --> 01:02:03,004\nthere."
        ));
        let vtt = render(&t, "vtt").unwrap().1;
        assert!(vtt.starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:01.200\nHi"));
        let verbose: Value = serde_json::from_str(&render(&t, "verbose_json").unwrap().1).unwrap();
        assert_eq!(verbose["duration"], 3.25);
        assert_eq!(verbose["segments"][1]["id"], 1);
        assert!(verbose.get("words").is_none());
        assert!(render(&t, "xml").is_err());
    }

    #[test]
    fn a_multipart_body_is_split() {
        let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nW\r\n--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n\x00\x01\r\n--XyZ--\r\n";
        let parts = parse_multipart("multipart/form-data; boundary=XyZ", body).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(
            parts[0],
            Part {
                name: "model".into(),
                filename: None,
                data: b"W"
            }
        );
        assert_eq!(parts[1].filename.as_deref(), Some("a.wav"));
        assert_eq!(parts[1].data, b"RIFF\r\n\x00\x01");
        assert!(parse_multipart("application/json", body).is_err());
        assert!(parse_multipart("multipart/form-data; boundary=Q", body).is_err());
    }
}
