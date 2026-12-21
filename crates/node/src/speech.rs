//! Text to speech: the voices a plugin's service of kind `speech` offers
//! (`pom-plugin-tts`, the `speech.*` contract), apart from speech to text
//! (`audio.rs`). Design: `docs/superpowers/specs/2026-12-07-voice-assistant-design.md`.
//!
//! - No deployments: a machine with the plugin serves the voices it has
//!   downloaded, and publishes them in `host.services` (`{kind: "speech",
//!   voices: [{id, engine, name, lang, gender}], in_flight}`).
//! - Calls: `POST /v1/audio/speech` (OpenAI JSON: `model`, `input`, `voice`,
//!   `response_format`, `speed`) and `POST /api/ui/chat/speak` (the panel's,
//!   `{text, voice, speed}`) pick a ready machine with the voice, the fewest
//!   calls in flight first and this one on a tie; another machine is reached
//!   through the signed `POST /api/internal/plugins/tts/speech/speak`, which
//!   runs the plugin's loopback bridge (`POST /pom/speak`, WAV back).
//! - `GET /v1/audio/voices` and `GET /api/ui/chat/voices` list the voices.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::gateway::GatewayState;

/// The plugin that serves voices today; the service carries its own code.
pub(crate) const SPEECH_PLUGIN: &str = "tts";
/// The longest text one call speaks (OpenAI's limit).
pub(crate) const MAX_INPUT_CHARS: usize = 4096;
/// The body limit of the routes that carry text.
pub(crate) const MAX_SPEECH_BODY: usize = 64 * 1024;
const SPEAK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
const INTERNAL_PATH: &str = "/api/internal/plugins/tts/speech/speak";

/// A voice offered somewhere on the network.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct NetworkVoice {
    pub id: String,
    pub engine: String,
    pub name: String,
    pub lang: String,
    pub gender: String,
    pub node_id: String,
    pub hostname: String,
    pub plugin_code: String,
    pub in_flight: u32,
}

/// The voices the speech services of one machine offer, when ready.
pub(crate) fn voices_of(node_id: &str, hostname: &str, services: &[Value]) -> Vec<NetworkVoice> {
    services
        .iter()
        .filter(|service| service["kind"] == "speech" && service["status"] == "ready")
        .flat_map(|service| {
            let code = service["plugin_code"]
                .as_str()
                .unwrap_or(SPEECH_PLUGIN)
                .to_owned();
            let in_flight = service["in_flight"].as_u64().unwrap_or(0) as u32;
            service["voices"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(move |v| {
                    let text = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
                    Some(NetworkVoice {
                        id: v["id"].as_str().filter(|id| !id.is_empty())?.to_owned(),
                        engine: text("engine"),
                        name: text("name"),
                        lang: text("lang"),
                        gender: text("gender"),
                        node_id: node_id.to_owned(),
                        hostname: hostname.to_owned(),
                        plugin_code: code.clone(),
                        in_flight,
                    })
                })
        })
        .collect()
}

pub(crate) async fn network_voices(state: &GatewayState) -> Vec<NetworkVoice> {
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
        voices_of(&node_id, &hostname, &services)
    });
    futures::future::join_all(lookups)
        .await
        .into_iter()
        .flatten()
        .collect()
}

/// The machines that offer `voice`, the fewest calls in flight first, this
/// node before the others on a tie.
pub(crate) fn replicas_for(network: &[NetworkVoice], voice: &str, here: &str) -> Vec<NetworkVoice> {
    let mut list: Vec<NetworkVoice> = network.iter().filter(|v| v.id == voice).cloned().collect();
    list.sort_by(|a, b| {
        a.in_flight
            .cmp(&b.in_flight)
            .then((a.node_id != here).cmp(&(b.node_id != here)))
            .then(a.node_id.cmp(&b.node_id))
    });
    list
}

/// The voices once each, for a listing: `{id, engine, name, lang, gender, machines}`.
pub(crate) fn listing(network: &[NetworkVoice]) -> Vec<Value> {
    let mut ids: Vec<&str> = network.iter().map(|v| v.id.as_str()).collect();
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| {
            let all: Vec<&NetworkVoice> = network.iter().filter(|v| v.id == id).collect();
            let first = all.first()?;
            let mut machines: Vec<&str> = all.iter().map(|v| v.hostname.as_str()).collect();
            machines.sort();
            machines.dedup();
            Some(json!({
                "id": first.id, "engine": first.engine, "name": first.name,
                "lang": first.lang, "gender": first.gender, "machines": machines,
            }))
        })
        .collect()
}

