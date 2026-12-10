//! Discovery of GGUF models already installed on this machine.
//!
//! Two kinds of directory, and the difference is what lives in them:
//!
//! * **whole models** — every directory in `Config::model_dirs`. Until the
//!   operator edits that list it is [`default_model_dirs`]: the LM Studio and
//!   Ollama libraries found on this machine, which is what the scan always did.
//!   Each directory is read according to what it *is* (see [`detect_source`]),
//!   so a plain folder of `.gguf` files works as well as an Ollama blob store.
//! * **slices** — one directory, `Config::shard_dir`, default
//!   `<project_root>/models`. It is where local slicing writes, where received
//!   files land, and the only place a peer may pull from.
//!
//! Nothing here reads a fixed path any more: moving every GGUF to
//! `/Volumes/sdcard/models` is a configuration change, not a code change.
//!
//! Library layouts recognised automatically:
//!
//! * **LM Studio** — home from `$LMSTUDIO_HOME`, then `~/.lmstudio-home-pointer`,
//!   then `~/.lmstudio`; the directory is `downloadsFolder` in
//!   `<home>/settings.json` when that path exists, else `<home>/models`. On
//!   Linux every `/home/*/.lmstudio` and `/root/.lmstudio` is also considered,
//!   because the peer typically runs as a different user than the one that
//!   installed LM Studio.
//! * **Ollama** — `$OLLAMA_MODELS`, then `~/.ollama/models`, plus the service
//!   locations on Linux. Weights are blobs addressed by digest, so the friendly
//!   name is recovered by reading the manifest tree.

use crate::gguf::{self, GgufInfo, ModelCapabilityEvidence};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::OnceLock;
use tracing::debug;

/// Deepest directory level walked when looking for `.gguf` files.
const MAX_WALK_DEPTH: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelSource {
    LmStudio,
    Ollama,
    /// The slice directory — the only source a peer is allowed to pull from.
    Local,
    /// Any other configured directory of `.gguf` files.
    Folder,
}

impl ModelSource {
    pub fn label(&self) -> &'static str {
        match self {
            ModelSource::LmStudio => "LM Studio",
            ModelSource::Ollama => "Ollama",
            ModelSource::Local => "Local",
            ModelSource::Folder => "Pasta",
        }
    }
}

/// Filesystem identity of the metadata generation already applied to a model.
///
/// This is deliberately not serialized. It only coordinates the in-process
/// catalog cache across inventory generations; the strong source hash belongs
/// to transfer verification, never to the metadata path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct MetadataIdentity {
    pub(crate) path: String,
    pub(crate) size: u64,
    pub(crate) mtime: u64,
}

/// One GGUF file found on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredModel {
    /// Stable identifier, unique per machine.
    pub id: String,
    /// Human-friendly name — the Ollama tag, or publisher/repo for LM Studio.
    pub name: String,
    pub source: ModelSource,
    pub source_label: &'static str,
    /// Absolute path of the `.gguf` file.
    pub path: String,
    /// Preferred adjacent llama.cpp multimodal projector. This is a UI
    /// suggestion, not a persisted binding: deployment may choose another
    /// compatible candidate from `mmproj_candidates`.
    #[serde(default)]
    pub mmproj_path: Option<String>,
    /// All adjacent projectors compatible by GGUF header identity/dimensions.
    /// No source payload hash is read to build this list.
    #[serde(default)]
    pub mmproj_candidates: Vec<String>,
    /// Reason why the catalog could not suggest a projector for this model.
    #[serde(default)]
    pub mmproj_reason: Option<String>,
    /// Identity names from the header, kept only in memory to relate
    /// slices to the logical model without exposing duplicated metadata in the API.
    #[serde(skip)]
    pub(crate) identity_names: Vec<String>,
    pub size_bytes: u64,
    /// True when the source GGUF declares a tensor-split set with more than
    /// one part. The catalog exposes only the first part as the selectable
    /// model, because the set is one logical source.
    #[serde(default)]
    pub multipart: bool,
    /// Physical parts that make up a multipart source, in split order.
    #[serde(default)]
    pub multipart_parts: Vec<MultipartPart>,
    /// Concrete reason a declared multipart source cannot currently be used.
    #[serde(default)]
    pub multipart_error: Option<String>,
    /// Terminal error reading this file's header in this generation of the
    /// catalog. A broken model does not keep the others from showing up.
    #[serde(default)]
    pub metadata_error: Option<String>,
    /// Identity of the file for which the metadata fields below were read.
    /// Kept in memory so a refreshed inventory can reuse completed work.
    #[serde(skip)]
    pub(crate) metadata_identity: Option<MetadataIdentity>,
    pub architecture: Option<String>,
    /// `<arch>.embedding_length`: the width a sidecar (projector or MTP draft)
    /// has to match to belong to this model.
    #[serde(default)]
    pub embedding_length: Option<u32>,
    /// `<arch>.context_length`: the largest context the model declares, the
    /// ceiling of a deployment's `n_ctx` (`splitter::read_context_length`).
    #[serde(default)]
    pub context_length: Option<u32>,
    /// True only when the GGUF header reports more than one expert.
    #[serde(default)]
    pub is_moe: bool,
    /// Layers of the *whole* model (shards report the original count).
    pub total_layers: Option<u32>,
    /// Quantisation tag parsed from the filename, e.g. "Q4_K_M".
    pub quant: Option<String>,
    /// `Some((start, end))` when this file is a slice of a bigger model.
    pub shard_range: Option<(u32, u32)>,
    /// Shards of the same model share this key.
    pub shard_group: Option<String>,
    /// sha256 of the part, when this file is a content-addressed part
    /// (`<sha256>.gguf`). It is the identity that crosses machines: two
    /// nodes with the same hash have, byte for byte, the same file.
    pub sha256: Option<String>,
    /// The label of the model this part came from, as the `.pom` stores it.
    /// `None` on a file that belongs to no manifest.
    #[serde(default)]
    pub model_label: Option<String>,
    /// The manifest of the original model that produced this part.
    #[serde(default)]
    pub pom_id: Option<String>,
    /// True when the file is a Tensor Parallelism shard, not a layer slice.
    #[serde(default)]
    pub tensor_parallel: bool,
    /// Rank metadata from the unified manifest, when this is a TP shard.
    #[serde(default)]
    pub tp_rank: Option<u32>,
    #[serde(default)]
    pub tp_size: Option<u32>,
    /// Capability evidence derived from the GGUF header. The structural
    /// confirmation through the tensor table stays in the readers that need
    /// it, outside the catalog's general scan.
    #[serde(default)]
    pub capabilities: Option<ModelCapabilityEvidence>,
    /// `Some("safetensors")` for a Hugging Face model folder (`path` is the
    /// folder: `config.json` and its `*.safetensors`), which only a plugin
    /// engine that names the format runs; the descriptor's own `format` for a
    /// model package folder (`describe_package_folder`), which only a service
    /// that lists it in `folder_formats` runs; absent for a GGUF, every other
    /// entry. `architecture` is then the folder's `model_type` (or the
    /// descriptor's `architecture`).
    /// engine that names the format runs; absent for a GGUF, every other
    /// entry. `architecture` is then the folder's `model_type`.
    /// `Some("basalt")` for a Basalt pack (one `*.basalt` file), described
    /// from its `meta` section's `gguf_kv`; only a plugin engine whose
    /// `basalt_architectures` names its architecture runs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultipartPart {
    pub index: u32,
    pub path: String,
    pub bytes: u64,
    pub tensor_count: u64,
}

impl DiscoveredModel {
    pub fn is_shard(&self) -> bool {
        self.shard_range.is_some()
    }

    pub fn is_tensor_parallel(&self) -> bool {
        self.tensor_parallel
    }
}

/// A set of slices that together (may) cover one model.
#[derive(Debug, Clone, Serialize)]
pub struct ShardSet {
    /// The manifest's key: `<model>-<short id>`, the same name as the folder
    /// on disk. Alternatives of the same model share this set.
    pub group: String,
    /// The model's label, for the screen. The `group` identifies; this is what
    /// is read. Empty on a slice without a manifest.
    #[serde(default)]
    pub model_label: String,
    /// Projector adjacent to a shard or to the whole model that originated it.
    /// The path is local to this peer and is only used by the pipeline head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mmproj_path: Option<String>,
    /// Compatible projectors inherited from the whole model or found in the slices.
    #[serde(default)]
    pub mmproj_candidates: Vec<String>,
    /// Actionable reason when no association could be proven.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mmproj_reason: Option<String>,
    /// The hash of the original model. Identification, not a name.
    #[serde(default)]
    pub pom_id: String,
    pub total_layers: Option<u32>,
    /// True when the total came from the slices' own coverage rather than from
    /// `pom.original_block_count`. Old slices carry no such metadata.
    pub total_layers_inferred: bool,
    /// Pipeline layer parts from the manifest's `parts` array.
    pub shards: Vec<DiscoveredModel>,
    /// Tensor-parallel ranks from the manifest's `tp_parts` array.
    pub tp_parts: Vec<DiscoveredModel>,
    /// True when the slices cover 0..total_layers with no gap or overlap.
    pub complete: bool,
}

/// Everything found on this machine, plus where we looked.
#[derive(Debug, Clone, Serialize)]
pub struct Catalog {
    pub models: Vec<DiscoveredModel>,
    pub shard_sets: Vec<ShardSet>,
    /// Directories actually scanned — shown in the UI so an empty list is
    /// explainable rather than mysterious.
    pub scanned: Vec<ScannedRoot>,
    /// False while the GGUF headers are being enriched asynchronously.
    pub metadata_complete: bool,
    /// Vision projectors and MTP drafts found under the scanned roots. Filled
    /// with the headers, by `enrich`.
    #[serde(default)]
    pub sidecars: Vec<Sidecar>,
    /// Image model files (safetensors and the other formats ComfyUI loads)
    /// in the whole-model folders, with their category. Filled beside the
    /// sidecars by the inventory (`image_catalog`).
    #[serde(default)]
    pub image_files: Vec<crate::image_catalog::ImageModelFile>,
    /// Where `enrich` looks for sidecars: the slice folder and the GGUF
    /// libraries `discover_fast` scanned. Not serialized.
    #[serde(skip)]
    pub(crate) sidecar_roots: Vec<PathBuf>,
}

/// What a sidecar is for. A projector loads on the pipeline head; an MTP
/// draft loads on the tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidecarKind {
    Mmproj,
    Mtp,
}

/// A vision projector or an external MTP draft found on disk.
///
/// Sidecars are not models: they cannot be sliced or served alone. They are
/// listed apart so a model can be linked to one wherever it lives - the folder
/// of another quantization, the root of a library - and so a deployment can
/// find (or copy) it on the machine that loads it. `file_name` + `size_bytes`
/// is the identity that crosses machines; `path` is only valid here.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Sidecar {
    pub kind: SidecarKind,
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    /// `clip` for a projector; the model architecture for an MTP draft.
    pub architecture: Option<String>,
    /// `clip.vision.projection_dim` for a projector, `<arch>.embedding_length`
    /// for an MTP draft: the width the model has to have.
    pub dim: Option<u32>,
    pub general_name: Option<String>,
    pub quant: Option<String>,
}

impl Sidecar {
    /// Whether this sidecar can serve a model with this architecture and
    /// embedding width. A projector only has to match the width; an MTP draft
    /// also has to share the architecture, because its blocks run inside it.
    pub fn compatible_with(
        &self,
        architecture: Option<&str>,
        embedding_length: Option<u32>,
    ) -> bool {
        let Some(width) = embedding_length else {
            return false;
        };
        if self.dim != Some(width) {
            return false;
        }
        match self.kind {
            SidecarKind::Mmproj => true,
            SidecarKind::Mtp => {
                let drafts_for = match self.architecture.as_deref() {
                    Some(DSPARK_ARCHITECTURE) => Some("deepseek41"),
                    other => other,
                };
                architecture.is_some() && drafts_for == architecture
            }
        }
    }
}

/// How a model gets a sidecar of one kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidecarMode {
    /// A file, by `file_name` + `size_bytes`.
    File,
    /// The model GGUF carries it (`nextn` for MTP). Never valid for vision.
    Embedded,
    /// The operator said this model has none.
    None,
}

/// The operator's choice of sidecar for one model, kept on the principal.
///
/// `model_key` is the model label: the `model_label` of a slice set and the
/// `name` of a whole model are the same string, so one link serves the model
/// whether it is deployed whole or sliced. The file is named by name + size,
/// never by path, because each machine keeps it somewhere else.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SidecarLink {
    pub model_key: String,
    pub kind: SidecarKind,
    pub mode: SidecarMode,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub updated_by: String,
}

impl SidecarLink {
    /// Refuses a link that cannot be resolved: a file without its identity,
    /// or vision "embedded", which no GGUF provides.
    pub fn validate(&self) -> Result<(), String> {
        if self.model_key.trim().is_empty() {
            return Err("link without a model".into());
        }
        match self.mode {
            SidecarMode::File
                if self
                    .file_name
                    .as_deref()
                    .is_none_or(|name| name.trim().is_empty())
                    || self.size_bytes.is_none() =>
            {
                Err("file link without a name or size".into())
            }
            SidecarMode::Embedded if self.kind == SidecarKind::Mmproj => {
                Err("vision is not embedded in the GGUF; choose a projector".into())
            }
            _ => Ok(()),
        }
    }
}

/// A sidecar named the way it crosses machines: each machine keeps it in its
/// own folder, so name + size is the identity and the path is resolved locally.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidecarFile {
    pub file_name: String,
    pub size_bytes: u64,
}

/// This machine's copy of a sidecar, read from disk now rather than from the
/// catalog cache: a file copied a moment ago has to be found.
pub(crate) fn find_local_sidecar(
    roots: &[PathBuf],
    kind: SidecarKind,
    file: &SidecarFile,
) -> Option<String> {
    discover_sidecars(roots).into_iter().find_map(|sidecar| {
        (sidecar.kind == kind
            && sidecar.file_name == file.file_name
            && sidecar.size_bytes == file.size_bytes)
            .then_some(sidecar.path)
    })
}

/// An MTP draft carries only the `nextn` block and a few tensors; a model with
/// embedded `nextn` carries every block. The observed draft has 34 tensors and
/// the smallest dense model with `nextn` has hundreds.
const MTP_DRAFT_MAX_TENSORS: u64 = 256;
/// The architecture of DeepSeek-V4.1's DSpark drafter.
const DSPARK_ARCHITECTURE: &str = "dflash";

/// What a GGUF is, when it is a sidecar. Read from the header, with the name
/// only as a hint: the observed MTP draft calls itself `Ckpt_Q38`.
///
/// A slice cut by POM is never a draft, however few tensors it has: a short
/// tail range of a model with `nextn` (13 layers, 177 tensors) has exactly the
/// shape of one, and treating it as a sidecar dropped a slice that had just
/// been cut from the catalog. The `pom.start_layer`/`pom.end_layer` the
/// splitter writes (`shard_range`) are what tells them apart.
pub(crate) fn sidecar_kind(filename: &str, info: &GgufInfo) -> Option<SidecarKind> {
    let lower = filename.to_ascii_lowercase();
    if info.architecture.as_deref() == Some("clip") || lower.contains("mmproj") {
        return Some(SidecarKind::Mmproj);
    }
    let draft_shaped = info.nextn_predict_layers.is_some_and(|layers| layers > 0)
        && info.shard_range.is_none()
        && info.split_count.unwrap_or(1) <= 1
        && info.tensor_count > 0
        && info.tensor_count <= MTP_DRAFT_MAX_TENSORS;
    // A DSpark drafter (`dflash`) is a draft whatever its name says: it runs nothing on its own.
    let dspark = info.architecture.as_deref() == Some(DSPARK_ARCHITECTURE);
    (lower.starts_with("mtp-") || draft_shaped || dspark).then_some(SidecarKind::Mtp)
}

/// Every sidecar under these roots. Header reads go through the same cache as
/// the catalog, so a second pass over the same files costs a `stat` each.
pub(crate) fn discover_sidecars(roots: &[PathBuf]) -> Vec<Sidecar> {
    let mut files = Vec::new();
    for root in roots {
        if root.is_dir() {
            find_gguf(root, 0, &mut files);
        }
    }
    files.sort();
    files.dedup();
    let mut sidecars = Vec::new();
    for path in files {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Ok(info) = cached_info(&path, meta.len(), file_mtime_fingerprint(&meta)) else {
            continue;
        };
        let Some(kind) = sidecar_kind(&file_name, &info) else {
            continue;
        };
        let dim = match kind {
            SidecarKind::Mmproj => info.projector_projection_dim,
            SidecarKind::Mtp => info.embedding_length,
        };
        sidecars.push(Sidecar {
            kind,
            path: path.to_string_lossy().into_owned(),
            quant: parse_quant(&file_name),
            file_name,
            size_bytes: meta.len(),
            architecture: info.architecture.clone(),
            dim,
            general_name: info.name.clone(),
        });
    }
    sidecars
}

#[derive(Debug, Clone, Serialize)]
pub struct ScannedRoot {
    pub source: ModelSource,
    pub path: String,
    pub exists: bool,
    pub found: usize,
}

