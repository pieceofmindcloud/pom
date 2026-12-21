//! Services a plugin offers to the cluster, and the authenticated path a peer
//! uses to reach a plugin on another machine.
//!
//! A plugin is local to its node, but what it runs can matter to everyone: a
//! vector database that is the retrieval source of the pipeline, for example.
//! Two generic pieces make that visible and reachable without the node knowing
//! any plugin:
//!
//! - `host.services`: a running plugin may describe what it serves. The node
//!   validates the answer and publishes it in `NodeInfo.plugin_services`, which
//!   is how the dashboard draws the service next to its machine.
//! - `POST /api/internal/plugins/:code/peer/:op`: a peer calls the plugin's
//!   `peer.<op>` operation. The call must carry the signed control envelope, so
//!   the plugin receives **who** is asking - the caller's `node_id` and whether
//!   it serves layer 0 of a model - and decides what to hand over. This is how
//!   a plugin shares a secret with the heads of the network and nobody else.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_SERVICES_PER_PLUGIN: usize = 8;
const MAX_TEXT: usize = 200;
pub(crate) const MAX_PEER_BODY: usize = 256 * 1024;
/// `/api/ui/node` is polled by every dashboard; the plugins are asked at most
/// this often.
const SERVICES_TTL: Duration = Duration::from_secs(5);

/// One service of a plugin, as the dashboard shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct PluginService {
    pub plugin_code: String,
    /// Stable within the plugin: `rag`.
    pub id: String,
    /// What the service is for, from a short open vocabulary: `rag`.
    pub kind: String,
    /// Product name shown to the operator: `Qdrant`.
    pub name: String,
    /// `ready`, `starting`, `installing`, `waiting` or `error`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// For a service of kind `inference`: the GGUF architectures its engine
    /// runs (`general.architecture`), which the deploy screen uses to offer
    /// only the models that engine can serve.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub architectures: Vec<String>,
    /// For a service of kind `inference`: the settings its engine takes,
    /// which the deploy inspector draws and `engine.load` receives back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<EngineSetting>,
    /// For a service of kind `inference`: its engine also runs POM layer
    /// slices, one stage per machine, linked through the nodes
    /// (`plugin_engine`, the stage link).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stages: bool,
    /// For a service with `stages`: the architectures whose models it runs as
    /// layer slices, when not all of them. A model of another architecture of
    /// `architectures` runs on that engine as the whole model only. Empty: every
    /// architecture it runs also runs in slices.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stage_architectures: Vec<String>,
    /// For a service with `stages`: the architectures whose stage it can also
    /// cut from the whole model at run time (`range` in `engine.load`), so the
    /// machine keeps the whole file and writes no slice. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stage_ranges: Vec<String>,
    /// Kind `inference`: the model architectures whose drafter file its engine takes from the deployment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub draft_architectures: Vec<String>,
    /// Kind `inference`: the Hugging Face `model_type`s whose model folders
    /// (safetensors, `catalog::describe_hf_folder`) its engine runs whole.
    /// Empty: it runs GGUF files only (`architectures`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hf_architectures: Vec<String>,
    /// Kind `inference`: the `format`s of model package folders (the descriptor's `format`,
    /// `catalog::describe_package_folder`) its engine runs whole. A package is a folder of the engine's own
    /// files (graphs, a tokenizer, head files) that is neither a GGUF nor a Hugging Face `config.json` folder.
    /// Empty: it runs no package.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder_formats: Vec<String>,
    /// For a service of kind `inference`: the routes its engine serves beyond
    /// generation. A client reaches one at `POST /v1/engines/:code/<path>`,
    /// and the engine receives it at `POST /pom/route/<path>`
    /// (`plugin_engine_route`). Empty: the engine serves generation only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<EngineRoute>,
    /// Kind `inference`: the architectures (`general.architecture` of the
    /// source GGUF) whose Basalt packs (`*.basalt`,
    /// `catalog::describe_basalt`) its engine runs whole.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub basalt_architectures: Vec<String>,
    /// Kind `inference`: the NVIDIA compute capabilities its engine runs on
    /// (`"12.0"`, `"12.1"`). Empty: any GPU. The deploy screen offers only
    /// the cards whose `gpu_ids` capability is listed (a card whose
    /// capability is unknown stays offered) and the node hands the engine
    /// only those (`plugin_engine::chosen_gpus`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpu_compute_capabilities: Vec<String>,
    /// For a service of kind `inference`: its engine reads images through the
    /// deployment's vision projector (`mmproj_path`), so the deploy screen
    /// offers the projector for it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub vision: bool,
    /// For a service of kind `inference`: the POM deployment settings that
    /// apply to its engine (`POM_SETTINGS`), which the deploy inspector draws
    /// in their own card, apart from the engine's settings.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pom_settings: Vec<String>,
    /// For a service of kind `image`: the image model components it serves
    /// now (`components.rs`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<ServedComponent>,
    /// For a service of kind `image`: the workflows the Chat may run on this
    /// machine (`chat_image.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workflows: Vec<ImageWorkflow>,
    /// For a service of kind `acp_agent`: where the plugin's upstream speaks
    /// the Agent Client Protocol, for the Chat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acp: Option<AcpAgent>,
    /// Any kind: the plugin answers `rpc.logs` (`{ service }` -> `{ lines }`)
    /// with this service's own log, which the Logs screen shows in a tab of
    /// its own. An inference service without it still gets the tab, read from
    /// the `log` its `status` returns.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub logs: bool,
    /// For a service of kind `audio`: the audio models it serves now
    /// (`audio.rs`), as the plugin publishes them in `models`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_models: Vec<AudioModel>,
    /// For a service of kind `speech`: the voices it speaks (`speech.rs`), as
    /// the plugin publishes them in `voices`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub voices: Vec<SpeechVoice>,
    /// For a service of kind `speech`: the utterances being made now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_flight: Option<u32>,
}

/// One voice a `speech` service speaks (`pom-plugin-tts`): `id` is
/// `<engine>:<name>`, the name the Chat and `/v1/audio/speech` ask for.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub(crate) struct SpeechVoice {
    pub id: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub gender: String,
}

/// Most voices one speech service may publish.
const MAX_VOICES: usize = 256;

fn parse_voices(kind: &str, value: &Value) -> Vec<SpeechVoice> {
    if kind != "speech" {
        return Vec::new();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_VOICES)
        .filter_map(|v| {
            let id =
                text(&v["id"]).filter(|id| id.len() <= 128 && !id.contains(char::is_whitespace))?;
            let field = |key: &str| text(&v[key]).unwrap_or_default();
            Some(SpeechVoice {
                id,
                engine: field("engine"),
                name: field("name"),
                lang: field("lang"),
                gender: field("gender"),
            })
        })
        .collect()
}