/// One utterance asked of the bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct SpeakRequest {
    pub voice: String,
    pub text: String,
    #[serde(default = "default_speed")]
    pub speed: f64,
}

fn default_speed() -> f64 {
    1.0
}

impl SpeakRequest {
    /// The request as the bridge gets it, or why it cannot be spoken.
    pub(crate) fn checked(mut self) -> Result<Self, (u16, String)> {
        self.text = self.text.trim().to_owned();
        if self.text.is_empty() {
            return Err((400, "there is no text to speak".into()));
        }
        if self.text.chars().count() > MAX_INPUT_CHARS {
            return Err((
                400,
                format!("the text is longer than {MAX_INPUT_CHARS} characters"),
            ));
        }
        if self.voice.trim().is_empty() {
            return Err((400, "the request names no voice".into()));
        }
        self.speed = if self.speed.is_finite() {
            self.speed.clamp(0.25, 4.0)
        } else {
            1.0
        };
        Ok(self)
    }
}

/// Runs an utterance on this node's plugin bridge: `(status, bytes)`, or why not.
async fn speak_local(
    state: &GatewayState,
    code: &str,
    request: &SpeakRequest,
) -> Result<(u16, Vec<u8>), String> {
    let upstream = state
        .plugins
        .query_audit(code, "speech.upstream", json!({}))
        .await
        .ok_or_else(|| format!("the plugin '{code}' did not answer"))?;
    if upstream["status"] != "ready" {
        return Err(upstream["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "the voices are {}",
                    upstream["status"].as_str().unwrap_or("not ready")
                )
            }));
    }
    let port = upstream["port"].as_u64().ok_or("the plugin gave no port")?;
    let token = upstream["token"].as_str().unwrap_or_default();
    let response = state
        .peer_http
        .plain()
        .post(format!("http://127.0.0.1:{port}/pom/speak"))
        .bearer_auth(token)
        .json(request)
        .timeout(SPEAK_TIMEOUT)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let bytes = response.bytes().await.map_err(|e| e.to_string())?;
    Ok((status, bytes.to_vec()))
}

/// The error text of a refusal body (`{"error": ..}` or plain text).
fn refusal(bytes: &[u8]) -> String {
    let body: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
    body["error"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| String::from_utf8_lossy(bytes).trim().to_owned())
}

/// One utterance on the network: WAV bytes. A transport failure or a 5xx
/// moves on to the next machine, a 4xx is the plugin's answer.
pub(crate) async fn speak(
    state: &GatewayState,
    request: SpeakRequest,
) -> Result<Vec<u8>, (u16, String)> {
    let request = request.checked()?;
    let network = network_voices(state).await;
    let order = replicas_for(&network, &request.voice, &state.network.node_id);
    if order.is_empty() {
        return Err((
            404,
            format!("no machine offers the voice {:?}", request.voice),
        ));
    }
    let started = std::time::Instant::now();
    let mut failures = Vec::new();
    for target in order {
        let result = if target.node_id == state.network.node_id {
            speak_local(state, &target.plugin_code, &request).await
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
                        serde_json::to_vec(&request).unwrap_or_default(),
                        SPEAK_TIMEOUT,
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
                tracing::info!(voice = %request.voice, machine = %target.hostname,
                    chars = request.text.chars().count(), ms = started.elapsed().as_millis() as u64,
                    "speech");
                return Ok(bytes);
            }
            Ok((status, bytes)) if status < 500 => return Err((status, refusal(&bytes))),
            Ok((status, _)) => failures.push(format!("{}: {status}", target.hostname)),
            Err(error) => failures.push(format!("{}: {error}", target.hostname)),
        }
    }
    Err((502, format!("no machine answered: {}", failures.join("; "))))
}

