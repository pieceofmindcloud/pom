# AGENTS.md - crates/node/src/backend/

## What this folder is

The HTTP backend of the `pom` node: every axum router and handler the
binary serves. It owns the single generation path (`gateway::generate_stream_with_stops`,
which routes to the **distributed pipeline** - there is no fallback to a local
or peer Ollama, a missing plan fails the request), the gateway state all
handlers share, the two protocol adapters (OpenAI and
Anthropic), the operator control plane (`/admin/*`, `/api/ui/*`, `/api/ui/deploy/*`,
`/api/ui/undeploy`),
slice transfer over HTTP `Range`, and the persistent request audit. No P2P, no
inference, no model loading lives here - those are `network/`, `inference/`,
`models/`. All state is `crate::gateway::GatewayState` (or `crate::auth::AuthState`
where a handler only needs the config); handlers are axum functions, most
behind an auth extractor.

The gateway keeps the pipeline transport (`/api/generate`, `/v1/*`, the relay
callbacks) separate from the administrative surface (`/api/ui/**`, `/admin/**`, the
static UI), and the two never share an authorization rule. The rules that decide who
may call what - the profile table, the in-memory browser session and its single
`ADMIN_SESSION_TTL`, the signed control envelope between nodes, the per-route
`RouteScope` (`PrincipalOnly`, `AnyAdmin`, `ServingMember`, `AnyMember`,
`LocalOnly`, `HandlerAuth`) and the `x-pom-admin-error` header the browser reads to know its
session died instead of printing a raw 401 inside whatever screen was open - are
`docs/subsystems/http-api.md`. The deployment lifecycle, the idle wake
(`reload_model`) and the role gate (`deployment_authority` /
`ProfileAction::ManageDeployment`) are `docs/subsystems/deployment.md`. The
generation pipeline, the two output budgets and the KV session rules are
`docs/subsystems/inference.md`.

The `webui` route registry is organized under `webui/routes/`: `common.rs` holds the
routes shared by every profile, `visitor.rs` the inference actions and the request
to join, `worker.rs` the operation of the local machine and its models (for
`worker` and `admin`) and `admin.rs` the administrative and lifecycle routes; `routes/mod.rs` is the only composition point. That organization is for
legibility - the gateway's central profile policy remains the effective authorization
boundary.

## Files

- `auth.rs` - auth extractors. `AdminAuth` protects the administrative surface
  with the real peer address, an Argon2id-verified human password, a
  server-side in-memory session cookie, or the explicit internal-node channel.
  Passwords are never persisted in plaintext; sessions use a cryptographically
  random identifier, bind to the current password hash, expire after the single
  `ADMIN_SESSION_TTL` value and never
  persist in the browser or on disk. `ConnectionAuth` (connection-key bearer
  only), `InternalNodeAuth` (the signed envelope, or that key plus an internal
  marker from a caller the transport proves is a member, `caller_is_member`
  against `Network::is_member_key`, set once by `set_member_oracle`; plain HTTP
  from loopback needs no proof, and a test bench without the oracle keeps the key
  alone), `ApiKeyAuth`
  (active inference API key only, from `authorization: Bearer` or `x-api-key`),
  `AuthState = Arc<RwLock<Config>>`.
  When both headers are present they are checked independently, so an invalid
  one cannot hide a valid one; a valid API key still supplies its non-secret
  `Caller`. Only a key this node minted is valid: keys never leave the node,
  no registry exists elsewhere and no other node is asked about an unknown
  key. The inference
  port does not use the shared `connection_key` alone on private networks; on public
  networks it demands TLS transport, the internal marker and a member caller, while the
  result callbacks validate the per-frame `Ticket`.
- `/handshake` is the admission proof of the private discovery. The key never travels: the
  node answers a challenge with a signed HMAC of it (`session.rs`), and a node without a key
  answers nothing, so an empty key never turns a setup process into a member of the swarm.
- `gateway/` - the module split into state/selection, budgets and generation types,
  generation, snapshots/planning, HTTP and tests: `GatewayState`,
  `start_gateway_with_ready`, `generate_stream_with_stops` /
  `generate_blocking_with_stops` / `spawn_logged_generation_with_stops`, o `StopMatcher` incremental,
  prompt-budget math, the
  direct-reply relay route (`POST /v1/relay-result`), the bounded remote-token
  callback route (`POST /v1/remote-stream-result`), the deployment-wide KV
  snapshot fan-out (`resolve_plan_for_model`, `snapshot_deployment`,
  `restore_deployment`, `erase_snapshot` - all-or-nothing across hops, mirroring
  `rewind_sessions`/`release_sessions`; used by `/admin/slots`), the persistent
  prefix cache (Phase 3, `slot_persist_prefix_cache`): `build_prefix_disk_index`
  builds `GatewayState.prefix_disk`, `generate_stream_with_stops` spills each
  retained turn to disk in a detached task and, on a memory miss, restores the
  longest strict-prefix snapshot before prefill (`prefix_reuse_status = "disk"`),
  the adaptive chunk tuner fits each hop and link as fixed + per-token cost
  from completed prefill traces for each model/route and simulates the chunked
  pipeline for the next prompt's size to pick the chunk (see
  `docs/subsystems/inference.md`, "Adaptive chunk"), capped by
  `prefill_chunk_tokens` and `n_batch`, and the `testkit`
  test scaffold (peer/state_with/body_of).
- `db.rs` - the only local SQLite store, internal to the crate: schema created at startup,
  WAL/timeout, deployments (each row tagged with its network, `network_id`, empty for the
  own one; `PomDb::for_network` is the handle `GatewayState::for_membership` gives a
  membership, which reads and writes only that network's records), API keys and revocations, thermal preferences,
  the Hugging Face secret, the catalog's durable history, the conversation
  history and the gateway's session pins (`session_pins`: one row per pinned
  conversation with its hop chain, pruned by age and cap on restore). Each
  effective admin keeps its own replica of the audit. The
  cluster process log is not here: the logs plugin keeps it in its own
  database, and the schema drops the old `cluster_logs` tables. The history identifies
  whole models by the local path, without
  hashing the weights during the catalog registration; content hashes live
  on the explicit boundaries of deployment, slicing and transfer.
  `PomDb` keeps one connection configured at startup, reused
  by every operation; an explicit mutex serializes writes and the same
  connection also does short reads in order, eliminating the opening and the DDL per
  operation. The path comes from `config::database_path()`; `POM_DB_DIR` points
  to a volume and, without it, the database sits at the project root.
  `known_public_networks` is the table of every public network this node has
  heard of (`remember_public_networks`, `known_public_networks`): one row per
  fingerprint with the listing's JSON view, folded search text and first/last
  seen times, pruned by age and capped on every write.
  `local_setting_keys_with_prefix` lets the runtime dynamically restore the
  persisted plugin codes without keeping a compiled list in the binary.
- `webapp.rs` - serves the frontend bundle from disk at `/admin-ui/`; `/`
  redirects there and the static surface is covered by the same local-only
  boundary, while nothing is compiled into the binary.
- `model_provider.rs` - an API-agnostic wrapper for the CLI's status, authentication, search,
  license, details, space and remote downloads. It injects `DynModelProvider`, uses
  `webui::Job` as persistent state, a `CancellationToken` per download and
  a two-process semaphore; it assembles no commands and exposes no token or stderr.
  Each download picks the first non-empty models folder resolved from the
  configuration, passes that folder to the provider and records the destination in the job.
  Cancelling a download that has not finished takes its job off the list at once (the task
  winding down updates nothing: progress only touches a listed job), and `retry` replaces the
  failed or cancelled job with the new attempt instead of listing both - the failed row had no
  other button and could never be dismissed. `POST .../downloads/:id/dismiss` takes a failed or
  cancelled job off the list without a new attempt, and refuses a running one (409; Cancel is for
  that). Every download route takes an optional `node_id` (in the start body, as `?node_id=`
  on `GET .../downloads` and the actions): another machine's id makes `forward_to_node` send the
  call to that member signed by this node and hand its answer back, so the admin starts and
  follows downloads on a worker; the worker uses its own token and folder. `forward_to_node`
  also serves `POST /api/ui/models/rescan` (`webui/catalog.rs`). `extra_files` in the start
  body runs `start_one` once per extra file after the main one; installed or running extras are
  `skipped`, others `failed`, and the main download is not undone. The `pom_id` hash of a model
  is cached by `webui::model_hash_cache` (`jobs_apply.rs`), keyed by every part's path, size
  and mtime, in memory and in `.<slug>-model-hashes.json` at the project root. The
  storage response exposes the eligible folders. The structured status in
  `GET /api/ui/model-provider/status` lets the UI tell an absent CLI, a required login and an
  authenticated session apart.
  `GET` and `POST /api/ui/model-provider/config` expose only the mask and the
  effective source of the token, and the POST saves the secret in `pom.db` with a restricted
  mode and updates the `HfTokenStore` without a restart. The secret never appears
  in a log, an error or a response.
  The handler clones the `ModelFile` before creating the `'static` task, it does not keep
  provider-response borrows in `tokio::spawn`, and the local file searches borrow the name on
  each iteration.
