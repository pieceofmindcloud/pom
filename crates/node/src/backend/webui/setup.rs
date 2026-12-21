use super::*;
// ── Setup API ────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct SetupState {
    pub config: AuthState,
    pub database: Arc<crate::db::PomDb>,
}

impl axum::extract::FromRef<SetupState> for AuthState {
    fn from_ref(state: &SetupState) -> Self {
        state.config.clone()
    }
}

#[derive(Debug, Serialize)]
pub struct SetupHardwareResponse {
    pub system: SystemLoad,
    pub gpu_detected: bool,
    pub cuda_available: bool,
    pub vulkan_available: bool,
    pub backend: String,
    pub p2p_discovery_available: bool,
    pub public_ipv6_available: bool,
    pub p2p_port: u16,
    pub default_model_dir: String,
    pub default_shard_dir: String,
    pub shard_max_gb: f64,
    pub thermal_limit_c: f64,
    pub ram_reserve_pct: f64,
    pub cpu_reserve_pct: f64,
    pub model_dirs: Vec<String>,
    pub shard_dir: String,
    pub node_name: Option<String>,
    pub network: crate::config::NetworkSettings,
    pub public_directory: Vec<String>,
}

#[derive(Debug, Serialize, Clone)]
pub struct SetupModel {
    pub id: String,
    pub name: String,
    pub source: String,
    pub repo_id: Option<String>,
    pub path: Option<String>,
    pub size_gb: Option<f64>,
    pub quantization: Option<String>,
    pub memory_gb: Option<f64>,
    pub installed: bool,
    pub recommended: bool,
}

#[derive(Debug, Serialize)]
pub struct SetupModelsResponse {
    pub models: Vec<SetupModel>,
    pub model_dirs: Vec<String>,
    pub default_model_dir: String,
    pub default_shard_dir: String,
}

#[derive(Debug, Deserialize)]
pub struct SetupHealthRequest {
    #[serde(default)]
    pub configuration_ready: bool,
}

#[derive(Debug, Serialize)]
pub struct SetupHealthResponse {
    pub gpu_detected: bool,
    pub cuda_working: bool,
    pub vulkan_working: bool,
    pub configuration_ready: bool,
    pub p2p_discovery_working: bool,
    pub public_ipv6_enabled: bool,
    pub firewall_allowed: bool,
    pub firewall_supported: bool,
}

pub(crate) fn fresh_connection_key() -> String {
    let raw = format!("{}-{}", uuid::Uuid::new_v4(), std::process::id());
    hex::encode(Sha256::digest(raw.as_bytes()))
}

fn setup_gpu_detected(gpus: &[sysmon::GpuStat]) -> bool {
    gpus.iter().any(|gpu| {
        matches!(
            gpu.vendor,
            crate::sysmon::GpuVendor::Nvidia | crate::sysmon::GpuVendor::Amd
        )
    })
}

async fn setup_hardware(config: AuthState, public_directory: Vec<String>) -> SetupHardwareResponse {
    let system = sysmon::sample().await;
    let gpu_detected = setup_gpu_detected(&system.gpus);
    let cuda_available = cfg!(feature = "cuda")
        && system
            .gpus
            .iter()
            .any(|gpu| matches!(gpu.vendor, crate::sysmon::GpuVendor::Nvidia));
    let vulkan_available = cfg!(feature = "vulkan")
        && system
            .gpus
            .iter()
            .any(|gpu| matches!(gpu.vendor, crate::sysmon::GpuVendor::Amd));
    let backend = if cuda_available {
        "CUDA"
    } else if vulkan_available {
        "Vulkan"
    } else if cfg!(feature = "metal") {
        "Metal"
    } else if gpu_detected {
        "GPU"
    } else {
        "CPU"
    };
    let cfg = config.read().await;
    let suggested_ip = tokio::task::spawn_blocking(crate::addrs::preferred_local_advertise_ip)
        .await
        .unwrap_or(None);
    SetupHardwareResponse {
        system,
        gpu_detected,
        cuda_available,
        vulkan_available,
        backend: backend.to_string(),
        p2p_discovery_available: std::net::UdpSocket::bind("0.0.0.0:0").is_ok(),
        public_ipv6_available: suggested_ip.as_deref().is_some_and(|ip| ip.contains(':')),
        p2p_port: cfg.p2p_port,
        default_model_dir: crate::config::default_model_dir()
            .to_string_lossy()
            .into_owned(),
        default_shard_dir: crate::config::default_shard_dir()
            .to_string_lossy()
            .into_owned(),
        shard_max_gb: cfg.shard_max_gb(),
        thermal_limit_c: cfg.thermal.limit_c,
        ram_reserve_pct: cfg.resources.ram_reserve_pct,
        cpu_reserve_pct: cfg.resources.cpu_reserve_pct,
        model_dirs: cfg
            .model_dir_paths()
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        shard_dir: cfg.shard_dir_path().to_string_lossy().into_owned(),
        node_name: cfg.node_name.clone(),
        network: cfg.network.clone(),
        public_directory,
    }
}