/// One audio model an `audio` service serves (`pom-plugin-whisper.cpp`).
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub(crate) struct AudioModel {
    pub deploy_id: String,
    pub name: String,
    pub file: String,
    /// `loading`, `ready` or `error`.
    pub state: String,
    #[serde(default)]
    pub in_flight: u32,
}

/// Most audio models one service may publish.
const MAX_AUDIO_MODELS: usize = 64;

fn parse_audio_models(kind: &str, value: &Value) -> Vec<AudioModel> {
    if kind != "audio" {
        return Vec::new();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_AUDIO_MODELS)
        .filter_map(|m| {
            let deploy_id = m["deploy_id"]
                .as_str()
                .filter(|id| crate::audio::valid_deploy_id(id))?;
            let state = m["state"]
                .as_str()
                .filter(|s| ["loading", "ready", "error"].contains(s))?;
            Some(AudioModel {
                deploy_id: deploy_id.to_owned(),
                name: text(&m["name"]).unwrap_or_else(|| deploy_id.to_owned()),
                file: text(&m["file"]).unwrap_or_default(),
                state: state.to_owned(),
                in_flight: m["in_flight"]
                    .as_u64()
                    .unwrap_or(0)
                    .min(u64::from(u32::MAX)) as u32,
            })
        })
        .collect()
}

/// One route an inference service serves beyond generation: a relative
/// `path` (`decide`, `image/decide`), the part after `/v1/engines/:code/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct EngineRoute {
    pub path: String,
}

/// Longest route path accepted, and how many routes one service may declare.
const MAX_ROUTE_PATH: usize = 128;
const MAX_ROUTES: usize = 32;

/// Whether `path` is a relative route path: segments of lowercase letters,
/// digits, `.`, `_` and `-` joined by single `/`, no segment made only of dots
/// (so no `.` or `..`), at most 128 bytes. A client path is checked with the
/// same rule before it is matched against what a service declares.
pub(crate) fn valid_route_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_ROUTE_PATH
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && !segment.bytes().all(|byte| byte == b'.')
                && segment.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'.' | b'_' | b'-')
                })
        })
}

/// `routes` of an `inference` entry: `[{"path": "decide"}]` (a bare string
/// is read too). An entry that is not a valid relative path is dropped, a
/// path declared twice counts once, and the list stops at `MAX_ROUTES`.
fn parse_routes(kind: &str, value: &Value) -> Vec<EngineRoute> {
    let mut routes: Vec<EngineRoute> = Vec::new();
    if kind != "inference" {
        return routes;
    }
    for entry in value.as_array().into_iter().flatten() {
        let Some(path) = entry.as_str().or_else(|| entry["path"].as_str()) else {
            continue;
        };
        if !valid_route_path(path) || routes.iter().any(|route| route.path == path) {
            continue;
        }
        if routes.len() == MAX_ROUTES {
            break;
        }
        routes.push(EngineRoute {
            path: path.to_owned(),
        });
    }
    routes
}

/// An ACP agent a plugin serves: `path` on its own upstream (`ui.upstream`),
/// reached by the browser as `/api/ui/plugins/<code>/proxy<path>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub(crate) struct AcpAgent {
    pub path: String,
    pub protocol_version: u32,
}

/// Longest `acp.path` accepted.
const MAX_ACP_PATH: usize = 128;

/// `acp` of an `acp_agent` entry: a plain absolute path (letters, digits,
/// `/._-`, no `..` segment, at most 128 bytes) and an ACP major version >= 1.
fn parse_acp(entry: &Value) -> Option<AcpAgent> {
    let path = entry["path"].as_str()?;
    let plain = path.len() >= 2
        && path.len() <= MAX_ACP_PATH
        && path.starts_with('/')
        && !path.starts_with("//")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
        && !path.split('/').any(|segment| segment == "..");
    let protocol_version = u32::try_from(entry["protocol_version"].as_u64()?).ok()?;
    (plain && protocol_version >= 1).then(|| AcpAgent {
        path: path.to_owned(),
        protocol_version,
    })
}

/// What the node keeps of an agent while its on-demand plugin is stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub(crate) struct SavedAgent {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub acp: AcpAgent,
}

/// The agents among `services`, as the node saves them.
pub(crate) fn saved_agents(services: &[PluginService]) -> Vec<SavedAgent> {
    services
        .iter()
        .filter_map(|service| {
            Some(SavedAgent {
                id: service.id.clone(),
                name: service.name.clone(),
                version: service.version.clone(),
                acp: service.acp.clone()?,
            })
        })
        .collect()
}

/// The Chat's agents: the live ones of running plugins, and the saved ones
/// (status `stopped`) of installed on-demand plugins whose process is
/// stopped. A plugin that is not installed has none, whatever was saved.
pub(crate) fn chat_agents(
    live: &[PluginService],
    saved: &std::collections::BTreeMap<String, Vec<SavedAgent>>,
    installed: &[crate::plugins::PluginSummary],
) -> Vec<PluginService> {
    let mut agents = Vec::new();
    for plugin in installed {
        if plugin.running {
            agents.extend(
                live.iter()
                    .filter(|s| s.plugin_code == plugin.code && s.acp.is_some())
                    .cloned(),
            );
        } else if plugin.lifecycle.is_on_demand() {
            for agent in saved.get(&plugin.code).into_iter().flatten() {
                agents.push(PluginService {
                    plugin_code: plugin.code.clone(),
                    id: agent.id.clone(),
                    kind: "acp_agent".into(),
                    name: agent.name.clone(),
                    status: "stopped".into(),
                    version: agent.version.clone(),
                    acp: Some(agent.acp.clone()),
                    ..PluginService::empty()
                });
            }
        }
    }
    agents
}

impl PluginService {
    fn empty() -> Self {
        Self {
            plugin_code: String::new(),
            id: String::new(),
            kind: String::new(),
            name: String::new(),
            status: String::new(),
            version: None,
            detail: None,
            architectures: Vec::new(),
            settings: Vec::new(),
            stages: false,
            stage_architectures: Vec::new(),
            stage_ranges: Vec::new(),
            draft_architectures: Vec::new(),
            hf_architectures: Vec::new(),
            folder_formats: Vec::new(),
            routes: Vec::new(),
            basalt_architectures: Vec::new(),
            gpu_compute_capabilities: Vec::new(),
            vision: false,
            pom_settings: Vec::new(),
            components: Vec::new(),
            workflows: Vec::new(),
            acp: None,
            logs: false,
            audio_models: Vec::new(),
            voices: Vec::new(),
            in_flight: None,
        }
    }
}

/// A ComfyUI workflow the Chat can run: a deployment's built-in text to
/// image (`builtin:<deploy_id>`) or one an admin published (`pub:<slug>`).
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub(crate) struct ImageWorkflow {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deploy_id: Option<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
    /// What the workflow does (the Chat's model reads it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The values a published workflow takes; empty for a built-in one and
    /// for a plugin that lists none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<WorkflowParam>,
}