/// `POST /api/internal/plugins/tts/speech/speak`: a live member asks this
/// node to speak with a voice its plugin offers.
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
    let request = match serde_json::from_slice::<SpeakRequest>(&body)
        .map_err(|e| (400, e.to_string()))
        .and_then(SpeakRequest::checked)
    {
        Ok(request) => request,
        Err((_, message)) => {
            return refuse(
                StatusCode::BAD_REQUEST,
                format!("malformed speech call: {message}"),
            )
        }
    };
    let services = crate::plugin_engine::services_of(&state, &state.network.node_id.clone()).await;
    let Some(voice) = voices_of(
        &state.network.node_id,
        &state.network.hostname(),
        &services.unwrap_or_default(),
    )
    .into_iter()
    .find(|v| v.id == request.voice) else {
        return refuse(
            StatusCode::NOT_FOUND,
            format!("this machine does not offer the voice {}", request.voice),
        );
    };
    match speak_local(&state, &voice.plugin_code, &request).await {
        Ok((status, bytes)) if status < 300 => (
            StatusCode::OK,
            [(axum::http::header::CONTENT_TYPE, "audio/wav")],
            bytes,
        )
            .into_response(),
        Ok((status, bytes)) => refuse(
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
            refusal(&bytes),
        ),
        Err(error) => refuse(StatusCode::BAD_GATEWAY, error),
    }
}

// ── The OpenAI routes ────────────────────────────────────────────────────────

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

/// The body of `POST /v1/audio/speech`.
#[derive(Debug, Deserialize)]
pub(crate) struct OpenAiSpeech {
    #[serde(default)]
    pub model: String,
    pub input: String,
    #[serde(default)]
    pub voice: Value,
    #[serde(default)]
    pub response_format: Option<String>,
    #[serde(default)]
    pub speed: Option<f64>,
}

/// The voice an OpenAI request names: a string, or `{"id": ..}`; with none,
/// or one of OpenAI's own names this network does not offer, the model
/// field may name it instead.
pub(crate) fn requested_voice(body: &OpenAiSpeech) -> String {
    let voice = match &body.voice {
        Value::String(s) => s.clone(),
        Value::Object(o) => o
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        _ => String::new(),
    };
    if voice.is_empty() {
        body.model.clone()
    } else {
        voice
    }
}

/// What `POST /v1/audio/speech` answers for a `response_format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpeechFormat {
    /// The engine's WAV as it is.
    Wav,
    /// The WAV's samples alone (16-bit little-endian mono), as OpenAI's
    /// `pcm`, with the rate in `X-Audio-Sample-Rate`: what a client that
    /// plays as it streams asks for (Hermes Agent's voice mode).
    Pcm,
}

/// `wav` and `pcm` are what they say. The engines encode nothing else, so a
/// compressed format (`mp3`, `opus`, `aac`, `flac`) is answered as WAV with
/// `audio/wav`, as other OpenAI-compatible servers do; clients that name a
/// format by habit (Hermes's `mp3` files, its `opus` voice notes) read the
/// container and convert it. Anything else is refused.
pub(crate) fn speech_format(requested: Option<&str>) -> Result<SpeechFormat, String> {
    match requested
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("") | Some("wav") | Some("mp3") | Some("opus") | Some("aac") | Some("flac") => {
            Ok(SpeechFormat::Wav)
        }
        Some("pcm") => Ok(SpeechFormat::Pcm),
        Some(other) => Err(format!(
            "response_format {other} is not offered; use wav or pcm"
        )),
    }
}

/// The samples of a 16-bit PCM WAV and their rate, `None` for anything else.
pub(crate) fn wav_samples(wav: &[u8]) -> Option<(u32, &[u8])> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let mut at = 12;
    let mut rate = None;
    while at + 8 <= wav.len() {
        let id = &wav[at..at + 4];
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().ok()?) as usize;
        let body = at + 8;
        if id == b"fmt " {
            let fmt = wav.get(body..body + 16)?;
            let format = u16::from_le_bytes([fmt[0], fmt[1]]);
            let channels = u16::from_le_bytes([fmt[2], fmt[3]]);
            let bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            if format != 1 || channels != 1 || bits != 16 {
                return None;
            }
            rate = Some(u32::from_le_bytes(fmt[4..8].try_into().ok()?));
        } else if id == b"data" {
            // A streamed WAV may say a larger size than it holds.
            let end = body.saturating_add(size).min(wav.len());
            return Some((rate?, &wav[body..end]));
        }
        at = body.checked_add(size)?.checked_add(size % 2)?;
    }
    None
}