pub async fn get_setup_hardware(State(state): State<SetupState>) -> impl IntoResponse {
    let public_directory = state
        .database
        .public_directory_settings()
        .ok()
        .flatten()
        .unwrap_or_default()
        .effective_with_env()
        .map(|settings| settings.replicas)
        .unwrap_or_default();
    Json(setup_hardware(state.config, public_directory).await)
}

/// The wizard's reads of the offline city database; same answers as the
/// operator routes in `network.rs`.
pub async fn get_setup_geo_countries() -> Response {
    super::network::geo_countries_response()
}

pub async fn get_setup_geo_cities(Query(query): Query<super::network::GeoCitiesQuery>) -> Response {
    super::network::geo_cities_response(query)
}

pub async fn get_setup_geo_nearest(
    Query(query): Query<super::network::GeoNearestQuery>,
) -> Response {
    super::network::geo_nearest_response(query)
}

pub fn reference_models() -> Vec<SetupModel> {
    [
        ("Qwen/Qwen2.5-7B-Instruct-GGUF", "Qwen 2.5 7B", 4.7, 8.0),
        (
            "bartowski/Llama-3.2-3B-Instruct-GGUF",
            "Llama 3.2 3B",
            2.0,
            4.0,
        ),
        ("unsloth/gemma-3-4b-it-GGUF", "Gemma 3 4B", 3.1, 5.0),
    ]
    .into_iter()
    .map(|(repo_id, name, size_gb, memory_gb)| SetupModel {
        id: repo_id.to_string(),
        name: name.to_string(),
        source: "huggingface".to_string(),
        repo_id: Some(repo_id.to_string()),
        path: None,
        size_gb: Some(size_gb),
        quantization: Some("GGUF · reference".to_string()),
        memory_gb: Some(memory_gb),
        installed: false,
        recommended: name.contains("3B") || name.contains("4B"),
    })
    .collect()
}

pub async fn get_setup_models(State(config): State<AuthState>) -> impl IntoResponse {
    let (model_dirs, shard_dir) = {
        let cfg = config.read().await;
        (cfg.model_dir_paths(), cfg.shard_dir_path())
    };
    let scan_dirs = model_dirs.clone();
    let catalog =
        tokio::task::spawn_blocking(move || crate::catalog::discover(&scan_dirs, &shard_dir))
            .await
            .unwrap_or_else(|_| crate::catalog::discover(&[], std::path::Path::new(".")));
    let mut models = catalog
        .models
        .into_iter()
        .map(|model| {
            let size_gb = model.size_bytes as f64 / 1_073_741_824.0;
            SetupModel {
                id: model.id,
                name: model.name,
                source: "local".to_string(),
                repo_id: None,
                path: Some(model.path),
                size_gb: Some(size_gb),
                quantization: model.quant,
                memory_gb: Some((size_gb * 1.15).max(size_gb)),
                installed: true,
                recommended: false,
            }
        })
        .collect::<Vec<_>>();
    models.extend(reference_models());
    Json(SetupModelsResponse {
        models,
        model_dirs: model_dirs
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        default_model_dir: crate::config::default_model_dir()
            .to_string_lossy()
            .into_owned(),
        default_shard_dir: crate::config::default_shard_dir()
            .to_string_lossy()
            .into_owned(),
    })
}

pub async fn get_setup_health(
    State(state): State<SetupState>,
    Json(request): Json<SetupHealthRequest>,
) -> impl IntoResponse {
    let hardware = setup_hardware(state.config.clone(), Vec::new()).await;
    let firewall = {
        let config = state.config.read().await;
        crate::windows_firewall::setup_check(&state.database, config.p2p_port)
    };
    Json(SetupHealthResponse {
        gpu_detected: hardware.gpu_detected,
        cuda_working: hardware.cuda_available,
        vulkan_working: hardware.vulkan_available,
        configuration_ready: request.configuration_ready,
        p2p_discovery_working: hardware.p2p_discovery_available,
        public_ipv6_enabled: hardware.public_ipv6_available,
        firewall_allowed: firewall.allowed,
        firewall_supported: firewall.supported,
    })
}

