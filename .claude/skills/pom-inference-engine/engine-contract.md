# The POM side of an inference engine plugin

The authority is the POM repository: `docs/subsystems/inference.md` section
7.1 and `crates/node/src/inference/{plugin_engine,plugin_session,plugin_stage_link}.rs`.
This file is the map; when it and the code differ, the code wins and this
file is corrected. The POM knows no engine by name: everything below is keyed
by the plugin code.

## Service (`host.services`)

```json
{"id": "<code>", "kind": "inference", "name": "<Display>", "status": "ready|starting|installing|waiting|error",
 "version": "<runtime version>", "detail": "<= 190 chars, no secret>",
 "architectures": ["<GGUF general.architecture>", "..."],
 "hf_architectures"?: ["<Hugging Face config.json model_type>", "..."],
 "folder_formats"?: ["<format of a model package folder (pom-model.json)>", "..."],
 "basalt_architectures"?: ["<general.architecture of a .basalt pack>", "..."],
 "gpu_compute_capabilities"?: ["12.0", "12.1"],
 "settings": [{"key", "type": "number|integer|boolean|select", "label": {"en","pt-BR"},
               "description": {"en","pt-BR"}, "min"?, "max"?, "options"?, "placement"?: "pom"}],
 "stages"?: true, "vision"?: true, "logs": true,
 "routes"?: [{"path": "decide"}, {"path": "image/decide"}],
 "pom_settings"?: ["prefill_max_inflight_chunks", "hidden_state_dtype", "inference_role", "prefill_min_tokens",
                  "cache_types", "batch", "sampling"]}
```

The deploy screen offers the service only for a model whose architecture is
listed and only on machines that publish it. `hf_architectures` opts the
engine into Hugging Face model folders (`config.json` + `*.safetensors`,
cataloged with `format: "safetensors"` and `architecture` = the folder's
`model_type`): `engine.load.model_path` is then the folder. llama.cpp never
gets a folder. `folder_formats` does the same for a model package, a folder of
the engine's own files that carries a `pom-model.json` descriptor
(`{"format", "architecture", "total_layers"?, "context_length"?, "hidden_size"?}`,
`deployment.md` 1.6.3; `total_layers` defaults to 1; the engine refuses an external data reference, like ONNX `location`, that leaves the folder); the catalog lists it with that `format`, and
`engine.load.model_path` is the folder. `basalt_architectures` does the same for Basalt packs
(`*.basalt`, `format: "basalt"`): `model_path` is the pack file.
`gpu_compute_capabilities` names the NVIDIA compute capabilities the engine
runs on: the deploy screen offers only those cards (from the node's
`gpu_ids[].compute_capability`, read with `nvidia-smi`; a card of unknown
capability stays) and the node leaves the others out of `gpus` and
`gpu_devices` (`plugin_engine::compatible_gpus`), refusing the load when no
chosen card is left. Empty: any GPU. `settings` are the engine's, drawn
in the inspector and sent back in `engine.load.settings`; `pom_settings` names
POM settings that apply to this engine's deployments.

## The engine's log (`logs`, `rpc.logs`, the POM terminal)

The POM's Logs screen (every admin and worker, no logs plugin needed) has a
tab per engine, and an admin reads the engine of any machine of the network
through `GET /api/ui/logs/read` (the node forwards it, signed). Publish
`"logs": true` in the service and answer `rpc.logs`:

| Request | Answer |
|---|---|
| `params`: `service` (the service id), `lines` (at most what the screen shows, 500); `profile` (`admin` when another machine's admin reads it, else the local profile) | `{"lines": [string]}`, oldest first: the engine's own output (`run/engine.log`, `log_tail`). Refuse anything but `admin` and `worker` with an `Ok` `{"error": ...}`. |

Never a prompt or a secret in those lines: start the engine with its request
logging off, keep the API key off its command line. A service without `logs`
still gets the tab from the `log` array of `rpc.status`, so released plugins
keep working, but a new engine answers `rpc.logs`.

The plugin screen draws that output with the POM's own terminal,
`components.Terminal` (host version 9, `hostTerminal()` in
`ui/src/host/runtime.ts`), the same component the cluster console and the
Logs screen use: lines as strings, or `{source, time, level, text}` records (a
tag at the start of a line, like Strata's `[strata]`, reads well as `source`).
Fall back to a plain `<pre>` when `hostTerminal()` is `null` (an older POM).
Never write a terminal of your own. `new-engine-plugin.sh` generates all of
this (`overlay/ui/src/screens/Main.tsx`, `EngineLog`).

## Lifecycle and menu

An engine plugin is `"lifecycle": "on_demand"` with an empty `menu`: the
operator starts and stops it in the POM's Settings > Services, a
deployment starts it (the node opens it before `engine.load`), and its log
and facts (`engine.status`: `model`, `n_ctx`, `in_flight`, `runtime.version`)
are a tab of the Logs screen. Keep `engine.status` filling those fields. A
screen route may stay for direct links. vLLM and Avalon are the references.

## Operations (local node only, through the plugin host)

| Operation | Request | Answer |
|---|---|---|
| `engine.load` | `params`: `model_path` (abs), `model_label`, `n_ctx`, `max_sessions`, `kv` (plugin names: `int8`, `q4_0`), `cache_type_k`/`cache_type_v` (llama.cpp names), `n_batch`, `n_ubatch`, `sampling` (temperature ... seed: the deployment's defaults), `gpus` (NVIDIA indices), `gpu_devices` (`{index, vendor, ordinal, name, vram_total_mb}`) - both hold only the GPUs the deployment chose for this machine, so an engine that pins its process to them (`CUDA_VISIBLE_DEVICES`, `HIP_VISIBLE_DEVICES`) honours the operator's choice with no extra field, `settings`, optional `link`, `mmproj_path`, `session_dir`, `role`, `prefill_min_tokens`, `range` (`{start_layer, end_layer}`: a stage cut from the whole model, see below) | `{"status": "accepted"}` at once; the load runs on the plugin's thread. A refusal is an `Err` with the reason. |
| `engine.status` | - | `{state: idle|loading|ready|stopping|error, detail, n_ctx, ...}`. Read every 2 s. `ready` makes `/health` say `model_loaded`; `error`, or `idle` after serving, ends the generation and the supervisor restarts it within its budget. |
| `engine.upstream` | - | `{"status": "ready", "port", "token"}` only while ready; `starting`; or `{"status": "error", "error"}` (an earlier stage answers error). |
| `engine.link` | - | Stages only: `{"status": "ready", "port", "token"}` of an earlier stage's loopback link; the node hands it only to the next stage's machine. |
| `engine.unload` | - | `{"status": "accepted"}`; stop the engine and free the GPU and RAM. |

While the plugin serves, the node announces `engine/plugin-v1:<code>` (and
`engine/plugin-role-v1:<role>` for a role) instead of the hidden-state
capabilities, so no gateway plans it as a llama.cpp hop. It also announces
`engine/plugin-routes-v1`: it takes the internal route that carries a
declared route from another machine's gateway (below).

## Generation (`POST /pom/generate` on `engine.upstream`)

`Authorization: Bearer <token>`. Body:

```json
{"prompt": "<rendered by the gateway>", "chat_template": true, "thinking": true, "max_tokens": 512, "stop": ["..."],
 "temperature", "top_p", "top_k", "min_p", "presence_penalty", "frequency_penalty", "seed",
 "session"?: "<conversation key>", "images"?: ["data:image/...;base64,..."],
 "probe"?: {"labels": ["Yes", "No"], "prefix_bytes"?: 123},
 "prefill_only"?: true, "decode_holds"?: 0, "session_source"?: "<node id>"}
```

- `chat_template: true`: apply the model's chat template to `prompt` as one
  user turn and open the assistant turn; `false`: raw completion, as is.
- `thinking`: open the reasoning block or not.
- `max_tokens`: fit it to the room the templated prompt leaves.

Answer: NDJSON, one object per line, in order:

| Line | Meaning |
|---|---|
| `{"t": "..."}` | answer text; tool calls stay here in the model's own form (the gateway parses them) |
| `{"r": "..."}` | reasoning text; never `<think>` markup inside `t` |
| `{"p": [read, total]}` | prompt progress (optional) |
| `{"done": {...}}` | `finish` (`stop`/`length`), `prompt_tokens`, `completion_tokens`, `reasoning_tokens`, `cached_tokens`, `timings` (llama.cpp style: `prompt_n`, `prompt_ms`, `predicted_n`, `predicted_ms`, optional `draft_n`, `draft_n_accepted`), `stop_sequence`; optional `probe`, `session`, `prefill` |
| `{"error": "..."}` | the request failed; nothing after it |

Between machines the gateway posts the same body to the target's
`/api/internal/plugins/<code>/engine/generate` (signed); the plugin sees only
loopback.

## Routes beyond generation (`engine_routes`, `routes`, `POST /pom/route/<path>`)

An engine whose API is not a text generator (embeddings, a classifier, a
decision engine) declares its routes **in its release manifest**, in the
`engine_routes` section the operator sees before installing, and repeats the
paths in its service's `routes` at run time. A route is served only while
both declare it.

```json
"engine_routes": {"list": [
  {"path": "decide", "description": "Answers typed questions",
   "max_body_kb": 256, "accept": ["application/json"], "produce": ["application/json"],
   "timeout_s": 60, "usage": {"unit": "work", "name": "decisions"}, "log_input": true}
]}
```

Paths are relative (lowercase letters, digits, `.`, `_`, `-`, `/`; no empty or
dot-only segment; at most 32 routes). `max_body_kb` 1..4096 (256),
`timeout_s` 1..600 (60). `accept` from `application/json`, `audio/wav|ogg|webm`,
`image/png|jpeg|webp`, `video/mp4|webm`; `produce` from `application/json`,
`text/event-stream`, `audio/wav|ogg` - never a type a browser runs.
`usage.unit` is how the route is metered: `gpu_ms`, `tokens` or `work` (with
a `name`). `log_input: false` is allowed only for a route that takes no JSON.
The node refuses a manifest whose section breaks a rule.

A client calls `POST /v1/engines/<code>/<path>` with an API key whose
`engine_scopes` opens the engine, a JSON body with a `model` (or a media body
and `?model=`). The node finds the machine that serves the model; that
machine checks the body size, the media type and the route, and posts the body
to `POST /pom/route/<path>` on `engine.upstream` with the bearer token of
`/pom/generate`, the request's `content-type`, and who calls:
`x-pom-caller-role` (`principal`, `admin`, `member`, `visitor`, proved by the
trust chain), `x-pom-key-id`, `x-pom-user-id` (when a person signed in),
`x-pom-gateway-node` and `x-pom-request-id`. A plugin that charges uses them.

Answer `200` with one of the route's `produce` types, or an error status
(`400`, `404`, `409`, `413`, `422`, `429` with `retry-after`, `503`) with
`{"error": {"message"}}`: the node relays only the message (300 characters),
any other status becomes `502`, and an undeclared type is refused. Report the
usage in the route's unit in `x_pom.usage` of a JSON answer or of the last SSE
event (`{"gpu_ms"}`, `{"input_tokens", "output_tokens"}` or `{"work"}`), or in
an `x-pom-usage` header (JSON) of a media answer; the node never records more
GPU time than the call took. Every call is audited with its input and answer.
Close the request when the connection drops. Between machines the gateway
posts a signed envelope (`content_type`, the body in base64, the caller) to
the target's `/api/internal/plugins/<code>/engine/route/<path>`, and the
target posts it to its own engine, so the plugin still sees loopback only.

What the operator sees: the install and update dialogs list each route with
its unit; the Logs plugin lists the calls as the `engine` kind with the input,
the answer (media played back when kept) and the usage; its Quota screen
limits GPU milliseconds per window (`gpu_ms_limit`), counted from the
`gpu_ms` the node recorded, so report `gpu_ms` honestly even on a route
metered in `work` or `tokens` if you want the operator's GPU budget to see it.
A budget is checked before the call and the cost known after it, so the call
that crosses it still runs. A worked example is `pom-plugin-base`: an `echo`
route, a button on its screen that calls it, and the record in the Logs plugin.

## Typed decisions (`probe`)

`probe.labels`: answer the probability of each label for the first generated
token in `done.probe` (as a llama.cpp peer reports it). `prefix_bytes`: the
part of the prompt repeated across questions; pin it in the prompt cache.

## Conversation sessions (all under `session_dir`, plugin bridge routes)

| Route | Use |
|---|---|
| `POST /pom/session {action: save|restore|save_delta|restore_delta, filename}` | `{tokens, bytes, ms}`; 501 when sessions are off (the POM then syncs nothing) |
| `GET /pom/session/offer?key=` | `{tokens, bytes, ram_tokens, layers, pending, config?}`: what a peer can fetch |
| `GET /pom/session/pending?key=` | `{pending}`: a deferred save not yet written |
| `GET /pom/session/file?key=&kind=full|full_ids&offset=&len=` | the file in pieces |
| `PUT /pom/session/chunk?key=&kind=&offset=&total=` | a piece arriving; published when whole |

The `done` line says `session: {key, saved: {ids, delta}}` or
`session: {key, saved: null, deferred: true}`. A session restores only where
the layers (`layers_compatible`) and the engine settings fingerprint
(`configs_compatible`) match.

## Prefill/decode split (`role`)

A `prefill` machine gets turns with `prefill_only: true`, `max_tokens: 1` and
`decode_holds`; it reads the prompt into a slot, keeps the session
(`done.prefill.tokens`) or answers `done.prefill.skipped` when the new part is
shorter than `prefill_min_tokens`. The decode head gets `session_source`,
fetches and restores the session, and reads only the rest. Requires sessions.

## Stages of a split model (`stages: true`)

- The model file is a POM slice: `blk.N` renumbered from 0, GGUF keys
  `pom.start_layer`, `pom.end_layer`, `pom.original_block_count` (the prefix is
  the brand slug). Load it under the whole model's layer numbers.
- First stage: `link: {}` - make a secret, serve the link on loopback,
  return it from `engine.link`. Later stage: `link: {token, prev_port,
  max_inflight}` - connect to `127.0.0.1:prev_port`, present the token.
- Frames both ways: little-endian `u32` length then bytes. Each payload starts
  with a kind byte: `1` raw bytes; `2` a tensor (`u32` meta length, meta, then
  `f32` values), which the node carries in the deployment's
  `hidden_state_dtype` and hands back as `f32`.
- Only the last stage takes requests. Up to `max_inflight` frames may be in
  flight; answers come back in order.
- Reference protocol: Strata `src/program/stage_link.hpp`.
- Optional, a stage from the whole model: a service that lists an architecture
  in `stage_ranges` gets `model_path` = the whole model (its first file) and
  `range: {start_layer, end_layer}` in `engine.load`, with the same `link`
  rules (first stage when `start_layer` is 0, last when `end_layer` is the
  last layer). It loads only those layers, the embedding on the first stage
  and the head on the last; nothing is written to disk. Reference: Strata
  `--stage-layers`, `pom-plugin-strata` `apply_range`.

## Which file a stage receives (`jobs_apply.rs::run_apply`)

The node picks, in this order, what `model_path` points at for a stage:

1. **The whole model with `range`** - the service lists the model's
   architecture in `stage_ranges` and the source is a whole GGUF
   (`plugin_cuts_range`). Nothing is written; the engine cuts the layers.
2. **A virtual slice** - the node runs with `<SLUG>_VIRTUAL_SLICES=1`
   (`plan::virtual_slices_enabled`): it writes a header-only GGUF under
   `<project root>/virtual-slices/` (`splitter::write_virtual_slice`) with the
   `pom.*` slice keys and `general.external_data.files`, `.tensor_files`,
   `.tensor_offsets`, so every tensor is read from the whole model's file(s)
   at an absolute offset. The node does **not** ask whether the plugin's
   engine reads that header: a `stages` engine without the external data
   loader fails to load it. An engine that cannot read it must list its
   architectures in `stage_ranges`, or the node must run without the switch.
3. **A real slice** written to disk (or found by `part_sha256`).

For an engine derived from llama.cpp, path 2 costs one engine branch: the
external tensor data loader of the POM's llama.cpp fork
(`fork-analysis.md`). Path 1 is the one for engines with their own loader
(Strata). Both announce `model/range-load-v1`, so no disk is charged.

## Health and placement the node derives

`/health` of a plugin engine: `model_loaded` only once `ready`, the layer
range, `n_ctx_per_session` (the whole window), `selected_path:
plugin/<code>`. Images are sent only when the service declares `vision` and
the deployment has a projector.