// ── GGUF header cache ────────────────────────────────────────────────────────
// The UI polls the catalog; re-reading every header each time is wasteful.
// Keyed by path + mtime + size so an edited file is re-read.

type HeaderKey = (String, u64, u64);

fn header_cache() -> &'static Mutex<HashMap<HeaderKey, Result<GgufInfo, String>>> {
    static CACHE: OnceLock<Mutex<HashMap<HeaderKey, Result<GgufInfo, String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_info(path: &Path, size: u64, mtime: u64) -> Result<GgufInfo, String> {
    let key = (path.to_string_lossy().into_owned(), size, mtime);
    if let Some(hit) = header_cache()
        .lock()
        .ok()
        .and_then(|c| c.get(&key).cloned())
    {
        return hit;
    }
    let info = gguf::read_info(path).map_err(|error| format!("{error:#}"));
    if let Ok(mut c) = header_cache().lock() {
        c.insert(key, info.clone());
    }
    info
}

// ── Path resolution ──────────────────────────────────────────────────────────

/// The user's directory, the way each system calls it.
///
/// On Windows there is no `HOME`: the one that answers is `USERPROFILE`. Without
/// this the catalog found neither LM Studio nor Ollama on that machine and the
/// Models screen came back empty, with nothing to explain why.
pub(crate) fn home_dir() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("HOME") {
        return Some(PathBuf::from(h));
    }
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

/// Every plausible LM Studio home on this machine, most specific first.
fn lmstudio_homes() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };

    if let Some(env) = std::env::var_os("LMSTUDIO_HOME") {
        push(PathBuf::from(env));
    }

    if let Some(home) = home_dir() {
        // The pointer file holds the path LM Studio is actually using. It can go
        // stale (it survives a home that was removed), so it is a hint, not law.
        if let Ok(txt) = std::fs::read_to_string(home.join(".lmstudio-home-pointer")) {
            let p = PathBuf::from(txt.trim());
            if p.is_dir() {
                push(p);
            }
        }
        push(home.join(".lmstudio"));
        // Pre-0.3 layout.
        push(home.join(".cache").join("lm-studio"));
    }

    // The peer often runs as root while LM Studio was installed by a desktop
    // user, so root's own home has nothing. Look inside the other homes too —
    // only at `<home>/.lmstudio`, never at every subdirectory of a home.
    if cfg!(target_os = "linux") {
        for home in child_dirs(Path::new("/home")) {
            let candidate = home.join(".lmstudio");
            if candidate.is_dir() {
                push(candidate);
            }
        }
        let root_home = PathBuf::from("/root/.lmstudio");
        if root_home.is_dir() {
            push(root_home);
        }
    }

    out
}

/// The directory LM Studio downloads models into for a given home.
fn lmstudio_models_dir(home: &Path) -> PathBuf {
    // `downloadsFolder` can point at an external volume that is not mounted;
    // only trust it when it is really there.
    if let Ok(txt) = std::fs::read_to_string(home.join("settings.json")) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&txt) {
            if let Some(folder) = v.get("downloadsFolder").and_then(|f| f.as_str()) {
                let p = PathBuf::from(folder);
                if p.is_dir() {
                    return p;
                }
            }
        }
    }
    home.join("models")
}

/// Every plausible Ollama models directory on this machine.
fn ollama_model_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if !out.contains(&p) {
            out.push(p);
        }
    };

    if let Some(env) = std::env::var_os("OLLAMA_MODELS") {
        push(PathBuf::from(env));
    }
    if let Some(home) = home_dir() {
        push(home.join(".ollama").join("models"));
    }
    if cfg!(target_os = "linux") {
        // Installed as a systemd service, Ollama runs as its own user.
        push(PathBuf::from("/usr/share/ollama/.ollama/models"));
        push(PathBuf::from("/var/lib/ollama/.ollama/models"));
        for dir in child_dirs(Path::new("/home")) {
            push(dir.join(".ollama").join("models"));
        }
        push(PathBuf::from("/root/.ollama/models"));
    }

    out
}

fn child_dirs(base: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(base) else {
        return Vec::new();
    };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

// ── Filesystem walking ───────────────────────────────────────────────────────

/// Whether a file name has no extension, so only its content can say it is a
/// GGUF. Hugging Face repositories publish such files (an MTP draft called
/// just `MTP`), and a name like `Qwen3.8-27B-MTP` has a version dot, not an
/// extension - what follows a real extension dot is alphanumeric only.
///
/// Hidden files are temporaries of this process and `sha256-...` is a blob of
/// the Ollama store, which the catalog reads through its manifests; neither
/// is a file the operator named.
pub(crate) fn is_extensionless_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with('.') || name.starts_with("sha256-") {
        return false;
    }
    match name.rsplit_once('.') {
        None => true,
        Some((_, tail)) => !tail.bytes().all(|byte| byte.is_ascii_alphanumeric()),
    }
}

/// The `GGUF` signature in the first four bytes.
fn has_gguf_magic(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut head))
        .is_ok_and(|()| &head == b"GGUF")
}

/// Collect GGUF files under `root`, bounded in depth and skipping the extra
/// parts of multi-part models (only `-00001-of-*` is kept). A file is taken by
/// its `.gguf` extension or, when it has no extension, by its signature.
fn find_gguf(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    let rd = match std::fs::read_dir(root) {
        Ok(rd) => rd,
        Err(error) => {
            debug!(
                path = %root.display(),
                error = %error,
                "ignoring an unreadable directory during model discovery"
            );
            return;
        }
    };
    for entry in rd {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                debug!(
                    path = %root.display(),
                    error = %error,
                    "ignoring an unreadable entry during model discovery"
                );
                continue;
            }
        };
        let path = entry.path();
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(error) => {
                debug!(
                    path = %path.display(),
                    error = %error,
                    "ignoring an entry whose type could not be read during model discovery"
                );
                continue;
            }
        };
        if ft.is_dir() {
            // Completed shared MTP drafts are a cache of the engine, not files
            // of the operator (`llama_engine::mtp_draft`).
            if entry.file_name() == llama_engine::mtp_draft::CACHE_DIR {
                continue;
            }
            // A slicing still running writes its parts here (`pom::scratch_dir`);
            // listed, they were loose `<sha256>.gguf` files with no manifest.
            // The job shows them; they enter the catalog from their final folder.
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with(crate::pom::SCRATCH_PREFIX)
            {
                continue;
            }
            find_gguf(&path, depth + 1, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("gguf")
            || (is_extensionless_name(&entry.file_name().to_string_lossy())
                && has_gguf_magic(&path))
        {
            if is_secondary_part(&path) {
                continue;
            }
            out.push(path);
        }
    }
}

/// True for `…-00002-of-00003.gguf` and later — llama.cpp loads the whole set
/// from part one, so listing the rest would just be noise.
fn is_secondary_part(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let parts: Vec<&str> = stem.rsplitn(4, '-').collect();
    // rsplitn yields reversed: [total, "of", index, rest…]
    if parts.len() < 3 || parts[1] != "of" {
        return false;
    }
    match parts[2].parse::<u32>() {
        Ok(n) => n > 1,
        Err(_) => false,
    }
}

// ── Name / quantisation parsing ──────────────────────────────────────────────

/// Pull a quantisation tag such as `Q4_K_M`, `IQ3_XXS` or `BF16` from a filename.
///
/// It only makes sense in the name of a whole model. A part is named by its
/// hash, which has no tag to find - its quantization comes from the `.pom`,
/// which copied it from here at slicing time.
pub fn parse_quant(filename: &str) -> Option<String> {
    let stem = filename.trim_end_matches(".gguf").to_string();

    for raw in stem.split(['-', '.', '_']) {
        let up = raw.to_ascii_uppercase();
        if up == "BF16" || up == "F16" || up == "F32" {
            return Some(up);
        }
        let looks_quant = (up.starts_with('Q') && up.len() >= 2 && up[1..2].parse::<u8>().is_ok())
            || (up.starts_with("IQ") && up.len() >= 3 && up[2..3].parse::<u8>().is_ok());
        if looks_quant {
            // Re-attach the suffix parts that belong to the tag (K_M, XXS…),
            // which are separated by '_' in every GGUF naming convention.
            let idx = stem.to_ascii_uppercase().find(&up)?;
            let tag: String = stem[idx..]
                .split(['-', '.'])
                .next()
                .unwrap_or(&up)
                .to_ascii_uppercase();
            return Some(tag);
        }
    }
    None
}

// ── Building the catalog ─────────────────────────────────────────────────────

/// What the `.pom` says about a file that is part of a slicing.
///
/// It is the source of truth of a part's identity: model name, layer
/// range and total. The file itself is named by its hash - and a hash is not
/// the name of anything an operator needs to read.
#[derive(Debug, Clone)]
pub struct PartContext {
    pub model_label: String,
    pub total_layers: u32,
    pub start_layer: u32,
    pub end_layer: u32,
    pub sha256: String,
    pub pom_id: String,
    /// Identifies the manifest: `<model>-<short id>`, the same name as the folder.
    /// It is the key by which the alternative slices are grouped.
    pub run_key: String,
    /// Quantization of the source model, copied by the slicer into the manifest.
    /// A part's name is the hash, so there is nowhere to deduce it from.
    pub quant: Option<String>,
    pub tensor_parallel: bool,
    pub tp_rank: Option<u32>,
    pub tp_size: Option<u32>,
}

impl PartContext {
    /// What this part is called on the screen: the model and the layers it carries.
    ///
    /// **Never the hash.** The file name is the content because that solves
    /// identity across machines; to a reader, `a3de…f1.gguf` says neither
    /// which model it is from nor which piece of it. The hash stays in `sha256`,
    /// for whoever needs to match two copies.
    pub fn display_name(&self) -> String {
        format!(
            "{} · L{}-{}",
            self.model_label, self.start_layer, self.end_layer
        )
    }
}

fn describe(
    path: &Path,
    name: String,
    source: ModelSource,
    part: Option<&PartContext>,
) -> Option<DiscoveredModel> {
    let meta = std::fs::metadata(path).ok()?;
    let size_bytes = meta.len();
    // A GGUF header alone is a few hundred bytes; anything this small is junk.
    if size_bytes < 1024 {
        return None;
    }
    let filename = path.file_name()?.to_string_lossy().into_owned();

    // Projector sidecars (`mmproj-*`, architecture "clip") are not language
    // models - they cannot be sliced or served, so they do not belong in a list
    // of things to run.
    if filename.starts_with("mmproj") {
        return None;
    }

    // MTP draft sidecars (`mtp-*`, e.g. Unsloth's "shared MTP module") reuse
    // the main model's `embed_tokens` and are not complete language models
    // either - see `find_mtp_draft_sibling`.
    if filename.to_ascii_lowercase().starts_with("mtp-") {
        return None;
    }

    // The `.pom` is in charge. The file name is the hash, and a hash says
    // neither which model it is from nor which piece of it it carries; the
    // manifest says both. Without a manifest the file is part of no slicing -
    // it is a GGUF someone left in the folder, and it shows up under its own name.
    let sha256 = part.map(|c| c.sha256.clone()).or_else(|| {
        path.file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| crate::pom::is_sha256_hex(s))
            .map(|s| s.to_string())
    });

    let shard_range = match part {
        Some(c) => Some((c.start_layer, c.end_layer)),
        // Without a manifest, the stamp in the GGUF header still identifies a
        // loose slice - it is what is left of a lost `.pom`.
        None => None,
    };
    // The set's key is the original model's manifest. Slicing the same
    // model twice with different cuts adds alternatives to the same
    // inventory, which is exactly what the planner can choose from.
    let shard_group = part.map(|c| c.run_key.clone());

    // Header-derived layer information is filled by `enrich` after the fast
    // inventory is published. Manifest-backed slices already know their total.
    let total_layers = part.map(|c| c.total_layers);

    // The name the operator reads. On a part it comes from the manifest; without
    // a manifest it is the file name, as it always was.
    let name = match part {
        Some(c) => c.display_name(),
        None => name,
    };

    Some(DiscoveredModel {
        id: format!("{:?}:{}", source, path.display()).to_lowercase(),
        name,
        source,
        source_label: source.label(),
        path: path.to_string_lossy().into_owned(),
        mmproj_path: None,
        mmproj_candidates: Vec::new(),
        mmproj_reason: Some(
            "waiting for the GGUF metadata to be read to validate the projector".into(),
        ),
        identity_names: Vec::new(),
        size_bytes,
        multipart: false,
        multipart_parts: Vec::new(),
        multipart_error: None,
        metadata_error: None,
        metadata_identity: None,
        architecture: None,
        embedding_length: None,
        context_length: None,
        is_moe: false,
        total_layers,
        // On a part the file name is the hash, and a hash has no quantization
        // tag to find: the one that knows is the manifest.
        quant: match part {
            Some(c) => c.quant.clone(),
            None => parse_quant(&filename),
        },
        shard_range,
        shard_group,
        sha256,
        model_label: part.map(|c| c.model_label.clone()),
        pom_id: part.map(|c| c.pom_id.clone()),
        tensor_parallel: part.is_some_and(|c| c.tensor_parallel),
        tp_rank: part.and_then(|c| c.tp_rank),
        tp_size: part.and_then(|c| c.tp_size),
        capabilities: None,
        format: None,
    })
}

#[derive(Debug)]
struct ProjectorResolution {
    path: Option<String>,
    candidates: Vec<String>,
    reason: Option<String>,
}

/// Resolve compatible siblings from header evidence. The first path is only a
/// deterministic UI suggestion; deployment may select any returned candidate.
/// Quantization is never used to select a projector, and no payload hash is read.
fn resolve_mmproj_sibling(model: &Path, model_info: &GgufInfo) -> ProjectorResolution {
    let Some(parent) = model.parent() else {
        return no_projector("the model has no parent directory to look for projectors");
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return no_projector("could not read the model directory to look for projectors");
    };
    let mut projectors = Vec::new();
    let mut sibling_models = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if path == model || !path.is_file() || !extension.eq_ignore_ascii_case("gguf") {
            continue;
        }
        let filename = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        let Ok(info) = cached_info(&path, metadata.len(), file_mtime_fingerprint(&metadata)) else {
            continue;
        };
        let is_projector = info.architecture.as_deref() == Some("clip")
            || filename.to_ascii_lowercase().contains("mmproj");
        if is_projector {
            projectors.push((path, filename, info));
        } else if let Some(dim) = info.embedding_length {
            sibling_models.push((dim, filename, info.identity_names));
        }
    }
    if projectors.is_empty() {
        return no_projector("no GGUF projector was found in this directory");
    }

    let model_name = model
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let mut identity_matches = Vec::new();
    let mut dimension_matches = Vec::new();
    let mut identity_dimension_mismatches = Vec::new();
    for (path, filename, info) in &projectors {
        let dimensions_known =
            model_info.embedding_length.is_some() && info.projector_projection_dim.is_some();
        let dimensions_match = match (model_info.embedding_length, info.projector_projection_dim) {
            (Some(model_dim), Some(projector_dim)) => model_dim == projector_dim,
            _ => true,
        };
        let identity_match = identities_match(&model_info.identity_names, &info.identity_names);
        let filename_match = identities_match(
            &[filename_identity(&model_name, false)],
            &[filename_identity(filename, true)],
        );
        let metadata_conflict = has_identity_evidence(&model_info.identity_names)
            && has_identity_evidence(&info.identity_names)
            && !identity_match;
        if identity_match {
            if dimensions_match {
                identity_matches.push(path.clone());
            } else {
                identity_dimension_mismatches
                    .push((model_info.embedding_length, info.projector_projection_dim));
            }
        } else if !metadata_conflict && filename_match && dimensions_known && dimensions_match {
            // Names corroborate dimensions but are never accepted by themselves.
            dimension_matches.push(path.clone());
        }
    }

    let selected = if !identity_matches.is_empty() {
        identity_matches
    } else if !dimension_matches.is_empty() {
        dimension_matches
    } else {
        // Generic sidecar names remain supported when both dimensions are
        // present and uniquely identify this model among its directory peers.
        let model_name_identities = model_info
            .identity_names
            .iter()
            .cloned()
            .chain(std::iter::once(filename_identity(&model_name, false)))
            .collect::<Vec<_>>();
        let matching_models = model_info.embedding_length.map_or(0, |dimension| {
            1 + sibling_models
                .iter()
                .filter(|(candidate_dim, _, _)| *candidate_dim == dimension)
                .filter(|(_, filename, identities)| {
                    !identities_match(
                        &model_name_identities,
                        &identities
                            .iter()
                            .cloned()
                            .chain(std::iter::once(filename_identity(filename, false)))
                            .collect::<Vec<_>>(),
                    )
                })
                .count()
        });
        if matching_models == 1 {
            projectors
                .iter()
                .filter(|(_, _, info)| {
                    model_info.embedding_length.is_some()
                        && info.projector_projection_dim == model_info.embedding_length
                        && (!has_identity_evidence(&model_info.identity_names)
                            || !has_identity_evidence(&info.identity_names)
                            || identities_match(&model_info.identity_names, &info.identity_names))
                })
                .map(|(path, _, _)| path.clone())
                .collect()
        } else {
            Vec::new()
        }
    };

    if !selected.is_empty() {
        let mut candidates = selected
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        candidates.sort();
        candidates.dedup();
        return ProjectorResolution {
            path: candidates.first().cloned(),
            candidates,
            reason: None,
        };
    }
    if let Some((model_dim, projector_dim)) = identity_dimension_mismatches.first() {
        return no_projector(&format!(
            "the projector identified for this model has an incompatible dimension: the model requires embedding_length={}, but the mmproj declares clip.vision.projection_dim={}; use the compatible projector",
            model_dim.map_or_else(|| "unknown".into(), |value| value.to_string()),
            projector_dim.map_or_else(|| "unknown".into(), |value| value.to_string()),
        ));
    }
    no_projector(
        "could not prove the projector association; confirm general.name/base_model in the GGUFs or unique compatible dimensions, and separate ambiguous models",
    )
}