/// A name a network can carry, from this machine's hostname.
fn local_network_name(hostname: &str) -> String {
    let name: String = hostname
        .trim()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(64)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        brand_network_fallback()
    } else {
        name.to_string()
    }
}

fn brand_network_fallback() -> String {
    format!("{}-local", crate::brand::slug())
}

/// The settings a machine's own network starts with: private, closed and on
/// its own relays, so it stands alone until its principal opens it
/// (network settings remodel spec, 3).
pub(crate) fn new_local_network_settings(name: &str) -> crate::config::NetworkSettings {
    crate::config::NetworkSettings {
        public_name: name.to_string(),
        listing: crate::config::NetworkListing::Private,
        admission: crate::config::Admission::Closed,
        connections: crate::config::Connections::OwnRelays,
        ..Default::default()
    }
}

/// Gives a machine without a network one of its own, with no question asked:
/// this node is its admin, the network is named after the host, and it is
/// private and closed (`new_local_network_settings`), so it stands alone:
/// nothing is announced and nothing lists it. The operator renames it and
/// opens it later, in Network settings. `config` is either blank or the preference
/// shell left by leaving a network; machine preferences in it are kept.
///
/// A trust root found on disk here belongs to a network whose configuration is
/// gone, so this node can no longer take part in it. It is never overwritten
/// or deleted: it is moved to `setup-backups/<date>/` and the node goes on
/// with a network of its own.
pub async fn bootstrap_local_network(
    mut config: crate::config::Config,
    database: &crate::db::PomDb,
) -> anyhow::Result<crate::config::Config> {
    let name = match config.node_name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => local_network_name(name),
        _ => local_network_name(&sysmon::sample().await.hostname),
    };
    let network = new_local_network_settings(&name);
    crate::config::validate_network_settings(&network)?;
    let password_hash = tokio::task::spawn_blocking(|| {
        crate::auth::hash_admin_password(crate::auth::DEFAULT_ADMIN_PASSWORD)
    })
    .await
    .context("hash the default password")??;
    // The network's authority is founded on this machine's key at startup
    // (`network_authority::ensure_own_network`), with the card signed from
    // these settings.
    config.profile = crate::profile::NodeProfile::Admin;
    config.setup_pending = false;
    // Same exposure the wizard leaves: reachable on the network behind the
    // default password, which the panel asks to change on first use.
    config.admin_exposure = crate::config::AdminExposure::Network;
    config.admin_access_token = Some(password_hash);
    config.admin_password_default = true;
    config.connection_key = fresh_connection_key();
    config.bootstrap_nodes.clear();
    config.advertise_addr = None;
    config.network = network;
    if config.model_dirs.is_none() {
        config.model_dirs = Some(vec![crate::config::default_model_dir()
            .to_string_lossy()
            .into_owned()]);
    }
    if config.shard_dir.is_none() {
        config.shard_dir = Some(
            crate::config::default_shard_dir()
                .to_string_lossy()
                .into_owned(),
        );
    }
    config.save()?;
    for (dir, error) in config.create_default_storage_dirs() {
        warn!(
            "could not create the default folder {}: {error}",
            dir.display()
        );
    }
    if let Err(error) = database.save_network_settings(&config.network) {
        warn!("could not save the network details in the database: {error:#}");
    }
    Ok(config)
}

// ── Helpers ──────────────────────────────────────────────────────────────────

/// A blob of the Ollama store: `<root>/blobs/sha256-...`, with `<root>/manifests`
/// beside it.
///
/// The manifest is what names the model, and it is not rewritten when the blob
/// is deleted from outside. Checking for the neighbouring `manifests/` matters
/// because the LM Studio library also has a `blobs/` folder - empty (see
/// `catalog::detect_source`).
pub(super) fn is_ollama_blob(path: &std::path::Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if parent.file_name().and_then(|n| n.to_str()) != Some("blobs") {
        return false;
    }
    parent
        .parent()
        .map(|root| root.join("manifests").is_dir())
        .unwrap_or(false)
}

#[derive(Debug, Deserialize)]
pub struct DeleteRequest {
    pub path: String,
    /// Without this, warnings become 409 and nothing is deleted.
    #[serde(default)]
    pub force: bool,
}