/// One value a published workflow takes. The graph's node and input stay in
/// the plugin.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub(crate) struct WorkflowParam {
    pub key: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// `text`, `number`, `integer`, `boolean`, `choice` or `image`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<Value>>,
}

const MAX_WORKFLOWS: usize = 32;
pub(crate) const MAX_PARAMS: usize = 24;
const PARAM_TYPES: [&str; 6] = ["text", "number", "integer", "boolean", "choice", "image"];
const MAX_PARAM_OPTIONS: usize = 200;

/// A scalar a parameter may hold: a short string, a number or a boolean.
fn scalar(value: &Value) -> Option<Value> {
    match value {
        Value::Bool(_) | Value::Number(_) => Some(value.clone()),
        Value::String(text) if text.len() <= 8000 => Some(value.clone()),
        _ => None,
    }
}

fn parse_param(entry: &Value) -> Option<WorkflowParam> {
    let key = entry["key"].as_str().filter(|key| {
        !key.is_empty()
            && key.len() <= 40
            && key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    })?;
    let kind = entry["type"].as_str().filter(|k| PARAM_TYPES.contains(k))?;
    let options = match kind {
        "choice" => {
            let list: Vec<Value> = entry["options"]
                .as_array()?
                .iter()
                .filter_map(scalar)
                .take(MAX_PARAM_OPTIONS)
                .collect();
            if list.is_empty() {
                return None;
            }
            Some(list)
        }
        _ => None,
    };
    let bound = |name: &str| {
        matches!(kind, "number" | "integer")
            .then(|| entry[name].as_f64())
            .flatten()
    };
    Some(WorkflowParam {
        key: key.to_owned(),
        label: text(&entry["label"]).unwrap_or_else(|| key.to_owned()),
        description: short_text(&entry["description"], 300),
        kind: kind.to_owned(),
        default: (kind != "image")
            .then(|| scalar(&entry["default"]))
            .flatten(),
        min: bound("min"),
        max: bound("max"),
        options,
    })
}

/// A trimmed text of at most `limit` bytes without control characters.
fn short_text(value: &Value, limit: usize) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && text.len() <= limit && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}

fn workflow_id(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    (!text.is_empty()
        && text.len() <= 96
        && text.bytes().all(|byte| {
            byte.is_ascii_lowercase()
                || byte.is_ascii_digit()
                || matches!(byte, b'.' | b'_' | b'-' | b':')
        }))
    .then(|| text.to_owned())
}

fn parse_workflows(kind: &str, value: &Value) -> Vec<ImageWorkflow> {
    if kind != "image" {
        return Vec::new();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_WORKFLOWS)
        .filter_map(|entry| {
            Some(ImageWorkflow {
                id: workflow_id(&entry["id"])?,
                name: text(&entry["name"])?,
                deploy_id: slug(&entry["deploy_id"]),
                inputs: entry["inputs"]
                    .as_array()
                    .map(|list| list.iter().filter_map(slug).take(MAX_PARAMS).collect())
                    .unwrap_or_default(),
                description: short_text(&entry["description"], 500),
                params: entry["params"]
                    .as_array()
                    .map(|list| {
                        let mut seen = std::collections::HashSet::new();
                        list.iter()
                            .filter_map(parse_param)
                            .filter(|p| seen.insert(p.key.clone()))
                            .take(MAX_PARAMS)
                            .collect()
                    })
                    .unwrap_or_default(),
            })
        })
        .collect()
}

/// One image model component a plugin serves: a part of an image deployment.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub(crate) struct ServedComponent {
    pub deploy_id: String,
    pub name: String,
    /// `diffusion`, `text_encoder` or `vae`.
    pub component: String,
    /// File names (never paths).
    pub files: Vec<String>,
    /// `ready`, `loading` or `error`.
    pub status: String,
    /// Calls being served now, when the plugin counts them.
    #[serde(default)]
    pub in_flight: Option<u32>,
}

const MAX_COMPONENTS: usize = 64;

fn parse_components(kind: &str, value: &Value) -> Vec<ServedComponent> {
    if kind != "image" {
        return Vec::new();
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .take(MAX_COMPONENTS)
        .filter_map(|entry| {
            Some(ServedComponent {
                deploy_id: slug(&entry["deploy_id"])?,
                name: text(&entry["name"])?,
                component: slug(&entry["component"])?,
                files: entry["files"]
                    .as_array()
                    .map(|files| files.iter().filter_map(text).take(8).collect())
                    .unwrap_or_default(),
                status: entry["status"]
                    .as_str()
                    .filter(|s| ["ready", "loading", "error"].contains(s))?
                    .to_owned(),
                in_flight: entry["in_flight"]
                    .as_u64()
                    .map(|n| n.min(u64::from(u16::MAX)) as u32),
            })
        })
        .collect()
}

/// The POM deployment settings an inference service may declare, by their
/// `RuntimeParams` name. The first two act on the hidden state the nodes carry
/// between the stages of a model split across machines; `inference_role` is a
/// whole-model machine's part in a prefill/decode split (`plugin_engine`), and
/// `prefill_min_tokens` the split's threshold. `cache_types`, `batch` and
/// `sampling` are groups of llama.cpp's default settings an engine takes: the
/// deploy inspector draws them in the same Default settings card, and
/// `engine.load` carries their values (`plugin_engine::load_params`).
const POM_SETTINGS: [&str; 7] = [
    "prefill_max_inflight_chunks",
    "hidden_state_dtype",
    "inference_role",
    "prefill_min_tokens",
    "cache_types",
    "batch",
    "sampling",
];

fn parse_pom_settings(kind: &str, value: &Value) -> Vec<String> {
    let mut settings: Vec<String> = Vec::new();
    if kind != "inference" {
        return settings;
    }
    for name in value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if POM_SETTINGS.contains(&name) && !settings.iter().any(|known| known == name) {
            settings.push(name.to_owned());
        }
    }
    settings
}

const MAX_SETTINGS: usize = 32;
const MAX_OPTIONS: usize = 32;
const SETTING_KINDS: [&str; 5] = ["number", "integer", "boolean", "enum", "list"];

/// One setting an inference service's engine takes. The node only checks the
/// shape; the plugin validates the values when it loads the model.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct EngineSetting {
    /// Lowercase words separated by dots or underscores: `sampling.top_k`.
    pub key: String,
    /// `number`, `integer`, `boolean`, `enum` or `list` (of names).
    #[serde(rename = "type")]
    pub kind: String,
    /// Per language; `en` is always present.
    pub label: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub description: std::collections::BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// `pom`: the deployment's POM settings card draws it, whatever the slices; absent: the engine's card.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<String>,
}

fn setting_key(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    (!text.is_empty()
        && text.len() <= 64
        && text.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_')
        })
        && !text.starts_with('.')
        && !text.ends_with('.'))
    .then(|| text.to_owned())
}