/// `POST /v1/audio/speech`: WAV, or its samples as `pcm` (the engines write WAV).
pub(crate) async fn speech_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let body: OpenAiSpeech = match serde_json::from_slice(&body) {
        Ok(body) => body,
        Err(error) => return openai_error(400, &format!("bad request body: {error}")),
    };
    let format = match speech_format(body.response_format.as_deref()) {
        Ok(format) => format,
        Err(message) => return openai_error(400, &message),
    };
    let request = SpeakRequest {
        voice: requested_voice(&body),
        text: body.input.clone(),
        speed: body.speed.unwrap_or(1.0),
    };
    match speak(&state, request).await {
        Ok(wav) if format == SpeechFormat::Pcm => match wav_samples(&wav) {
            Some((rate, samples)) => (
                [
                    (
                        axum::http::header::CONTENT_TYPE,
                        format!("audio/pcm;rate={rate}"),
                    ),
                    (
                        axum::http::HeaderName::from_static("x-audio-sample-rate"),
                        rate.to_string(),
                    ),
                ],
                samples.to_vec(),
            )
                .into_response(),
            None => openai_error(502, "the voice did not answer 16-bit mono WAV"),
        },
        Ok(wav) => ([(axum::http::header::CONTENT_TYPE, "audio/wav")], wav).into_response(),
        Err((status, message)) => openai_error(status, &message),
    }
}

/// `GET /v1/audio/voices`: the voices a client may name.
pub(crate) async fn voices_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
) -> axum::Json<Value> {
    let data = listing(&network_voices(&state).await);
    axum::Json(json!({ "object": "list", "data": data }))
}

pub(crate) fn routes() -> axum::Router<GatewayState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/v1/audio/speech",
            post(speech_route).layer(axum::extract::DefaultBodyLimit::max(MAX_SPEECH_BODY)),
        )
        .route("/v1/audio/voices", get(voices_route))
}

// ── The panel ────────────────────────────────────────────────────────────────

/// `POST /api/ui/chat/speak` `{text, voice, speed}` -> `audio/wav`.
pub(crate) async fn chat_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let refuse = |status: u16, message: String| {
        (
            axum::http::StatusCode::from_u16(status).unwrap_or(axum::http::StatusCode::BAD_GATEWAY),
            axum::Json(json!({ "error": message })),
        )
            .into_response()
    };
    let request: SpeakRequest = match serde_json::from_slice(&body) {
        Ok(request) => request,
        Err(error) => return refuse(400, format!("bad request body: {error}")),
    };
    match speak(&state, request).await {
        Ok(wav) => ([(axum::http::header::CONTENT_TYPE, "audio/wav")], wav).into_response(),
        Err((status, message)) => refuse(status, message),
    }
}