/// Deletes a GGUF from this machine's disk.
///
/// It warns but does not prevent: whoever operates decides. What is not done
/// is silently deleting something that is live - the response names what
/// holds the file.
pub(super) async fn delete_model(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(req): Json<DeleteRequest>,
) -> Response {
    let path = match std::path::Path::new(&req.path).canonicalize() {
        Ok(p) => p,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": format!("file not found: {}", req.path) })),
            )
                .into_response()
        }
    };

    // A model file and nothing else: a GGUF (the gate that governs what
    // leaves the machine) or an image model file of the catalog.
    let model_dirs = state.auth.read().await.model_dir_paths();
    if let Err(e) = ensure_deletable_model(&path, &model_dirs) {
        return bad_request(e);
    }

    let size = tokio::fs::metadata(&path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let mut warnings = Vec::new();

    // Files a remote membership brought (plan task 5.3): that network's
    // admins delete only their own; this machine's operator is warned.
    let root = crate::config::project_root();
    let target_text = path.to_string_lossy().to_string();
    let serving = state.auth.read().await.serving_network.clone();
    let members: Vec<crate::memberships::NetworkId> = match crate::registry::get() {
        Some(registry) => registry.remote_ids(),
        None => Vec::new(),
    };
    let owner = crate::memberships::owner_of_in(&root, &members, &target_text);
    if let Some(network) = &serving {
        if owner.as_ref() != Some(network) {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "reason": "not_owned",
                    "error": "this network may delete only the files it brought to this machine",
                })),
            )
                .into_response();
        }
    } else if let Some(network) = &owner {
        warnings.push(json!({
            "kind": "membership_file",
            "message": format!("this file belongs to network {}, which may still use it", network.short()),
        }));
    }

    // Serving now: deleting the model, one of its multipart files or one of
    // its active sidecars must never be silent.
    if let Some(cfg) = state.runtime.config().await {
        warnings.extend(active_resource_warnings(
            &cfg.model_path,
            cfg.mmproj_path.as_deref(),
            cfg.mtp_draft_path.as_deref(),
            cfg.start_layer,
            cfg.end_layer,
            &path,
        ));
    }

    // In transit: deleting from under a transfer in progress.
    let target = path.to_string_lossy().to_string();
    let in_flight: Vec<String> = state
        .transfers
        .jobs
        .read()
        .await
        .values()
        .filter(|j| j.path == target && (j.state == "running" || j.state == "verifying"))
        .map(|j| j.id.clone())
        .collect();
    for id in &in_flight {
        warnings.push(json!({
            "kind": "transfer",
            "message": format!("there is a transfer in progress with this file (job {id})"),
        }));
    }

    if is_ollama_blob(&path) {
        warnings.push(json!({
            "kind": "ollama_store",
            "message": "this file is inside the Ollama store; deleting it leaves the Ollama manifest orphaned. The right way there is `ollama rm`",
        }));
    }

    if !warnings.is_empty() && !req.force {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "warnings": warnings,
                "path": target,
                "size_bytes": size,
            })),
        )
            .into_response();
    }

    if let Err(e) = tokio::fs::remove_file(&path).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("could not delete: {e}") })),
        )
            .into_response();
    }
    if let Some(network) = &owner {
        let _ = crate::memberships::untag_file_in(&root, network, &target_text);
    }
    info!("🗑️  deleted from disk: {}", path.display());
    Json(json!({ "deleted": true, "path": target, "freed_bytes": size })).into_response()
}

fn active_resource_warnings(
    model_path: &str,
    mmproj_path: Option<&str>,
    mtp_draft_path: Option<&str>,
    start_layer: u32,
    end_layer: u32,
    target: &std::path::Path,
) -> Vec<serde_json::Value> {
    let mut warnings = Vec::new();
    if active_multipart_file(model_path, target) {
        warnings.push(json!({
            "kind": "serving",
            "message": format!(
                "this node is serving layers {start_layer}-{end_layer} from this model; deleting the file takes the model offline"
            ),
        }));
    }
    if mmproj_path.is_some_and(|active| canonical_file_matches(active, target)) {
        warnings.push(json!({
            "kind": "serving",
            "message": "this node is using this file as its active vision projector; deleting it disables image input",
        }));
    }
    if mtp_draft_path.is_some_and(|active| canonical_file_matches(active, target)) {
        warnings.push(json!({
            "kind": "serving",
            "message": "this node is using this file as its active MTP draft; deleting it disables this draft",
        }));
    }
    warnings
}