- `webui/` - the `/api/ui/*` control API behind the dashboard, split into
  `mod.rs`, `routes/` (common, infer, node and admin), `catalog.rs`, `cluster.rs`, `params.rs`, `jobs.rs`,
  `jobs_apply.rs`, `slicing.rs`, `lifecycle.rs`, `setup.rs`, `card.rs` and test fragments:
  catalog, cluster view, slicing, apply/launch, merge, jobs, release, leave,
  storage paths, model-file deletion (`POST /api/ui/models/delete`: only
  catalog-eligible GGUF/image files; 409 warnings cover active model/multipart
  parts, projector/draft sidecars, in-flight transfers and Ollama blobs), thermal
  policy (`GET/POST /api/ui/thermal`), the machine's transport mode
  (`GET/POST /api/ui/network/transport`, LocalOnly like the relay options: it
  saves `no_iroh` - the saved `--no-iroh` - and answers `no_iroh`/`live`/`restart_needed`;
  turning iroh off applies live, the mode lands on `Network` and the gate while
  `PkarrPublishHandle::publish_if_changed` stops publishing for a direct-only
  node and the route retires the record once, and a saved re-enable waits for
  the restart its gossip subscription needs; the route and `save_relay` refuse
  the pair with `relay.everyone`, which the startup refuses too), cluster process
  logs (`GET /api/ui/logs/read`, one machine's llama.cpp or plugin service
  log - another machine's forwarded signed, admins only;
  `GET /api/ui/cluster-console`, the core's in-memory tail with no
  plugin; `GET /api/ui/cluster-logs` answered by the logs plugin, 403
  `logs_plugin_required` without it; `POST /api/ui/network/logs`, any
  admin - a secondary forwards it to the principal, signed - turns collection
  on or off with or without the plugin), slice retention
  and the authenticated CRUD of the conversation history (`/api/ui/chat/history`).
  `GET /api/ui/plugins` (all profiles) lists local state for independent
  plugins restored or seen by the runtime (`crate::plugins`), each with its
  own features, validity, authenticated usage and updates.
  `POST /api/ui/plugins/activate` activates every `plugin_code` granted by the
  server in one batch; `POST /api/ui/plugins/:code/refresh|deactivate|update/check|update/apply`
  acts on one plugin. GitHub repositories are local to the node and use the
  PrincipalOnly routes `GET/POST /api/ui/plugins/github-repositories`,
  `POST /api/ui/plugins/github-repositories/:id/refresh`,
  `DELETE /api/ui/plugins/github-repositories/:id` and
  `POST /api/ui/plugins/github-repositories/:id/install` with
  `{release_id}`. POM queries GitHub directly and does not ask the license
  server whether a plugin requires a license. Sources are stored in
  `plugin_github_repositories`; installations use
  `plugin_public_install:<code>` without a lease or grant. Typed preferences
  stay local at `/api/ui/plugins/:code/preferences`; these routes do not
  activate a license. With `POM_DEV_MODE=1`, `GET
  /api/ui/plugins/dev-sources` lists mounted sources and
  `POST /api/ui/plugins/dev-sources/:repository/rebuild-install` builds and
  installs or rebuilds a local plugin without prior activation. Both routes
  are PrincipalOnly; the handler accepts mounted direct-child `pom-plugin-*`
  sources only after validating their manifests and plugin codes, uses fixed
  Cargo commands and never exposes compiler output. A development-only installation persists in
  `plugin_dev_install:<code>` and starts the host without granting licensed
  features. If a license or GitHub installation already exists, its
  entitlement is preserved. The browser reads the commercial catalog through
  `GET /api/ui/plugin-catalog[/:code]` (`plugins::plugin_catalog`), which
  passes on only `q`, `page` and `per_page`, sends the store no credential and
  returns its JSON as it is. Purchases redirect the operator to the public store with the
  plugin code. Updating POM itself is a separate boundary in
  `crate::pom_core_update` (GitHub releases, then the site):
  `GET /api/ui/pom-update/status`, `POST /api/ui/pom-update/check` forces an
  on-demand check, and `POST /api/ui/pom-update/apply` requires explicit
  confirmation before downloading the release and handing the swap and restart
  to `pom-plugin-host`. The cluster view transports
  `SystemLoad.gpus[].power_watts` as optional telemetry and keeps it `null`
  when the system does not report board power. The
  `/api/ui/network/geo/{countries,cities,nearest}` routes read the offline
  city database embedded in the binary (`utils/geo.rs`) for the location
  editor and use `LocalOnly`; they do not create or change network data
  and look nothing up on the internet. `GET /api/ui/deployments` is `ServingMember` so a
  `worker` profile can see the read-only inspector, while mutations and deployment actions stay
  under the existing administrative policy.
  The authority surface exposes the presentation contract in
  `/api/ui/network/admin-authority`. There is no route that changes a
  node's role in place (infer-to-node and node-to-infer were removed): a role
  is set at admission. Authority offers share the offers feed so the browser's bell does not
  choose the granting or signing mechanism.
  The network's card lives in `webui/card.rs`: `GET /api/ui/network/card`
  answers the own network's signed card (`network_authority::NetworkCard`),
  with the connection key only for the principal of a network that is not
  public, and `refresh_card` re-signs it on the principal when a saved
  setting the card carries changed (called on every settings save that
  changes something and before the export). There is no anchoring screen:
  the network is the principal's node key, founded at startup.
  `POST /api/ui/chat-key` is allowed to `node` because it only creates the local
  key `pom-<node_id>`, which stays on this node like every key (the secret in
  `local_secrets`, `PomDb::node_api_key`, swapped when it no longer matches an
  active key). Joining or leaving a network keeps the node's keys.
  `POST /api/ui/network-chat` checks the browser's key locally and clears it
  before the action goes to the principal.
  The read `/api/cluster/network-settings` is internal and read-only: a
  node adopts the complete `NetworkSettings` document from the principal, including
  visibility and metadata, after the first authenticated `Announce`.
  `GET /api/ui/infer/heads?model=...` is the only dedicated read of the layer-zero
  heads: it delivers the candidates and the planner's choice, without general peers or control
  actions. A head still loading its model (`is_warming`) is never a candidate. The capacity gate
  (`request_output_limit_for_head`) plans the route from the head the request chose
  (`inference_head`), as generation does. The route is `LocalOnly`, so admin and infer can read it from their own screen. Each candidate's load
  comes from its own `/api/ui/node` and stays `null` when the report does not arrive, so the UI
  shows it unavailable instead of zero. The RTT's validity is five minutes; expired values
  appear as a diagnostic, but they do not enter the generation's selection.
  `NodeInfo` carries the same thermal policy used by the runtime. It also
  carries `pom_dev_mode`, which is true only for the exact startup environment
  value `POM_DEV_MODE=1`; this flag controls only local UI visibility, so every
  deploy boundary preserves development-only runtime fields received in the
  request. A missing inference mode uses `dense` (`llama.cpp`) by default.
  `slice/plan` and `slice` accept the
  explicit `tensor_parallel` mode with `tp_size`; the job extracts every rank
  and seals `tp_parts` in the same source-hash manifest used by pipeline
  `parts`. Jobs and the cluster view use conditional JSON responses:
  matching `If-None-Match` returns 304 without a body, and the cluster keeps
  a 2s fingerprinted snapshot cache that bypasses its TTL on known state
  changes.
  The read of each peer in `/api/ui/cluster` walks `gateway_candidates()`,
  not a single address, and feeds the `RouteTable`'s failure memory
  (`mark_failure`/`mark_success`) - the same one the inference path uses. With no usable
  candidate it calls `Network::request_peer_addresses` and returns
  `rediscovering: true` instead of `unreachable`, and `model_inventory[]` names in
  `unreadable_nodes` the peers whose coverage it depends on without being able to read them.
  `PeerView.load` is the in-flight load reported by the peer itself: for the local node it combines
  the local `LoadTracker` (this gateway's turns) with the plugin engine's serving-stream
  counter (turns sent by other gateways to this node); remote peers report their
  own combined count in `/api/ui/node`. A missing or invalid remote read stays `null`,
  because the local tracker's zero only means no request went through this gateway.
  The local `NodeInfo.load` and the cluster fingerprint must use the same combined count.
  `model_inventory[].complete` and `/api/ui/chat/capabilities` only confirm a
  pipeline when every contributing peer has `runtime_capacity` confirmed
  by `/health` or is `idle`; gossip capacities during the boot stay
  visible as coverage, but they are not presented as ready.
  Temporary IPv6 addresses run on their own: see `docs/subsystems/p2p-network.md`,
  "The address that stopped answering".
  `plan` reads the GGUF header from the node that owns `model_path` and, when
  calculating budget-driven ranges, includes the configured context, sessions
  and K/V cache types in the byte arithmetic. The response exposes weight,
  KV and total bytes per shard; absent KV metadata is an explicit bad request.
  `POST /api/ui/deploy/capacity-preview` (`capacity_preview_endpoint`,
  `ConnectionAuth`) is the deploy-time, per-step, peer-local version: it
  resolves a `NodeConfig`/`EngineConfig` for a locally-present slice, reads
  the GGUF layout and live `SystemLoad.gpus[]`, and returns projected VRAM per
  GPU. The lazy lookup tables (`plan::LAZY_LOOKUP_TABLES`, read row by row
  from the mapped file) are left out of the resident weights
  (`plan::resident_weight_bytes`). Weight and KV are calculated analytically; the endpoint never calls
  `llama_backend_init`, `llama_rs_fit_params` or the real-load `fit_plan`.
  `fits` is therefore an estimate. When the raw projection does not fit,
  `degraded` is true only when `fit_memory` is enabled and the requested layer
  count is the default all-layers value, which signals that the real load may
  trim the request; it does not claim a native result. The response note tells
  the operator that the real load confirms the final layout. KV quantization is in the byte math
  (`cache_type_k/v` from the installation); KV only counts toward VRAM when
  `offload_kqv` is on. A process admits four previews at once and returns
  `429` immediately when all slots are occupied. `split_projection` always
  divides projected weight+KV bytes proportionally to current free VRAM. The
  compute buffer is deliberately left out because the estimate is a planning
  signal, not a replacement for the real load.
  `RuntimeParams.prefill_max_inflight_chunks` is persisted with the other
  inference knobs and sets the prefill pipeline depth (1..8, default 8).
  `RuntimeParams.fit_memory_margin_mb` is also persisted and controls the
  per-device safety reserve used by llama.cpp's automatic layer fit (default
  256 MiB).
  `RuntimeParams.unload_if_idle` and `idle_minutes` are persisted with each
  deployment; the runtime applies them independently on each peer and the
  registry reports `idle` while a live peer has released its model.
  `/api/ui/peer/:node_id/runtime` forwards the inference `/health` unchanged,
  including `mtp_ready`, `mtp_allocation` and `mtp_unavailable_reason`, so the
  dashboard can distinguish MTP in VRAM, MTP in RAM, a model without `nextn`,
  and a memory failure.
  GGUF multipart sources are read through models::multipart::GgufSource:
  slice plans and extraction use all tensor parts, and model identity hashes
  the complete ordered set. An incomplete set is a concrete bad request, so
  the UI cannot start a one-file slice by accident.
  `POST /api/ui/slice/plan` and `/api/ui/slice` also accept one `range` with
  explicit start/end layers. The handler validates architectural boundaries,
  estimates the real output against the configured destination volume, and
  appends the resulting part to the source-hash manifest. Existing ranges are
  preserved and a matching file is reused only after SHA-256 verification.
  The same preflight checks architecture-specific output contracts before a
  plan or job is accepted. `deepseek4` requires its complete output head in a
  final slice; non-final ranges repeat the real required head weights, and the
  plan exposes their per-slice disk cost. If the source is missing any tensor
  that must be copied, the refusal names it before writing any payload.
  Slicing does not invoke automatic retention, so it cannot silently remove an
  older range. Jobs report named phases, source bytes read, current file, rate,
  ETA when measurable, terminal errors and partial outputs.
  (local or forwarded to a peer).
- `RuntimeParams.hidden_state_dtype` is persisted and forwarded through the same
  apply/launch path as the other global knobs. f16 stays the default, f32
  is the lossless option without extra negotiation; `DeployPlan.capabilities` for
  f8/i4 blocks the lossy formats when some peer does not announce support. The redeploy queries
  `/api/ui/node` of every participant before reconfiguring any node,
  avoiding a partially mixed deployment.
- **Deployments are versioned** (`Deployment`, `DEPLOYMENT_VERSION = 2`,
  `models/deployment.rs`): `versions` keeps every `RuntimeParams` that already ran
  under the same `deploy_id`, `active_version` points to the one that is live and `nodes` is
  the flattened list of the active version. `POST /api/ui/deploy` (`deploy_endpoint`),
  before minting an id, looks in the local `pom.db` for a deployment of the same
  shape (`deployment::matching_shape`: `kind` + a proven `DeploymentIdentity` +
  the set of `(node_id, range, tp_rank)`); finding one, it passes
  `RecordPlan::ReuseVersion` to `run`, which calls `upsert_version` (it reuses the
  version of equal `params`, otherwise it appends `max+1`). Without proof of identity,
  `RecordPlan::New` with a new id. The response carries `deploy_id` and `reused`. Every
  record read (`PomDb`, `find_record`, `list_deployments`) runs
  `ensure_versions` to synthesize the v1 of a legacy v1 record. `find_record`
  gathers the local copy and the copies of the participating peers and picks, by
  `activated_at` and then `active_version`, the current version before
  `redeploy`/`activate` use it.
- `POST /api/ui/deployments/:id/redeploy` (`redeploy_endpoint` ->
  `run_redeploy`, `deploy/`): same `deploy_id`, same machines and ranges.
  `RedeployRequest` carries `params` (optional), `version` (optional) and
  `per_node`; give one of the two (400 when both are missing or `version` does not
  exist). `RedeployRequest::resolve` runs before the TP detour: `version`
  reactivates a registered version without appending; new `params` append - or
  reactivate - by the same comparison as `deploy_endpoint`; it mutates the record and
  returns the base parameters. The bring-up uses the active version's `no.config` (the
  parameters with the per-machine adjustments embedded), so redeploying a
  version gives each machine back what it was running. It photographs each node's live
  `NodeConfig`, **unloads** every peer announcing the `deploy_id`
  (`release_one` in parallel), and **brings up one machine at a time** waiting for
  each one to report `ready` (`wait_for_peer_serving_with_timeout`). It works
  even if a node was not serving: `/api/ui/reconfigure` accepts an
  optional `ReconfigureSlice` (`webui/`) and `reconfigure_local` rebuilds the
  `NodeConfig` from it. The file is resolved in three steps: the `model_path`
  photographed before the unload; the record's `part_sha256`
  (`transfer::find_part`); and, when the record has no part hash (whole
  model, or a slice from an older round), the local catalog matching the model's label + the
  layer range (`resolve_deployment_slice_file`). Only when all three fail is it an error naming
  the range. `DeploymentNode.source_model_path`
  (`models/deployment.rs`, `#[serde(default)]`) records the file each node
  loaded, so the redeploy finds it even with the node offline. `finish_redeploy`
  records per machine what was accepted, synchronizes the active version's snapshot
  (`commit_active_nodes`) and publishes it; `job.outputs` carries the result per
  machine. Tensor Parallelism still uses the older path
  (`run_redeploy_in_place` -> `reconfigure_one`, without an unload).
- `POST /api/ui/deploy/node/options` traverses the `target_node_id`'s real catalog
  and returns only the sliced ranges and the whole GGUF materialized on that machine, plus the
  local GPU/KV defaults. The screen does not use the old plan as a fallback when it already
  knows the model's group.
  `POST /api/ui/deploy/node` validates that option again on the target, applies
  `cache_type_k`/`cache_type_v` through the local or remote API and
  launches only the chosen machine. When there is a `deploy_id`, the operation appends
  a topology version and changes `kind` to `mixed` when a whole head and
  a sliced one come to coexist. `POST /api/ui/deploy/node/remove` unloads
  only the target and appends a version with the remaining machines; a partial removal
  keeps the record serving, while the last one writes an empty version and leaves
  it out of the active deployments' selection. The empty snapshot is forwarded
  to the peers that already knew the deployment so the removed machine is withdrawn without
  touching the others' inference.
- `gateway/generation.rs` - every planned generation is registered with the
  machines of its plan (`RunningGeneration`); `stop_generations_through`
  fails and cancels the ones running through a machine removed from the
  network, called by `webui/network_sync.rs::settle_changes` on a ban or
  expiry, so the client hears it at once instead of at a round timeout.
  `log_early_outcome` guarantees that every accepted
  request leaves **exactly one** outcome line. The early exits of
  `generate_stream_inner` (a cancellation before the start, the prompt budget,
  no valid pipeline, vision without a projector) were mute: the record showed the
  request arriving and the output-limit adjustment, and then nothing - neither
  `Pipeline planejado` ("Pipeline planned") nor an error. For the client that is a hung
  request, and that is what put a backing-off agent into repeating the same request in
  production on 2026-09-08. `idle_steps` never wakes a peer announcing `lent`
  (its GPU is leased to Jupyter), and `state.rs::admission_candidate` leaves it
  out of admission, so the plan goes around it.
- `profile.rs` - `NodeProfile` is the durable product profile and the one source
  for network listing and profile transitions. The web UI serializes it
  through `GET /api/ui/node`. Infer nodes can read a local-only network view;
  a role never changes in place. A secondary admin keeps management access
  but cannot promote another admin, and is not the principal: it decides
  admissions and removes workers and visitors on the admission list every
  admin holds in the shared database (`webui/network_sync.rs`).
