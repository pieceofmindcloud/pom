# Subsystem: audio models (speech to text)

Speech to text runs on the Whisper plugin (`pom-plugin-whisper.cpp`), which
supervises one `whisper-server` (official whisper.cpp, pinned) per audio
deployment. The node side is `crates/node/src/audio.rs`. It is a service kind
of its own, `audio`, apart from the LLM pipeline and the image components: an
audio model is never offered to the Chat as a language model and never enters
the pipeline planner.

## 1. The catalog

A whisper model is a `ggml-*.bin` file whose header is the `ggml` magic
(`0x67676d6c`) followed by whisper's eleven `i32` hparams. `audio::whisper_header`
accepts it only with a 1500-frame audio context, 80 or 128 mels and a vocabulary
of at least 51000 tokens; the size (tiny..large) comes from `n_audio_state` and
`multilingual` from `n_vocab >= 51865`. The file name is never trusted.
`discover_audio_files` reads the `.bin` files under the model folders (depth 4).
`GET /api/ui/audio/files` (`ServingMember`) answers this machine's files and the
status of its `audio` service.

## 2. Assignments on a node

`POST /api/ui/audio/apply` (`AnyAdmin`, refused on an inference node:
`VISITOR_REFUSES`) takes `{deploy_id, name, path, plugin_code, settings,
device?}`: the path must be one of this machine's whisper files, `device` is
`cpu` or `gpu:<index>` of a GPU this machine has (anything else is a 400), the
plugin must accept
`audio.serve`, and only then is it stored in `pom.db` (`served_audio`).
`POST /api/ui/audio/release` calls `audio.release` and forgets it. The node
serves its list again on every plugin context refresh (`plugins::spawn_host_context`,
`audio::restore`); `audio.serve` is idempotent in the plugin.

What `audio.serve` receives: `{deploy_id, name, model_path, gpus,
gpu_devices, settings}`. whisper.cpp runs a model on one device, so an
assignment names at most one (`AudioAssignment.device`):

- `gpu:<index>` - `gpus` is `[index]` and `gpu_devices` that GPU's entry
  (`index`, `vendor`, `ordinal`, `name`, `vram_total_mb`, from
  `plugin_engine::node_gpus`); the plugin pins it (`CUDA_VISIBLE_DEVICES` or
  `HIP_VISIBLE_DEVICES` with the vendor ordinal).
- `cpu` - both lists empty and `settings.use_gpu: false` (whisper-server
  `--no-gpu`).
- absent (a record from before the field) - both lists empty: the plugin's
  default device.

`GET /api/ui/audio/files` adds `gpus`, this machine's `gpu_devices`, which the
deploy form offers.

## 3. Deployments

Kept by the admin that deployed, in `pom.db` `audio_deployments`
(`AudioDeployment`: name, file identity name + size, replicas, settings).
One replica per machine, no stages, no versions.

