# Subsystem: voices (text to speech)

Text to speech runs on the Text to Speech plugin (`pom-plugin-tts`), which
downloads pinned voice packages (Kokoro v1.0 multilingual, Piper voices) and
supervises one speech engine, `pom-tts-engine` (sherpa-onnx on CPU). The node
side is `crates/node/src/speech.rs`. It is a service kind of its own,
`speech`, the mirror of speech to text (`audio.md`) without deployments: a
machine with the plugin offers every voice it has downloaded. Design:
`docs/superpowers/specs/2026-12-07-voice-assistant-design.md`.

## 1. Voices

A voice is named `<engine>:<name>`: `kokoro:pf_dora`, `kokoro:pm_alex`,
`piper:pt_BR-faber-medium`. The plugin publishes them in `host.services`:

```json
{"kind": "speech", "plugin_code": "tts", "status": "ready",
 "voices": [{"id": "kokoro:pf_dora", "engine": "kokoro", "name": "Dora",
             "lang": "pt-BR", "gender": "female"}],
 "in_flight": 0}
```

Only a service with `status: "ready"` counts (`speech::voices_of`).
`network_voices` reads the services of this node and of every live peer.

## 2. Speaking

`speech::speak` takes `{voice, text, speed}` (text trimmed, at most 4096
characters, speed clamped to 0.25-4), orders the machines that offer the voice
(`replicas_for`: fewest calls in flight, then this node, then node id) and
tries each in turn: a transport failure or a 5xx moves on, a 4xx is the
plugin's answer. Here it asks the plugin `speech.upstream`
(`{status: "ready", port, token}`) and posts the JSON to the engine's loopback
`POST /pom/speak` with the bearer token; another machine is reached through
the signed `POST /api/internal/plugins/tts/speech/speak` (a live peer only),
which does the same there. The answer is 16-bit PCM mono WAV (Kokoro 24 kHz,
Piper 22.05 kHz).

## 3. Routes

| Route | Auth | Body / answer |
|---|---|---|
| `POST /v1/audio/speech` | API key | OpenAI JSON `{model, input, voice, response_format?, speed?}`; `voice` is a string or `{id}`, the `model` names the voice when `voice` is absent; `response_format` `wav` (or none) answers `audio/wav`, `pcm` answers the WAV's 16-bit mono samples as `audio/pcm;rate=N` with `X-Audio-Sample-Rate` (`speech_format`, `wav_samples`: Hermes Agent's streaming voice), and a compressed format (`mp3`, `opus`, `aac`, `flac`) is answered as WAV, as other OpenAI-compatible servers do; errors in the OpenAI shape |
| `GET /v1/audio/voices` | API key | `{object: "list", data: [{id, engine, name, lang, gender, machines}]}` |
| `POST /api/ui/chat/speak` | chat key | `{text, voice, speed?}` -> `audio/wav`, `{error}` on refusal |
| `GET /api/ui/chat/voices` | chat key | `{voices: [...]}` as above |
| `POST /api/internal/plugins/tts/speech/speak` | signed peer | the checked `{voice, text, speed}` -> `audio/wav` |

The panel's client is `apps/frontend/src/lib/chatSpeech.ts`; host SDK 13
hands it to plugins as `plugin(code).speech.voices()` and
`.speak(text, {voice, speed?, signal?})` (`plugins-ui.md`). The voice
assistant (`pom-plugin-jarvis`) speaks its replies through it.

## Open items

- No quota or request-log record per utterance; the call is a tracing line.
- No MP3/Opus encoding: a compressed `response_format` gets WAV back, which clients that read the container (Hermes Agent) convert themselves.
- `in_flight` is always 0: the node calls the engine directly, so the plugin
  does not count; balancing among machines is by node order on a tie.
- No streaming: a long text is spoken whole before the answer starts (the
  voice assistant cuts its reply into parts itself).