- `deploy/` - `/api/ui/deploy/*` + `POST /api/ui/undeploy`, split into
  `mod.rs`, `routes.rs`, `types.rs`, `survey.rs`, `planning.rs`, `preview.rs`,
  `launch.rs`, `lifecycle.rs`, `node.rs` and test fragments: the capacity survey,
  the simple/full strategies, the directional RTT, coverage, the projected load,
  the machine choice and the sequencing of the copies; it re-surveys the cluster on deploy and
  keeps the technical `group` separate from the operational `deployment_name`.
  The survey's in-flight load comes from each machine's `/api/ui/node`. The internal
  struct keeps zero only so the planner can order machines without a read,
  but `load_known` keeps that fallback from reaching the `MachineView` or the UI;
  in that case the published load is `null`.
  After assembling the steps (and only with `blocked` empty), `plan_endpoint` calls
  `enrich_capacity_previews`: one `capacity-preview` request per locally materialized
  `Step` (not `merged`, with a `target_path`), aggregated
  per machine in `MachineView.capacity` (a sum per GPU). The fan-out uses at most
  four simultaneous calls; TP and steps still to copy/merge stay without a
  projection. It is a warning, never a block: the screen shows the overflowing machine in pink
  and asks for a `Confirm` before deploying.

  When a whole model selected still has no `total_layers` in
  `/api/ui/models`, the survey calls `model-metadata` only for that path;
  the neighbours' `metadata_complete` can still be false without blocking the
  deployment. The complete layout is only asked for when there is an explicit prefix
  cut.
  Before transferring or launching, it proves the identity by `pom_id` or by the GGUF's hash,
  releases only the provably equal deployment and waits for each peer
  to become idle within a deadline; identity refusals, unload failures and
  timeouts stay in the job with the peer and the reason.
  In `tensor_parallel`, it prefers `shard_sets[].tp_parts`, assembles a `TpTarget` per
  rank and transfers by the original file's hash; the `apply` uses
  `skip_split: true` so it does not slice again. Without `tp_parts`, it keeps the
  runtime path that extracts each rank from a whole model.
  `route_options` builds a graph of the selected machines whose execution sub-ranges are
  contiguous; it keeps more than one entry when there are alternative
  paths and it never invents a jump to a later layer. Overlapping loaded
  ranges are allowed when they belong to distinct paths;
  the coverage is validated by the executable path, not by the union of the files.
  In whole-model mode, a plugin's full-range head may stand beside a complete
  split route; the route-option edges still connect its split stages even when
  the full head sorts between them. A partial overlap stays blocked.
  The `route_options` RTT of a pair no worker measured is the admin's
  estimate (`estimated: true`); `deploy/hop_probe.rs` replaces each chosen
  link's estimate with the source machine's reading in the preview
  (`deployment.md`, section 3).
  `undeploy` takes a whole pipeline off the air.
- `webui/backup.rs` - machine backup and restore (`LocalOnly`, format in
  `crate::machine_backup`): `POST /api/ui/machine/backup {passphrase,
  password}` re-checks the panel password and answers the sealed file as a
  download, recording `machine_backup.last` (date and the network database's
  digest) in `local_settings`; `backup_status` is `NodeInfo.backup`
  (`{last_at, stale}`, stale when the digest moved).
  `POST /api/ui/machine/restore {backup, passphrase}` takes only loopback
  (`serve::PeerAddr`) and only on the first run wizard's first screen
  (`first_run_guide` without `names`), writes the key, authority (card
  `seq + 1`) and database, updates `pom.json` and respawns; a wrong
  passphrase or damaged file is `400 backup_unreadable`.
- `webui/appearance.rs` - the Pieces wallpaper on the node (`LocalOnly`
  `/api/ui/appearance*`): the choice, the operator's Unsplash key and the
  added images (raster only, sniffed by magic bytes, content-hash ids) under
  `<project root>/appearance/`. Contract in `http-api.md`.
- `webui/branding.rs` - the panel's branding (Business Pack): name, tagline
  and three images under `<project root>/branding/`, edited through the
  `LocalOnly` `/api/ui/branding*` routes by the logs plugin's screen and
  served publicly at `/api/public/branding*` only while the logs plugin's
  `request_logs` feature is licensed (`branding_entitled`). Contract in
  `http-api.md`.
- `webui/https.rs` - the local CA for the interface (`LocalOnly`):
  `GET /api/ui/tls/ca` (fingerprint, trust state, a past refusal, whether this
  request may install), `GET /api/ui/tls/ca.crt` (the public certificate as a
  download) and `POST /api/ui/tls/ca/install`, which also demands loopback
  (`serve::PeerAddr`) because it opens the system dialog of the node's own
  machine. The CA is `network/web_ca.rs`, the installers `src/trust_store.rs`.
- `webui/sidecars.rs` - `GET/POST /api/ui/model-sidecar-links`: the
  principal's model -> projector / MTP draft links, a table of the admins'
  shared database (`network_db::SIDECAR_LINKS`), so every admin reads them
  locally; a node that is not an admin reads them from the principal
  (`stale` when it cannot), and a secondary forwards a save there.
  `load_sidecar_links` is what the deploy preview and launch read.
- `webui/network_sync.rs` - the admins' shared database of each network
  (`crate::network_db`): `ensure_shared` opens it on an admin (the own
  network's `.<slug>-network-<id>.db` at the project root, a remote one's
  `networks/<id>/network.db`) and removes it when the node stops being one;
  `spawn_network_sync` pushes the rows written here every second to the
  admins in sight (`POST /api/internal/network/rows`, `internal_rows`), and
  every 30 s writes the principal's roster and card rows and trades digests
  with one admin (`POST /api/internal/network/digest`, `sync_with`), rows
  only when they differ. `merge_rows` takes another admin's rows (adopting a
  newer roster or card first) and reloads the admission list;
  `settle_changes` (also called after a decision here) acts on the members
  no longer approved (`NetworkChat::take_unapproved`): their connections
  close, the machines that asked about them get `member_dropped` on their
  feeds, a ban or expiry goes into the timeline and the principal rotates
  the key. `share_settings` writes the principal's settings envelope (with
  the connection key) as the `settings` row on every save and tick, and a
  secondary admin applies a newer one as the feed's `settings` frame would
  (`take_settings`). `ensure_shared` also installs the member oracles. Both routes
  refuse a caller that is not an admin.
- `deploy/sidecars.rs` - `attach_sidecars` fills `Plan.sidecars`: the
  compatible files of the network with every holder, the projector of the step
  that reads the prompt (`vision_reader`: the head under llama.cpp, the last stage
  under a plugin's inference service, `vision_on_tail`) and
  the tail's MTP draft (screen choice, else the link), and `vision_heads`: the same
  projector for every other head of a whole model on several machines (a
  prefill/decode split, where each machine answers and reads images), resolved
  and copied per machine and set on each launch target, whether each is already
  on its target or copied from a holder, and the refusal when nobody has it
  (`vision_heads` holds file projectors only: a model that is its own projector,
  a Basalt pack, gets every whole replica reading images from
  `lifecycle::whole_replicas_read_images`, each with the path its survey
  gave). A
  compatible external draft turns `capabilities.mtp` supported for a model
  without `nextn`. `lifecycle::run` adds the copies to its `pulls` and sends
  `mmproj_file` / `mtp_draft_file` so the target resolves the path on its own
  disk (`jobs_apply`). The pull request to each target and the polling of its
  copy (`node.rs::wait_for_transfers`) are `control_post_json`/`control_get`
  calls to the peer, so they end in the p2p tunnel for a target behind NAT;
  `node.rs::peer_of` finds the peer. `transfer::servable_path` serves a path outside the
  shard folder only when it is in the node's sidecar inventory, and a finished
  download invalidates the receiver's catalog.
- One serving network (spec `2026-11-29-single-network-workers-design.md`):
  `webui/lobby.rs::join_network` checks `Memberships::check_worker_join`
  (`already_a_worker`, `own_network_has_members`, `own_network_serving`) and
  stops the own runtime on `unload_own`; `webui/jobs_apply.rs` refuses an own
  apply with `serving_elsewhere`, and `inference/runtime.rs::apply_locked`
  refuses the own runtime's load whatever path asks; `deploy::lifecycle`
  fails a deploy whose `launch` result has a target not dispatched
  (`undispatched_targets`); `GatewayState::for_membership` builds a router
  for a membership without a runtime (visitor, validator);
  `metering_verify::does_not_fit` voids a
  re-execution that would not fit beside the serving slice.
- Visitor expiry: `webui/membership.rs::spawn_visitor_expiry` (principal,
  every 5 min) notes live visitors (`NetworkChat::note_visitors_seen`,
  `AdmissionRecord.last_seen_at`) and marks expired those unseen for
  `membership::VISITOR_EXPIRY_SECS` (`expired_visitors`, `expire_visitor`:
  the row's status becomes `expired`, as a ban's becomes `banned`). The
  visitor hears it on its feed (`removed`) and records
  `Memberships::note_ended` (`end_removed_membership`); with no admin of the
  network in sight `spawn_removal_check` asks the principal over the lobby
  once a minute (`claim_from_principal`: `ClaimKey`, whose answer carries
  `removed`, or the grant a still-admitted member adopts with
  `adopt_claimed_grant` - roster, card, settings and a rotated key), the
  only path an expiry reaches a visitor that was away; the membership feed
  runs the same claim when the principal refuses it. `memberships_ui.rs::dismiss_ended`
  clears the notice. See `http-api.md`, "Visitor expiry".
- `attestation/` - visitor verification (spec
  `2026-12-28-visitor-verification-design.md`): `mod.rs` keeps which
  networks stamp (`stamps_on`, refreshed with the metering context from
  `MeteringSettings.visitor_attestations`) and prunes hourly; `stamp.rs` the
  signed stamp (`<slug>-answer-stamp/v1`), the material and its
  `answer_material` table, the `STAMP` task-local `delegation::delegate_route`
  scopes for a visitor and `MeterCollect` reads; `routes.rs`
  `POST /v1/gateway/attestation` (the material, only to the visitor the
  stamp names); `visitor.rs` the stamps a visitor keeps (`answer_stamps`,
  from `delegation::tap_payment`); `check.rs` the token test (the engine's
  sampler chain mirrored, a logit margin and a likelihood z bound from
  `CALIBRATED`, `cannot` without an entry); `rerun.rs` the teacher-forced
  re-run through `metering_verify::run_range` (its `LogitsSink` hands the
  last range's logits through `start`/`logits`, the output detokenized and
  the reasoning budget rebuilt) and the `#[ignore]` calibration tests;
  `visitor_job.rs` the visitor's side: the asker (exponential gaps, uniform
  pick, decoys, an hour of retries), the checker (idle only, model by
  identity, binding, re-run, `verify` shared with the principal), the
  status, the routes `/api/ui/memberships/{id}/verification` and
  `/verification-work`, and the delivery of failed checks' reports to the
  principal (`report_failures`); `reports.rs` the principal's side:
  `POST /v1/gateway/answer-report` (`accept`: an admin's stamp for the
  caller, of this network), the `answer_reports` table, the bell kind
  `answer_reported`, and `GET /api/ui/answer-reports` with
  `POST /api/ui/answer-reports/:rid/rerun` (no dispute, no refund). The
  entry node keeps the machines that ran each stamped answer
  (`answer_material.route`).
  `memberships_ui.rs` takes `verify_answers`/`asks_per_day` on the `PUT` and
  `lobby.rs` the opt-in of a visitor's admission request (kept here, never
  sent). Contract: `payments.md`, "Answer stamps", "Checking answers" and
  "Reporting a failed check".
- A visitor's models are its own (visitor verification spec, 7):
  `gateway/state.rs` answers `403 visitor_private` to another node on the
  `webui::VISITOR_PRIVATE` routes (catalog, model metadata, downloads, jobs,
  paths), and `webui/cluster.rs::cluster_models` asks no visitor.