- `GET /api/ui/audio-machines` (`AnyAdmin`): every machine's whisper files,
  audio service status and GPUs (each peer's `/api/ui/audio/files`, signed).
- `POST /api/ui/audio-deploy` (`AnyAdmin`) `{name, file, size_bytes?, node_ids?,
  settings?, devices?}`: empty `node_ids` takes every machine holding the file with an
  audio service not in error; a named machine without the file or the plugin is
  a 400 naming it. `devices` maps a node id to `cpu` or `gpu:<index>`; a GPU the
  survey did not list on that machine is a 400, a machine left out gets the
  plugin's default. Each recorded replica keeps its `device`, and
  `/api/ui/audio-deployments` reports it per replica. The machines that accept are recorded; none is a 502. Answers
  `{deploy_id: "aud-<12 hex>", failed: [{node_id, hostname, error}]}`.
- `GET /api/ui/audio-deployments` (GET `ServingMember`): records plus what the
  network's services publish, each replica `ready`/`loading`/`error` or
  `missing` (recorded, not listed by any service).
- `POST /api/ui/audio-undeploy` (`AnyAdmin`) `{deploy_id}`: every machine named
  or serving is asked to release; a machine that did not answer stays on record.

The screens (`apps/frontend/src/components/AudioDeployStudio.tsx`): the Deploy
screen's Audio model mode deploys, with a device select beside each machine
(Automatic, each of its GPUs, CPU; an older node that reports no GPUs offers
Automatic and CPU); the Dashboard lists each audio deployment in the same
model bar as the LLMs and image models (`AudioPipelineMap.tsx`: one machine
card per replica with its state, device, calls in flight and the machine's
VRAM, memory and load) and the Deployments screen's audio rows show the same
replicas; both undeploy behind a confirmation (`AudioUndeployButton`, admin
only on the Dashboard); the Models screen's Audio tab (`AudioModelTable`) lists the whisper
files, every machine's through `/api/ui/audio-machines` for an admin, this
machine's through `/api/ui/audio/files` for anyone else.

## 4. The service

A service of kind `audio` lists `models: [{deploy_id, name, file, state,
in_flight}]` (`state` `loading|ready|error`, at most 64, invalid ids dropped);
the node republishes it as `audio_models` (`plugin_services::AudioModel`), which
is what `audio::models_of` reads from every peer.

## 5. Transcription

`audio::transcribe` picks the ready replicas of the model the client names (a
deployment's name or id), fewest calls in flight first, this node first on a
tie. A transport failure or a 5xx moves to the next replica; a 4xx is the
plugin's answer. This node runs `audio.upstream` and posts the audio to the
plugin's loopback bridge (`POST /pom/transcribe`, Bearer token, the options in
the query). Another machine is reached with the signed
`POST /api/internal/plugins/whisper/audio/transcribe` (`InternalNodeAuth`, live
peer, the machine must hold that assignment); its body is a frame - `u32` LE
length, the options JSON, the audio bytes - because a signed control call
carries no query. The bridge's NDJSON (`seg`, `done`, `error`) is read into a
`Transcript`. Files up to 25 MiB (`MAX_AUDIO_BYTES`); the formats are WAV, MP3,
FLAC and Ogg Vorbis (the plugin refuses the others by magic bytes).

Routes:

- `POST /v1/audio/transcriptions` and `POST /v1/audio/translations`
  (`ApiKeyAuth`, OpenAI multipart: `file`, `model`, `language`, `prompt`,
  `temperature`, `response_format` json|text|srt|vtt|verbose_json,
  `timestamp_granularities[]=word`). OpenAI's own model names (`whisper-1`,
  `gpt-4o-transcribe`, `gpt-4o-mini-transcribe`, `audio::ANY_AUDIO_MODEL`) take
  any ready audio model unless a deployment carries that name, for clients
  that cannot name this network's (Hermes Agent). The multipart body is split by
  `audio::parse_multipart` (no extra dependency). Errors use the OpenAI shape.
- `GET /v1/audio/models` (`ApiKeyAuth`): the ready audio models, `type: "audio"`.
  They are not in `/v1/models`, so a chat client never offers them.
- `POST /api/ui/chat/transcribe?model=&language=&task=` and
  `GET /api/ui/chat/audio-models` (`ApiKeyAuth`, `HandlerAuth` scope): the Chat's
  path. An audio file attached in the Chat is transcribed on the first ready
  model and enters the conversation as a text attachment
  (`apps/frontend/src/lib/chatAudio.ts`).

## Open items

- No quota or request-log record per transcription yet: the duration
  (`Transcript.duration`) is logged only as a tracing line. Charging per
  second of audio needs a `quota.check` kind and an audit record like the image
  jobs (`components::image_telemetry`).
- No GPU arbitration: a `whisper-server` holds its VRAM while deployed and the
  LLM arbiter (`gpu_arbiter.rs`) does not see it. Releasing is `audio.release`.
- The Chat has the attached-audio path only; a transcription tool for the LLM
  and recording from the microphone (the browser records WebM/Opus, which the
  runtime does not decode) are still to do.
- The plugin's builds for HIP/ROCm, Vulkan and Metal and its release on the
  license server (phase F5 of the plugin's `docs/PLAN.md`).