pub(crate) fn find_verified_mmproj_sibling(model: &Path) -> Result<String, String> {
    let info = gguf::read_info(model)
        .map_err(|error| format!("could not read the GGUF header of the model: {error:#}"))?;
    let resolution = resolve_mmproj_sibling(model, &info);
    resolution.path.ok_or_else(|| {
        resolution
            .reason
            .unwrap_or_else(|| "could not prove the projector association".into())
    })
}

fn no_projector(reason: &str) -> ProjectorResolution {
    ProjectorResolution {
        path: None,
        candidates: Vec::new(),
        reason: Some(reason.to_string()),
    }
}

fn filename_identity(filename: &str, projector: bool) -> String {
    let stem = filename
        .strip_suffix(".gguf")
        .or_else(|| filename.strip_suffix(".GGUF"))
        .unwrap_or(filename);
    let mut value = stem.to_ascii_lowercase();
    if projector {
        value = value.replace("mmproj", " ");
    }
    strip_quant_suffix(&value)
}

fn strip_quant_suffix(value: &str) -> String {
    let Some(quant) = parse_quant(value) else {
        return value.to_string();
    };
    let uppercase = value.to_ascii_uppercase();
    uppercase
        .find(&quant)
        .map(|index| value[..index].to_string())
        .unwrap_or_else(|| value.to_string())
}

fn identities_match(left: &[String], right: &[String]) -> bool {
    left.iter().any(|left| {
        let a = identity_tokens(left);
        right.iter().any(|right| {
            let b = identity_tokens(right);
            if a.is_empty() || b.is_empty() {
                return false;
            }
            let robust_whole_name = |tokens: &[String]| {
                tokens.len() >= 2 || tokens.iter().any(|token| token.len() >= 5)
            };
            if (a == b && robust_whole_name(&a))
                || (b.len() >= 2 && contains_tokens(&a, &b))
                || (a.len() >= 2 && contains_tokens(&b, &a))
            {
                return true;
            }
            let shared = a
                .iter()
                .filter(|token| b.contains(token))
                .collect::<Vec<_>>();
            shared.len() >= 2
        })
    })
}

fn has_identity_evidence(names: &[String]) -> bool {
    names.iter().any(|name| !identity_tokens(name).is_empty())
}

fn contains_tokens(haystack: &[String], needle: &[String]) -> bool {
    needle.len() <= haystack.len()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn identity_tokens(value: &str) -> Vec<String> {
    let stop_words = [
        "base",
        "chat",
        "clip",
        "for",
        "gguf",
        "instruct",
        "mmproj",
        "model",
        "multimodal",
        "projector",
    ];
    strip_quant_suffix(value)
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_ascii_lowercase)
        .filter(|token| {
            !stop_words.contains(&token.as_str())
                && parse_quant(token).is_none()
                && !token.chars().all(|character| character.is_ascii_digit())
        })
        .collect()
}

/// Validate an explicitly persisted projector against the selected GGUF. This
/// catches stale configurations before the inference server is touched.
pub(crate) fn validate_mmproj_pair(model: &Path, projector: &Path) -> anyhow::Result<()> {
    // A Basalt pack carries its projector (`describe_basalt`): only the pack
    // itself is its projector, never a GGUF beside it.
    if model
        .extension()
        .is_some_and(|extension| extension == "basalt")
    {
        anyhow::ensure!(
            projector == model,
            "a Basalt pack reads images through its own projector; choose the pack, not {}",
            projector.display()
        );
        return Ok(());
    }
    let model_info = gguf::read_info(model)
        .map_err(|error| anyhow::anyhow!("could not read the model GGUF: {error:#}"))?;
    let projector_info = gguf::read_info(projector)
        .map_err(|error| anyhow::anyhow!("could not read the mmproj GGUF: {error:#}"))?;
    anyhow::ensure!(
        projector_info.architecture.as_deref() == Some("clip")
            || projector.file_name().is_some_and(|name| name
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("mmproj")),
        "the configured file does not identify itself as a GGUF multimodal projector"
    );
    let dimensions_match = if let (Some(model_dim), Some(projector_dim)) = (
        model_info.embedding_length,
        projector_info.projector_projection_dim,
    ) {
        anyhow::ensure!(
            model_dim == projector_dim,
            "incompatible mmproj: the model requires embedding_length={model_dim}, but the projector declares clip.vision.projection_dim={projector_dim}"
        );
        true
    } else {
        false
    };
    let metadata_identity_match =
        identities_match(&model_info.identity_names, &projector_info.identity_names);
    anyhow::ensure!(
        metadata_identity_match
            || (dimensions_match
                && (!has_identity_evidence(&model_info.identity_names)
                    || !has_identity_evidence(&projector_info.identity_names))),
        "could not prove that this mmproj belongs to the model; associate compatible general.name/base_model metadata and equal GGUF dimensions"
    );
    Ok(())
}

/// A `.gguf` sibling in the same directory whose filename starts with
/// `mtp-`, choosing the closest quantisation when more than one candidate
/// exists. This is separate from the verified projector association above:
/// some architectures ship an MTP draft head ("shared MTP module") instead of
/// embedding `nextn` weights in the main GGUF - see `crate::llm::mtp`.
///
/// The `mtp-` prefix is the convention observed in the wild (e.g. Unsloth's
/// `mtp-Qwen3.8-Flash-Next-shared-Q8_0.gguf`); `mmproj`'s convention is a
/// substring match instead of a prefix because llama.cpp itself only checks
/// `contains`, but no such precedent exists for MTP drafts, so a prefix is
/// used here to avoid false positives on an unrelated model whose name
/// happens to contain "mtp".
pub(crate) fn find_mtp_draft_sibling(model: &Path) -> Option<String> {
    let parent = model.parent()?;
    let model_name = model.file_name()?.to_string_lossy();
    let model_bits = parse_quant_bits(&model_name);
    let mut candidates = std::fs::read_dir(parent)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_string_lossy().into_owned();
            if path == model
                || !path.is_file()
                || !name.to_ascii_lowercase().starts_with("mtp-")
                || !name.to_ascii_lowercase().ends_with(".gguf")
            {
                return None;
            }
            let distance = match (model_bits, parse_quant_bits(&name)) {
                (Some(model_bits), Some(draft_bits)) => model_bits.abs_diff(draft_bits),
                _ => u32::MAX,
            };
            Some((distance, name, path))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    candidates
        .first()
        .map(|(_, _, path)| path.to_string_lossy().into_owned())
}

fn parse_quant_bits(filename: &str) -> Option<u32> {
    let quant = parse_quant(filename)?;
    let digits = quant
        .strip_prefix("IQ")
        .or_else(|| quant.strip_prefix('Q'))
        .or_else(|| quant.strip_prefix('F'))?;
    digits
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()
}

fn file_mtime_fingerprint(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

fn metadata_identity(path: &Path, meta: &std::fs::Metadata) -> MetadataIdentity {
    MetadataIdentity {
        path: path.to_string_lossy().into_owned(),
        size: meta.len(),
        mtime: file_mtime_fingerprint(meta),
    }
}

pub(crate) fn current_metadata_identity(model: &DiscoveredModel) -> Option<MetadataIdentity> {
    let path = Path::new(&model.path);
    let meta = std::fs::metadata(path).ok()?;
    Some(metadata_identity(path, &meta))
}

/// Whether a model's metadata still describes the bytes currently on disk.
pub(crate) fn metadata_is_current(model: &DiscoveredModel) -> bool {
    model
        .metadata_identity
        .as_ref()
        .is_some_and(|expected| current_metadata_identity(model).as_ref() == Some(expected))
}

enum EnrichResult {
    /// The header and optional capability evidence were read successfully.
    Ready,
    /// The file could not be read in this generation. Keep it visible with a
    /// concrete error, and let a later invalidation create a new generation.
    Failed,
    /// The fast scan found an item that is not a runnable model.
    Drop,
}

/// Read the header for one item after the fast inventory is already visible.
fn enrich_model(model: &mut DiscoveredModel) -> EnrichResult {
    if model.format.is_some() {
        // A Hugging Face folder or a Basalt pack: described from its
        // config.json or `meta` section at discovery.
        // Its identity is the folder's own (`current_metadata_identity`), so
        // the catalog sees it as current and does not enrich it again.
        model.metadata_identity = current_metadata_identity(model);
        return EnrichResult::Ready;
    }
    let path = PathBuf::from(&model.path);
    let Some(meta) = std::fs::metadata(&path).ok() else {
        model.metadata_identity = None;
        model.metadata_error = Some(format!("file not found: {}", path.display()));
        return EnrichResult::Failed;
    };
    let identity = metadata_identity(&path, &meta);
    model.metadata_identity = Some(identity);
    model.size_bytes = meta.len();
    if model.size_bytes < 1024 {
        model.metadata_error = Some(format!("GGUF file too small: {} bytes", model.size_bytes));
        return EnrichResult::Failed;
    }
    let filename = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let info = match cached_info(&path, model.size_bytes, file_mtime_fingerprint(&meta)) {
        Ok(info) => info,
        Err(error) => {
            model.metadata_error = Some(format!("could not read the GGUF header: {error}"));
            return EnrichResult::Failed;
        }
    };
    if sidecar_kind(&filename, &info).is_some() {
        return EnrichResult::Drop;
    }

    model.identity_names = info.identity_names.clone();
    let projector = resolve_mmproj_sibling(&path, &info);
    model.mmproj_path = projector.path;
    model.mmproj_candidates = projector.candidates;
    model.mmproj_reason = projector.reason;
    model.architecture = info.architecture.clone();
    model.embedding_length = info.embedding_length;
    model.context_length = crate::splitter::read_context_length(&path).ok().flatten();
    model.is_moe = info.is_moe();
    if let Err(error) = fill_multipart_metadata(model, &path, &info) {
        if info.split_count.unwrap_or(1) > 1 {
            let split_count = info.split_count.unwrap_or_default();
            model.multipart = true;
            model.multipart_parts.clear();
            model.multipart_error = Some(format!(
                "multipart GGUF declares split.count={split_count}, but the set could not be read: {error}. Put all the parts in the same directory and select the first part."
            ));
            // The first physical file is not the model size. Zero makes the UI
            // refuse to present a false byte count until the set is complete.
            model.size_bytes = 0;
        } else {
            model.metadata_error = Some(format!("could not describe the GGUF source: {error:#}"));
            return EnrichResult::Failed;
        }
    } else {
        model.multipart_error = None;
    }
    model.metadata_error = None;
    // The catalog is a header index, not a model validator. Layer count,
    // architecture and the MTP hint are all available in the KV header. The
    // tensor table and payload stay behind the slicing/inference boundaries;
    // scanning tensor names for every model made a slow volume hold
    // `metadata_complete` open for no catalog field that needed it.
    model.capabilities = Some(ModelCapabilityEvidence {
        thinking: info.thinking_capability(),
        mtp: info.nextn_predict_layers.map(|layers| layers > 0),
    });
    if model.shard_range.is_none() {
        model.shard_range = info.shard_range;
        model.total_layers = match model.shard_range {
            Some(_) => info.original_block_count,
            None => info.total_layers(),
        };
    }
    EnrichResult::Ready
}

/// Enrich one already-listed model without walking the rest of the catalog.
///
/// Deployment uses this when the operator has selected a whole model while
/// unrelated files are still waiting for their headers. It deliberately shares
/// the same header-only path as the background catalog task.
pub(crate) fn enrich_selected(model: &mut DiscoveredModel) -> Result<(), String> {
    match enrich_model(model) {
        EnrichResult::Ready => Ok(()),
        EnrichResult::Failed => Err(model
            .metadata_error
            .clone()
            .unwrap_or_else(|| "could not read the GGUF metadata".to_string())),
        EnrichResult::Drop => Err("the file is not a deployable GGUF model".to_string()),
    }
}

fn fill_multipart_metadata(
    model: &mut DiscoveredModel,
    path: &Path,
    info: &GgufInfo,
) -> anyhow::Result<()> {
    let metadata = crate::multipart::catalog_metadata(path, info)?;
    model.multipart = metadata.multipart;
    let source_bytes = metadata.source_bytes;
    model.multipart_parts = metadata
        .parts
        .into_iter()
        .map(|part| MultipartPart {
            index: part.index,
            path: part.path.to_string_lossy().into_owned(),
            bytes: part.bytes,
            tensor_count: part.tensor_count,
        })
        .collect();
    if metadata.multipart {
        model.size_bytes = source_bytes;
    }
    Ok(())
}

/// LM Studio stores models as `<publisher>/<repo>/<file>.gguf`; show that.
fn lmstudio_name(models_dir: &Path, path: &Path) -> String {
    match path.strip_prefix(models_dir) {
        Ok(rel) => {
            let comps: Vec<String> = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            match comps.len() {
                0 => path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                1 => comps[0].clone(),
                _ => format!("{}/{}", comps[0], comps[comps.len() - 2]),
            }
        }
        Err(_) => path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    }
}

/// The libraries this machine already has, used until the operator edits the
/// list. Only directories that really exist are offered: the configuration
/// screen refuses paths that are not there, so proposing a phantom default
/// would hand the user a list they cannot save.
pub fn default_model_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut push = |p: PathBuf| {
        if p.is_dir() && !out.contains(&p) {
            out.push(p);
        }
    };
    if let Some(home) = home_dir() {
        push(home.join(".pom").join("models"));
    }
    for home in lmstudio_homes() {
        push(lmstudio_models_dir(&home));
    }
    for dir in ollama_model_dirs() {
        push(dir);
    }
    out
}

/// What a configured directory turns out to be, decided by looking at it.
///
/// An Ollama store has to be read through its manifests, since the weights are
/// digest-named blobs; LM Studio and anything else are just trees of `.gguf`
/// files — which is exactly what the captain's `/Volumes/sdcard/models` will be.
///
/// LM Studio is checked first on purpose: its model directory also carries
/// `blobs/` and `manifests/`, both empty, so the Ollama layout alone would
/// misread it and the library would silently come back empty.
pub fn detect_source(dir: &Path) -> ModelSource {
    let text = dir.to_string_lossy().to_ascii_lowercase();
    if text.contains("lmstudio") || text.contains("lm-studio") {
        return ModelSource::LmStudio;
    }
    if text.contains(".ollama") || text.ends_with("ollama/models") || is_ollama_store(dir) {
        return ModelSource::Ollama;
    }
    ModelSource::Folder
}

/// A store with manifests *and* blobs in it. Empty directories prove nothing.
fn is_ollama_store(dir: &Path) -> bool {
    let has_entries = |p: PathBuf| {
        std::fs::read_dir(p)
            .map(|mut rd| rd.next().is_some())
            .unwrap_or(false)
    };
    has_entries(dir.join("manifests")) && has_entries(dir.join("blobs"))
}

/// Walk one directory of `.gguf` files.
/// Hugging Face model folders under `dir`: a folder holding `config.json`
/// and at least one `*.safetensors`. Read from the config alone (no weight is
/// opened): `model_type`, layers and context (top level or `text_config`),
/// the quantization method, and the size of the weights.
fn scan_hf_dir(dir: &Path, out: &mut Vec<DiscoveredModel>) {
    let mut folders = Vec::new();
    find_hf_folders(dir, 0, &mut folders);
    for folder in folders {
        let path = folder.display().to_string();
        if out.iter().any(|model| model.path == path) {
            continue;
        }
        if let Some(model) = describe_hf_folder(dir, &folder) {
            out.push(model);
        }
    }
}

/// Model package folders under `dir`: a folder holding the descriptor
/// (`brand::package_filename()`, `pom-model.json`), whatever else it holds.
/// The package is the folder: the search does not go into it.
fn scan_package_dir(dir: &Path, out: &mut Vec<DiscoveredModel>) {
    let mut folders = Vec::new();
    find_package_folders(dir, 0, &mut folders);
    for folder in folders {
        let path = folder.display().to_string();
        if out.iter().any(|model| model.path == path) {
            continue;
        }
        if let Some(model) = describe_package_folder(dir, &folder) {
            out.push(model);
        }
    }
}