/// Texts per language: `en` required for a label; languages are short tags.
fn localized(value: &Value, max_len: usize) -> std::collections::BTreeMap<String, String> {
    value
        .as_object()
        .map(|map| {
            map.iter()
                .filter(|(lang, _)| {
                    lang.len() <= 8 && lang.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
                .filter_map(|(lang, text)| {
                    let text = text.as_str()?.trim();
                    (!text.is_empty()
                        && text.len() <= max_len
                        && !text.chars().any(char::is_control))
                    .then(|| (lang.clone(), text.to_owned()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_setting(entry: &Value) -> Option<EngineSetting> {
    let key = setting_key(&entry["key"])?;
    let kind = entry["type"]
        .as_str()
        .filter(|kind| SETTING_KINDS.contains(kind))?
        .to_owned();
    let label = localized(&entry["label"], MAX_TEXT);
    if !label.contains_key("en") {
        return None;
    }
    let options: Vec<String> = if kind == "enum" {
        let options: Vec<String> = entry["options"]
            .as_array()?
            .iter()
            .filter_map(|option| text(option).filter(|option| option.len() <= 64))
            .take(MAX_OPTIONS)
            .collect();
        if options.is_empty() {
            return None;
        }
        options
    } else {
        Vec::new()
    };
    let bound = |field: &str| entry[field].as_f64().filter(|value| value.is_finite());
    Some(EngineSetting {
        key,
        kind,
        label,
        description: localized(&entry["description"], 600),
        min: bound("min"),
        max: bound("max"),
        options,
        placement: (entry["placement"].as_str() == Some("pom")).then(|| "pom".to_owned()),
    })
}

fn parse_settings(value: &Value) -> Vec<EngineSetting> {
    let mut settings: Vec<EngineSetting> = Vec::new();
    for setting in value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_setting)
    {
        if settings.len() == MAX_SETTINGS {
            break;
        }
        if !settings.iter().any(|known| known.key == setting.key) {
            settings.push(setting);
        }
    }
    settings
}

const MAX_ARCHITECTURES: usize = 16;

const STATUSES: [&str; 5] = ["ready", "starting", "installing", "waiting", "error"];

fn slug(value: &Value) -> Option<String> {
    let text = value.as_str()?;
    (!text.is_empty()
        && text.len() <= 64
        && text.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        }))
    .then(|| text.to_owned())
}

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && text.len() <= MAX_TEXT && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}

/// Reads a `host.services` answer: `{"services": [{id, kind, name, status,
/// version?, detail?}]}`. An entry that does not follow the contract is
/// dropped; the rest of the answer still counts.
pub(crate) fn parse_services(plugin_code: &str, answer: &Value) -> Vec<PluginService> {
    let Some(entries) = answer.get("services").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut services: Vec<PluginService> = Vec::new();
    for entry in entries.iter().take(MAX_SERVICES_PER_PLUGIN) {
        let (Some(id), Some(kind), Some(name)) = (
            slug(&entry["id"]),
            slug(&entry["kind"]),
            text(&entry["name"]),
        ) else {
            continue;
        };
        let Some(status) = entry["status"]
            .as_str()
            .filter(|status| STATUSES.contains(status))
        else {
            continue;
        };
        if services.iter().any(|service| service.id == id) {
            continue;
        }
        let acp = if kind == "acp_agent" {
            match parse_acp(&entry["acp"]) {
                Some(acp) => Some(acp),
                None => continue,
            }
        } else {
            None
        };
        let stages = kind == "inference" && entry["stages"] == true;
        let vision = kind == "inference" && entry["vision"] == true;
        let pom_settings = parse_pom_settings(&kind, &entry["pom_settings"]);
        let components = parse_components(&kind, &entry["components"]);
        let workflows = parse_workflows(&kind, &entry["workflows"]);
        let routes = parse_routes(&kind, &entry["routes"]);
        let kind_for_audio = kind.clone();
        services.push(PluginService {
            plugin_code: plugin_code.to_owned(),
            id,
            kind,
            name,
            status: status.to_owned(),
            version: text(&entry["version"]),
            detail: text(&entry["detail"]),
            architectures: entry["architectures"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(slug)
                        .take(MAX_ARCHITECTURES)
                        .collect()
                })
                .unwrap_or_default(),
            settings: parse_settings(&entry["settings"]),
            hf_architectures: entry["hf_architectures"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(slug)
                        .take(MAX_ARCHITECTURES)
                        .collect()
                })
                .unwrap_or_default(),
            folder_formats: entry["folder_formats"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(slug)
                        .take(MAX_ARCHITECTURES)
                        .collect()
                })
                .unwrap_or_default(),
            gpu_compute_capabilities: entry["gpu_compute_capabilities"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|value| value.as_str())
                        .filter(|cap| {
                            !cap.is_empty()
                                && cap.len() <= 8
                                && cap.chars().all(|c| c.is_ascii_digit() || c == '.')
                        })
                        .map(str::to_owned)
                        .take(MAX_ARCHITECTURES)
                        .collect()
                })
                .unwrap_or_default(),
            basalt_architectures: entry["basalt_architectures"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(slug)
                        .take(MAX_ARCHITECTURES)
                        .collect()
                })
                .unwrap_or_default(),
            draft_architectures: entry["draft_architectures"]
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(slug)
                        .take(MAX_ARCHITECTURES)
                        .collect()
                })
                .unwrap_or_default(),
            stage_ranges: if stages {
                entry["stage_ranges"]
                    .as_array()
                    .map(|list| {
                        list.iter()
                            .filter_map(slug)
                            .take(MAX_ARCHITECTURES)
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            },
            stage_architectures: if stages {
                entry["stage_architectures"]
                    .as_array()
                    .map(|list| {
                        list.iter()
                            .filter_map(slug)
                            .take(MAX_ARCHITECTURES)
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            },
            routes,
            stages,
            vision,
            pom_settings,
            components,
            workflows,
            acp,
            logs: entry["logs"] == true,
            audio_models: parse_audio_models(&kind_for_audio, &entry["models"]),
            voices: parse_voices(&kind_for_audio, &entry["voices"]),
            in_flight: (kind_for_audio == "speech").then(|| {
                entry["in_flight"]
                    .as_u64()
                    .unwrap_or(0)
                    .min(u64::from(u32::MAX)) as u32
            }),
        });
    }
    services
}

fn cache() -> &'static Mutex<Option<(Instant, Vec<PluginService>)>> {
    static CACHE: OnceLock<Mutex<Option<(Instant, Vec<PluginService>)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// The services of every running plugin of this node, for `NodeInfo`.
pub(crate) async fn node_services(plugins: &crate::plugins::PluginManager) -> Vec<PluginService> {
    if let Some((at, services)) = cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
    {
        if at.elapsed() < SERVICES_TTL {
            return services.clone();
        }
    }
    let answers = plugins.query_running("host.services").await;
    let services: Vec<PluginService> = answers
        .iter()
        .flat_map(|(code, answer)| parse_services(code, answer))
        .collect();
    // Agents first: a plugin is never "seen" before its agent is recorded.
    crate::user_session::note_agent_plugins(
        services
            .iter()
            .filter(|service| service.acp.is_some())
            .map(|service| service.plugin_code.as_str()),
    );
    // Every running plugin was asked: one that did not answer (no
    // `host.services`) cannot have announced an agent either.
    let running: Vec<String> = plugins
        .installed_summaries()
        .await
        .into_iter()
        .filter(|plugin| plugin.running)
        .map(|plugin| plugin.code)
        .collect();
    crate::user_session::note_seen_plugins(
        answers
            .iter()
            .map(|(code, _)| code.as_str())
            .chain(running.iter().map(String::as_str)),
    );
    // A stopped on-demand engine keeps its inference service, as `stopped`.
    let services = plugins.with_saved_inference_services(services).await;
    *cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some((Instant::now(), services.clone()));
    services
}

/// Drops the cached services, so a plugin just opened or closed shows at once.
pub(crate) fn invalidate_services() {
    *cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
}

/// An operation name of the peer API: lowercase words separated by dots,
/// dashes or underscores.
pub(crate) fn valid_peer_op(op: &str) -> bool {
    !op.is_empty()
        && op.len() <= 64
        && op.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
        && !op.starts_with('.')
        && !op.ends_with('.')
}

/// What the plugin is told about the peer that is calling it.
pub(crate) fn caller_of(peer: &crate::network::PeerInfo, role: &str) -> Value {
    let visitor = role == "visitor";
    json!({
        "node_id": peer.node_id,
        // Layer 0 is where every prompt enters a model: its head. An
        // inference node serves no layer, whatever it announces.
        "head": !visitor && peer.total_layers > 0 && peer.start_layer == 0,
        "model": peer.model,
        "role": role,
    })
}

/// This machine's own role, as the trust chain proves it: what a plugin is
/// told when the caller is its own node.
pub(crate) async fn local_role(state: &crate::gateway::GatewayState) -> &'static str {
    let profile = state.auth.read().await.profile;
    match state
        .admin_trust
        .effective_authority(&state.authority_principal, profile)
    {
        Some(crate::network_authority::EffectiveAuthority::Principal) => "principal",
        Some(_) => "admin",
        None if profile == crate::profile::NodeProfile::Visitor => "visitor",
        None => "member",
    }
}