fn canonical_file_matches(candidate: &str, target: &std::path::Path) -> bool {
    std::path::Path::new(candidate)
        .canonicalize()
        .map(|candidate| candidate == target)
        .unwrap_or(false)
}

/// Match any physical source file, not only the first file selected in the
/// runtime configuration. `declared_split_count` reads only the GGUF header;
/// the source maps the parts without loading their weights.
fn active_multipart_file(model_path: &str, target: &std::path::Path) -> bool {
    if canonical_file_matches(model_path, target) {
        return true;
    }
    if !crate::multipart::declared_split_count(std::path::Path::new(model_path))
        .ok()
        .flatten()
        .is_some_and(|count| count > 1)
    {
        return false;
    }
    crate::multipart::GgufSource::open(std::path::Path::new(model_path))
        .map(|source| {
            source.parts().iter().any(|part| {
                part.path
                    .canonicalize()
                    .map(|part| part == target)
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

/// What the Full models screen may delete: a GGUF, or a file with an image
/// model extension inside one of the whole-model folders. The folder rule
/// keeps a generic extension like `.bin` from reaching any file on disk.
pub(crate) fn ensure_deletable_model(
    path: &std::path::Path,
    model_dirs: &[std::path::PathBuf],
) -> Result<(), String> {
    let gguf = crate::transfer::ensure_gguf(path);
    if gguf.is_ok() {
        return Ok(());
    }
    let inside = model_dirs.iter().any(|dir| {
        dir.canonicalize()
            .map(|dir| path.starts_with(dir))
            .unwrap_or(false)
    });
    if !inside {
        return gguf;
    }
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    // Inside a model folder the extension is enough: a corrupt or cut-short
    // file is exactly the one worth deleting, and the folder is the guard.
    match extension.as_str() {
        "safetensors" | "sft" | "ckpt" | "pt" | "pth" | "bin" if path.is_file() => Ok(()),
        _ => gguf,
    }
}

pub(super) fn bad_request(message: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.into() })),
    )
        .into_response()
}

/// Unused query extractor placeholder kept out of the router; documented here
/// so future filters have an obvious home.
#[allow(dead_code)]
pub(super) type UiQuery = Query<HashMap<String, String>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_an_active_projector_or_mtp_draft_returns_a_serving_warning() {
        let dir = tempfile::tempdir().unwrap();
        let projector = dir.path().join("mmproj.gguf");
        let draft = dir.path().join("mtp.gguf");
        std::fs::write(&projector, b"projector").unwrap();
        std::fs::write(&draft, b"draft").unwrap();

        let projector_warnings = active_resource_warnings(
            "/models/model.gguf",
            Some(projector.to_str().unwrap()),
            None,
            0,
            32,
            &projector,
        );
        assert_eq!(projector_warnings.len(), 1);
        assert!(projector_warnings[0]["message"]
            .as_str()
            .unwrap()
            .contains("active vision projector"));

        let draft_warnings = active_resource_warnings(
            "/models/model.gguf",
            None,
            Some(draft.to_str().unwrap()),
            0,
            32,
            &draft,
        );
        assert_eq!(draft_warnings.len(), 1);
        assert!(draft_warnings[0]["message"]
            .as_str()
            .unwrap()
            .contains("active MTP draft"));
    }

    #[test]
    fn unified_apple_gpu_is_not_reported_as_a_dedicated_setup_gpu() {
        let apple = sysmon::GpuStat {
            index: 0,
            name: "Apple M4".into(),
            vendor: sysmon::GpuVendor::Apple,
            vram_total_mb: None,
            vram_used_mb: Some(128.0),
            vram_used_pct: None,
            utilization_pct: Some(5.0),
            power_watts: None,
            temperature_c: None,
        };
        let nvidia = sysmon::GpuStat {
            vendor: sysmon::GpuVendor::Nvidia,
            ..apple.clone()
        };

        assert!(!setup_gpu_detected(std::slice::from_ref(&apple)));
        assert!(setup_gpu_detected(std::slice::from_ref(&nvidia)));
    }

    #[test]
    fn reference_models_are_marked_as_remote_and_not_installed() {
        let references = reference_models();
        assert!(!references.is_empty());
        assert!(references.iter().all(|model| {
            model.source == "huggingface"
                && !model.installed
                && model
                    .repo_id
                    .as_deref()
                    .is_some_and(|repo| repo.contains('/'))
        }));
    }
}