fn find_package_folders(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    if root.join(crate::brand::package_filename()).is_file() {
        out.push(root.to_path_buf());
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(entry.file_type(), Ok(kind) if kind.is_dir()) && !name.starts_with('.') {
            find_package_folders(&entry.path(), depth + 1, out);
        }
    }
}

/// The largest model package descriptor read (`pom-model.json`).
const MAX_PACKAGE_DESCRIPTOR_BYTES: u64 = 64 * 1024;

/// Whether every symbolic link under a package folder resolves inside it. A
/// model format with external references (ONNX external data `location`)
/// is the engine's to check when it loads; the catalog refuses a folder whose
/// links already leave it.
fn package_stays_inside(folder: &Path) -> bool {
    let Ok(root) = std::fs::canonicalize(folder) else {
        return false;
    };
    fn walk(dir: &Path, root: &Path, depth: usize) -> bool {
        if depth > MAX_WALK_DEPTH {
            return true;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return true;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                match std::fs::canonicalize(entry.path()) {
                    Ok(target) if target.starts_with(root) => {}
                    _ => return false,
                }
            } else if kind.is_dir() && !walk(&entry.path(), root, depth + 1) {
                return false;
            }
        }
        true
    }
    walk(&root, &root, 0)
}

/// The size of every file under a model package folder (the folder's own
/// files and its subfolders', which hold graphs and head files).
fn folder_bytes(folder: &Path, depth: usize) -> u64 {
    if depth > MAX_WALK_DEPTH {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => folder_bytes(&entry.path(), depth + 1),
            Ok(kind) if kind.is_file() => entry.metadata().map(|meta| meta.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// A model package folder read from its descriptor: `{"format", "architecture",
/// "total_layers"?, "context_length"?, "hidden_size"?}`. `format` and
/// `architecture` are plain names (lowercase letters, digits, `.`, `_`, `-`);
/// `format` is the one a service lists in `folder_formats`, and may not be
/// `gguf` or `safetensors`, which keep their meaning. A package is never sliced;
/// `total_layers` is the author's count when given, else 1, so the planner
/// places it and the Dashboard reads its coverage. A descriptor over 64 KiB, or
/// a folder with a link that leaves it, is not listed. A descriptor that
/// does not read this way leaves the folder to the other scans. The descriptor
/// wins over a `config.json` in the same folder.
pub(crate) fn describe_package_folder(library: &Path, folder: &Path) -> Option<DiscoveredModel> {
    let descriptor_path = folder.join(crate::brand::package_filename());
    // The descriptor is small: a larger file is not one, and is never read whole.
    let meta = std::fs::symlink_metadata(&descriptor_path).ok()?;
    if !meta.is_file() || meta.len() > MAX_PACKAGE_DESCRIPTOR_BYTES {
        return None;
    }
    // Every file of a package lives inside its folder: a link that leaves it
    // (to a key, another model, a system file) refuses the package.
    if !package_stays_inside(folder) {
        return None;
    }
    let text = std::fs::read_to_string(&descriptor_path).ok()?;
    let descriptor: serde_json::Value = serde_json::from_str(&text).ok()?;
    let plain = |key: &str| {
        descriptor
            .get(key)
            .and_then(|value| value.as_str())
            .filter(|text| {
                !text.is_empty()
                    && text.len() <= 64
                    && text.bytes().all(|byte| {
                        byte.is_ascii_lowercase()
                            || byte.is_ascii_digit()
                            || matches!(byte, b'.' | b'_' | b'-')
                    })
            })
            .map(str::to_string)
    };
    let number = |key: &str| {
        descriptor
            .get(key)
            .and_then(|value| value.as_u64())
            .and_then(|value| u32::try_from(value).ok())
    };
    let format =
        plain("format").filter(|format| !matches!(format.as_str(), "gguf" | "safetensors"))?;
    let architecture = plain("architecture")?;
    let name = folder
        .strip_prefix(library)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(folder)
        .display()
        .to_string();
    let path = folder.display().to_string();
    Some(DiscoveredModel {
        id: format!("package:{path}"),
        name,
        source: ModelSource::Folder,
        source_label: ModelSource::Folder.label(),
        path,
        mmproj_path: None,
        mmproj_candidates: Vec::new(),
        mmproj_reason: None,
        identity_names: Vec::new(),
        size_bytes: folder_bytes(folder, 0),
        multipart: false,
        multipart_parts: Vec::new(),
        multipart_error: None,
        metadata_error: None,
        metadata_identity: None,
        architecture: Some(architecture),
        embedding_length: number("hidden_size"),
        context_length: number("context_length"),
        is_moe: false,
        // A package is never sliced, but every screen that reads coverage needs a count:
        // the author's, else one indivisible unit.
        total_layers: number("total_layers")
            .filter(|layers| *layers > 0)
            .or(Some(1)),
        quant: None,
        shard_range: None,
        shard_group: None,
        sha256: None,
        model_label: None,
        pom_id: None,
        tensor_parallel: false,
        tp_rank: None,
        tp_size: None,
        capabilities: None,
        format: Some(format),
    })
}

fn find_hf_folders(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut has_config = false;
    let mut has_weights = false;
    let mut children = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() && !name.starts_with('.') => children.push(entry.path()),
            Ok(_) if name == "config.json" => has_config = true,
            Ok(_) if name.ends_with(".safetensors") || name == "model.safetensors.index.json" => {
                has_weights = true
            }
            _ => {}
        }
    }
    if has_config && has_weights {
        out.push(root.to_path_buf());
        return;
    }
    for child in children {
        find_hf_folders(&child, depth + 1, out);
    }
}

/// Basalt model packs under `dir`: single `*.basalt` files (magic
/// `BASALTMF`, version 2). Read from the pack's header and its `meta`
/// section alone (no weight is opened): `gguf_kv` gives the architecture,
/// layers, context and embedding width as the source GGUF had them.
fn scan_basalt_dir(dir: &Path, out: &mut Vec<DiscoveredModel>) {
    let mut files = Vec::new();
    find_basalt(dir, 0, &mut files);
    for file in files {
        let path = file.display().to_string();
        if out.iter().any(|model| model.path == path) {
            continue;
        }
        if let Some(model) = describe_basalt(dir, &file) {
            out.push(model);
        }
    }
}

fn find_basalt(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() && !name.starts_with('.') => {
                find_basalt(&entry.path(), depth + 1, out)
            }
            Ok(_) if name.ends_with(".basalt") => out.push(entry.path()),
            _ => {}
        }
    }
}

const BASALT_MAGIC: &[u8; 8] = b"BASALTMF";
const BASALT_VERSION: u32 = 2;
const BASALT_HEADER_BYTES: usize = 64 << 10;
const BASALT_ENTRY_BYTES: usize = 128;
/// The `meta` JSON of a real pack is a few MiB (it lists every tensor).
const BASALT_META_MAX: u64 = 256 << 20;

/// The `meta` section of a `.basalt` file, parsed. `None` when the file is
/// not a version 2 pack or the section is missing or unreadable.
fn read_basalt_meta(file: &Path) -> Option<serde_json::Value> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(file).ok()?;
    let mut head = vec![0u8; BASALT_HEADER_BYTES];
    f.read_exact(&mut head).ok()?;
    if &head[..8] != BASALT_MAGIC {
        return None;
    }
    let u32_at = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap());
    let u64_at = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap());
    if u32_at(8) != BASALT_VERSION {
        return None;
    }
    let count = u32_at(12) as usize;
    let max = (BASALT_HEADER_BYTES - 64) / BASALT_ENTRY_BYTES;
    for i in 0..count.min(max) {
        let at = 64 + i * BASALT_ENTRY_BYTES;
        let name = &head[at..at + 64];
        let name = &name[..name.iter().position(|b| *b == 0).unwrap_or(64)];
        if name != b"meta" {
            continue;
        }
        let (offset, size) = (u64_at(at + 64), u64_at(at + 72));
        if size > BASALT_META_MAX {
            return None;
        }
        f.seek(SeekFrom::Start(offset)).ok()?;
        let mut bytes = vec![0u8; size as usize];
        f.read_exact(&mut bytes).ok()?;
        return serde_json::from_slice(&bytes).ok();
    }
    None
}

pub(crate) fn describe_basalt(library: &Path, file: &Path) -> Option<DiscoveredModel> {
    let meta = read_basalt_meta(file)?;
    let kv = meta.get("gguf_kv")?;
    let architecture = kv
        .get("general.architecture")
        .and_then(|value| value.as_str())?
        .to_string();
    let number = |key: &str| {
        kv.get(format!("{architecture}.{key}"))
            .and_then(|value| value.as_u64())
            .and_then(|value| u32::try_from(value).ok())
    };
    let name = file
        .strip_prefix(library)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(file)
        .display()
        .to_string();
    let path = file.display().to_string();
    // A pack with a `vision` section carries its own projector: the pack is
    // its projector, so a deployment with images needs no other file.
    let own_projector = meta.get("vision").is_some_and(|vision| vision.is_object());
    let mut model = DiscoveredModel {
        id: format!("basalt:{path}"),
        name,
        source: ModelSource::Folder,
        source_label: ModelSource::Folder.label(),
        mmproj_path: own_projector.then(|| path.clone()),
        path,
        mmproj_candidates: Vec::new(),
        mmproj_reason: None,
        identity_names: Vec::new(),
        size_bytes: std::fs::metadata(file).map(|meta| meta.len()).unwrap_or(0),
        multipart: false,
        multipart_parts: Vec::new(),
        multipart_error: None,
        metadata_error: None,
        metadata_identity: None,
        embedding_length: number("embedding_length"),
        context_length: number("context_length"),
        is_moe: number("expert_count").is_some_and(|n| n > 1),
        total_layers: number("block_count"),
        architecture: Some(architecture),
        quant: None,
        shard_range: None,
        shard_group: None,
        sha256: None,
        model_label: None,
        pom_id: None,
        tensor_parallel: false,
        tp_rank: None,
        tp_size: None,
        capabilities: None,
        format: Some("basalt".into()),
    };
    model.metadata_identity = current_metadata_identity(&model);
    Some(model)
}

/// The size of the `*.safetensors` under a model folder: at its root or in
/// the subfolders its index points into (one level, e.g. `tensors/`).
fn safetensors_bytes(folder: &Path, depth: usize) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() && depth == 0 => safetensors_bytes(&entry.path(), 1),
            Ok(kind)
                if kind.is_file()
                    && entry
                        .file_name()
                        .to_string_lossy()
                        .ends_with(".safetensors") =>
            {
                entry.metadata().map(|meta| meta.len()).unwrap_or(0)
            }
            _ => 0,
        })
        .sum()
}

pub(crate) fn describe_hf_folder(library: &Path, folder: &Path) -> Option<DiscoveredModel> {
    let text = std::fs::read_to_string(folder.join("config.json")).ok()?;
    let config: serde_json::Value = serde_json::from_str(&text).ok()?;
    let text_config = config
        .get("text_config")
        .unwrap_or(&serde_json::Value::Null);
    let number = |key: &str| {
        config
            .get(key)
            .or_else(|| text_config.get(key))
            .and_then(|value| value.as_u64())
            .and_then(|value| u32::try_from(value).ok())
    };
    let architecture = config
        .get("model_type")
        .and_then(|value| value.as_str())?
        .to_string();
    let size_bytes = safetensors_bytes(folder, 0);
    let name = folder
        .strip_prefix(library)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(folder)
        .display()
        .to_string();
    let quant = config
        .get("quantization_config")
        .and_then(|quant| quant.get("quant_method"))
        .and_then(|method| method.as_str())
        .map(str::to_string);
    let path = folder.display().to_string();
    Some(DiscoveredModel {
        id: format!("hf:{path}"),
        name,
        source: ModelSource::Folder,
        source_label: ModelSource::Folder.label(),
        path,
        mmproj_path: None,
        mmproj_candidates: Vec::new(),
        mmproj_reason: None,
        identity_names: Vec::new(),
        size_bytes,
        multipart: false,
        multipart_parts: Vec::new(),
        multipart_error: None,
        metadata_error: None,
        metadata_identity: None,
        architecture: Some(architecture),
        embedding_length: number("hidden_size"),
        context_length: number("max_position_embeddings"),
        is_moe: number("num_experts")
            .or(number("num_local_experts"))
            .is_some_and(|n| n > 1),
        total_layers: number("num_hidden_layers"),
        quant,
        shard_range: None,
        shard_group: None,
        sha256: None,
        model_label: None,
        pom_id: None,
        tensor_parallel: false,
        tp_rank: None,
        tp_size: None,
        capabilities: None,
        format: Some("safetensors".into()),
    })
}

fn scan_gguf_dir(
    dir: &Path,
    source: ModelSource,
    out: &mut Vec<DiscoveredModel>,
    roots: &mut Vec<ScannedRoot>,
) {
    let exists = dir.is_dir();
    let mut files = Vec::new();
    if exists {
        find_gguf(dir, 0, &mut files);
    }
    let mut found = 0;
    for f in files {
        // LM Studio stores `<publisher>/<repo>/<file>.gguf` and that pairing is
        // the name people know. Anywhere else the filename is the name — and it
        // has to be, since two slices in one subfolder would otherwise both be
        // called after the folder and stop being telling apart.
        let name = match source {
            ModelSource::LmStudio => lmstudio_name(dir, &f),
            _ => f
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        };
        if let Some(m) = describe(&f, name, source, None) {
            if !out.iter().any(|e| e.path == m.path) {
                out.push(m);
                found += 1;
            }
        }
    }
    roots.push(ScannedRoot {
        source,
        path: display_path(dir),
        exists,
        found,
    });
}

/// Ollama manifest: a JSON document whose `layers` array carries the digest of
/// the weights blob. Everything else (params, template, license) is skipped.
#[derive(Deserialize)]
struct OllamaManifest {
    #[serde(default)]
    layers: Vec<OllamaLayer>,
}

#[derive(Deserialize)]
struct OllamaLayer {
    #[serde(rename = "mediaType")]
    media_type: String,
    digest: String,
    #[serde(default)]
    #[allow(dead_code)]
    size: u64,
}

fn scan_ollama_dir(
    models_dir: &Path,
    out: &mut Vec<DiscoveredModel>,
    roots: &mut Vec<ScannedRoot>,
) {
    let manifests = models_dir.join("manifests");
    let blobs = models_dir.join("blobs");
    let exists = manifests.is_dir() && blobs.is_dir();
    let mut found = 0;

    if exists {
        let mut files = Vec::new();
        collect_files(&manifests, 0, &mut files);
        for manifest_path in files {
            let Some((name, blob)) = resolve_ollama_model(&manifests, &blobs, &manifest_path)
            else {
                continue;
            };
            if let Some(m) = describe(&blob, name, ModelSource::Ollama, None) {
                if !out.iter().any(|e| e.path == m.path) {
                    out.push(m);
                    found += 1;
                }
            }
        }
    }

    roots.push(ScannedRoot {
        source: ModelSource::Ollama,
        path: display_path(models_dir),
        exists,
        found,
    });
}

/// `manifests/<registry>/<namespace>/<name>/<tag>` → ("name:tag", blob path).
fn resolve_ollama_model(
    manifests_root: &Path,
    blobs: &Path,
    manifest_path: &Path,
) -> Option<(String, PathBuf)> {
    let txt = std::fs::read_to_string(manifest_path).ok()?;
    let manifest: OllamaManifest = serde_json::from_str(&txt).ok()?;
    let layer = manifest
        .layers
        .iter()
        .find(|l| l.media_type == "application/vnd.ollama.image.model")?;

    // Blobs are stored with the ':' of the digest replaced by '-'.
    let blob = blobs.join(layer.digest.replace(':', "-"));
    if !blob.is_file() {
        // Cloud-hosted tags have a manifest but no local weights.
        return None;
    }

    let rel = manifest_path.strip_prefix(manifests_root).ok()?;
    let comps: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    // [registry, namespace, name, tag]
    let name = match comps.len() {
        n if n >= 4 => {
            let tag = &comps[n - 1];
            let model = &comps[n - 2];
            let ns = &comps[n - 3];
            if ns == "library" {
                format!("{model}:{tag}")
            } else {
                format!("{ns}/{model}:{tag}")
            }
        }
        _ => comps.join("/"),
    };

    Some((name, blob))
}

fn collect_files(root: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_WALK_DEPTH {
        return;
    }
    let rd = match std::fs::read_dir(root) {
        Ok(rd) => rd,
        Err(error) => {
            debug!(
                path = %root.display(),
                error = %error,
                "ignoring an unreadable directory during manifest discovery"
            );
            return;
        }
    };
    for entry in rd {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                debug!(
                    path = %root.display(),
                    error = %error,
                    "ignoring an unreadable entry during manifest discovery"
                );
                continue;
            }
        };
        let path = entry.path();
        match entry.file_type() {
            Ok(ft) if ft.is_dir() => collect_files(&path, depth + 1, out),
            Ok(ft) if ft.is_file() => out.push(path),
            Ok(_) => {}
            Err(error) => {
                debug!(
                    path = %path.display(),
                    error = %error,
                    "ignoring an entry whose type could not be read during manifest discovery"
                );
            }
        }
    }
}