/// The caller's role as the trust chain proves it, for a plugin that shares
/// something only with the admins: `principal`, `admin`, `visitor` or
/// `member`. The announced profile alone never makes a caller an admin.
pub(crate) fn caller_role(
    state: &crate::gateway::GatewayState,
    issuer: &crate::network_authority::AuthorityPrincipal,
    peer: &crate::network::PeerInfo,
) -> &'static str {
    if crate::gateway::peer_is_visitor(state, peer) {
        "visitor"
    } else if crate::gateway::issuer_is_principal(state, issuer) {
        "principal"
    } else if crate::network_authority::control_issuer_is_admin(&state.admin_trust.document(), issuer) {
        "admin"
    } else {
        "member"
    }
}

fn refuse(status: StatusCode, error: &str) -> Response {
    (status, axum::Json(json!({ "error": error }))).into_response()
}

/// `POST /api/internal/plugins/:code/peer/:op`: a peer asks this node's plugin
/// for something. Only a signed call from a live peer of this network gets
/// through; the plugin sees the caller and answers or refuses.
pub(crate) async fn plugin_peer_call(
    auth: crate::auth::InternalNodeAuth,
    State(state): State<crate::gateway::GatewayState>,
    Path((code, op)): Path<(String, String)>,
    body: axum::body::Bytes,
) -> Response {
    let Some(principal) = auth.principal() else {
        // A shared key proves membership, not identity: the plugin could not
        // tell a head from any other machine.
        return refuse(StatusCode::FORBIDDEN, "a signed peer call is required");
    };
    if !valid_peer_op(&op) {
        return refuse(StatusCode::BAD_REQUEST, "invalid operation");
    }
    if body.len() > MAX_PEER_BODY {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "body too large");
    }
    let params: Value = if body.is_empty() {
        Value::Null
    } else {
        match serde_json::from_slice(&body) {
            Ok(value) => value,
            Err(_) => return refuse(StatusCode::BAD_REQUEST, "body is not JSON"),
        }
    };
    let Some(peer) = state
        .network
        .alive_peers()
        .await
        .into_iter()
        .find(|peer| peer.node_id == principal.node_id)
    else {
        return refuse(StatusCode::FORBIDDEN, "the caller is not a live peer");
    };
    // The metering ledger's node operations are answered by the node itself,
    // whether or not it runs the plugin (`crate::metering::node_op`).
    if crate::metering::is_node_op(&code, &op) {
        let role = caller_role(&state, principal, &peer);
        // A remote caller is never local, whatever its body says.
        let mut params = params;
        if let Some(object) = params.as_object_mut() {
            object.remove("local");
        }
        return match crate::metering::node_op(&state, role, &op, &params).await {
            Ok(reply) => axum::Json(reply).into_response(),
            Err(error) => refuse(StatusCode::FORBIDDEN, &error),
        };
    }
    // Told apart from a failure below: the caller skips a node that does not
    // run the plugin, but a node that runs it and did not answer may hold the
    // data it asked for (the quota lookup, `backend/quota.rs`).
    if !state
        .plugins
        .status(&code)
        .await
        .is_some_and(|status| status.active)
    {
        return refuse(
            StatusCode::NOT_FOUND,
            "the plugin does not run on this node",
        );
    }
    match state
        .plugins
        .query_audit(
            &code,
            &format!("peer.{op}"),
            json!({
                "params": params,
                "caller": caller_of(&peer, caller_role(&state, principal, &peer)),
            }),
        )
        .await
    {
        Some(reply) => axum::Json(reply).into_response(),
        None => refuse(
            StatusCode::BAD_GATEWAY,
            "plugin unavailable or the operation was refused",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acp_entry(acp: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"services": [{"id": "goose", "kind": "acp_agent", "name": "Goose",
            "status": "ready", "version": "1.60.2", "acp": acp}]})
    }

    #[test]
    fn a_service_of_any_kind_may_declare_its_log() {
        let services = parse_services(
            "qdrant",
            &json!({"services": [{"id": "rag", "kind": "rag", "name": "Qdrant", "status": "ready", "logs": true},
                                 {"id": "other", "kind": "rag", "name": "Other", "status": "ready"}]}),
        );
        assert!(services[0].logs);
        assert_eq!(serde_json::to_value(&services[0]).unwrap()["logs"], true);
        assert!(!services[1].logs);
        assert!(serde_json::to_value(&services[1])
            .unwrap()
            .get("logs")
            .is_none());
    }

    #[test]
    fn acp_agent_entries_keep_a_valid_path() {
        let services = parse_services(
            "goose",
            &acp_entry(serde_json::json!({"path": "/acp", "protocol_version": 1})),
        );
        assert_eq!(
            services[0].acp,
            Some(AcpAgent {
                path: "/acp".into(),
                protocol_version: 1
            })
        );
        let shown = serde_json::to_value(&services[0]).unwrap();
        assert_eq!(shown["acp"]["path"], "/acp");
    }

    #[test]
    fn acp_agent_entries_with_a_bad_path_are_dropped() {
        let long = format!("/{}", "x".repeat(128));
        for path in ["acp", "/a/../b", "/..", long.as_str(), "", "/a b", "/a?x"] {
            let services = parse_services(
                "goose",
                &acp_entry(serde_json::json!({"path": path, "protocol_version": 1})),
            );
            assert!(services.is_empty(), "{path:?} was kept");
        }
        for acp in [
            serde_json::Value::Null,
            serde_json::json!({"path": "/acp", "protocol_version": 0}),
            serde_json::json!({"path": "/acp"}),
        ] {
            assert!(
                parse_services("goose", &acp_entry(acp.clone())).is_empty(),
                "{acp}"
            );
        }
    }

    fn summary(code: &str, running: bool) -> crate::plugins::PluginSummary {
        crate::plugins::PluginSummary {
            code: code.into(),
            version: Some("0.1.0".into()),
            lifecycle: crate::plugin_ui::Lifecycle::OnDemand,
            running,
        }
    }

    fn live_goose() -> Vec<PluginService> {
        parse_services(
            "goose",
            &acp_entry(serde_json::json!({"path": "/acp", "protocol_version": 1})),
        )
    }

    #[test]
    fn stopped_on_demand_plugin_keeps_its_agents_as_stopped() {
        let saved = saved_agents(&live_goose());
        assert_eq!(saved.len(), 1);
        let mut by_plugin = std::collections::BTreeMap::new();
        by_plugin.insert("goose".to_string(), saved);
        let agents = chat_agents(&[], &by_plugin, &[summary("goose", false)]);
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].status, "stopped");
        assert_eq!(agents[0].acp.as_ref().unwrap().path, "/acp");
        let running = chat_agents(&live_goose(), &by_plugin, &[summary("goose", true)]);
        assert_eq!(running[0].status, "ready");
    }

    #[test]
    fn agents_are_forgotten_when_the_plugin_is_removed() {
        let mut by_plugin = std::collections::BTreeMap::new();
        by_plugin.insert("goose".to_string(), saved_agents(&live_goose()));
        assert!(chat_agents(&[], &by_plugin, &[]).is_empty());
        assert!(chat_agents(&live_goose(), &by_plugin, &[]).is_empty());
    }

    #[test]
    fn acp_is_ignored_on_other_kinds() {
        let answer = serde_json::json!({"services": [{"id": "rag", "kind": "rag", "name": "Q",
            "status": "ready", "acp": {"path": "/acp", "protocol_version": 1}}]});
        let services = parse_services("qdrant", &answer);
        assert_eq!(services.len(), 1);
        assert_eq!(services[0].acp, None);
        assert!(serde_json::to_value(&services[0])
            .unwrap()
            .get("acp")
            .is_none());
    }

    #[test]
    fn audio_models_are_parsed_from_an_audio_service_only() {
        let services = parse_services(
            "whisper",
            &json!({"services": [
                {"id": "whisper", "kind": "audio", "name": "Whisper", "status": "ready", "models": [
                    {"deploy_id": "aud-1", "name": "W", "file": "ggml-base.bin", "state": "ready", "in_flight": 2},
                    {"deploy_id": "bad id", "name": "X", "state": "ready"},
                    {"deploy_id": "aud-2", "state": "sleeping"}]},
                {"id": "other", "kind": "rag", "name": "R", "status": "ready",
                 "models": [{"deploy_id": "aud-3", "state": "ready"}]}
            ]}),
        );
        assert_eq!(services[0].audio_models.len(), 1);
        assert_eq!(services[0].audio_models[0].in_flight, 2);
        assert!(services[1].audio_models.is_empty());
        let published = serde_json::to_value(&services[0]).unwrap();
        assert_eq!(published["audio_models"][0]["state"], "ready");
    }

    #[test]
    fn voices_are_parsed_from_a_speech_service_and_reach_the_speech_router() {
        let services = parse_services(
            "tts",
            &json!({"services": [
                {"id": "speech", "kind": "speech", "name": "Text to Speech", "status": "ready", "in_flight": 1,
                 "voices": [
                    {"id": "piper:pt_BR-faber-medium", "engine": "piper", "name": "faber", "lang": "pt-BR", "gender": "male"},
                    {"id": "bad id"},
                    {"engine": "kokoro"}]},
                {"id": "other", "kind": "rag", "name": "R", "status": "ready", "voices": [{"id": "x:y"}]}
            ]}),
        );
        assert_eq!(services[0].voices.len(), 1);
        assert_eq!(services[0].in_flight, Some(1));
        assert!(services[1].voices.is_empty());
        assert_eq!(services[1].in_flight, None);
        // what `node_services` hands to `speech::voices_of`, here and over the wire
        let published = serde_json::to_value(&services).unwrap();
        let voices = crate::speech::voices_of("n", "h", published.as_array().unwrap());
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].id, "piper:pt_BR-faber-medium");
        assert_eq!(voices[0].in_flight, 1);
    }

    #[test]
    fn components_are_parsed_from_an_image_service() {
        let answer = json!({"services": [
            {"id": "comfyui-image", "kind": "image", "name": "ComfyUI", "status": "ready",
             "components": [
                {"deploy_id": "img-1", "name": "Z-Image", "component": "vae",
                 "files": ["ae.safetensors"], "status": "ready"},
                {"deploy_id": "img-1", "name": "Z-Image", "component": "diffusion",
                 "files": ["z.safetensors"], "status": "loading"},
                {"deploy_id": "", "component": "vae"}
             ]},
            {"id": "comfyui", "kind": "app", "name": "ComfyUI", "status": "ready"}
        ]});
        let services = parse_services("imagestudio", &answer);
        assert_eq!(services[0].components.len(), 2);
        assert_eq!(services[0].components[0].component, "vae");
        assert_eq!(services[0].components[1].status, "loading");
        assert!(services[1].components.is_empty());
    }

    /// A plugin learns the caller's proven role, and an inference node is
    /// never a head even when it announces layer 0.
    #[test]
    fn the_caller_carries_its_role_and_an_inference_node_is_no_head() {
        let mut peer = crate::gateway::testkit::peer("n", "n", 8080);
        peer.start_layer = 0;
        peer.total_layers = 32;
        assert_eq!(caller_of(&peer, "member")["head"], true);
        assert_eq!(caller_of(&peer, "admin")["role"], "admin");
        let visitor = caller_of(&peer, "visitor");
        assert_eq!(visitor["head"], false);
        assert_eq!(visitor["role"], "visitor");
    }

    #[test]
    fn a_setting_placed_in_the_pom_card_keeps_its_placement() {
        let answer = json!({"services": [
            {"id": "e", "kind": "inference", "name": "Engine", "status": "ready", "settings": [
                {"key": "sampling.top_k", "type": "integer", "label": {"en": "Top k"}},
                {"key": "session_save", "type": "boolean", "placement": "pom", "label": {"en": "Save the KV cache"}},
                {"key": "other", "type": "boolean", "placement": "engine", "label": {"en": "Other"}}
            ]}
        ]});
        let services = parse_services("engine", &answer);
        let settings = &services[0].settings;
        assert_eq!(settings[0].placement, None);
        assert_eq!(settings[1].placement.as_deref(), Some("pom"));
        assert_eq!(settings[2].placement, None);
        let published = serde_json::to_value(&services[0]).unwrap();
        assert!(published["settings"][0].get("placement").is_none());
        assert_eq!(published["settings"][1]["placement"], "pom");
    }

    #[test]
    fn a_service_answer_is_validated_entry_by_entry() {
        let answer = json!({"services": [
            {"id": "rag", "kind": "rag", "name": "Qdrant", "status": "ready", "version": "v1.19.1", "detail": "2 collections"},
            {"id": "rag", "kind": "rag", "name": "Duplicate", "status": "ready"},
            {"id": "Bad Id", "kind": "rag", "name": "X", "status": "ready"},
            {"id": "other", "kind": "rag", "name": "X", "status": "sleeping"},
            {"id": "noname", "kind": "rag", "status": "ready"},
            {"id": "plain", "kind": "search", "name": "Plain", "status": "starting", "version": 7}
        ]});
        let services = parse_services("qdrant", &answer);
        assert_eq!(services.len(), 2);
        assert_eq!(services[0].plugin_code, "qdrant");
        assert_eq!(services[0].name, "Qdrant");
        assert_eq!(services[0].version.as_deref(), Some("v1.19.1"));
        assert_eq!(services[0].detail.as_deref(), Some("2 collections"));
        assert_eq!(services[1].id, "plain");
        assert_eq!(services[1].version, None);
        assert!(services[0].architectures.is_empty());
        assert!(serde_json::to_value(&services[1])
            .unwrap()
            .get("version")
            .is_none());
    }

    #[test]
    fn an_inference_service_names_the_architectures_it_runs() {
        let answer = json!({"services": [
            {"id": "strata", "kind": "inference", "name": "Strata", "status": "ready",
             "architectures": ["qwen4exp", "Bad Arch", 7]}
        ]});
        let services = parse_services("strata", &answer);
        assert_eq!(services[0].architectures, vec!["qwen4exp".to_string()]);
        assert!(!services[0].stages);
        let staged = parse_services(
            "strata",
            &json!({"services": [{"id": "s", "kind": "inference", "name": "S", "status": "ready", "stages": true},
                                 {"id": "r", "kind": "rag", "name": "R", "status": "ready", "stages": true}]}),
        );
        assert!(staged[0].stages && !staged[1].stages);
        assert_eq!(serde_json::to_value(&staged[0]).unwrap()["stages"], true);
        // vision, too, only for an inference service
        let seeing = parse_services(
            "strata",
            &json!({"services": [{"id": "s", "kind": "inference", "name": "S", "status": "ready", "vision": true},
                                 {"id": "r", "kind": "rag", "name": "R", "status": "ready", "vision": true}]}),
        );
        assert!(seeing[0].vision && !seeing[1].vision);
        assert_eq!(serde_json::to_value(&seeing[0]).unwrap()["vision"], true);

        // Only known POM settings, once each, and only for an inference service.
        let declared = parse_services(
            "p",
            &json!({"services": [
                {"id": "s", "kind": "inference", "name": "S", "status": "ready",
                 "pom_settings": ["hidden_state_dtype", "n_gpu_layers", "hidden_state_dtype", 7]},
                {"id": "r", "kind": "rag", "name": "R", "status": "ready",
                 "pom_settings": ["hidden_state_dtype"]}]}),
        );
        assert_eq!(declared[0].pom_settings, ["hidden_state_dtype"]);
        assert!(declared[1].pom_settings.is_empty());
        assert!(serde_json::to_value(&declared[1])
            .unwrap()
            .get("pom_settings")
            .is_none());
        assert_eq!(
            serde_json::to_value(&services[0]).unwrap()["architectures"],
            json!(["qwen4exp"])
        );
    }

    #[test]
    fn an_inference_service_publishes_its_engine_settings_validated() {
        let answer = json!({"services": [
            {"id": "e", "kind": "inference", "name": "Engine", "status": "ready", "settings": [
                {"key": "sampling.top_k", "type": "integer", "min": 1, "max": 64,
                 "label": {"en": "Top k", "pt-BR": "Top k"}, "description": {"en": "Default top_k"}},
                {"key": "mode", "type": "enum", "options": ["a", "b"], "label": {"en": "Mode"}},
                {"key": "mode", "type": "boolean", "label": {"en": "Duplicate"}},
                {"key": "Bad Key", "type": "boolean", "label": {"en": "x"}},
                {"key": "nolabel", "type": "boolean", "label": {"pt-BR": "x"}},
                {"key": "kind", "type": "date", "label": {"en": "x"}},
                {"key": "empty_enum", "type": "enum", "options": [], "label": {"en": "x"}}
            ]}
        ]});
        let services = parse_services("engine", &answer);
        let settings = &services[0].settings;
        assert_eq!(settings.len(), 2);
        assert_eq!(settings[0].key, "sampling.top_k");
        assert_eq!(settings[0].max, Some(64.0));
        assert_eq!(settings[1].options, vec!["a".to_string(), "b".to_string()]);
        let published = serde_json::to_value(&services[0]).unwrap();
        assert_eq!(published["settings"][0]["type"], "integer");
        assert_eq!(published["settings"][0]["label"]["pt-BR"], "Top k");
    }

    #[test]
    fn answers_without_a_service_list_publish_nothing() {
        for answer in [
            json!({}),
            json!({"services": "rag"}),
            json!(null),
            json!([]),
        ] {
            assert!(parse_services("qdrant", &answer).is_empty());
        }
    }

    #[test]
    fn text_is_bounded_and_carries_no_control_characters() {
        let long = "x".repeat(MAX_TEXT + 1);
        let answer = json!({"services": [
            {"id": "a", "kind": "rag", "name": long, "status": "ready"},
            {"id": "b", "kind": "rag", "name": "ok", "status": "ready", "detail": "line\nbreak"}
        ]});
        let services = parse_services("qdrant", &answer);
        assert_eq!(services.len(), 1);
        assert_eq!(services[0].id, "b");
        assert_eq!(services[0].detail, None);
    }

    #[test]
    fn peer_operation_names_are_plain() {
        for good in ["connection", "search.v1", "a-b_c"] {
            assert!(valid_peer_op(good), "{good}");
        }
        for bad in ["", ".a", "a.", "A", "a/b", "a b", &"x".repeat(65)] {
            assert!(!valid_peer_op(bad), "{bad}");
        }
    }

    #[test]
    fn workflow_params_are_parsed_and_bounded() {
        let mut params: Vec<Value> = vec![
            json!({"key": "prompt", "label": "Prompt", "node": "6", "input": "text", "type": "text",
                   "description": "What to draw"}),
            json!({"key": "steps", "label": "Steps", "node": "3", "input": "steps", "type": "integer",
                   "min": 1, "max": 50, "default": 20}),
            json!({"key": "sampler", "label": "Sampler", "node": "3", "input": "sampler_name",
                   "type": "choice", "options": ["euler", "dpmpp_2m"], "default": "euler"}),
            json!({"key": "Bad Key", "label": "x", "type": "text"}),
            json!({"key": "odd", "label": "x", "type": "video"}),
            json!({"key": "pick", "label": "x", "type": "choice"}),
        ];
        params.extend(
            (0..30).map(|i| json!({"key": format!("k{i}"), "label": "K", "type": "boolean"})),
        );
        let answer = json!({"services": [
            {"id": "comfyui-image", "kind": "image", "name": "ComfyUI", "status": "ready",
             "workflows": [{"id": "pub:typed", "name": "Typed", "description": "Paints a picture",
                            "inputs": ["prompt", "steps"], "params": params}]}
        ]});
        let workflow = &parse_services("imagestudio", &answer)[0].workflows[0];
        assert_eq!(workflow.description.as_deref(), Some("Paints a picture"));
        assert_eq!(workflow.params.len(), MAX_PARAMS, "at most 24 parameters");
        let keys: Vec<_> = workflow.params.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(
            &keys[..4],
            ["prompt", "steps", "sampler", "k0"],
            "bad entries are dropped"
        );
        assert_eq!(
            workflow.params[0].description.as_deref(),
            Some("What to draw")
        );
        assert_eq!(workflow.params[1].kind, "integer");
        assert_eq!(
            (workflow.params[1].min, workflow.params[1].max),
            (Some(1.0), Some(50.0))
        );
        assert_eq!(workflow.params[2].options.as_ref().unwrap().len(), 2);
        assert_eq!(workflow.params[2].default, Some(json!("euler")));
        let older = json!({"services": [
            {"id": "comfyui-image", "kind": "image", "name": "ComfyUI", "status": "ready",
             "workflows": [{"id": "pub:old", "name": "Old", "inputs": ["prompt"]}]}
        ]});
        let workflow = &parse_services("imagestudio", &older)[0].workflows[0];
        assert!(workflow.params.is_empty() && workflow.description.is_none());
    }

    #[test]
    fn an_inference_service_lists_the_package_formats_it_runs() {
        let answer = json!({"services": [{"id": "s1s2", "kind": "inference", "name": "S1S2",
            "status": "ready", "folder_formats": ["s1s2", "Bad Name", 3, "onnx-pack"]}]});
        let service = &parse_services("s1s2", &answer)[0];
        assert_eq!(service.folder_formats, ["s1s2", "onnx-pack"]);
        // the saved form of an on-demand engine is read back by `parse_services`
        let shown = serde_json::to_value(service).unwrap();
        assert_eq!(shown["folder_formats"], json!(["s1s2", "onnx-pack"]));
        let again = parse_services("s1s2", &json!({"services": [shown]}));
        assert_eq!(again[0].folder_formats, service.folder_formats);
        let plain = json!({"services": [{"id": "s1s2", "kind": "inference", "name": "S1S2",
            "status": "ready"}]});
        let service = &parse_services("s1s2", &plain)[0];
        assert!(service.folder_formats.is_empty());
        assert!(serde_json::to_value(service)
            .unwrap()
            .get("folder_formats")
            .is_none());
    }

    fn inference_with_routes(kind: &str, routes: serde_json::Value) -> serde_json::Value {
        json!({"services": [{"id": "s1s2", "kind": kind, "name": "S1S2", "status": "ready",
            "routes": routes}]})
    }

    #[test]
    fn an_inference_service_declares_the_routes_it_serves() {
        let answer = inference_with_routes(
            "inference",
            json!([{"path": "decide"}, {"path": "decide/many"}, "forecast", {"path": "decide"}]),
        );
        let service = &parse_services("s1s2", &answer)[0];
        let paths: Vec<_> = service.routes.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["decide", "decide/many", "forecast"]);
        // the saved form of an on-demand engine is read back by `parse_services`
        let shown = serde_json::to_value(service).unwrap();
        let again = parse_services("s1s2", &json!({"services": [shown]}));
        assert_eq!(again[0].routes, service.routes);
    }

    #[test]
    fn a_service_without_routes_serves_none() {
        let answer = json!({"services": [{"id": "s1s2", "kind": "inference", "name": "S1S2",
            "status": "ready"}]});
        let service = &parse_services("s1s2", &answer)[0];
        assert!(service.routes.is_empty());
        assert!(serde_json::to_value(service)
            .unwrap()
            .get("routes")
            .is_none());
    }

    #[test]
    fn only_an_inference_service_has_routes() {
        let answer = inference_with_routes("rag", json!([{"path": "decide"}]));
        assert!(parse_services("qdrant", &answer)[0].routes.is_empty());
    }

    #[test]
    fn a_route_that_is_not_a_relative_path_is_dropped() {
        let long = "a".repeat(129);
        let bad = [
            "",
            "/decide",
            "decide/",
            "a//b",
            ".",
            "..",
            "a/../b",
            "a/./b",
            "Decide",
            "a b",
            "a?x",
            "a%2fb",
            long.as_str(),
        ];
        for path in bad {
            let answer = inference_with_routes("inference", json!([{"path": path}]));
            let service = &parse_services("s1s2", &answer)[0];
            assert!(service.routes.is_empty(), "{path:?} was kept");
        }
        let answer = inference_with_routes(
            "inference",
            json!([{"path": 3}, {"nope": "x"}, null, {"path": "image/decide"}]),
        );
        let service = &parse_services("s1s2", &answer)[0];
        assert_eq!(service.routes.len(), 1);
        assert!(valid_route_path("v1.2/a_b-c"));
    }

    #[test]
    fn a_service_declares_at_most_max_routes() {
        let many: Vec<_> = (0..MAX_ROUTES + 8)
            .map(|index| json!({"path": format!("r{index}")}))
            .collect();
        let answer = inference_with_routes("inference", json!(many));
        assert_eq!(parse_services("s1s2", &answer)[0].routes.len(), MAX_ROUTES);
    }
}