- Visitors apart: `webui/cluster.rs::cluster` partitions them out of `peers`
  into `visitors` (by `Network::peer_is_visitor`: the admission list on an
  admin, an admin's answer on a member, else the announce);
  `webui/membership.rs::connection_status` counts them in `visitors`, not
  `peers`; `admin.rs` `/admin/nodes` reports that role as `profile`.
- `webui/lobby.rs::network_info_from_cluster` (what a network publishes to
  the directory: models, machines, VRAM) leaves visitors out
  (`is_visitor_peer`): they are not part of the cluster.
- LAN listing and pairing (specs `2026-12-20-lan-discovery-design.md` and
  `2026-12-20-network-settings-remodel-design.md`): the principal's pairing
  window of a private network is `webui/network.rs::save_lan_window`
  (`POST /api/ui/network/lan-window`); `webui/lan_discovery.rs` serves
  `GET /api/ui/lan-discovery` (what this machine does per network, and
  `lan_address`: whether the endpoint has an address on the LAN),
  `GET /api/ui/lan-networks` (`lan_networks`: the networks heard on the LAN
  listing, each read keeping the browse on for a minute, `member` read from
  the own and the registry's network authorities) and `spawn_lan_address_keeper`
  (started with the gateway companions), which saves each network's admins'
  LAN addresses every minute and offers them to the endpoint at startup
  (`registry::dial_hint`). `webui/lobby.rs` listens for a network when its
  lobby is opened or admission asked (`lan_discovery::note_join`) and serves
  `POST /api/ui/network-chat/lobby/lan-address`, a dial hint for the lobby
  client (`network_lobby::LobbyClient::set_lan_hint`); the lobby client
  tries a LAN-heard principal before pkarr (`dial_address`).
- `network_journal.rs` - one timeline per network (`network_journal` in
  `pom.db`, schema created by `db.rs`): `note`/`note_in` write through a
  `GatewayState`'s database, `record` through the one `install`ed at startup;
  a repeat of the newest entry within 6 h is folded into it. Read by
  `GET /api/ui/memberships/journal/:id` (`list`). `webui/network_watch.rs`
  (`spawn_network_watch`) looks at the own network and every membership every
  30 s and writes the changes (`view_changes`), and every 5 min, while the
  membership feed of that network is down, asks a member's admins what it may see (`network_view::refresh_access`, which
  with the Dashboard's reads writes `access.deployments`). Saved network
  settings write their changes (`webui::network::settings_changes`).
  `GET /api/ui/memberships/notices` (`notices`) is the bell's share of it
  (`NOTICE_KINDS`). Kinds and contract: `http-api.md`, "Network timeline".
- `webui/membership_feed.rs` - the membership feed: a member's long-lived
  `POST /api/internal/membership/feed` to an admin, which pushes the roster
  and card (`admins`, `card` frames), the member's own standing (`you`), the
  members it asked about that were dropped (`member_dropped`), relay passes, the principal's
  settings, the deployment view, the models it may call (`models`, built
  by the admin, `offered_models_of` on the member), the member directory (`directory`
  frames, need to know, diffed per subscriber) and the admin's own pkarr
  relays (`pkarr_relays`, `backend/pkarr_relays.rs`) as NDJSON lines when they
  change (`feed_changed`, called from the hooks that change them; a frame
  that changes the member's view moves `NodeInfo.view_revision`); the
  member hands its own announce back at `POST /api/internal/membership/entry`
  (`internal_entry`, `send_entries`). The member
  side (`spawn_membership_feeds`, one per network) applies the frames, and
  `safety_net_due` holds the exchanges to one run per 10 min while the feed
  is live. A removed member gets `removed` with the reason and the stream
  ends; a promoted one gets the roster and the end of the stream, never
  `removed`, and an admin that stops being one ends the feeds it serves.
  The member leaves a secondary's feed for the principal once it is in
  sight (only the principal hands over settings), retries a refused admin
  after `DENIED_WAIT`, and on the principal's 403 claims its standing over
  the lobby (`membership::claim_from_principal`). Contract: `http-api.md`,
  "Membership feed".
- `webui/memberships_ui.rs` - the local operator's memberships routes
  (plan task 6.1): list with link state and credit, `PUT` quotas and
  delegation (applied to running contexts), `DELETE` to leave, and
  `GET /api/ui/memberships/{id}/network` (`joined_network_view`): what a
  joined network's principal published and what its rules give this role,
  from the settings stored off the feed, no key. Both report the role held
  there (`held_role`: the context's profile, admin once that network's
  roster names this machine).
- `webui/membership.rs` - membership at run time (network key identity
  spec, 4.5). Every admin holds the admission list in the shared database
  (`webui/network_sync.rs`) and decides on it itself (`apply_decision`,
  which refuses to remove an admin; forgetting an approved member bans it:
  the row stays `banned`, so the lobby refuses it until an admin approves it
  again). `install_member_oracles` (called by `network_sync::ensure_shared`)
  gives the network context how it judges a caller: on an admin the list
  (`Network::set_member_source`), elsewhere a question to an admin
  (`Network::set_member_asker` -> `ask_admins`, the admin whose feed this
  node holds first). `internal_member_status` (`POST
  /api/internal/network/member-status`, `MEMBER_STATUS_PATH`) answers it for
  a caller that is a member, from `Network::member_status_here`, and
  remembers the asker (`take_askers`) so `network_sync::settle_changes` can
  tell it on its feed when that member is dropped. `end_removed_membership`
  ends a remote membership an admin removed and keeps the notice.
  `internal_relays` answers on any admin with the relay passes it signs for
  the member that called (`relay_passes`: each visitor's anonymous relay the
  admin sees, with a fresh relay pass, only for a URL on a public host among
  that visitor's own addresses, `relay_url_is_peers`; nothing for a peer whose
  announce said direct-only - it dials no relay, `peer_direct_only`); `spawn_membership_keeper`
  stores them in `Network::set_anonymous_relays`, an admin signing its own
  every tick, a member asking `/api/internal/membership/relays` - it looks
  again every 2 s while no admin is in sight, and backs off from 2 s to the
  30 s tick after a refused request; it keeps the last refusal for the
  interface. `GET /api/ui/connection` (`connection_status`, `LocalOnly`)
  reports this node's `ConnectionPhase` - `standalone` (an admin, or off the
  network), `discovering` (no admin heard yet), `authenticating` (an admin in
  sight, no standing from it yet), `connected` (an admin told this node it is
  a member, `Network::own_status`) - with `since` (unix seconds, when the
  phase started), `last_error`, `peers` (other live peers in sight) and
  `admin_in_sight`. `NetworkChat::admitted_role` reads the list: an approved
  row only. The roster vouches, the signed revocations and their keepers
  were deleted with the network key identity (2026-12-20).
- `webui/gpu_metrics.rs` - the GPU energy and temperature feed of the logs
  plugin's Metrics screen: `spawn_gpu_metrics_sampler` (started with the
  gateway companions) runs once a minute and, only on a node that may see the
  network's peers and runs the logs plugin, reads every member's
  `/api/ui/node` (its own through `node_info`), keeps each GPU's power,
  temperature, utilization and VRAM plus the served model, and ingests one
  `{"type": "gpu_samples", "at", "machines"}` event into that plugin. A card
  two nodes of one machine report is counted once (hostname + index). Nothing
  is stored here; the plugin keeps the hour and writes it.
- `webui/kv_cache.rs` - this machine's KV cache for the dashboard:
  `kv_cache_disk` measures the snapshot directory (`NodeInfo.kv_cache`) and
  `POST /api/ui/kv-cache/clear` (PrincipalOnly, also empties the `strata-sessions/` subfolder, forwarded by `node_id` like
  `/api/ui/leave`) deletes its `.bin`/`.json` files, resets
  `GatewayState.prefix_disk` and clears the inference server's host-memory
  cache. See `http-api.md`.
- `transfer.rs` (1542) - **deprecated**: `routes()` adds `Deprecation: true` to every answer;
  served one more release for older admins, then removed (deploys no longer copy:
  `deploy::planning::copies_refusal`). Slice push/pull over HTTP `Range` with resume and MD5;
  offers carry only a `stat`, the digest is computed by the receiver. Pushes
  accept only a catalog basename in `filename` (models, sidecars, image
  files), resolve it server-side and require `.gguf`, `.safetensors` or no
  extension (`ensure_transferable`). A whole file received lands in a
  whole-model folder (`receive_dir`: the accept body's `dest_dir` or the
  first); only slice parts still go under `shard_dir`. Manifest v1 are merged by `pom_id` on the receiving peer,
  preserving the local `parts` and `tp_parts`. **The verdict goes back to whoever
  offered** (`receive_answer`), and every outcome passes through
  `TransferState::finish`, which stamps `finished_at`. A job carries the slice's label
  (`SliceLabel`: model + range), read from the `.pom` - a hash is not a name.
  When no direct address connects, `run_download` falls back to
  `download_over_tunnel`: closed 4 MiB pieces through the p2p tunnel, only
  over a connection that may carry a file - **never across a public relay**
  (`Network::transfer_links`, and the 421 the serving node answers). `download`
  serves a closed range as one piece of the same job.
- `decisions.rs` - typed decisions, `POST /v1/systemone` and `/v1/decisions`
  (Jev API shape). Each question is one blocking generation with
  `max_tokens=1`, thinking off and a `prefill::DecisionProbe`: the last peer
  returns the probability of each single-token label (`A`.. for choice,
  `0`.. for score, `Yes`/`No` for noul) and this file turns them into typed
  answers and confidences. The prompt is ordered fixed system turn ->
  question head (instructions + answer format) -> compact state -> options;
  the text up to the state is the prefix-cache key and the head's retain
  boundary (`retain_prefix_bytes`), so repeated questions over new states
  reuse the question's KV. See `docs/subsystems/inference.md` 3.9.
- `turn.rs` - `POST /v1/turn`, one micro-turn of a full-duplex voice call
  (host SDK 16 `llm.turn`). It resolves the model (named, else the active
  one) and its plan: a plugin engine that declares a `turn` route gets the
  call through `plugin_engine_route::engine_route` with `model` filled in;
  the llama.cpp pipeline is answered here with a blocking generation, thinking
  off, a `DecisionProbe` prefix probe (`p_listen`) and, below
  `listen_threshold`, one more generation with the prefix banned
  (`inference.md` 3.9.1); any other engine is `409 turn_unsupported`. Listed
  in `delegation::DECISION_ROUTES`.
  `gateway::resolve_plan_for_model_from_head` (here, in the engine routes and
  `/admin/slots`) reads a `name@d-xxxxxxxx` selector as that deployment;
  matched whole it found no peer and the route answered `model_not_served`.
- `openai.rs` - OpenAI-compatible `/v1/*` on top of the generation path;
  `/v1/models` marks local plugin-engine models with `x_pom.engine` or
  `x_pom.engines` for the host SDK's engine picker; it also registers
  `POST /v1/engines/:code/*path` (`plugin_engine_route.rs`, a plugin engine's own routes);
  `max_tokens` of the request is `min(requested, n_ctx remaining)`, with
  a request that names no ceiling (`max_tokens`/`max_completion_tokens`
  absent, also in `/v1/messages`) asks `UNBOUNDED_MAX_TOKENS`, which
  `output_token_limit` turns into the context left, as OpenAI does;
  `DEFAULT_MAX_TOKENS=512` stays only for `/api/generate` and for an
  unknown context. The
  deployment's `max_new_tokens` does **not** enter that arithmetic: it is the ceiling of one
  **leg** of the continuation loop (see `gateway/` below). The reduction is
  recorded and returned in `x_pom.output_limits`
  (`requested`/`effective`/`deployment`/`context_available`/`leg`),
  and `x_pom.continuation_legs` says how many legs the answer stitched together.
  Streaming and blocking use the same finish-reason order, and it has no
  exception: an exhausted **total** budget is `length`/`max_tokens` even with a tool call read,
  because reaching the ceiling is a terminal stop; an exhausted leg never is. When the cut falls
  **inside** a call, it comes back structured and incomplete (`x_pom.truncated_tool_call: true`),
  which is what the two providers return - never raw markup, never a discard. The audit line of
  that result is `incomplete`,
  while a transport failure stays `partial`, keeps the salvaged text and ends the
  stream in an error event carrying `GenSummary.error` (also `x_pom.error` and
  the audit's `error`). `/v1/models` exposes
  `context_length` and the `top_provider.max_completion_tokens` compatible with
  OpenRouter, which is the **request's** capacity derived from the `n_ctx`, not the
  size of one leg. The available context shrinks the budget when the prompt already occupies
  part of the window. `GenEvent::Reasoning` is never fed to the visible-content
  scanner: OpenAI chat emits it as `reasoning_content` (streaming and blocking),
  which Pi renders as a thinking block; completion-token accounting still uses
  the engine's total generated-token count.
  `messages.rs` accepts `output_config.task_budget` (advisory, it never cuts) and
  injects the countdown marker into the prompt; see `http-api.md`.
  **A call's arguments come out in fragments** (`CallArgsStreamer`),
  as the model generates them: `eager_input_streaming` per tool in
  `/v1/messages`, always in `/v1/chat/completions` because OpenAI has no
  switch. Concatenating the fragments is always the string the non-streaming path would
  produce, and the transmitted prefix only grows - there is no un-sending an SSE fragment.
  The Chat may send an `inference_head` with a layer-0 `node_id`; the gateway
  validates the live candidate, pins that head in the planner and repeats it in
  `x_pom.source`/trace, without re-choosing by RTT or load. The Chat sends it only when the
  user picks a head in the Chat (`headChoice`); the screen's default is not sent. Without a
  pin and with more than one layer-0 head of the model (`generation.rs::auto_head`): a request
  whose session is already held by a live head goes back to that head, reusing its cache;
  otherwise the heads take turns round robin (`routing::fastest::rotate_head`, per-model turn in
  `pipeline::next_head_turn`), and a head with generations in flight is passed over for the next
  free one, or the least loaded when all are busy. A named conversation (the body's `session`,
  or the `auto-` name hashed from its first user turn) additionally pins its whole
  hop chain between turns (`gateway::SessionPin`, admin-hub routing 3.3): while
  the chain resolves against the live peers the next turns run on it unchanged,
  the pin's head is the plan's head, and a peer that dies, is quarantined or
  moved releases the pin for one fresh plan.
  `/v1/models` and `/v1/models/{id}` also publish `capabilities.vision` from
  the serving head's projector configuration; the harness uses it to mark
  image input only for deployed vision models. The capacity published in
  `/v1/models` and used by
  `request_output_limit_for_model` is the smallest `RuntimeCapacity` among the peers
  of the pipeline chosen for the model/deployment. An idle peer in that
  pipeline is woken by the `reload_model` event in parallel to the other idle
  peers before the first prefill; the barrier waits for `/health` for up to 15
  minutes and fails explicitly if the peer does not come back. A live peer of an alternative
  route does not block the request. The runtime only
  announces that value after the effective `/health`; apply, error and unload take
  the capacity away during a restart.
- `messages.rs` - Anthropic Messages API (`/v1/messages`), same output-limit
  and finish-reason rules, with `x_pom.output_limits` and
  `x_pom.continuation_legs` on blocking responses and the final streaming
  `message_delta`.
- `continuation_lab.rs` (`#[cfg(test)]`) - the bench of the continuation loop: two fake
  hops, the real `/v1` routes on a TCP socket and `reqwest` on the other
  side, including reading the SSE byte by byte. It proves the output comes back whole, that
  the stitching does not appear as an intermediate `finish_reason` nor as a second
  `[DONE]`, that the tool call arrives with complete JSON, and that the ceiling is absolute for a
  looping model. The fragmentation proof does not depend on a fixed fraction of the wall clock,
  because the scheduler and the socket's grouping are not part of the SSE contract.
- `tool_call.rs` (725) - tool-call text rendering + `TagScanner` output scan.
- `devupdate.rs` (647) - env-gated remote `git pull` + rebuild + self-restart.
- `webui/discovery.rs` - `GET /api/ui/discovery` (`ServingMember`, `AnyAdmin`
  node to node like `logs/read`, `?node_id=` forwarded by an admin only):
  `network/discovery_log.rs`'s status plus the pkarr key, NAT, peer routes,
  relay server and directory hosting. `logs_read` (`webui/catalog.rs`) serves
  the same module's events as `source=discovery`.
- `pkarr_relays.rs` - the pkarr relays a machine falls back on where the DHT
  does not answer it (network privacy spec, 4.2): the admins' (from the
  membership feed's `pkarr_relays` frames, each pinned to the admin that sent
  it), the known directory hosts' (`directory_hosts::known_pkarr_relays`)
  and the operator's `--pkarr-relays`, in that order; rebuilt every minute,
  what was learned saved as `pkarr_relays_learned` in `local_settings`, and
  handed to `PkarrNode::set_relays`. It also installs the relay clients:
  pinned by node id through `peer_http.for_peer`, the web PKI for an
  operator's relay. No relay is built in. It is also the relay a directory
  host serves (spec 4.3): `GET`/`PUT /api/public/pkarr/:key` (`relay_get`,
  `relay_put`), with the signed-packet checks (`check_put`), a cache
  (`CACHE_CAP`, `CACHE_TTL`) and a per-IP token bucket
  (`utils/rate_budget.rs`); closed off a host.
- `directory_hosts.rs` - public directory hosts (directory spec 2026-12-13,
  phase 3): the `directory_host` choice (`on` by default, hosting while an
  admin of a public network the internet reaches, or `off`; an earlier
  `auto` reads as `on`) and its `--directory-host` override,
  the Mainline DHT rendezvous, the known hosts, the digest sync, the push of
  a principal's record, and `/api/public/directory/{digest,hosts}` plus
  `/api/ui/network/directory-host`. `hosting` is whether the machine hosts
  at all, and `serves(Service)` gates each route that serves another network
  by the part it belongs to (`Config.directory_services`: the records routes
  in `gateway/http.rs` and the digest with `Records`, the host list with
  `Hosts`, the pkarr relay with `PkarrRelay`): a machine that does not host,
  or a part switched off, answers only its own record. `HostEntry.records`
  tells others whether a host takes records. `public_admin` is the gate of every
  public role (hosting `on`, relaying for everyone in `webui/catalog.rs`):
  an admin of a public network, own or remote, or a machine started with
  `--public-roles` (`RelayGate::public_roles`). `own_pkarr_relays` is what a
  host lists in its entry and an admin sends over the feed. What a
  stranger can do is bounded here: host entries keep public addresses only
  (`HostEntry::sanitized`, `is_dialable`), the record POST has a budget per
  source and per /24 or /48 (`admit_record_post`), one digest round takes at
  most `NEW_PUBLISHERS_PER_SYNC` unknown publishers, and the host proves
  publishers by their lobby (`probe_publisher`, `trust_of`, 8 a round;
  the proofs saved in `local_settings` `directory_publisher_proofs` and
  restored at the loop's start, `restore_proofs`/`save_proofs`) so a
  full cache keeps live networks over made-up keys
  (`public_directory::Standing`; `gateway::merge_into_directory_cache` and
  the POST pass `trust_of`, the POST probes before answering 507
  `directory_full`). Each live listing reports what it reached
  (`note_listing`: the directory relays asked and answered, beside the last
  host round's count) and `GET /api/ui/networks/directory-reach`
  (`directory_reach`) hands it to the Networks screen's warning. Contract: `p2p-network.md`, "Federated
  directory of public networks".
- `admin.rs` - the operator's control plane: nodes, blocking, keys and
  authority. `promote_node_to_admin` refuses an inference target before
  signing, signs an admin roster with the target (`add_admin`), delivers the
  authority to the target and signs a roster without it when the target
  answers without becoming an admin; silence leaves the roster standing
  (202, `pending`). `demote_secondary` first signs every shared row the
  admin wrote as the principal's own (`SharedStore::adopt_rows_of`: a
  demoted admin's rows no longer verify, its bans included), then a roster
  without the admin.
  There is no principal transfer and no resignation. `adopt_trust_chain` is
  how any member takes a newer roster or card (`NetworkAuthority::reconcile`)
  and sets its profile from it (an inference node never rises).
  `spawn_trust_fanout` sends the roster and card to every member after a
  promotion or demotion over `POST /api/internal/network/admins`
  (`ADMINS_PATH`, `internal_admins`: any member reads them, only an admin
  hands one over); `fetch_roster_from` asks a caller for its roster when it
  is not an admin here and its envelope carries a newer `roster_seq`
  (`network_authority::roster_behind`, from
  `auth::validate_signed_control_metadata`); the envelope itself proves only
  who signed (a member signs its feed, entries and questions too) and the
  issuer must be a peer in sight, and each route judges the role;
  `post_in_network` is `post_internal_json` in the network a state serves.
  `publish_chain_version` announces `<roster seq>.<card seq>` as a hint and
  writes the principal's roster and card rows into the shared database;
  there is no chain keeper: members keep in step through the membership
  feed, admins through the shared database. The roster names admins only: a
  worker's or visitor's role is decided by the admission list every admin
  holds (`webui/network_sync.rs`) and otherwise by an admin's answer
  (`Network::known_role`, `peer_role_is_attested`); a non-admin caller of a
  `ServingMember` route needs one of them (`caller_may_ask`). `chain_status` feeds
  `NodeInfo.cluster_version` (`{roster_seq, card_seq}`).
- Image models live outside this folder, in `crates/node/src/`:
  `components.rs` (a node serves components, `POST /api/ui/components/apply|release`;
  the live view `GET /api/ui/image-deployments`; undeploy; replica routing of
  component calls and the internal `POST /api/internal/plugins/:code/component/...`
  forward), `image_records.rs` (the versioned record: stages in flow order with
  replicas), `image_plan.rs` (`POST /api/ui/image-deploy/plan`, the deploy job,
  `/image-deploy/:deploy_id/{add,remove,redeploy}`) and `chat_image.rs` (the
  Chat's workflows, `POST /api/ui/chat/image`, `GET /api/ui/chat/image/:hash`,
  the internal workflow run, outputs of any kind stored by magic bytes) and
  `chat_tools.rs` (the same functions through `/v1`: `GET /v1/pom/tools`,
  `POST /v1/pom/tools/call`, `GET /v1/pom/media/:file`,
  `POST /v1/images/generations`); the `host_api` routes are in `plugin_host_api.rs`.
  `gpu_identity.rs` and `gpu_arbiter.rs` arbitrate one physical GPU shared by
  an LLM and image components in the LLM's favour (`/api/internal/gpu/*`). `gpu_arbiter.rs` also keeps the per-card lease
  registry a plugin fills through `POST /api/plugin-host/gpu/lease`
  (`set_lease`, `leased_cards`, 30 s TTL, `lease_action`).
  Contracts: `docs/subsystems/deployment.md` 1.7 and `http-api.md` "Chat images".
- Audio models (speech to text, the Whisper plugin) live in
  `crates/node/src/audio.rs`: the whisper catalog, a node's assignments
  (`/api/ui/audio/apply|release`), the deployments
  (`/api/ui/audio-deploy`, `-deployments`, `-undeploy`, `-machines`), replica
  routing (OpenAI's model names take any ready model, `ANY_AUDIO_MODEL`),
  `/v1/audio/transcriptions|translations|models` and the Chat's
  `/api/ui/chat/transcribe`. Contract: `docs/subsystems/audio.md`.
- Voices (text to speech, the TTS plugin) live in `crates/node/src/speech.rs`:
  the `speech` services' voices, replica routing, `/v1/audio/speech|voices`
  (`wav` or `pcm` samples, a compressed format answered as WAV),
  the panel's `/api/ui/chat/speak|voices` and the signed
  `/api/internal/plugins/tts/speech/speak`. Contract: `docs/subsystems/speech.md`.
- `user_session.rs` - people on the node: the session principal
  (`Operator` / `User`), the providers plugins offer (`auth_providers`,
  `/api/access.auth_providers`), the public `/auth/<code>/*` forwarder
  (`auth_http`), the operator path and its throttle (`before_gate`), the user
  surface allowlist, redaction and session chat tokens (`after_gate`, called
  by `gateway::require_admin_for_surface`; its live chat token carries exact
  engine-route scopes from installed manifests), `DEMO_MODE` (with the demo's
  network Chat post, `demo_network_chat_post`, the deploy survey a worker lets
  through, `demo_previews_deploy`, and `unalias_node` for the Chat's head
  choice, called by `openai.rs`), a person's quota
  (`user_quota`) and workspace folder (`user_workspace`). `demo_slots.rs` is the
  demo seats and queue (`DEMO_MAX_SESSIONS`, `DEMO_SESSION_TIME`) and the guest
  cool-down of `DEMO_NO_AUTH` (`note_expired`, `cooldown_left`), consulted by
  `after_gate`. A demonstration with a worker membership serves that network:
  its principal authorizes it (`demo_authorization`,
  `webui::network::spawn_demo_membership_authorizer`) and a person's browser
  calls go to its router (`gateway::http::demo_visitor_network_when`), marked
  `gateway::http::DemoVisitorSurface`: the profile gate and the `profile` that
  `/api/ui/node` and `/api/ui/cluster` report follow this node's own profile,
  so the screens stay the demonstration's (writes still stop at
  `user_may_call`); see
  `security-model.md`. `user_keys.rs` serves a person's own `/api/ui/my-keys`. See
  `security-model.md`.
- `provider_settings.rs` - the Providers settings (`/api/ui/providers`,
  `/api/ui/providers/:code`, `/api/ui/providers-fallback`, all `LocalOnly`):
  `routes` for the operator (the node's keys, owner `""`, `ConnectionAuth`),
  `handle_user` for a signed-in business pack user (their own, reached through
  `user_session`, never in demo mode). A key is checked against the
  provider's `/models` before it is saved; no answer carries a key, only
  `last4`. The keys themselves live in `crate::providers`.
- `mcp_server_settings.rs` - Settings -> MCP servers (`/api/ui/mcp-servers`,
  `/:id`, `/:id/refresh`, all `LocalOnly` + `ConnectionAuth`): the remote MCP
  servers of `crate::mcp_servers`, saved only after they answer, header
  values never returned. Contract: `docs/subsystems/mcp-servers.md`.
- `node_names.rs` - the last name each machine announced, kept after it
  leaves: `spawn_node_names` (a gateway companion) reads the own network's
  and every membership's live peers into the book every 30 s and saves it in
  `local_settings` `node_names` (capped, oldest out); `name_of` fills a gap
  in an answer (`admin.rs` blocked nodes), `GET /api/ui/node-names` serves
  it to the panel. A name is only what the machine said about itself.
- `trace.rs` - the event trace (`event_trace` in `pom.db`, schema in
  `SCHEMA`, created by `db.rs`): `record` queues an entry for one writer
  thread (`install`, started with the gateway companions) and never waits;
  `GET/POST /api/ui/trace` (`LocalOnly`) read it and take the browser's
  entries (the Chat, the Jarvis). The node records plugin events
  (`plugin_host_api.rs`, with the MCP sessions `McpSessions::publish` reached),
  plugin messages and every plugin tool call (`plugin_tools::call_plugins`).
  Contract: `http-api.md`, "Event trace".
- `quota.rs` - token budgets before the pipeline: `admit` asks the local logs
  plugin, then each live admin (`peer.quota.check` over the signed peer call),
  and the inference handlers answer its `Denial` with 429 + `Retry-After` and
  `record_rejected`. Fail-open with a per-node memory of refusals; the plugin's
  `cache_ms` sets how long a verdict is reused. Also the node's own Budget
  routes (`/api/ui/quota`, `/reset`, `/request`). Contract:
  `docs/subsystems/http-api.md`, "Token budgets, checked before the pipeline".
- `metering.rs` - GPU work metering, node side: the metering context the
  inference server reads (`context_for(network)`: a session opened for a
  remote membership signs its receipt with that network's context - its
  settings, its `net` - rebuilt from the registry's contexts by
  `refresh_remote`; the inference server's `MeterTable` asks by the session's
  network, `session_networks::network_of`) (refreshed from `NetworkSettings.metering` every 5 s
  by `spawn_refresher`, absent while metering is off), the TOPLOC proof buffer
  of a session, the stores `metering_proofs` / `metering_tokens` /
  `metering_outbox` (schema in `SCHEMA`, created by `db.rs`), the gateway's
  bundle (`mint_ticket`, `finish_bundle`, the consumer through the task-local
  `CONSUMER` set by `spawn_logged_generation_with_stops`), the outbox delivery
  and the ledger's node operations (`node_op`). The gateway's collector is
  `gateway::generation::MeterCollect`. Spec
  `docs/superpowers/specs/2026-11-08-gpu-work-metering-design.md`.
- `delegation.rs` - the member gateway and the payment gate for visitors
  (and, on a node with remote memberships, `delegate_to_membership`: a model
  `pick_network` places in a membership goes to that network's admin entry
  nodes with its key and network header, whatever this node's own role;
  the decision routes `/v1/systemone` and `/v1/decisions` take that
  remote path too - a plugin's loopback decision on a node whose own network
  serves nothing otherwise fell back to the empty own pipeline and answered
  502 - but never the own network's delegation, and the entry node accepts
  them on `/v1/gateway/delegate`)
  (`POST /v1/gateway/delegate`, `member_layer`): every member that is not an
  admin delegates - the one shape the product has, since decision 5 of
  2026-11-15 deleted the access-mode knobs: a visitor (phase A) and a worker
  (phase B) alike; the `worker_delegation` escape hatch was removed by the
  need-to-know workers line
  - and the entry is always an admin the chain proves
  (`entry_nodes`, phase A of
  `docs/superpowers/specs/2026-11-14-admin-hub-routing-design.md`); with no
  admin entry node in sight the caller gets `503 no_entry_node`, there is no
  self-planning fallback. The entry
  node accepts a signed call from a visitor named by the roster or an attested
  worker (`peer_role_is_attested`), refuses an admin caller with `409
  plan_locally`, refuses a caller that may not consume with `403
  inference_needs_visitor` (`gateway::peer_may_consume`: a visitor, a worker
  while `NetworkSettings.workers_consume` is on, any member of an open network), holds the
  request's worst case - charging whoever consumes -
  refuses in the route's vocabulary (`speak`), and settles at the summary with
  the metering bundle (`GenSummary.metering_bundle`,
  also held back on the plugin engine path until the stages' receipts are in);
  the caller relays the answer and records `x_pom.payment`
  (`tap_payment`). See `docs/subsystems/payments.md`.
- `network_view.rs` - what a member sees of a network's deployments (need-to-know
  workers spec 12.2): an admin answers `POST /api/internal/network-deployments`
  by `NetworkSettings.privacy` / `deployments_visible_to` (a worker or visitor the
  list is open to also gets each part's node name and layers, `shows_topology`), and the operator's
  `GET /api/ui/network-deployments?network=` asks the own network's or a
  membership's admins. On a node that is not an admin `webui/cluster.rs` lists
  only itself, and `GatewayState::displayed_model` (the cluster's
  `active_model`, the Chat capabilities' default) names only the model it
  serves, never one it hears an admin announce. See `http-api.md`.
- `remote_management.rs` - admin delegation, admin side: `forward_layer`
  re-sends a `/api/ui/plugins*` or `/api/ui/plugin-catalog*` call that names
  another machine (`?node_id=`) to it, signed by this node
  (`GatewayState::control_call`), after this node's gate let its operator
  through; never a plugin's own interface (`forwards`) and never a call another
  node signed. The worker decides in `webui::node_to_node_scope`
  (`RemoteManagement`): delegated (`Config.admin_delegated`), its plugin surface
  is `AnyAdmin` from another node; not delegated, a remote download is
  `LocalOnly`. `webui/catalog.rs::save_admin_delegation`
  (`POST /api/ui/network/admin-delegation`) is the worker's switch. See
  `docs/subsystems/security-model.md` (Admin delegation).
- `metering_verify.rs` - re-execution for the ledger (`node.reexecute`, an
  asynchronous job): cuts and loads each range of the local whole model, runs
  the head's sequence teacher-forced with each boundary's codec, and checks the
  audited hop's TOPLOC chunks: the residual a range hands on, or for the last
  range (and a calibration's shortened last range, `output_head`) its
  post-norm rows through the engine's embeddings output, in chunks of
  `TAIL_CHUNK` positions. In `readings` mode (a validator's answer) the
  request names chunk positions and no proof, and the job returns this node's
  reading of each chunk (`read_chunks`); `metering.rs` lets only a validator or
  an admin answer it, and adds `node.validators` and `node.holds`. A
  validator (`Config.validator`) refuses the `visitor_refuses` routes
  (`gateway/state.rs`) and is left out of the deploy survey and targets
  (`peer_is_validator`).
- `reqlog.rs` - the audit adapter and the migration fallback. With the plugin
  active, the host writes in `enterprise.db`; independently of that destination, the
  POM's `AuditLog` replicates `begin` and `complete` to the effective admins over the p2p endpoint.
  The receiver orders the events in a bounded queue and hands them to its own active
  host; if it does not accept them, it persists them in the legacy `pom.db`. Received events are
  never retransmitted. `AuditDb` creates the schema and the FTS5 index only in the test
  adapter, opens requests in `in_progress`, completes the same row,
  marks old records as `incomplete` and serves authenticated paginated queries plus statistics on
  the server. The queries accept `node_id`, an API key's identity, a user label, a model, a prompt
  and an input range; the user is the API key's human label because the audit does not
  store a separate account. An enqueueing or write failure always records
  the operation and the request id. Requests and conversations stay in `pom.db`; the
  Enterprise audit stays in the isolated `enterprise.db`, while the legacy
  adapter remains as a fallback. The permissions of the databases and of the WAL/SHM sidecars
  are applied at startup. Empty user and model filters are ignored
  before the SQL query, preserving the broad search when the field was not filled in. The routes
  `/api/ui/requests` and `/api/ui/requests/stats` are Enterprise and fail closed with
  `enterprise_required` without an entitlement. With an active entitlement, the handlers forward
  the listing and the statistics (filters, `kind` included) to the
  `pom-plugin-host` process; while that plugin runs, a query it does not answer
  is 503 `logs_plugin_unavailable`, never the stale legacy store.
- **Every call to a peer leaves through `GatewayState.peer_http`** (`PeerClients`), which
  pins the destination's certificate by node_id. There is no longer a shared client without
  pinning in the state: with TLS on it verified no one,
  and a caller that took it out of habit failed silently. Loopback and Ollama use
  `peer_http.plain()`. A control call to another node uses
  `GatewayState::control_get`/`control_post_json`/`control_post_empty`: it signs
  once, tries each announced address - in `gateway_bases` order, the host that already answered
  first - and falls back to the p2p tunnel
  (`peer_client::send_to_gateway_over`), which is the path to a peer behind symmetric
  NAT. A control call to this node itself goes only to
  `http://127.0.0.1:<gateway_port>` (`GatewayState::control_bases`), where a plain
  loopback call counts as a member (`auth::from_local_plain`): through its own LAN
  or public IP it failed on a Mac without the Local Network permission, and the
  deployment survey left the node off its own screen. `gateway_bases` is left
  alone because its first entry is handed to other machines. A signed command that changes state is sent to **one** delivered address: after a timeout on an established connection it is not repeated elsewhere, because the same envelope would be refused as a replay (409) while the peer still runs the first copy. Calls that stop a server (`/api/ui/unload`, `/api/ui/stop-inference`, `/api/ui/leave`) use `webui::PEER_STOP_TIMEOUT` (60 s), not `PEER_TIMEOUT`. `control_get_via_tunnel` is the last resort of whoever already
  traversed the addresses with the `RouteTable`'s failure memory (the read of
  `/api/ui/cluster`). `admin.rs` calls to the principal (`post_internal_json`)
  use the same `send_to_gateway_over`: direct addresses and, last, the
  tunnel. Only weight transfer stays outside
  the tunnel.
- `gateway/http.rs` builds the router with `build_app(state)`; the own router
  carries `membership_dispatch`, which sends a call naming a remote membership
  (or coming from a caller only it knows) to a router built over
  `GatewayState::for_membership` - that network's runtime, context, config,
  network authority and Chat - so a membership's deploys run with its own role
  checks on its own runtime (plan 5.0). A browser call it routes that carries
  this node's own connection key and the operator's panel session
  (`auth::own_panel_operator`) loses the key and gets `auth::ScopedOperator`,
  which `ConnectionAuth` takes: how a secondary admin of a joined network
  deploys there from its own panel (`http-api.md`).
- `serve.rs` - the accept loop: it spies on the first byte, keeps the `PeerAddr` in the
  request (`request_origin`: a request from the loopback carrying the p2p tunnel's mark becomes
  `TUNNELED_ORIGIN`, non-loopback, and that mark header leaves every request - see
  `p2p-network.md`) and serves TLS or cleartext on the same TCP port, with connection upgrades
  enabled (the plugin proxy's WebSocket,
  `crate::plugin_proxy`). The HTTP/3 endpoint
  receives a separate QUIC configuration and comes up on the dedicated announced UDP port,
  even when the TCP is in plain HTTP; `TlsServer` covers only the TCP configurations and the strict
  mode. Each TLS connection's handshake duration goes into its requests' extensions as
  `TlsHandshake`, which only the connection's first request takes (`take_ms`); every
  later request on it reads zero. The TLS configuration is picked per connection
  from the ClientHello (`LazyConfigAcceptor`, `tls::wants_peer`): a peer is asked for its node
  certificate, a browser for nothing. A plain connection from outside is redirected to https, or, with
  `--no-tls` / `POM_NO_TLS=1` on the gateway (or the development-only
  `POM_INSECURE_ADMIN_UI=1`), served as HTTP for browser/client routes. Peer-only
  paths and signed control headers are refused on that clear-text path;
  `TlsServer::peers_only` leaves the inference listener unchanged.
  `TransportPeer` is the caller's node as the transport
  proved it - the client certificate, or the tunnel's PeerId beside the mark - and goes into the
  request's extensions. See
  `docs/subsystems/p2p-network.md`, section 5.
- `models::OllamaClient::is_available` is only an optional probe of the
  `/health`: it returns the last value and schedules a background check of at most 500 ms
  every 15 s. It does not inherit the generation's 300 s, and a cold or absent Ollama never
  holds up the gateway's answer.
- `session.rs` - `POST /handshake` proves the connection key without sending
  it. The prober sends `{node_id, pubkey, challenge}` (32 random bytes, hex);
  the node answers `{node_id, proofs, signature}`: one HMAC-SHA256 per key it
  accepts (current, and the old one during a rotation's grace) over a fixed
  label, the challenge, its own id and the prober's, all signed with its node
  key. `answer_proves_key` is the prober's check: the signature against the
  peer's announced key, then the HMAC recomputed with its own key, in constant
  time. Refusals (403 `reason`): `blocked`, `no_key`, `identity_mismatch`,
  `invalid_challenge`. The node keeps no state per probe.

## Key functions and routes

### The network Chat

`GatewayState.network_chat` exposes the network Chat's p2p service. `webui`
serves `GET/POST /api/ui/network-chat` for the interface, the persistence and the actions
with an API key. `POST /api/ui/network/chat` writes on the real principal; when the
interface is on a secondary admin, the route forwards the authenticated mutation
to that principal. The policy route between nodes is
`GET /api/cluster/network-chat`, and the probe only treats the `authority_pubkey`
confirmed by the `NetworkAuthority` as the principal, not the announced profile.
The policy GETs (`/api/cluster/logs` and `/api/cluster/network-chat`) demand
`InternalNodeAuth`: a `connection_key` plus `x-pom-internal-node: 1`, from a
caller the transport proves is a member; they are not a human-token surface.
The backend does not retransmit through the HTTP UI: the action enters the `NetworkChat`'s bounded
queue and `discovery.rs` validates and forwards it over the endpoint. The snapshot does not
repeat file bytes on every polling; `GET /api/ui/network-chat/file/:message_id`
does the authenticated download of the persisted blob.

### What each file owns

The route-by-route contract (method, path, scope, body, refusal) is
`docs/subsystems/http-api.md`; the generation pipeline, the two output budgets and the KV
session rules are `docs/subsystems/inference.md` (9, 9.1); the deploy and undeploy
lifecycle is `docs/subsystems/deployment.md`; the transfer protocol is
`docs/subsystems/file-transfer.md`. What follows is only which file owns which piece, so a
change lands in the right place.

- `gateway/` - `GatewayState` (network, ollama, default_model, local_assignment, loads,
  http, runtime, gateway_port, auth, transfers, `reply_inbox`,
  `session_pins` - the pinned hop chains of named conversations, `SessionPin`
  in `state.rs`, persisted in `pom.db`'s `session_pins` and restored at
  startup; read and validated in the planning loop of `generate_stream_inner`); `FromRef<GatewayState> for
  AuthState`; `peers_visible_to_cluster` filters blocked nodes; `all_peers` appends the local
  node with `self_dial_host` (advertised > local IP > loopback). Admission probing, the
  pinned-route order (`bases_by_route_plan`), the quarantine, the longer first wait
  for a peer never admitted (`FIRST_ADMISSION_BUDGET`), the background warm-up
  (`spawn_admission_warmup`, started by `main::spawn_gateway_companions`) and the perf feed
  (`AdmissionHealth::note_perf` -> `fastest::PeerPerf`, read by `generation::plan_by_delivery_time`
  and `catalog::model_peer_perf`) are `docs/subsystems/inference.md`, "Pipeline admission
  probe"; a direct success is remembered with `RouteTable::mark_success`. The capability list a
  node advertises (`inference/frame-v1-batch` only when `network.batching_ready()`,
  `transport/link-v1`, `relay/v1-chain`, `relay/v2-direct`, `speculate/v1-lookup`,
  `speculate/v1-mtp-sliced` always, `speculate/v1-mtp` only when `mtp_ready`) is
  `docs/subsystems/p2p-network.md`. `prompt_budget_of` / `prompt_budget_error_of` and the
  chunked prefill are `docs/subsystems/inference.md` (9, "Adaptive chunk").
  `generate_stream_with_stops` builds a `crate::direct::DirectReply` from `reply_inbox` and
  `self_reply_urls(self_reply_hosts(), gateway_port)`; the log line `resposta=direta|anel|hub`
  says which of the three carried the answer. `GenSummary` (`source: "pipeline:hop_chain"`) is
  the terminal telemetry event: it carries `GenerationTimings` aggregated over the pipeline plus
  `legs`, which is what makes the leg stitching inspectable. `generation_finish_reason` tests
  the total budget before the EOS in each decoding branch; `audit_status_for_summary` records
  `length` as `incomplete` - a typed decision always stops at its single token, so it is `ok` -
  and reserves `partial` for a transport failure with saved text. `start_gateway_with_ready`
  binds the listener before signalling the Windows shell, registers `POST /v1/relay-result` and
  `POST /v1/remote-stream-result` (`crate::direct::RELAY_RESULT_PATH`, 1 MB body limit, no
  client API-key auth - the per-frame `Ticket` is the credential) beside `POST /v1/link`, and
  serves with `tcp_nodelay(true)` because Nagle delayed the small SSE writes. `#[cfg(test)] mod
  testkit` is the shared scaffold for route tests - a whole `GatewayState` with the peer table
  seeded by hand, loopback-only socket, nothing touches the LAN, and nothing touches the
  real configuration either (its own folder holds the `Config::saved_at` file and the
  runtime's `last-slice` annotation): `peer(node_id, hostname,
  gateway_port)`, `state_with(node_id, peers)`, `state_with_secondary_admin(node_id, peers)`,
  `body_of(response)`.
- `openai.rs` - `render_prompt` flattens the conversation into one user message and labels
  **every** turn including the first, so one turn's prompt is an exact prefix of the next one's
  - the property the prefix cache rests on; raw unlabelled text is what `/v1/completions` and
  `/api/generate` are for. `conversation_cache_key` is the canonical rendered prompt the head
  tokenizes, travelling as `GenerationInput::cache_key`; the Anthropic version
  `conversation_cache_key_with_budget` prefixes the task budget's identity so an entry without
  a budget or with a different marker is never reused. Both chat adapters also pass
  `GenerationInput::shared_prefix` (`SharedPrefix::offer`): where the system part ends in the
  prompt and the key, which the gateway reads alone and pins so a new conversation of the same
  client starts warm (`inference.md` §3.1.1). `usage.prompt_tokens_details.cached_tokens`
  reports the prompt tokens the pipeline did not reprocess, read from the trace - the executed
  number, not the cache's choice. `approx_tokens` is chars/4. `model_ids` comes only from live
  peer announcements (never the stale CLI default) and keeps an `idle` deployment selectable
  while its weights are unloaded; `resolve_model` accepts only a name a peer announces or an
  explicit `<model>@<deploy_id>` selector still pending gossip, refusing anything else with 404
  before generation starts; with remote memberships `pick_network` first decides which
  network serves the name (`model@network`, `x_pom.network`, a unique remote match;
  `remote_model_objects` and `pick_network` read a membership's models from what its
  admins push over the membership feed (`remote_offers`, the `models` frame: the admin
  builds the list, empty for a member that may not consume, so a member never reads a
  network's models from peers it may not know; while the feed is down the last offer
  stays, unreachable) and
  answers a typed `ModelRefusal` (`ambiguous_model` with `choices`, `unknown_network`,
  `not_transitive`: a remote target that reaches a handler came from another node, since a
  local client's is sent on by `delegation::member_layer`, decision 6). `chat_completions`/`completions` -> `blocking_response` or
  `sse_stream`; `chat_message_json` (flat content + `tool_calls` array), `apply_scan_events_openai`
  (tool_call deltas), `chunk_json` (+ the `x_pom` extension), `cors_headers` (allow `*`).
- `messages.rs` - Anthropic `POST /v1/messages` (+ OPTIONS) and `POST /v1/messages/count_tokens`,
  with its own `render_prompt` and `conversation_cache_key` for the same reason as `openai.rs`;
  `SystemPrompt::as_text` pins Claude Code's billing stamps (`pin_billing_stamp`: `cch=` and the
  4th part of `cc_version=` become `f`s), which change per request and per session at the first
  line of the prompt and would otherwise defeat every prefix reuse;
  `content_blocks` for tool_use/tool_result, `stop_reason` (end_turn / max_tokens / tool_use /
  stop_sequence), `usage.cache_read_input_tokens` carrying the honoured prefix reuse, and
  `blocking_response` / `stream_response` with Anthropic's SSE event names. `tool_choice` is
  parsed-and-ignored; `stop_sequences` is applied by the gateway matcher.
- `webui/` - `CATALOG_TTL=20s`, `CLUSTER_CACHE_TTL=2s`, `pub(crate) PEER_TIMEOUT=4s` (reused by
  deploy/), the job store (`Job`, `JOB_RETENTION=600s`, `jobs()`/`new_job`/`set_job`/
  `set_job_progress`) and the catalog cache (`CachedCatalog`, `warm_catalog` at startup,
  stale-while-revalidate, `metadata_complete`). The catalog publishes a quick inventory first and
  the GGUF headers later; a file the enrichment discards (a sidecar only the header reveals, like
  an MTP draft without the `mtp-` prefix) also leaves the current inventory (`drop_discarded`) -
  pending forever it restarted the enrichment in a loop, hundreds of times per second.
  `leave_network` takes an optional `LeaveRequest { node_id }`: absent, or this node's own id,
  detaches this node; a peer's id is **forwarded** to that peer's same route (`forward_leave`,
  same pattern as `dev/update` - the panel only talks to its own node, and only the owner of a
  process can detach it). The local leave stops the runtime and detaches without consulting model
  config, health or readiness, so a node can still use it after repeated load failures.
  `merge_parts`, `run_apply`/`run_slice`/`release_slice`, `apply_cluster_policy` and the reads
  `crate::reqlog::list_requests` / `stats_requests` live here too. The setup handlers for
  hardware, models and health are deliberately NOT registered here - they
  belong to the deprecated wizard's router in `main.rs` (`start_setup_mode`), which nothing starts
  any more.
- `deploy/` - `DeployKind` (`shards` | `whole` | `tensor_parallel`) chooses which inventory the
  `survey` reads (`shard_sets`, or whole models through `parse_whole`, which reads an unsliced
  GGUF as the range `0..total-1`); `DeployKind::unit` is the only thing that changes noun between
  the three kinds - from the plan on it is the same planner, the same `launch_targets` and the
  same `launch` (`a_whole_model_is_launched_as_one_plain_target` is the test that pins that).
  `TpLaunch {size, primary_node_id, worker_node_ids}` carries the operator's choice; the node
  derives `rank0_url` and its candidates from `Machine.inference_url` /
  `Machine.inference_candidates` (`tp_identity`). Two-layer validation before the deploy:
  `tp_group_checks` inside the plan, and `tp_shardability_check` (`POST /api/ui/tp/check` ->
  `splitter::validate_tensor_parallel`) refusing MoE/SSM/weight-tied on the screen. That route is
  **authenticated** (`ConnectionAuth`), so the call carries `bearer_auth(connection_key)`:
  `peer_http.for_peer` resolves only the TLS, the credential is per request - without it the
  primary answers 401 and no TP deployment passes, on any machine. `tp_check_verdict` reads the
  answer in a separate function so it is testable and so it repeats the peer's `error` instead of
  calling every answer without `ok` an old binary's. `tp_members` transfers each machine's
  endpoint id, UDP address candidates and tunnel capability to every rank so `broadcast_to` and the
  reduce can hand the destination's dial hints to the endpoint and try each reachable HTTPS address when the
  tunnel is not available; `register_tp_reduce` receives the group's size, and the node publishes
  it and the collectives snapshot in `node_timings.tp` without mixing TP bytes or waits with the
  pipeline telemetry. `RuntimeParams.fit_memory` stays on by default in shards and whole models so
  llama.cpp can fit the layers to free memory; `effective_params_for_kind` turns it off in tensor
  parallelism, which does not support the automatic fit in `split-mode tensor` - that is the only
  structural rule it applies. There is no engine choice in `RuntimeParams` (llama.cpp runs every
  model; an old record's `inference_mode` is ignored). The survey carries `is_moe` from the GGUF
  catalog (only expert metadata identifies MoE) and the plan exposes `inference_mode_supported` /
  `inference_mode_reason`, which refuse Tensor Parallelism of a MoE model.
  `overlapping_layers`, `split_position`, `resolve_group` (empty picks the only pipeline in the
  air; two pipelines is a 400 - never guess), `undeploy_endpoint` and `deployment_authority` are
  the deploy and undeploy surface; the rules they enforce are `docs/subsystems/deployment.md`.
- `transfer.rs` - `CHUNK=1MB`, `DISK_HEADROOM_MB=512`, `GGUF_MAGIC=b"GGUF"`. Path safety is
  directional: `safe_model_path` confines the *pull* direction to `models/` (`servable_path`
  canonicalizes and checks `starts_with`), while `local_send_path` lets the *operator's own* screen
  offer any readable GGUF through an opaque `grant` id (`TransferState::grants`) so a path never
  travels; `ensure_gguf` (magic + name, conjunction: `.gguf` or no extension, never an Ollama
  `sha256-` blob) gates every exit. `DEV_AUTO_ACCEPT_ENV` (`POM_DEV_AUTO_ACCEPT_TRANSFERS`, read
  once at startup by `dev_auto_accept`) is the receiver's own variable and is OFF unless the
  receiver sets it - a sender cannot ask for it. The protocol, the `.part`/`Range`/MD5 order and
  the two-sided outcome are `docs/subsystems/file-transfer.md`.
- `admin.rs` - `admin_routes()`: `GET /admin/nodes`, `POST /admin/nodes/:id/block` + `/unblock`,
  `DELETE /admin/nodes/:id`, `POST /admin/regenerate-key`, `GET+POST /admin/api-keys`,
  `DELETE /admin/api-keys/:key`, `POST /admin/api-keys/:key/plugin-tools {enabled}` (turns the
  `/mcp` permission on or off for an existing active key; 404 for an unknown or revoked one;
  `PomDb::set_api_key_plugin_tools`), `POST /admin/api-keys/:key/engine-scopes {scopes}` (the plugin
  engine routes a key opens, `*`, `<code>`, `<code>/<path>`; `PomDb::set_api_key_engine_scopes`, the
  `api_keys.engine_scopes` JSON column), `GET /admin/transfer-offers` (the same offers as
  `transfer.rs::list_offers`), `GET /admin/slots` (local `/health` view of KV snapshots plus
  `prefix_auto_cache` index stats when Phase 3 is on) and
  `POST /admin/slots/:name?action=save|restore|erase` (the deployment-wide KV snapshot via
  `gateway::{snapshot,restore,erase}` - `docs/subsystems/inference.md` 3.1.1). `list_nodes`
  appends blocked-but-disconnected nodes so the panel is not empty, and gives each remote peer a
  `route` (`Network::peer_route`): the path this node actually uses to reach it - direct HTTP,
  a direct endpoint path (maybe hole punched) or relayed - as opposed to `addr`, which is only what it
  advertises. **The wizard is deprecated and unreachable**: nothing starts its router, so none of
  the `/api/setup/*` handlers below is served; they are kept until the wizard is removed for good.
  Setup mode exposed `/api/setup/hardware`, `/api/setup/models`,
  `/api/setup/geo/{countries,cities,nearest}` and `/api/setup/health` on its loopback-only
  router; its anchoring and save handlers were deleted with the trust document (2026-12-20). `setup_pending` keeps that router active after leaving, and
  `setup_public_networks`, `setup-backups/<date>/`, `Config::first_run_guide` and `advance_guide`
  belong to the same dormant code.
- `webui/network.rs` - `GET /api/ui/network/info` delivers the `network` block the interface
  reads; `lobby_info` / `setup_lobby_info` the lobby's view; `lobby_requests` / `lobby_latency`
  what a candidate reports about itself. `fanout_network_settings`, `gateway::collect_public_networks`,
  `gateway::listed_public_networks`, `gateway::directory_public_networks`,
  `gateway::local_network_view`, `local_public_network`, `pinned_networks`,
  `remember_listed_publishers`, `pkarr_publisher`, `relay_directory`, `PomDb::custom_networks`,
  `known_networks_page`, `import_document` and `network_from_card` (an imported network is
  its signed card) are the network/listing side of `webui`. The joining
  rules are `docs/subsystems/web-ui.md` and `docs/subsystems/p2p-network.md`.
- `devupdate.rs` - `ENV_GATE=POM_DEV_UPDATE`, `ENV_FEATURES=POM_DEV_FEATURES`, the `Pending` job
  state and `gate_rejection`: the development-only update/feature gate, with `dev/update` forwarded
  to the owning node the same way `leave` is. The gate contract is `docs/subsystems/build-and-run.md`.
- `auth.rs` - `ConnectionAuth` accepts the private connection key or a signed internal-node token
  (`internal_node_token`); `AuthRejection` is the refusal type. API keys: `generate_api_key_secret`
  (`sk-pom-` prefix), `api_key_hash` / `api_key_identity` / `api_key_hint` / `key_hint` (the hint is
  non-secret and survives the hash), `migrate_api_key_secrets` for records written before the
  secret existed, `IssuedApiKey` as the one-time answer, `ApiKey.id` and `connection_key_accepted`
  for the key-vs-credential distinction. `decide_admission`, `issuer_is_principal` and
  `outbound_connection_key` are the authority side. The
  whole authorization model is `docs/subsystems/http-api.md`.
- `reqlog.rs` - `AuditLog::begin` records the exact prompt, request body, resolved model, entry
  node, API-key identity and arrival time before generation when the Enterprise host is
  unavailable; the active Enterprise path sends the same neutral events to `pom-plugin-host`, which
  persists them in `enterprise.db`. `spawn_logged_generation_with_stops` later calls `complete` on
  that id with result, telemetry, timings, token counts, hop chain and error. The request body
  contains no headers or secrets. `list_requests` requires `ConnectionAuth`, supports node, API-key
  identity, prompt FTS, time-range, limit and offset filters, and returns newest first with
  incomplete/error tallies; `stats_requests` uses the same auth and filters and returns token,
  node, day, model, peer, cache, terminal, inference and TTFT aggregates for the Logs statistics
  tab. The retention policy is an open item in `docs/subsystems/http-api.md`.
- `tool_call.rs` - `render_tools_block` (empty when no tools),
  `render_tool_call` (`<tool_call><function=NAME><parameter=P>...</parameter>`,
  string args raw, others re-serialized). `TagScanner` incrementally splits a
  token stream into text / tool-call spans tolerating tags split across chunk
  boundaries (`CALL_FORMATS` + `longest_prefix_overlap`); the registry is
  extended only with markers verified in the active GGUF's
  `tokenizer.chat_template`, except explicit compatibility recovery for output
  observed in audited sessions. `CallKind::Wrapped` (the real `<tool_call>`
  convention), `CallKind::FunctionCalls` (the older
  `<function_calls><invoke name=...>` repair dialect, including multiple
  invokes) and `CallKind::BareFunction` (a tolerated wrapper-less
  `<function>NAME</function>` fallback, name-only, whitespace guard). A
  `<tool_call>` opened with `<parameter=NAME>` where `<function=NAME>`
  belongs (either spelling, `<parameter name="NAME">` too) is read as a call
  to NAME (`repair_parameter_opening`) when the next tag is another parameter
  tag and, for a complete call, it closes with
  `</function>`. The quantized models also misspell the wrapper, so
  `<function_call>` and `<parameter_call>` open a `Wrapped` call, a bare
  `<invoke name=...>` is `CallKind::Invoke`, and any closer of the family
  (`CallKind::closers`) ends a span, whichever tag opened it - the kind's
  own closer anywhere, a foreign one only outside an open parameter value
  (`closer_position`), so content that mentions those tags is not cut. A
  `<function_calls>` holding a `<function=...>` body is read as one call, a
  repeated `<tool_call>` opener and a doubled or foreign trailing closer are
  normalized (`normalize_wrapped_body`), a `<function_calls>` container
  shut by a foreign closer (`</function>`) keeps the invokes already read
  (`parse_function_calls_xml` skips `STRAY_CLOSERS` after the first one), both `<parameter=P>` and
  `<parameter name="P">` are read inside one call (`parameter_open`), as is
  a parameter written as its own element, `<path>a.html</path>`, and a
  `<function=NAME>` call shut by `</NAME>` (both seen from Gemma 4;
  `parse_parameters`, `element_open`), a
  complete call the model left unshut at the end of its output is a call
  (`TagScanner::finish`), and a closer that trails a finished call is dropped
  instead of shown (`after_call`, `STRAY_CLOSERS`).
  A `<function=NAME>` call with no opener at all is `CallKind::BareXml`: it
  ends only on a `</function>` outside a parameter value and, with tools
  declared, only for a declared name, so prose quoting the tag stays text.
  `<NAME><code>...</code></NAME>`, a declared tool's name as the element
  followed by a parameter element, is `CallKind::NamedElement` (Gemma 4 under
  Hermes Agent): its closer depends on the name, so it is outside
  `CALL_FORMATS` and the scanner keeps the name (`element_opening`,
  `named_element_call`). A `<tool_call>` body whose opener lost its brackets, `function=NAME` or
  `<function=NAME` with no `>`, is read by `parse_loose_function_call`
  (seen in the Chat): no arguments, regular `<parameter=K>V</parameter>`, or
  arguments written as attributes, `<parameter=parameter code="x">` and
  `<parameter code="x"/>`. Flint's
  `<tool_call>NAME<arg_key>K</arg_key><arg_value>V</arg_value></tool_call>`
  (verified against its GGUF template) is a `Wrapped` body read by
  `parse_arg_key_call`: a string value raw, any other JSON; a bare name is a
  call without arguments. Gemma 4's native
  `<|tool_call>call:NAME{key:<|"|>text<|"|>}<tool_call|>` is `CallKind::Native`
  in `CALL_FORMATS` (verified against the Gemma 4 vocabulary GGUF's template):
  `parse_native_call` reads bare keys, `<|"|>` strings and JSON literals,
  `native_closer_position` ignores a closer inside a string, and
  `parse_partial_native_call` recovers a call cut by the cap. Text after a complete call is dropped by
  `drop_text_after_calls` on every exit of the scanner, so streaming and
  blocking agree; later calls still count.
  The invoke dialect's tags may carry an XML namespace prefix (the opener
  prefixed, the closer plain, as a Strata session wrote them): the prefixed
  `invoke` / `function_calls` openers and closers are registered, and
  `strip_namespace` reads the prefixed `invoke`, `parameter` and
  `function_calls` tags as the plain ones before parsing. A bare invoke shut
  by `</function></tool_call>` also ends and parses (`invoke_body`).
  A call written with parameters and no name at all is attributed through
  the request's declared tools (`ToolSignatures`, passed by both adapters to
  `TagScanner::with_tools` / `parse_output_with_tools`) when exactly one tool
  takes every parameter it carries, a trailing `</function>` included;
  otherwise it stays text.
  `ToolSignatures` also carries each tool's `ParamTypes`: a parameter its
  schema types as `"string"` (or `["string", "null"]`) keeps its raw text in
  every XML-like dialect (`<parameter=P>`, invoke, `<arg_value>`, attribute
  values), even when that text is JSON, instead of being decoded by
  `decode_parameter_value`; other or missing types decode as before. A
  nameless call is read untyped to attribute it, then again with that tool's
  types. `CallArgsStreamer::new(eager, tools)` reads the same types, so a
  string parameter streams eagerly whatever its first character and the
  fragments still concatenate to the blocking arguments.
  `parse_call_body` accepts the nested `<function=...>` XML form or the legacy
  Hermes JSON-object form, including an extra JSON-encoded `arguments` string;
  a sole object parameter named `arguments` is unwrapped for provider schemas;
  malformed spans and incomplete calls degrade to literal text. `parse_output`
  is the scanner over the whole text -> `Vec<OutputPart>` (`Text` |
  `ToolCall { name, arguments }`), with adjacent text merged. The same scanner
  feeds the blocking OpenAI message and its streaming tool-call deltas.
- `webapp.rs` - `API_PREFIXES = ["api/", "v1/", "admin/", "peers", "health",
  "generate"]`; `routes<S>()` serves `GET /` (index) and `GET /*path`. A miss
  under an API prefix is a JSON 404, a miss with a file extension is "asset
  não encontrado" ("asset not found"), anything else falls back to `index.html`. `resolve`
  rejects `..`, absolute and prefixed components. Cache: index.html no-cache,
  hashed assets immutable (1 year). Missing bundle -> 500 explaining the
  `npm run build` / `POM_UI_DIST` remedy.
- `session.rs` - `handle_handshake` answers a challenge with signed key proofs
  and `answer_proves_key` checks them; see the file's entry above.

## Links to other folders

- This folder calls: `crate::network` (`Network`, `PeerInfo` - discovery,
  `alive_peers`, `advertised_host`, `self_addr_candidates`), `crate::pipeline`
  (`plan_pipeline`, `LoadTracker`, `PipelinePlan` - the distributed path),
  `crate::ollama` (`OllamaClient` - model resolution and `/health` only, no
  generation fallback), `crate::runtime`
  (`NodeRuntime`, `NodeConfig` - model/slice lifecycle), `crate::config`
  (`Config`, `ApiKey`, `ui_dist_dir()`, `shard_dir_path()`,
  `model_dir_paths()`, `workspace_root_path()`),
  `crate::models`/`crate::catalog`/`crate::gguf`/`crate::plan`
  (`Catalog`, `GgufLayout`, `PeerBudget`, `pom::PomManifest`), `crate::splitter`
  (`MergePart`, `merge`), `crate::sysmon`, `crate::route` (`RouteTable` for the
  cluster view), `crate::addrs` (`outbound_local_ip`), `crate::prefill`
  (`RequestTrace` in the summaries), `crate::direct` (`ReplyInbox`,
  `DirectReply`, `Ticket`, `self_reply_urls`, `handle_relay_result`,
  `RELAY_RESULT_PATH` - the direct-reply relay that lets the tail answer the
  originator instead of bubbling through every hop),
  `REMOTE_STREAM_RESULT_PATH` - the bounded callback inbox used when a remote
  head owns the decode loop. A remote-capable head is selected by
  `generate_stream_inner` only when the gateway can receive callbacks. A
  sliced MTP plan sends the initial MTP request to that head; every hop rolls
  back its own rejected KV suffix before bubbling the existing reply, so no
  rollback request or probe frame is added per token. The local path and peers
  without the capability keep the established route. The stream degrades with
  `peer_without_sliced_mtp_wire` when a peer lacks the MTP wire capability.
  `routing_contract` capability types.
- Who calls it: `crate::main` (`start_gateway_with_ready` spawns the router, `warm_catalog`
  runs at startup);
  the frontend bundle in `apps/frontend/dist` hits `/api/ui/*`; harnesses hit
  `/v1/*` (OpenAI/Anthropic) and `POST /api/generate`; peers call each other's
  gateway HTTP for transfers, deploy forwarding, and cancel notices.

### Vision in the deployment and in the chat

The projector side (`mmproj_candidates` / `mmproj_reason` from the whole model or the chosen
`ShardSet`, `DeployRequest.vision` enabling it only on the peer whose `start_layer` is zero,
`planning::resolve_head_projector` resolving a path or a unique file name against the head and
refusing with the file named, `webui::ApplyRequest.use_mmproj` persisting the choice in
`NodeConfig`) is `docs/subsystems/http-api.md` and `docs/subsystems/deployment.md`. The Chat side
(`GET /api/ui/chat/capabilities?model=<label>` aggregating coverage, `mmproj_path` and `no_thinking`
of the deployment's head without exposing the topology to the `visitor` profile; `supported` /
`unsupported` / `unavailable`, never an invented empty value; a head with a plugin inference service
(`config.inference_service`) offers the thinking switch whatever `no_thinking` says, because the plugin
decides it per request; a plugin service's `vision` (`plugin_services::PluginService.vision`) is what lets
the deploy screen offer it a projector; `openai::ChatRequest.thinking_enabled`
travelling in `GenerationInput` and the prefill metadata, with the head applying the global
kill-switch before rendering the template) is `docs/subsystems/web-ui.md` and
`docs/subsystems/inference.md`.

## Open items

- **Preloading member answers at launch.** A worker that receives the first
  frame from a hop it does not know asks an admin
  (`Network::is_member_key`, then cached 5 min); the plan's preload of
  `member_status` frames to each hop at launch (network key identity plan,
  3.7) is not done, so the first call to a new neighbour costs one round
  trip to the admin.

- **Providers on `/v1/messages`.** `openai::chat_completions_entry` sends a
  `<model>@<provider>` request to the provider (`crate::providers`), but
  `messages::messages` resolves its model on its own and does not: a
  provider model there is `model_not_found`. Serving it needs the Anthropic
  request turned into a chat completion and the answer back (spec
  `2026-12-03-model-providers-design.md`).
- A remote membership's `NetworkSettings` reach a worker or visitor only
  through the membership feed from that network's principal
  (`webui::network::apply_remote_settings`), and a secondary admin through
  the shared database's `settings` row; with the principal out of sight they
  stay at the last copy.

## Defects noted

- `user_session::tests::gate::the_operator_path_opens_a_session_and_throttles_wrong_passwords`
  and `network::network_chat_tests::chat_pressure_is_try_send_only_and_does_not_wait`
  (a 250 ms wall-clock bound) failed once together in a full
  `cargo test -p node --bin pom` (2026-12-29) and passed alone: timing
  dependent under the suite's load, not traced.

- **The map of a joined network's Dashboard gets no latency.** `useNetworkRtt`
  posts `/api/ui/chat/telemetry` with the network scope and so without the
  connection key, which `ConnectionAuth` refuses with 401: that route is not
  in `auth::JOINED_NETWORK_READS`.
- `webui::peer_runtime_tests::the_peers_health_is_forwarded_whole`
  (`webui/tests/core_b.rs`) failed once in a full `cargo test -p node` run
  (2026-12-18) and passed alone: timing dependent under the full suite's
  load, not traced.

- `webui::profile_network_tests::chat_capabilities_reads_mmproj_from_a_remote_sliced_head_config`
  passes alone but failed once in the full `cargo test --bin pom` (2026-12-07): order or
  shared-state dependent, not traced. On 2026-12-10 it failed again in the full
  `cargo test --workspace`, together with
  `chat_capabilities_offer_thinking_on_a_plugin_engine_head` (`webui/tests/core_c.rs`); both
  passed when run alone.

- `webui::leave_tests::leaving_for_a_peer_is_forwarded_to_that_peer` (`webui/tests/early.rs`)
  passes alone and in the full `cargo test -p node --bin pom`, but failed twice in a row
  (2026-11-08) when run filtered to `deploy:: webui::` together: it depends on test order or
  shared state, not yet traced.
- Selector mismatch between asking and running (inherited from develop's `fcb4f4da`,
  2026-11-16): the generation path keeps an `@<deploy_id>` no peer announced
  (`resolve_label` holds it on purpose - "refusing here would swap 'this deployment did
  not answer' for 'I served from another one'"), while `chat_capabilities` matches that id
  against the announcements and answers `coverage: "unavailable"` when it finds none. The
  interface then shows no model for a request it would still run. The test
  `chat_capabilities_answer_for_a_model_served_elsewhere_on_a_node_that_serves_nothing`
  asked such an id and went red with the change; its fixture now announces the id the ask
  names, so the two paths still disagree in the open.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.