/// The slice folder: one directory per model, and inside it the parts
/// (`<sha256>.gguf`) plus the manifests (`.pom`) of the slicing runs.
///
/// The manifest is in charge here, not the file name. A part listed in a
/// `.pom` enters the catalog knowing which model it is from and what range it
/// covers; a loose `.gguf` in the folder still shows up (the operator may have
/// dropped a whole model there), only without a group - and without a group it
/// is a slice of nothing.
fn scan_shard_dir(dir: &Path, out: &mut Vec<DiscoveredModel>, roots: &mut Vec<ScannedRoot>) {
    let exists = dir.is_dir();
    let mut found = 0;

    // The manifests first, always. They are where each part's identity comes
    // from - which model it is from, which layers it carries, what the
    // quantization is -, and without that a `<sha256>.gguf` in the catalog is a
    // file with an unreadable name that the screen would show as a whole model.
    let index = part_index(dir);

    let mut files = Vec::new();
    if exists {
        find_gguf(dir, 0, &mut files);
    }
    for f in files {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let canonical = f.canonicalize().unwrap_or_else(|_| f.clone());
        let ctx = index.get(&canonical).or_else(|| index.get(&f));
        if let Some(m) = describe(&f, name, ModelSource::Local, ctx) {
            if !out.iter().any(|e| e.path == m.path) {
                out.push(m);
                found += 1;
            }
        }
    }
    roots.push(ScannedRoot {
        source: ModelSource::Local,
        path: display_path(dir),
        exists,
        found,
    });
}

/// Every part file the `.pom`s of the slice folder describe.
///
/// Scans `<shard_dir>/<model>/*.pom` and returns, per file path, what
/// the manifest says about that part. It is this scan that makes the node,
/// on startup, rebuild the catalog from the manifests instead of trying to
/// guess anything at all from the file names.
///
/// A part listed in a manifest but absent from disk simply does not enter:
/// the index describes what exists.
pub fn part_index(shard_dir: &Path) -> HashMap<PathBuf, PartContext> {
    let mut index = HashMap::new();
    let rd = match std::fs::read_dir(shard_dir) {
        Ok(rd) => rd,
        Err(error) => {
            debug!(
                path = %shard_dir.display(),
                error = %error,
                "ignoring an unreadable slices folder during manifest discovery"
            );
            return index;
        }
    };
    for entry in rd {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                debug!(
                    path = %shard_dir.display(),
                    error = %error,
                    "ignoring an unreadable entry during slice indexing"
                );
                continue;
            }
        };
        let folder = entry.path();
        if !folder.is_dir() {
            continue;
        }
        for m in crate::pom::load_dir(&folder) {
            for (part, tensor_parallel) in m
                .parts
                .iter()
                .map(|part| (part, false))
                .chain(m.tp_parts.iter().map(|part| (part, true)))
            {
                let Ok(path) = crate::pom::part_path(&folder, &part.sha256) else {
                    continue;
                };
                if !path.is_file() {
                    continue;
                }
                let ctx = PartContext {
                    model_label: m.model.label.clone(),
                    total_layers: m.model.total_layers,
                    start_layer: part.start_layer,
                    end_layer: part.end_layer,
                    sha256: part.sha256.clone(),
                    pom_id: m.pom_id.clone(),
                    run_key: format!(
                        "{}-{}",
                        crate::pom::sanitize_name(&m.model.name),
                        crate::pom::short_id(&m.pom_id)
                    ),
                    quant: m.model.quant.clone(),
                    tensor_parallel,
                    tp_rank: part.tp.map(|tp| tp.rank),
                    tp_size: part.tp.map(|tp| tp.size),
                };
                let key = path.canonicalize().unwrap_or(path);
                index.insert(key, ctx);
            }
        }
    }
    index
}

/// The path as configured — what the operator typed and will recognise.
///
/// Deliberately not resolved: the captain's `~/.ollama/models` is a symlink into
/// the LM Studio library, and reporting the far end of it made the screen name a
/// directory nobody had configured.
fn display_path(dir: &Path) -> String {
    dir.to_string_lossy().into_owned()
}

/// The path as the filesystem sees it, used only to tell two entries apart.
fn identity_path(dir: &Path) -> PathBuf {
    dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf())
}

/// Group slices by their shared base name and report whether the set covers the
/// model end to end.
fn build_shard_sets(models: &[DiscoveredModel]) -> Vec<ShardSet> {
    build_shard_sets_without_source_hash(models)
}

/// Build the shard inventory without reading an entire source model. Projector
/// candidates are carried by catalog metadata and selected later by the
/// operator, so this path never compares a source SHA-256 with `pom_id`.
fn build_shard_sets_fast(models: &[DiscoveredModel]) -> Vec<ShardSet> {
    build_shard_sets_without_source_hash(models)
}

fn build_shard_sets_without_source_hash(models: &[DiscoveredModel]) -> Vec<ShardSet> {
    let mut groups: HashMap<String, (Vec<DiscoveredModel>, Vec<DiscoveredModel>)> = HashMap::new();
    for m in models.iter().filter(|m| m.is_shard()) {
        let key = m.shard_group.clone().unwrap_or_else(|| m.name.clone());
        let entry = groups.entry(key).or_default();
        if m.is_tensor_parallel() {
            entry.1.push(m.clone());
        } else {
            entry.0.push(m.clone());
        }
    }

    let mut sets: Vec<ShardSet> = groups
        .into_iter()
        .map(|(group, (mut shards, mut tp_parts))| {
            shards.sort_by_key(|s| s.shard_range.map(|r| r.0).unwrap_or(0));
            // Keep alternative TP groups together first, then order each group
            // by rank. The UI can render each group as 1ofN, 2ofN, etc.
            tp_parts
                .sort_by_key(|s| (s.tp_size.unwrap_or(u32::MAX), s.tp_rank.unwrap_or(u32::MAX)));

            // How far at least one exact pipeline chain reaches without a gap.
            // A source manifest can contain alternatives such as 0-15 and
            // 0-19; stopping at the first sorted row would incorrectly call
            // the aggregate incomplete even when 0-15 + 16-31 is complete.
            let mut contiguous_to = 0u32;
            while let Some(end) = shards
                .iter()
                .filter_map(|s| match s.shard_range {
                    Some((start, end)) if start == contiguous_to => Some(end),
                    _ => None,
                })
                .max()
            {
                contiguous_to = end.saturating_add(1);
            }

            // Slices written by split_model.py record the original layer count.
            // Older ones do not, so fall back to what the set itself covers —
            // which is the honest reading: "these slices reach layer N".
            let declared = shards
                .iter()
                .chain(tp_parts.iter())
                .find_map(|s| s.total_layers);
            let total_layers = declared.or(if contiguous_to > 0 {
                Some(contiguous_to)
            } else {
                None
            });

            let pipeline_complete = matches!(total_layers, Some(t) if t > 0 && contiguous_to >= t);
            let mut tp_sizes: Vec<u32> = tp_parts.iter().filter_map(|s| s.tp_size).collect();
            tp_sizes.sort_unstable();
            tp_sizes.dedup();
            let tensor_complete = tp_sizes.into_iter().any(|size| {
                let mut ranks: Vec<u32> = tp_parts
                    .iter()
                    .filter(|part| part.tp_size == Some(size))
                    .filter_map(|part| part.tp_rank)
                    .collect();
                ranks.sort_unstable();
                ranks.dedup();
                ranks == (0..size).collect::<Vec<_>>()
            });
            let complete = if shards.is_empty() {
                tensor_complete
            } else {
                pipeline_complete
            };

            let model_label = shards
                .iter()
                .chain(tp_parts.iter())
                .find_map(|s| s.model_label.clone())
                .unwrap_or_else(|| group.clone());
            let pom_id = shards
                .iter()
                .chain(tp_parts.iter())
                .find_map(|s| s.pom_id.clone())
                .unwrap_or_default();
            let direct_projectors = shards
                .iter()
                .chain(tp_parts.iter())
                .flat_map(|shard| {
                    shard
                        .mmproj_candidates
                        .iter()
                        .cloned()
                        .chain(shard.mmproj_path.iter().cloned())
                })
                .collect::<HashSet<_>>();
            let (mmproj_path, mmproj_candidates, mmproj_reason) = if !direct_projectors.is_empty() {
                let mut candidates = direct_projectors.into_iter().collect::<Vec<_>>();
                candidates.sort();
                let preferred = shards
                    .iter()
                    .chain(tp_parts.iter())
                    .find_map(|shard| shard.mmproj_path.clone())
                    .or_else(|| candidates.first().cloned());
                (preferred, candidates, None)
            } else if let Some(label) = shards
                .iter()
                .chain(tp_parts.iter())
                .find_map(|shard| shard.model_label.as_deref())
            {
                let label_matches = models
                    .iter()
                    .filter(|model| !model.is_shard())
                    .filter(|model| {
                        identities_match(
                            &model
                                .identity_names
                                .iter()
                                .cloned()
                                .chain(std::iter::once(model.name.clone()))
                                .collect::<Vec<_>>(),
                            &[label.to_string()],
                        )
                    })
                    .collect::<Vec<_>>();
                let mut candidates = label_matches
                    .iter()
                    .flat_map(|source| {
                        source
                            .mmproj_candidates
                            .iter()
                            .cloned()
                            .chain(source.mmproj_path.iter().cloned())
                    })
                    .collect::<Vec<_>>();
                candidates.sort();
                candidates.dedup();
                let preferred = label_matches
                    .iter()
                    .find_map(|source| source.mmproj_path.clone())
                    .or_else(|| candidates.first().cloned());
                if !candidates.is_empty() {
                    (preferred, candidates, None)
                } else if label_matches.is_empty() {
                    (
                        None,
                        Vec::new(),
                        Some("no whole model with the manifest label was found; select a compatible mmproj in the deployment".into()),
                    )
                } else {
                    (
                        None,
                        Vec::new(),
                        Some("no compatible projector was found for the manifest label; select a compatible mmproj in the deployment".into()),
                    )
                }
            } else {
                (
                    None,
                    Vec::new(),
                    Some("the slices do not have enough manifest identity to suggest a projector".into()),
                )
            };

            ShardSet {
                model_label,
                mmproj_path,
                mmproj_candidates,
                mmproj_reason,
                pom_id,
                group,
                total_layers,
                total_layers_inferred: declared.is_none(),
                shards,
                tp_parts,
                complete,
            }
        })
        .collect();

    sets.sort_by(|a, b| a.group.cmp(&b.group));
    sets
}

/// Scan the configured directories without opening any GGUF header.
///
/// `shard_dir` is where this node keeps its own slices; `model_dirs` are the
/// libraries of whole models. The slice directory is scanned first so a file
/// reachable from both is reported as a slice, which is the reading that
/// decides whether a peer may pull it.
pub fn discover_fast(model_dirs: &[PathBuf], shard_dir: &Path) -> Catalog {
    let mut models: Vec<DiscoveredModel> = Vec::new();
    let mut scanned: Vec<ScannedRoot> = Vec::new();

    scan_shard_dir(shard_dir, &mut models, &mut scanned);

    // Two entries pointing at the same directory — a symlink, or the slice
    // directory listed again — must be scanned once. Compared resolved, because
    // that is the only way to see that they are the same place.
    let mut seen = vec![identity_path(shard_dir)];
    for dir in model_dirs {
        let id = identity_path(dir);
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        match detect_source(dir) {
            ModelSource::Ollama => scan_ollama_dir(dir, &mut models, &mut scanned),
            source => scan_gguf_dir(dir, source, &mut models, &mut scanned),
        }
        // A package folder first: its descriptor wins over a `config.json` beside it.
        scan_package_dir(dir, &mut models);
        scan_hf_dir(dir, &mut models);
        scan_basalt_dir(dir, &mut models);
    }

    models.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.path.cmp(&b.path))
    });

    let shard_sets = build_shard_sets_fast(&models);
    let mut sidecar_roots = vec![shard_dir.to_path_buf()];
    sidecar_roots.extend(
        model_dirs
            .iter()
            .filter(|dir| detect_source(dir) != ModelSource::Ollama)
            .cloned(),
    );
    Catalog {
        models,
        shard_sets,
        scanned,
        metadata_complete: false,
        sidecars: Vec::new(),
        image_files: Vec::new(),
        sidecar_roots,
    }
}

/// The roots image model files are looked for in: the whole-model folders
/// that are not an Ollama store, never the slice folder.
pub fn image_roots(model_dirs: &[PathBuf]) -> Vec<(PathBuf, ModelSource)> {
    model_dirs
        .iter()
        .map(|dir| (dir.clone(), detect_source(dir)))
        .filter(|(_, source)| *source != ModelSource::Ollama)
        .collect()
}

/// Enrich an already published inventory with GGUF header information.
///
/// This stays synchronous so callers can run it in `spawn_blocking`; keeping
/// it separate from `discover_fast` is what lets the HTTP catalog answer with
/// names and paths while a slow volume is still being read.
pub fn enrich(mut catalog: Catalog) -> Catalog {
    catalog
        .models
        .retain_mut(|model| !matches!(enrich_model(model), EnrichResult::Drop));
    catalog.shard_sets = build_shard_sets(&catalog.models);
    for set in &catalog.shard_sets {
        for shard in catalog
            .models
            .iter_mut()
            .filter(|model| model.shard_group.as_deref() == Some(set.group.as_str()))
        {
            shard.mmproj_path = set.mmproj_path.clone();
            shard.mmproj_candidates = set.mmproj_candidates.clone();
            shard.mmproj_reason = set.mmproj_reason.clone();
        }
    }
    catalog.sidecars = discover_sidecars(&catalog.sidecar_roots);
    catalog.metadata_complete = true;
    catalog
}

/// Rebuild the derived slice grouping after metadata from one generation is
/// copied into another.
pub(crate) fn rebuild_shard_sets(catalog: &mut Catalog) {
    catalog.shard_sets = build_shard_sets(&catalog.models);
}

/// Rebuild the derived slice groups without hashing whole source models.
/// Background inventory publication uses this form so manifest verification
/// cannot hold the cache lock while a large model is read from disk.
pub(crate) fn rebuild_shard_sets_fast(catalog: &mut Catalog) {
    catalog.shard_sets = build_shard_sets_fast(&catalog.models);
}