/// `GET /api/ui/chat/voices`: the network's voices, for the panel.
pub(crate) async fn chat_voices_route(
    _auth: crate::auth::ApiKeyAuth,
    axum::extract::State(state): axum::extract::State<GatewayState>,
) -> axum::Json<Value> {
    axum::Json(json!({ "voices": listing(&network_voices(&state).await) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(status: &str, voices: Value, in_flight: u64) -> Value {
        json!({"kind": "speech", "plugin_code": "tts", "status": status, "voices": voices, "in_flight": in_flight})
    }

    fn voice(node: &str, id: &str, in_flight: u32) -> NetworkVoice {
        NetworkVoice {
            id: id.into(),
            engine: "kokoro".into(),
            name: id.into(),
            lang: "pt-BR".into(),
            gender: "female".into(),
            node_id: node.into(),
            hostname: format!("host-{node}"),
            plugin_code: "tts".into(),
            in_flight,
        }
    }

    #[test]
    fn the_voices_are_read_from_ready_speech_services_only() {
        let services = vec![
            service(
                "ready",
                json!([{"id": "kokoro:pf_dora", "engine": "kokoro", "name": "Dora", "lang": "pt-BR", "gender": "female"}, {"id": ""}]),
                2,
            ),
            service("starting", json!([{"id": "piper:pt_BR-faber-medium"}]), 0),
            json!({"kind": "audio", "audio_models": []}),
        ];
        let voices = voices_of("n1", "ksia", &services);
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].id, "kokoro:pf_dora");
        assert_eq!(voices[0].in_flight, 2);
        assert_eq!(voices[0].hostname, "ksia");
    }

    #[test]
    fn replicas_are_the_least_busy_first_and_this_node_on_a_tie() {
        let network = vec![
            voice("b", "v", 1),
            voice("c", "v", 0),
            voice("a", "v", 0),
            voice("here", "v", 0),
            voice("d", "other", 0),
        ];
        let order: Vec<String> = replicas_for(&network, "v", "here")
            .into_iter()
            .map(|v| v.node_id)
            .collect();
        assert_eq!(order, vec!["here", "a", "c", "b"]);
    }

    #[test]
    fn the_listing_names_each_voice_once_with_its_machines() {
        let network = vec![voice("b", "v", 0), voice("a", "v", 0), voice("a", "w", 0)];
        let list = listing(&network);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["id"], "v");
        assert_eq!(list[0]["machines"], json!(["host-a", "host-b"]));
    }

    #[test]
    fn a_request_is_checked_before_it_travels() {
        let ok = SpeakRequest {
            voice: "v".into(),
            text: "  oi  ".into(),
            speed: 9.0,
        }
        .checked()
        .unwrap();
        assert_eq!(ok.text, "oi");
        assert_eq!(ok.speed, 4.0);
        let empty = SpeakRequest {
            voice: "v".into(),
            text: " ".into(),
            speed: 1.0,
        };
        assert_eq!(empty.checked().unwrap_err().0, 400);
        let long = SpeakRequest {
            voice: "v".into(),
            text: "a".repeat(MAX_INPUT_CHARS + 1),
            speed: 1.0,
        };
        assert_eq!(long.checked().unwrap_err().0, 400);
        let nameless = SpeakRequest {
            voice: "".into(),
            text: "oi".into(),
            speed: f64::NAN,
        };
        assert_eq!(nameless.checked().unwrap_err().0, 400);
    }

    fn wav(rate: u32, samples: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF".to_vec();
        out.extend(((36 + samples.len()) as u32).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * 2).to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"LIST");
        out.extend(3u32.to_le_bytes());
        out.extend(b"abc\0");
        out.extend(b"data");
        out.extend((samples.len() as u32).to_le_bytes());
        out.extend(samples);
        out
    }

    #[test]
    fn pcm_is_the_wav_samples_with_their_rate() {
        let samples = [1u8, 0, 2, 0, 3, 0];
        assert_eq!(
            wav_samples(&wav(24_000, &samples)),
            Some((24_000, &samples[..]))
        );
        assert_eq!(wav_samples(b"not a wav"), None);
        let mut stereo = wav(24_000, &samples);
        stereo[22] = 2;
        assert_eq!(wav_samples(&stereo), None);
    }

    #[test]
    fn a_compressed_format_is_answered_as_wav_and_pcm_as_samples() {
        assert_eq!(speech_format(None), Ok(SpeechFormat::Wav));
        assert_eq!(speech_format(Some("wav")), Ok(SpeechFormat::Wav));
        assert_eq!(speech_format(Some("mp3")), Ok(SpeechFormat::Wav));
        assert_eq!(speech_format(Some("opus")), Ok(SpeechFormat::Wav));
        assert_eq!(speech_format(Some("PCM")), Ok(SpeechFormat::Pcm));
        assert!(speech_format(Some("midi")).is_err());
    }

    #[test]
    fn the_openai_voice_comes_from_voice_or_else_model() {
        let parse = |body: Value| -> OpenAiSpeech { serde_json::from_value(body).unwrap() };
        assert_eq!(
            requested_voice(&parse(
                json!({"model": "tts-1", "input": "x", "voice": "kokoro:pf_dora"})
            )),
            "kokoro:pf_dora"
        );
        assert_eq!(
            requested_voice(&parse(
                json!({"model": "x", "input": "x", "voice": {"id": "piper:a"}})
            )),
            "piper:a"
        );
        assert_eq!(
            requested_voice(&parse(json!({"model": "kokoro:pm_alex", "input": "x"}))),
            "kokoro:pm_alex"
        );
    }
}