/// Full discovery for non-UI callers that still need a complete answer before
/// continuing, such as transfer path resolution and existing tests.
pub fn discover(model_dirs: &[PathBuf], shard_dir: &Path) -> Catalog {
    let mut catalog = enrich(discover_fast(model_dirs, shard_dir));
    catalog.image_files = crate::image_catalog::discover_image_files(&image_roots(model_dirs));
    catalog
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn gguf_header_fixture(
        metadata: &[(&str, u32)],
        strings: &[(&str, &str)],
    ) -> Vec<u8> {
        const GGUF_MAGIC: u32 = 0x4655_4747;
        const TYPE_UINT32: u32 = 4;
        const TYPE_STRING: u32 = 8;
        let encoded_string = |value: &str| {
            let mut bytes = (value.len() as u64).to_le_bytes().to_vec();
            bytes.extend_from_slice(value.as_bytes());
            bytes
        };
        let mut entries = Vec::new();
        for (key, value) in strings {
            let mut entry = encoded_string(key);
            entry.extend_from_slice(&TYPE_STRING.to_le_bytes());
            entry.extend_from_slice(&encoded_string(value));
            entries.push(entry);
        }
        for (key, value) in metadata {
            let mut entry = encoded_string(key);
            entry.extend_from_slice(&TYPE_UINT32.to_le_bytes());
            entry.extend_from_slice(&value.to_le_bytes());
            entries.push(entry);
        }

        let mut bytes = Vec::new();
        bytes.extend_from_slice(&GGUF_MAGIC.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&(entries.len() as u64).to_le_bytes());
        for entry in entries {
            bytes.extend_from_slice(&entry);
        }
        bytes.resize(4096, 0);
        bytes
    }

    pub(crate) fn text_model_fixture(
        name: &str,
        architecture: &str,
        embedding_length: u32,
    ) -> Vec<u8> {
        let embedding_key = format!("{architecture}.embedding_length");
        let layers_key = format!("{architecture}.block_count");
        gguf_header_fixture(
            &[
                (embedding_key.as_str(), embedding_length),
                (layers_key.as_str(), 32),
            ],
            &[
                ("general.architecture", architecture),
                ("general.name", name),
            ],
        )
    }

    /// An MTP draft as the observed one: the model architecture, `nextn`,
    /// a few dozen tensors and a name that says nothing about the model.
    pub(crate) fn mtp_draft_fixture(
        architecture: &str,
        embedding_length: u32,
        tensors: u64,
    ) -> Vec<u8> {
        let embedding_key = format!("{architecture}.embedding_length");
        let nextn_key = format!("{architecture}.nextn_predict_layers");
        let mut bytes = gguf_header_fixture(
            &[
                (embedding_key.as_str(), embedding_length),
                (nextn_key.as_str(), 1),
            ],
            &[
                ("general.architecture", architecture),
                ("general.name", "Ckpt_Q38"),
            ],
        );
        bytes[8..16].copy_from_slice(&tensors.to_le_bytes());
        bytes
    }

    #[test]
    fn sidecars_are_recognized_by_metadata_and_kept_out_of_the_models() {
        let root = std::env::temp_dir().join(format!("pom-sidecars-{}", uuid::Uuid::new_v4()));
        let library = root.join("library");
        let other_quant = library.join("other-quant");
        std::fs::create_dir_all(&other_quant).unwrap();
        std::fs::write(
            library.join("Model-Q2.gguf"),
            text_model_fixture("Model", "llama", 3072),
        )
        .unwrap();
        std::fs::write(
            library.join("mmproj-Model-BF16.gguf"),
            projector_fixture("Model", 3072),
        )
        .unwrap();
        // No `mtp-` prefix: only the header says what it is.
        std::fs::write(
            other_quant.join("draft.gguf"),
            mtp_draft_fixture("llama", 3072, 34),
        )
        .unwrap();
        std::fs::write(
            other_quant.join("mmproj-other.gguf"),
            projector_fixture("Other", 1024),
        )
        .unwrap();
        // As Hugging Face publishes it: no extension, so only the content
        // says it is a GGUF. The same content under names that are not the
        // operator's files stays out.
        std::fs::write(library.join("MTP"), mtp_draft_fixture("llama", 3072, 18)).unwrap();
        std::fs::write(
            library.join("Model3.8-MTP"),
            mtp_draft_fixture("llama", 3072, 18),
        )
        .unwrap();
        std::fs::write(library.join("notes"), b"not a model").unwrap();
        std::fs::write(
            library.join("draft.part"),
            mtp_draft_fixture("llama", 3072, 18),
        )
        .unwrap();
        std::fs::write(library.join(".draft"), mtp_draft_fixture("llama", 3072, 18)).unwrap();
        std::fs::write(
            library.join("sha256-abc123"),
            mtp_draft_fixture("llama", 3072, 18),
        )
        .unwrap();

        let catalog = discover(&[library.clone()], &root.join("shards"));

        assert_eq!(
            catalog
                .models
                .iter()
                .map(|model| model.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Model-Q2.gguf"]
        );
        let model = &catalog.models[0];
        assert_eq!(model.embedding_length, Some(3072));
        let mut kinds = catalog
            .sidecars
            .iter()
            .map(|sidecar| (sidecar.file_name.as_str(), sidecar.kind, sidecar.dim))
            .collect::<Vec<_>>();
        kinds.sort();
        assert_eq!(
            kinds,
            vec![
                ("MTP", SidecarKind::Mtp, Some(3072)),
                ("Model3.8-MTP", SidecarKind::Mtp, Some(3072)),
                ("draft.gguf", SidecarKind::Mtp, Some(3072)),
                ("mmproj-Model-BF16.gguf", SidecarKind::Mmproj, Some(3072)),
                ("mmproj-other.gguf", SidecarKind::Mmproj, Some(1024)),
            ]
        );
        let compatible = catalog
            .sidecars
            .iter()
            .filter(|sidecar| {
                sidecar.compatible_with(model.architecture.as_deref(), model.embedding_length)
            })
            .map(|sidecar| sidecar.file_name.as_str())
            .collect::<Vec<_>>();
        assert!(compatible.contains(&"draft.gguf"));
        assert!(compatible.contains(&"mmproj-Model-BF16.gguf"));
        assert!(!compatible.contains(&"mmproj-other.gguf"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_dspark_drafter_is_a_draft_of_deepseek41_only() {
        let info = GgufInfo {
            architecture: Some("dflash".into()),
            tensor_count: 78,
            ..Default::default()
        };
        assert_eq!(
            sidecar_kind("dspark-DeepSeek-V4.1-Flash-1017-Q8_0.gguf", &info),
            Some(SidecarKind::Mtp)
        );
        let drafter = Sidecar {
            kind: SidecarKind::Mtp,
            path: "/m/dspark.gguf".into(),
            file_name: "dspark.gguf".into(),
            size_bytes: 1,
            quant: None,
            architecture: Some("dflash".into()),
            dim: Some(5120),
            general_name: None,
        };
        assert!(drafter.compatible_with(Some("deepseek41"), Some(5120)));
        assert!(!drafter.compatible_with(Some("deepseek41"), Some(4096)));
        assert!(!drafter.compatible_with(Some("qwen4exp"), Some(5120)));
    }

    #[test]
    fn a_model_with_embedded_nextn_is_not_an_mtp_draft() {
        let mut info = GgufInfo {
            architecture: Some("qwen4exp".into()),
            nextn_predict_layers: Some(1),
            tensor_count: 1224,
            ..Default::default()
        };
        assert_eq!(sidecar_kind("Qwen-Q2_K.gguf", &info), None);
        info.tensor_count = 34;
        assert_eq!(sidecar_kind("Ckpt.gguf", &info), Some(SidecarKind::Mtp));
        // A short tail slice of the same model has as few tensors as a draft.
        let slice = GgufInfo {
            tensor_count: 177,
            shard_range: Some((52, 64)),
            ..info.clone()
        };
        assert_eq!(sidecar_kind("bcdcd8ef.gguf", &slice), None);
        info.split_count = Some(3);
        info.tensor_count = 0;
        assert_eq!(sidecar_kind("Qwen-00001-of-00003.gguf", &info), None);
    }

    pub(crate) fn projector_fixture(name: &str, projection_dim: u32) -> Vec<u8> {
        gguf_header_fixture(
            &[("clip.vision.projection_dim", projection_dim)],
            &[("general.architecture", "clip"), ("general.name", name)],
        )
    }

    fn generic_projector_fixture(projection_dim: u32) -> Vec<u8> {
        gguf_header_fixture(
            &[("clip.vision.projection_dim", projection_dim)],
            &[("general.architecture", "clip"), ("general.name", "mmproj")],
        )
    }

    #[test]
    fn parses_quant_tags() {
        assert_eq!(parse_quant("phi-4-Q6_K.gguf").as_deref(), Some("Q6_K"));
        assert_eq!(
            parse_quant("Qwen3.6-35B-A3B-UD-IQ3_S.gguf").as_deref(),
            Some("IQ3_S")
        );
        assert_eq!(parse_quant("model-BF16.gguf").as_deref(), Some("BF16"));
    }

    #[test]
    fn skips_secondary_parts_only() {
        assert!(!is_secondary_part(Path::new("m-00001-of-00003.gguf")));
        assert!(is_secondary_part(Path::new("m-00002-of-00003.gguf")));
        assert!(!is_secondary_part(Path::new("plain.gguf")));
    }

    #[test]
    fn catalog_records_the_verified_mmproj_sibling_without_listing_it() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-catalog-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        let model = models.join("gemma-3-4b-it-Q4_K_M.gguf");
        let projector = models.join("mmproj-gemma-3-4b-it-f16.gguf");
        std::fs::write(&model, text_model_fixture("Gemma 3 4B IT", "gemma", 2560)).unwrap();
        std::fs::write(&projector, projector_fixture("Gemma 3 4B IT", 2560)).unwrap();

        let catalog = discover(std::slice::from_ref(&models), &shards);
        assert_eq!(catalog.models.len(), 1);
        assert_eq!(catalog.models[0].mmproj_path.as_deref(), projector.to_str());

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_exposes_multiple_compatible_mmproj_formats_without_hashing() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-catalog-multiple-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        let model = models.join("gemma-3-4b-it-Q4_K_M.gguf");
        let projector_f16 = models.join("mmproj-gemma-3-4b-it-f16.gguf");
        let projector_q8 = models.join("mmproj-gemma-3-4b-it-q8_0.gguf");
        std::fs::write(&model, text_model_fixture("Gemma 3 4B IT", "gemma", 2560)).unwrap();
        for projector in [&projector_f16, &projector_q8] {
            std::fs::write(projector, projector_fixture("Gemma 3 4B IT", 2560)).unwrap();
        }

        let catalog = discover(std::slice::from_ref(&models), &shards);
        let discovered = catalog
            .models
            .iter()
            .find(|item| item.path == model.to_string_lossy())
            .unwrap();
        let mut candidates = discovered.mmproj_candidates.clone();
        candidates.sort();
        assert_eq!(
            candidates,
            vec![
                projector_f16.to_string_lossy().into_owned(),
                projector_q8.to_string_lossy().into_owned(),
            ]
        );
        assert_eq!(
            discovered.mmproj_path.as_deref(),
            Some(candidates[0].as_str())
        );

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_pairs_models_with_their_projectors_instead_of_nearest_quantization() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-model-pairing-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();

        let ornith = models.join("Ornith-1.5-Q4_K_M.gguf");
        let qwen = models.join("Qwen3.8-Flash-Next-Q4_K_M.gguf");
        let ornith_projector = models.join("mmproj-Ornith-1.5-F16.gguf");
        let qwen_projector = models.join("mmproj-Qwen3.8-Flash-Next-Q4_K_M.gguf");
        std::fs::write(&ornith, text_model_fixture("Ornith 1.5", "llama", 3072)).unwrap();
        std::fs::write(
            &qwen,
            text_model_fixture("Qwen3.8 Flash Next", "qwen3", 2048),
        )
        .unwrap();
        std::fs::write(&ornith_projector, projector_fixture("Ornith 1.5", 3072)).unwrap();
        std::fs::write(
            &qwen_projector,
            projector_fixture("Qwen3.8 Flash Next", 2048),
        )
        .unwrap();

        let catalog = discover(std::slice::from_ref(&models), &shards);
        let model = |path: &Path| {
            catalog
                .models
                .iter()
                .find(|model| Path::new(&model.path) == path)
                .unwrap()
        };
        assert_eq!(
            catalog.models.len(),
            2,
            "projectors are not listable models"
        );
        assert_eq!(
            model(&ornith).mmproj_path.as_deref(),
            Some(ornith_projector.to_string_lossy().as_ref())
        );
        assert_eq!(
            model(&qwen).mmproj_path.as_deref(),
            Some(qwen_projector.to_string_lossy().as_ref())
        );

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_supports_generic_projector_name_when_dimension_identifies_one_model() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-generic-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        let model = models.join("base.gguf");
        let projector = models.join("vision.gguf");
        std::fs::write(&model, text_model_fixture("Base Model", "llama", 4096)).unwrap();
        std::fs::write(&projector, generic_projector_fixture(4096)).unwrap();

        let catalog = discover(std::slice::from_ref(&models), &shards);
        let discovered = catalog
            .models
            .iter()
            .find(|item| item.path == model.to_string_lossy())
            .unwrap();
        assert_eq!(discovered.mmproj_path.as_deref(), projector.to_str());

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_does_not_use_a_filename_without_header_evidence() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-filename-only-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        let model = models.join("Model-X-Q4_K_M.gguf");
        let projector = models.join("mmproj-Model-X-F16.gguf");
        std::fs::write(&model, text_model_fixture("Model X", "llama", 3072)).unwrap();
        std::fs::write(
            &projector,
            gguf_header_fixture(&[], &[("general.architecture", "clip")]),
        )
        .unwrap();

        let catalog = discover(std::slice::from_ref(&models), &shards);
        let discovered = catalog
            .models
            .iter()
            .find(|item| item.path == model.to_string_lossy())
            .unwrap();
        assert!(discovered.mmproj_path.is_none());

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_refuses_ambiguous_generic_projectors_and_models() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-ambiguous-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        let model = models.join("base-a.gguf");
        std::fs::write(&model, text_model_fixture("Base A", "llama", 4096)).unwrap();
        std::fs::write(
            models.join("base-b.gguf"),
            text_model_fixture("Base B", "llama", 4096),
        )
        .unwrap();
        std::fs::write(
            models.join("vision-a.gguf"),
            generic_projector_fixture(4096),
        )
        .unwrap();
        std::fs::write(
            models.join("vision-b.gguf"),
            generic_projector_fixture(4096),
        )
        .unwrap();

        let catalog = discover(std::slice::from_ref(&models), &shards);
        let discovered = catalog
            .models
            .iter()
            .find(|item| item.path == model.to_string_lossy())
            .unwrap();
        assert!(discovered.mmproj_path.is_none());
        assert!(discovered
            .mmproj_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("prove") || reason.contains("ambiguous")));

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_rejects_identity_matched_projector_with_incompatible_dimension() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-dimension-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        let model = models.join("model-Q4_K_M.gguf");
        std::fs::write(&model, text_model_fixture("Shared Identity", "llama", 3072)).unwrap();
        std::fs::write(
            models.join("mmproj-model-F16.gguf"),
            projector_fixture("Shared Identity", 2048),
        )
        .unwrap();

        let catalog = discover(std::slice::from_ref(&models), &shards);
        let discovered = catalog
            .models
            .iter()
            .find(|item| item.path == model.to_string_lossy())
            .unwrap();
        assert!(discovered.mmproj_path.is_none());
        assert!(discovered
            .mmproj_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("incompatible dimension")));
        assert!(validate_mmproj_pair(&model, &models.join("mmproj-model-F16.gguf")).is_err());

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn find_mtp_draft_sibling_matches_the_unsloth_naming_convention() {
        let root = std::env::temp_dir().join(format!(
            "pom-mtp-draft-sibling-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let model = root.join("Qwen3.8-Flash-Next-Q8_0.gguf");
        let draft = root.join("mtp-Qwen3.8-Flash-Next-shared-Q8_0.gguf");
        std::fs::write(&model, vec![0u8; 4096]).unwrap();
        std::fs::write(&draft, vec![0u8; 4096]).unwrap();

        assert_eq!(find_mtp_draft_sibling(&model).as_deref(), draft.to_str());

        // A file that merely contains "mtp" without the leading prefix must
        // not match: the convention is a prefix, not a substring, precisely
        // to avoid false positives on an unrelated model.
        std::fs::remove_file(&draft).unwrap();
        let decoy = root.join("qwen-mtp-experiment-Q8_0.gguf");
        std::fs::write(&decoy, vec![0u8; 4096]).unwrap();
        assert_eq!(find_mtp_draft_sibling(&model), None);

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_excludes_the_mtp_draft_sidecar_from_listing() {
        let root = std::env::temp_dir().join(format!(
            "pom-mtp-draft-catalog-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        let model = models.join("Qwen3.8-Flash-Next-Q8_0.gguf");
        let draft = models.join("mtp-Qwen3.8-Flash-Next-shared-Q8_0.gguf");
        std::fs::write(&model, crate::splitter::test_gguf_bytes(8)).unwrap();
        std::fs::write(&draft, vec![0u8; 4096]).unwrap();

        let catalog = discover_fast(std::slice::from_ref(&models), &shards);
        assert_eq!(catalog.models.len(), 1, "the draft sidecar is not a model");
        assert_eq!(catalog.models[0].path, model.to_string_lossy());

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn catalog_does_not_pair_a_projector_from_another_directory() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-scope-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let other = root.join("other");
        let shards = root.join("shards");
        for directory in [&models, &other, &shards] {
            std::fs::create_dir_all(directory).unwrap();
        }
        std::fs::write(
            models.join("model-Q4_K_M.gguf"),
            crate::splitter::test_gguf_bytes(4),
        )
        .unwrap();
        std::fs::write(other.join("mmproj-model-f16.gguf"), vec![0u8; 4096]).unwrap();

        let catalog = discover_fast(std::slice::from_ref(&models), &shards);
        assert_eq!(catalog.models[0].mmproj_path, None);

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn shard_set_completeness() {
        let mk = |start: u32, end: u32, total: u32| DiscoveredModel {
            id: format!("s{start}"),
            name: format!("s_{start}_{end}.gguf"),
            source: ModelSource::Local,
            source_label: "Local",
            path: format!("/tmp/s_{start}_{end}.gguf"),
            mmproj_path: None,
            mmproj_candidates: Vec::new(),
            mmproj_reason: None,
            identity_names: Vec::new(),
            size_bytes: 4096,
            architecture: None,
            embedding_length: None,
            context_length: None,
            is_moe: false,
            total_layers: Some(total),
            quant: None,
            shard_range: Some((start, end)),
            shard_group: Some("s".into()),
            sha256: None,
            model_label: None,
            pom_id: None,
            tensor_parallel: false,
            tp_rank: None,
            tp_size: None,
            capabilities: None,
            format: None,
            multipart: false,
            multipart_parts: Vec::new(),
            multipart_error: None,
            metadata_error: None,
            metadata_identity: None,
        };
        let complete = build_shard_sets(&[mk(0, 15, 32), mk(16, 31, 32)]);
        assert!(complete[0].complete);
        assert!(!complete[0].total_layers_inferred);

        let with_gap = build_shard_sets(&[mk(0, 15, 32), mk(20, 31, 32)]);
        assert!(!with_gap[0].complete);
    }

    #[test]
    fn shard_set_inherits_projector_by_catalog_identity_without_source_hash() {
        let source = DiscoveredModel {
            id: "source".into(),
            name: "vision-model.gguf".into(),
            source: ModelSource::Local,
            source_label: "Local".into(),
            path: "/models/vision-model.gguf".into(),
            mmproj_path: Some("/models/mmproj-vision-model.gguf".into()),
            mmproj_candidates: vec!["/models/mmproj-vision-model.gguf".into()],
            mmproj_reason: None,
            identity_names: vec!["vision-model".into()],
            size_bytes: 4096,
            architecture: None,
            embedding_length: None,
            context_length: None,
            is_moe: false,
            total_layers: Some(32),
            quant: None,
            shard_range: None,
            shard_group: None,
            sha256: None,
            model_label: None,
            pom_id: None,
            tensor_parallel: false,
            tp_rank: None,
            tp_size: None,
            capabilities: None,
            format: None,
            multipart: false,
            multipart_parts: Vec::new(),
            multipart_error: None,
            metadata_error: None,
            metadata_identity: None,
        };
        let mut slice = source.clone();
        slice.id = "slice".into();
        slice.name = "vision-0-15.gguf".into();
        slice.path = "/shards/vision-0-15.gguf".into();
        slice.mmproj_path = None;
        slice.mmproj_candidates = Vec::new();
        slice.shard_range = Some((0, 15));
        slice.shard_group = Some("vision-slices".into());
        slice.model_label = Some("vision-model".into());
        let mut second = slice.clone();
        second.id = "slice-2".into();
        second.name = "vision-16-31.gguf".into();
        second.path = "/shards/vision-16-31.gguf".into();
        second.shard_range = Some((16, 31));

        let sets = build_shard_sets(&[source, slice, second]);
        assert_eq!(sets.len(), 1);
        assert_eq!(
            sets[0].mmproj_path.as_deref(),
            Some("/models/mmproj-vision-model.gguf")
        );
    }

    #[test]
    fn shard_set_finds_all_projectors_for_a_quantized_original_model_without_hash() {
        let root = std::env::temp_dir().join(format!(
            "pom-mmproj-shard-pom-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let source_path = root.join("vision-model-Q4_K_M.gguf");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&source_path, b"the source GGUF bytes").unwrap();
        let pom_id = "a".repeat(64);
        let source = DiscoveredModel {
            id: "source".into(),
            name: "vision-model-Q4_K_M.gguf".into(),
            source: ModelSource::Local,
            source_label: "Local",
            path: source_path.to_string_lossy().into_owned(),
            mmproj_path: Some("/models/mmproj-vision-model-f16.gguf".into()),
            mmproj_candidates: vec!["/models/mmproj-vision-model-f16.gguf".into()],
            mmproj_reason: None,
            identity_names: vec!["vision-model".into()],
            size_bytes: 4096,
            architecture: None,
            embedding_length: None,
            context_length: None,
            is_moe: false,
            total_layers: Some(32),
            quant: Some("Q4_K_M".into()),
            shard_range: None,
            shard_group: None,
            sha256: None,
            model_label: None,
            pom_id: None,
            tensor_parallel: false,
            tp_rank: None,
            tp_size: None,
            capabilities: None,
            format: None,
            multipart: false,
            multipart_parts: Vec::new(),
            multipart_error: None,
            metadata_error: None,
            metadata_identity: None,
        };
        let mut slice = source.clone();
        slice.id = "slice".into();
        slice.name = "vision-part-0.gguf".into();
        slice.path = "/shards/vision-part-0.gguf".into();
        slice.mmproj_path = None;
        slice.mmproj_candidates = Vec::new();
        slice.shard_range = Some((0, 15));
        slice.shard_group = Some(format!("vision-model-{}", crate::pom::short_id(&pom_id)));
        slice.model_label = Some("vision-model".into());
        slice.pom_id = Some(pom_id);
        let mut second = slice.clone();
        second.id = "slice-2".into();
        second.name = "vision-part-1.gguf".into();
        second.path = "/shards/vision-part-1.gguf".into();
        second.shard_range = Some((16, 31));

        let sets = build_shard_sets(&[source, slice, second]);
        assert_eq!(
            sets[0].mmproj_path.as_deref(),
            Some("/models/mmproj-vision-model-f16.gguf")
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn shard_set_separates_pipeline_parts_from_tensor_parallel_parts() {
        let mk = |id: &str, start: u32, end: u32, tensor_parallel: bool| {
            let mut model = DiscoveredModel {
                id: id.into(),
                name: format!("{id}.gguf"),
                source: ModelSource::Local,
                source_label: "Local".into(),
                path: format!("/tmp/{id}.gguf"),
                mmproj_reason: None,
                identity_names: Vec::new(),
                size_bytes: 4096,
                architecture: None,
                embedding_length: None,
                context_length: None,
                is_moe: false,
                total_layers: Some(32),
                quant: None,
                shard_range: Some((start, end)),
                shard_group: Some("model-aaaa".into()),
                sha256: Some(id.repeat(64 / id.len())),
                model_label: Some("model".into()),
                pom_id: Some("a".repeat(64)),
                tensor_parallel,
                tp_rank: tensor_parallel.then_some(if id == "c" { 0 } else { 1 }),
                tp_size: tensor_parallel.then_some(2),
                capabilities: None,
                format: None,
                multipart: false,
                multipart_parts: Vec::new(),
                multipart_error: None,
                metadata_error: None,
                mmproj_path: None,
                mmproj_candidates: Vec::new(),
                metadata_identity: None,
            };
            if tensor_parallel {
                model.name = format!("{id}-tp.gguf");
            }
            model
        };

        let sets = build_shard_sets(&[
            mk("a", 0, 15, false),
            mk("b", 16, 31, false),
            mk("c", 0, 31, true),
            mk("d", 0, 31, true),
        ]);

        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].shards.len(), 2);
        assert_eq!(sets[0].tp_parts.len(), 2);
        assert!(sets[0].complete);
    }

    #[test]
    fn a_directory_is_read_according_to_what_it_is() {
        let base = std::env::temp_dir().join(format!("pom-cat-kind-{}", std::process::id()));
        let ollama = base.join("store/models");
        std::fs::create_dir_all(ollama.join("manifests")).unwrap();
        std::fs::create_dir_all(ollama.join("blobs")).unwrap();
        std::fs::write(ollama.join("manifests/x"), b"{}").unwrap();
        std::fs::write(ollama.join("blobs/sha256-x"), b"x").unwrap();

        let plain = base.join("sdcard/models");
        std::fs::create_dir_all(&plain).unwrap();

        // LM Studio also has `blobs/` and `manifests/`, empty - the Ollama
        // layout alone would read its library as if it had nothing.
        let lmstudio = base.join("home/.lmstudio/models");
        std::fs::create_dir_all(lmstudio.join("manifests")).unwrap();
        std::fs::create_dir_all(lmstudio.join("blobs")).unwrap();

        assert_eq!(detect_source(&ollama), ModelSource::Ollama);
        assert_eq!(detect_source(&lmstudio), ModelSource::LmStudio);
        assert_eq!(
            detect_source(&plain),
            ModelSource::Folder,
            "any folder of .gguf files is nobody's library"
        );
        assert_eq!(
            detect_source(&base.join("vazio-mas-ollama/.ollama/models")),
            ModelSource::Ollama,
            "an Ollama store still without blobs is still Ollama's"
        );

        std::fs::remove_dir_all(&base).ok();
    }

    /// The configuration is what governs the scan: a directory nobody listed is
    /// invisible, and one that was listed is read even with nothing familiar
    /// about it.
    #[test]
    fn only_the_configured_directories_are_scanned() {
        let base = std::env::temp_dir().join(format!("pom-cat-dirs-{}", std::process::id()));
        let listed = base.join("listada");
        let unlisted = base.join("nao-listada");
        let shards = base.join("slices");
        for d in [&listed, &unlisted, &shards] {
            std::fs::create_dir_all(d).unwrap();
        }
        // Big enough to pass the "this is not a real GGUF" floor in `describe`.
        let filler = vec![0u8; 4096];
        std::fs::write(listed.join("visivel.gguf"), &filler).unwrap();
        std::fs::write(unlisted.join("invisivel.gguf"), &filler).unwrap();
        // A real GGUF: the slice's range now comes from the header the
        // slicer stamps, not from the file name.
        std::fs::write(
            shards.join("m_0_3.gguf"),
            crate::splitter::test_gguf_bytes(4),
        )
        .unwrap();

        let catalog = discover(&[listed.clone()], &shards);
        let names: Vec<&str> = catalog.models.iter().map(|m| m.name.as_str()).collect();
        assert!(names.contains(&"visivel.gguf"));
        assert!(names.contains(&"m_0_3.gguf"));
        assert!(!names.contains(&"invisivel.gguf"));

        // And the slice keeps the source that lets a peer pull it.
        let shard = catalog
            .models
            .iter()
            .find(|m| m.name == "m_0_3.gguf")
            .unwrap();
        assert_eq!(shard.source, ModelSource::Local);
        // Without a `pom.start_layer` stamp in the header there is no range: the
        // file name stopped being proof of anything.
        assert_eq!(shard.shard_range, None);

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn old_slices_without_metadata_infer_the_total_from_coverage() {
        // Slices predating `pom.original_block_count` report no total; the
        // set must not claim the shard's own block count is the model's.
        let mk = |start: u32, end: u32| DiscoveredModel {
            id: format!("s{start}"),
            name: format!("qwen_{start}_{end}.gguf"),
            source: ModelSource::Local,
            source_label: "Local",
            path: format!("/tmp/qwen_{start}_{end}.gguf"),
            mmproj_path: None,
            mmproj_candidates: Vec::new(),
            mmproj_reason: None,
            identity_names: Vec::new(),
            size_bytes: 4096,
            architecture: None,
            embedding_length: None,
            context_length: None,
            is_moe: false,
            total_layers: None,
            quant: None,
            shard_range: Some((start, end)),
            shard_group: Some("qwen".into()),
            sha256: None,
            model_label: None,
            pom_id: None,
            tensor_parallel: false,
            tp_rank: None,
            tp_size: None,
            capabilities: None,
            format: None,
            multipart: false,
            multipart_parts: Vec::new(),
            multipart_error: None,
            metadata_error: None,
            metadata_identity: None,
        };
        let sets = build_shard_sets(&[mk(0, 15), mk(16, 31)]);
        assert_eq!(sets[0].total_layers, Some(32));
        assert!(sets[0].total_layers_inferred);
        assert!(sets[0].complete);
    }

    #[test]
    fn fast_discovery_exposes_model_before_header_enrichment() {
        let root =
            std::env::temp_dir().join(format!("pom-cat-fast-{}", uuid::Uuid::new_v4().simple()));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        std::fs::write(
            models.join("model.gguf"),
            crate::splitter::test_gguf_bytes(8),
        )
        .unwrap();

        let fast = discover_fast(&[models], &shards);
        assert!(!fast.metadata_complete);
        assert_eq!(fast.models.len(), 1);
        assert_eq!(fast.models[0].name, "model.gguf");
        assert_eq!(fast.models[0].total_layers, None);

        let complete = enrich(fast);
        assert!(complete.metadata_complete);
        assert_eq!(complete.models[0].total_layers, Some(8));

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn fast_discovery_keeps_source_model_unhashed() {
        let root = std::env::temp_dir().join(format!(
            "pom-cat-fast-no-hash-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let models = root.join("models");
        let shards = root.join("shards");
        let run = shards.join("model-aaaaaaaa");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&run).unwrap();

        // The source model is deliberately not named by its content hash. A
        // manifest-backed slice with the same label used to make the fast
        // inventory hash this entire file before publishing any catalog data.
        std::fs::write(
            models.join("model-thing-Q4_K_M.gguf"),
            vec![0u8; 1024 * 1024],
        )
        .unwrap();
        let part_sha = "b".repeat(64);
        let part = crate::pom::part_path(&run, &part_sha).unwrap();
        std::fs::write(&part, vec![1u8; 4096]).unwrap();
        let manifest = crate::pom::PomManifest::new(
            crate::pom::PomModel {
                name: "model-thing".into(),
                label: "model thing".into(),
                total_layers: 32,
                quant: Some("Q4_K_M".into()),
            },
            crate::pom::PomKind::Layers,
            "test",
            "a".repeat(64),
            vec![crate::pom::PomPart {
                sha256: part_sha,
                bytes: 4096,
                start_layer: 0,
                end_layer: 31,
                is_first: true,
                is_last: true,
                tp: None,
            }],
        );
        crate::pom::write_atomic(&run, &manifest).unwrap();

        let fast = discover_fast(std::slice::from_ref(&models), &shards);

        assert_eq!(fast.models.len(), 2);
        assert!(!fast.metadata_complete);

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn enrichment_marks_unreadable_model_terminal_without_blocking_catalog() {
        let root =
            std::env::temp_dir().join(format!("pom-cat-invalid-{}", uuid::Uuid::new_v4().simple()));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();
        std::fs::write(models.join("broken.gguf"), vec![0u8; 1024]).unwrap();
        std::fs::write(
            models.join("valid.gguf"),
            crate::splitter::test_gguf_bytes(1),
        )
        .unwrap();

        let enriched = enrich(discover_fast(&[models], &shards));
        assert!(enriched.metadata_complete);
        assert_eq!(enriched.models.len(), 2);
        let broken = enriched
            .models
            .iter()
            .find(|model| model.name == "broken.gguf")
            .unwrap();
        assert_eq!(broken.architecture, None);
        assert!(broken.metadata_error.is_some());
        let valid = enriched
            .models
            .iter()
            .find(|model| model.name == "valid.gguf")
            .unwrap();
        assert_eq!(valid.architecture.as_deref(), Some("llama"));

        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn enrichment_does_not_require_validating_tensor_payload() {
        let root =
            std::env::temp_dir().join(format!("pom-cat-header-{}", uuid::Uuid::new_v4().simple()));
        let models = root.join("models");
        let shards = root.join("shards");
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(&shards).unwrap();

        // `read_info` only needs the GGUF KV header. The tensor table below is
        // intentionally unusable so the catalog test proves that enrichment
        // does not open the full tensor source just to publish architecture.
        let string = |value: &str| {
            let mut bytes = (value.len() as u64).to_le_bytes().to_vec();
            bytes.extend_from_slice(value.as_bytes());
            bytes
        };
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0x4655_4747u32.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&1u64.to_le_bytes());
        bytes.extend_from_slice(&string("general.architecture"));
        bytes.extend_from_slice(&8u32.to_le_bytes());
        bytes.extend_from_slice(&string("llama"));
        bytes.extend_from_slice(&string("blk.0.weight"));
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&4u64.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&u64::MAX.to_le_bytes());
        bytes.resize(1024, 0);
        let path = models.join("header-only.gguf");
        std::fs::write(&path, bytes).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(1 << 30)
            .unwrap();

        let enriched = enrich(discover_fast(&[models], &shards));
        assert!(enriched.metadata_complete);
        assert_eq!(enriched.models[0].architecture.as_deref(), Some("llama"));

        std::fs::remove_dir_all(root).ok();
    }
}

/// The catalog rebuilds itself from the `.pom`s, and the hash never becomes a name.
#[cfg(test)]
mod part_naming_tests {
    use super::*;
    use crate::pom::{PomKind, PomManifest, PomModel, PomPart};

    /// Writes a real GGUF named by its own hash and the manifest beside it.
    fn sliced_model(root: &Path) -> (PomManifest, Vec<String>) {
        // As production does: it cuts in a work folder and, with the manifest
        // ready, moves the run to `<model>-<round id>`.
        let folder = crate::pom::scratch_dir(root);
        std::fs::create_dir_all(&folder).unwrap();

        let mut parts = Vec::new();
        let mut hashes = Vec::new();
        // Different layer counts on purpose: `test_gguf_bytes(n)` is
        // deterministic, so two 16-layer slices would give **the same
        // hash** - and, with the name being the content, a single file. What
        // matters here is the identity coming from the manifest, and it is the
        // one that declares the ranges.
        for (start, end, layers) in [(0u32, 15u32, 16u32), (16, 31, 12)] {
            let bytes = crate::splitter::test_gguf_bytes(layers);
            let tmp = folder.join(format!("tmp-{start}"));
            std::fs::write(&tmp, &bytes).unwrap();
            let (sha, n) = crate::pom::hash_file(&tmp).unwrap();
            std::fs::rename(&tmp, crate::pom::part_path(&folder, &sha).unwrap()).unwrap();
            parts.push(PomPart {
                sha256: sha.clone(),
                bytes: n,
                start_layer: start,
                end_layer: end,
                is_first: start == 0,
                is_last: end == 31,
                tp: None,
            });
            hashes.push(sha);
        }

        let m = PomManifest::new(
            PomModel {
                name: "qwen3-8b".into(),
                label: "qwen3:8b".into(),
                total_layers: 32,
                quant: Some("Q4_K_M".into()),
            },
            PomKind::Layers,
            "no-1",
            "a".repeat(64),
            parts,
        );
        crate::pom::finalize_run(root, &folder, &m).unwrap();
        (m, hashes)
    }

    /// The reported defect: the slice showed up with a hash name, as if it were
    /// a whole model. The name the operator reads has to say **which model** and
    /// **which layers**; the hash is internal identification.
    #[test]
    fn a_part_is_named_by_the_model_and_the_layers_never_by_the_hash() {
        let root = std::env::temp_dir().join(format!("pom-cat-{}", uuid::Uuid::new_v4().simple()));
        let (_m, hashes) = sliced_model(&root);

        let cat = discover(&[], &root);
        assert_eq!(cat.models.len(), 2, "both parts enter the catalog");

        for m in &cat.models {
            assert!(
                !crate::pom::is_sha256_hex(m.name.trim_end_matches(".gguf")),
                "the name cannot be the hash: {}",
                m.name
            );
            assert!(m.name.contains("qwen3:8b"), "the model label: {}", m.name);
            // And the hash stays available, as side information.
            assert!(m
                .sha256
                .as_deref()
                .is_some_and(|h| hashes.contains(&h.to_string())));
            assert!(
                m.is_shard(),
                "with a manifest, it is a slice - not a whole model"
            );
            assert_eq!(m.total_layers, Some(32));
            assert_eq!(m.quant.as_deref(), Some("Q4_K_M"));
        }

        let first = cat
            .models
            .iter()
            .find(|m| m.shard_range == Some((0, 15)))
            .expect("the range comes from the manifest");
        assert!(first.name.contains("L0-15"), "{}", first.name);

        // And the set closes, which is what the deploy screen needs.
        assert_eq!(cat.shard_sets.len(), 1);
        let set = &cat.shard_sets[0];
        assert!(set.complete);
        // The set's key is the original source, so that all the pipeline
        // alternatives and the TP shards of the same model share the group.
        assert_eq!(
            set.group,
            format!("qwen3-8b-{}", crate::pom::short_id(&_m.pom_id))
        );
        // ...but what the screen shows is the model's label.
        assert_eq!(set.model_label, "qwen3:8b");
        assert_eq!(set.pom_id, _m.pom_id);

        std::fs::remove_dir_all(&root).ok();
    }

    /// The same original file, sliced in two ways, shares the folder and
    /// the manifest; the catalog preserves all the alternatives of `parts`.
    #[test]
    fn two_slicings_of_the_same_file_land_in_the_same_folder() {
        let root = std::env::temp_dir().join(format!("pom-col-{}", uuid::Uuid::new_v4().simple()));

        // Two runs of the same model, with different cuts.
        let one = make_slice(
            &root,
            "qwen3-8b",
            "qwen3:8b",
            32,
            &[(0, 15, 16), (16, 31, 12)],
        );
        let other = make_slice(
            &root,
            "qwen3-8b",
            "qwen3:8b",
            32,
            &[(0, 19, 20), (20, 31, 9)],
        );

        assert_eq!(
            one.pom_id, other.pom_id,
            "the source is the identity of the model"
        );
        let one_folder = crate::pom::dir_for(&root, &one);
        let other_folder = crate::pom::dir_for(&root, &other);
        assert_eq!(one_folder, other_folder, "a single manifest per source");
        assert!(one_folder.is_dir());

        // The four parts appear in the same manifest, each with its range.
        let cat = discover(&[], &root);
        assert_eq!(cat.models.len(), 4);
        assert_eq!(cat.shard_sets.len(), 1, "one set per original file");
        assert!(cat.shard_sets[0].complete);
        assert_eq!(cat.shard_sets[0].shards.len(), 4);

        std::fs::remove_dir_all(&root).ok();
    }

    /// Cuts a model into ranges and seals the run, as production does.
    fn make_slice(
        root: &Path,
        name: &str,
        label: &str,
        total: u32,
        cuts: &[(u32, u32, u32)],
    ) -> crate::pom::PomManifest {
        let work = crate::pom::scratch_dir(root);
        std::fs::create_dir_all(&work).unwrap();

        let mut parts = Vec::new();
        for (start, end, layers) in cuts {
            let bytes = crate::splitter::test_gguf_bytes(*layers);
            let tmp = work.join(format!("tmp-{start}"));
            std::fs::write(&tmp, &bytes).unwrap();
            let (sha, n) = crate::pom::hash_file(&tmp).unwrap();
            std::fs::rename(&tmp, crate::pom::part_path(&work, &sha).unwrap()).unwrap();
            parts.push(crate::pom::PomPart {
                sha256: sha,
                bytes: n,
                start_layer: *start,
                end_layer: *end,
                is_first: *start == 0,
                is_last: *end + 1 >= total,
                tp: None,
            });
        }

        let m = crate::pom::PomManifest::new(
            crate::pom::PomModel {
                name: name.into(),
                label: label.into(),
                total_layers: total,
                quant: None,
            },
            crate::pom::PomKind::Layers,
            "no-1",
            "a".repeat(64),
            parts,
        );
        crate::pom::finalize_run(root, &work, &m).unwrap();
        m
    }

    /// Without a manifest the file is a slice of nothing: it is a GGUF someone
    /// left in the folder, and it still shows up under its own name.
    #[test]
    fn a_loose_gguf_in_the_slices_folder_does_not_become_a_part() {
        let root = std::env::temp_dir().join(format!("pom-cat-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("modelo-inteiro.gguf"),
            crate::splitter::test_gguf_bytes(8),
        )
        .unwrap();

        let cat = discover(&[], &root);
        assert_eq!(cat.models.len(), 1);
        assert_eq!(cat.models[0].name, "modelo-inteiro.gguf");
        assert!(cat.models[0].sha256.is_none());
        assert!(cat.models[0].shard_group.is_none());

        std::fs::remove_dir_all(&root).ok();
    }

    /// A part listed in the manifest but absent from disk does not enter the
    /// index: it describes what exists, not what should exist.
    #[test]
    fn the_index_only_knows_parts_that_are_on_disk() {
        let root = std::env::temp_dir().join(format!("pom-cat-{}", uuid::Uuid::new_v4().simple()));
        let (m, hashes) = sliced_model(&root);

        let folder = crate::pom::dir_for(&root, &m);
        std::fs::remove_file(crate::pom::part_path(&folder, &hashes[1]).unwrap()).unwrap();

        let index = part_index(&root);
        assert_eq!(index.len(), 1);
        assert!(index.values().all(|c| c.sha256 == hashes[0]));
        assert_eq!(m.parts.len(), 2, "o manifesto segue descrevendo as duas");

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_hugging_face_folder_is_a_safetensors_model_read_from_its_config() {
        let library = tempfile::tempdir().unwrap();
        let folder = library.path().join("org/Model-NVFP4");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("config.json"),
            r#"{"model_type":"gemma4","text_config":{"num_hidden_layers":30,"max_position_embeddings":262144,"hidden_size":2816},"quantization_config":{"quant_method":"modelopt"}}"#,
        )
        .unwrap();
        std::fs::write(
            folder.join("model-00001-of-00001.safetensors"),
            vec![0u8; 2048],
        )
        .unwrap();
        let mut found = Vec::new();
        scan_hf_dir(library.path(), &mut found);
        assert_eq!(found.len(), 1);
        let model = &found[0];
        assert_eq!(model.format.as_deref(), Some("safetensors"));
        assert_eq!(model.name, "org/Model-NVFP4");
        assert_eq!(model.architecture.as_deref(), Some("gemma4"));
        assert_eq!(model.total_layers, Some(30));
        assert_eq!(model.context_length, Some(262144));
        assert_eq!(model.quant.as_deref(), Some("modelopt"));
        assert_eq!(model.size_bytes, 2048);
        let mut enriched = found[0].clone();
        assert!(matches!(enrich_model(&mut enriched), EnrichResult::Ready));
        assert!(
            metadata_is_current(&enriched),
            "an enriched folder is current, never enriched again"
        );
    }

    #[test]
    fn a_folder_whose_index_points_into_a_subfolder_is_found_with_its_size() {
        let library = tempfile::tempdir().unwrap();
        let folder = library.path().join("Model-FP4");
        std::fs::create_dir_all(folder.join("tensors")).unwrap();
        std::fs::write(
            folder.join("config.json"),
            r#"{"model_type":"qwen4_exp","text_config":{"num_hidden_layers":48}}"#,
        )
        .unwrap();
        std::fs::write(folder.join("model.safetensors.index.json"), "{}").unwrap();
        std::fs::write(folder.join("tensors/part-1.safetensors"), vec![0u8; 3000]).unwrap();
        let mut found = Vec::new();
        scan_hf_dir(library.path(), &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].architecture.as_deref(), Some("qwen4_exp"));
        assert_eq!(found[0].total_layers, Some(48));
        assert_eq!(found[0].size_bytes, 3000);
    }
    fn basalt_pack(meta: &str) -> Vec<u8> {
        let mut file = vec![0u8; 64 << 10];
        file[..8].copy_from_slice(b"BASALTMF");
        file[8..12].copy_from_slice(&2u32.to_le_bytes());
        file[12..16].copy_from_slice(&1u32.to_le_bytes());
        file[64..68].copy_from_slice(b"meta");
        let offset = file.len() as u64;
        file[128..136].copy_from_slice(&offset.to_le_bytes());
        file[136..144].copy_from_slice(&(meta.len() as u64).to_le_bytes());
        file.extend_from_slice(meta.as_bytes());
        file
    }

    #[test]
    fn a_basalt_pack_is_read_from_its_meta_section() {
        let library = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(library.path().join("packs")).unwrap();
        let pack = basalt_pack(
            r#"{"format":"basalt","version":2,"gguf_kv":{"general.architecture":"qwen4exp","qwen4exp.block_count":41,"qwen4exp.context_length":1048576,"qwen4exp.embedding_length":2048,"qwen4exp.expert_count":256}}"#,
        );
        std::fs::write(
            library.path().join("packs/Qwen4-35B-A3B-NVFP4.basalt"),
            &pack,
        )
        .unwrap();
        std::fs::write(library.path().join("packs/broken.basalt"), b"not a pack").unwrap();
        let mut found = Vec::new();
        scan_basalt_dir(library.path(), &mut found);
        assert_eq!(found.len(), 1);
        let model = &found[0];
        assert_eq!(model.format.as_deref(), Some("basalt"));
        assert_eq!(model.name, "packs/Qwen4-35B-A3B-NVFP4.basalt");
        assert_eq!(model.architecture.as_deref(), Some("qwen4exp"));
        assert_eq!(model.total_layers, Some(41));
        assert_eq!(model.context_length, Some(1048576));
        assert_eq!(model.embedding_length, Some(2048));
        assert!(model.is_moe);
        assert_eq!(model.mmproj_path, None, "no vision section, no projector");
        assert_eq!(model.size_bytes, pack.len() as u64);
        let mut enriched = found[0].clone();
        assert!(matches!(enrich_model(&mut enriched), EnrichResult::Ready));
        assert!(metadata_is_current(&enriched));
    }

    #[test]
    fn a_basalt_pack_with_vision_is_its_own_projector() {
        let library = tempfile::tempdir().unwrap();
        let file = library.path().join("v.basalt");
        std::fs::write(
            &file,
            basalt_pack(r#"{"gguf_kv":{"general.architecture":"qwen4exp"},"vision":{"mmproj":"vision/mmproj"}}"#),
        )
        .unwrap();
        let mut found = Vec::new();
        scan_basalt_dir(library.path(), &mut found);
        assert_eq!(
            found[0].mmproj_path.as_deref(),
            Some(file.to_str().unwrap())
        );
        assert!(validate_mmproj_pair(&file, &file).is_ok());
        assert!(validate_mmproj_pair(&file, &library.path().join("mmproj.gguf")).is_err());
    }

    #[test]
    fn a_basalt_file_of_another_version_is_skipped() {
        let library = tempfile::tempdir().unwrap();
        let mut pack = basalt_pack(r#"{"gguf_kv":{"general.architecture":"gemma4"}}"#);
        pack[8..12].copy_from_slice(&1u32.to_le_bytes());
        std::fs::write(library.path().join("old.basalt"), &pack).unwrap();
        let mut found = Vec::new();
        scan_basalt_dir(library.path(), &mut found);
        assert!(found.is_empty());
    }

    fn package(library: &Path, relative: &str, descriptor: &str) -> PathBuf {
        let folder = library.join(relative);
        std::fs::create_dir_all(folder.join("onnx")).unwrap();
        std::fs::write(folder.join(crate::brand::package_filename()), descriptor).unwrap();
        std::fs::write(folder.join("onnx/model.onnx"), vec![0u8; 1000]).unwrap();
        std::fs::write(folder.join("onnx/model.onnx_data"), vec![0u8; 5000]).unwrap();
        std::fs::write(folder.join("tokenizer.json"), vec![0u8; 24]).unwrap();
        folder
    }

    #[test]
    fn a_package_folder_is_a_model_read_from_its_descriptor() {
        let library = tempfile::tempdir().unwrap();
        let descriptor = r#"{"format":"s1s2","architecture":"s1s2","total_layers":36,"context_length":8192,"hidden_size":2560}"#;
        package(library.path(), "org/Pack-q4", descriptor);
        let mut found = Vec::new();
        scan_package_dir(library.path(), &mut found);
        assert_eq!(found.len(), 1);
        let model = &found[0];
        assert_eq!(model.format.as_deref(), Some("s1s2"));
        assert_eq!(model.name, "org/Pack-q4");
        assert_eq!(model.architecture.as_deref(), Some("s1s2"));
        assert_eq!(model.total_layers, Some(36));
        assert_eq!(model.context_length, Some(8192));
        assert_eq!(model.embedding_length, Some(2560));
        assert_eq!(
            model.size_bytes,
            6024 + descriptor.len() as u64,
            "every file counts, not the safetensors only"
        );
        let mut enriched = found[0].clone();
        assert!(matches!(enrich_model(&mut enriched), EnrichResult::Ready));
        assert!(metadata_is_current(&enriched));
    }

    #[test]
    fn a_descriptor_that_does_not_read_leaves_the_folder_unlisted() {
        let library = tempfile::tempdir().unwrap();
        for (index, descriptor) in [
            "not json",
            r#"{"architecture":"s1s2"}"#,
            r#"{"format":"s1s2"}"#,
            r#"{"format":"S1S2","architecture":"s1s2"}"#,
            r#"{"format":"gguf","architecture":"llama"}"#,
            r#"{"format":"safetensors","architecture":"llama"}"#,
        ]
        .iter()
        .enumerate()
        {
            package(library.path(), &format!("bad{index}"), descriptor);
        }
        let mut found = Vec::new();
        scan_package_dir(library.path(), &mut found);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn the_descriptor_wins_over_a_config_json_in_the_same_folder() {
        let library = tempfile::tempdir().unwrap();
        let folder = package(
            library.path(),
            "Both",
            r#"{"format":"s1s2","architecture":"s1s2","total_layers":36}"#,
        );
        std::fs::write(
            folder.join("config.json"),
            r#"{"model_type":"qwen3","num_hidden_layers":36}"#,
        )
        .unwrap();
        std::fs::write(folder.join("heads.safetensors"), vec![0u8; 100]).unwrap();
        let catalog = discover_fast(
            &[library.path().to_path_buf()],
            &library.path().join("shards"),
        );
        let listed: Vec<_> = catalog
            .models
            .iter()
            .filter(|model| model.path == folder.display().to_string())
            .collect();
        assert_eq!(listed.len(), 1, "the folder is one model");
        assert_eq!(listed[0].format.as_deref(), Some("s1s2"));
    }

    #[test]
    fn a_package_folder_is_not_searched_inside() {
        let library = tempfile::tempdir().unwrap();
        let outer = package(
            library.path(),
            "Outer",
            r#"{"format":"s1s2","architecture":"s1s2"}"#,
        );
        let inner = outer.join("nested");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(
            inner.join(crate::brand::package_filename()),
            r#"{"format":"s1s2","architecture":"s1s2"}"#,
        )
        .unwrap();
        let mut found = Vec::new();
        scan_package_dir(library.path(), &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Outer");
    }

    #[test]
    fn a_package_without_a_layer_count_is_one_unit() {
        let library = tempfile::tempdir().unwrap();
        package(
            library.path(),
            "p",
            r#"{"format":"s1s2","architecture":"s1s2"}"#,
        );
        let mut found = Vec::new();
        scan_package_dir(library.path(), &mut found);
        assert_eq!(found[0].total_layers, Some(1));
    }

    #[test]
    fn a_large_descriptor_is_not_read() {
        let library = tempfile::tempdir().unwrap();
        let padding = " ".repeat(70 * 1024);
        package(
            library.path(),
            "p",
            &format!(r#"{{"format":"s1s2","architecture":"s1s2"}}{padding}"#),
        );
        let mut found = Vec::new();
        scan_package_dir(library.path(), &mut found);
        assert!(found.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_package_with_a_link_outside_its_folder_is_not_listed() {
        let library = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.key"), b"k").unwrap();
        let folder = package(
            library.path(),
            "p",
            r#"{"format":"s1s2","architecture":"s1s2"}"#,
        );
        std::os::unix::fs::symlink(
            outside.path().join("secret.key"),
            folder.join("onnx/data.bin"),
        )
        .unwrap();
        let mut found = Vec::new();
        scan_package_dir(library.path(), &mut found);
        assert!(found.is_empty());
        std::fs::remove_file(folder.join("onnx/data.bin")).unwrap();
        std::os::unix::fs::symlink(folder.join("tokenizer.json"), folder.join("onnx/tok.json"))
            .unwrap();
        scan_package_dir(library.path(), &mut found);
        assert_eq!(found.len(), 1, "a link inside the folder is fine");
    }
}
