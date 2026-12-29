# AGENTS.md - docs/

Design, plan and reference documentation. Everything in this folder is written
in English. The operator manual is the root `AGENTS.md` (maintained
separately). Layout:

- `guides/` - the guides for people shown in the panel's Documentation screen:
  `concepts/` (how POM works), `screens/` (one guide per screen, with the
  screenshots in `images/<locale>/`), `settings/` (the deployment inspector's
  categories). One file per language, `<name>.md` and `<name>.pt-BR.md`; the
  format is in `apps/frontend/scripts/guides-md.mjs` and
  `apps/frontend/src/guides/AGENTS.md`.
- `human/` - `HUMAN.md` beside the path of a source folder
  (`human/crates/node/src/network/HUMAN.md` explains `crates/node/src/network/`):
  the logic of that folder for people, in the same guide format, linked from
  the folder's `AGENTS.md` page in the reference. Only folders whose logic is
  hard to follow from the `AGENTS.md` alone have one.
- `subsystems/` - the permanent runtime guides ("how it works and why").
- `architecture/` - permanent notes about repository boundaries.
- `reports/` - dated technical reports (investigations, benchmarks, delivery
  reports). They describe the code at the time they were written.
- `superpowers/` - historical specs and plans. Naming rule: **spec is design,
  plan is implementation**, both dated (`YYYY-MM-DD-<slug>`). These files are
  kept as written (some in Portuguese) and are not part of the living docs.

## architecture/

- `routing-plugin-contract.md` - boundary between the public crates
  (`crates/routing-contract`, `crates/routing-base`) and a future private
  enterprise provider: the provider only receives a `RoutingRequest` and
  returns a `RoutingPlan`, never sockets, model files, HTTP credentials or the
  inference engine; the node keeps using the internal planner
  (`crates/node/src/routing/pipeline.rs`) while equivalence coverage grows.
  The root README.md points to it.
- `outside-pull-requests.md` - how outside pull requests are handled: target
  `develop`, tests, the security questions, core or plugin, finishing them on
  the author's branch without rewriting their commits.
- `kv-cache-device-placement.md` - investigation of separating the weights
  device from the KV cache device, including the pending decision that needs a
  new API in the llama.cpp fork.

## reports/

- `2026-11-29-plugin-tools-release-notes.md` - draft release notes of plugin
  tools over MCP: the `/mcp` door, the plugin-tools key permission, the
  breaking manifest change and the 10 s rule for plugin authors.
- `hf-provider-reuse.md` - pre-implementation survey and reuse boundaries of
  the `ModelProvider` integration with the Hugging Face CLI.
- `hf-provider.md` - delivery report of that integration: authenticated CLI
  status, license lookup and the fallback to model details.
- `hf-provider-http.md` - the switch to native HTTP: the factual answer about
  Python packaging, the own cache, resume, cancellation, integrity,
  authentication and the removal of the CLI path.
- `hf-provider-ui-reuse.md` / `hf-provider-ui.md` - reuse survey and delivery
  report of the UI phase: status panel, gated models and the license shown
  before download.
- `bench-llamacpp-qwen36-unified.md` - versioned record of the comparison of
  plain llama.cpp with unified cache, MTP and the POM geometry.
- `moe-nan-heterogeneous.md` - handoff report on the NaN in the MoE path for
  the heterogeneous Q4_K + Q6_K Ornith-1.5-35B GGUF.
- `three-machine-network.md` - the three-machine network investigation: the
  deploy button that would not enable, the silent gossipsub and the untested
  tunnel.
- `gpu-work-metering-live-run.md` - the metering checked on three real nodes
  (CPU, f16 and f8 wires): the two defects it found and the re-executions that
  passed.
- `2026-11-27-plugin-sandbox-linux-spike.md` - phase 0 of the plugin sandbox
  on Linux: Landlock + seccomp works unprivileged on the host and in Docker
  (GPU included); process listing needs a PID namespace, which AppArmor and
  Docker's seccomp refuse by default; Landlock filters TCP by port only.
- `2026-11-28-plugin-sandbox-live-run.md` - the sandbox run for real: the
  plugins sandboxed on the cluster's GPU node (baseline level in Docker), the
  `TMPDIR` rule it found, and the macOS Seatbelt tests.
- `2026-11-28-plugin-sandbox-release-notes.md` - draft notes for the POM
  release that ships the sandbox, with the breaking change for plugin releases.
- `2026-11-29-multi-network-live-run.md` - the multi-network membership run
  for real: own network, a visitor and a worker membership on one machine,
  generation through each, leaving one with a request in flight, and the
  seven defects it found.
- `2026-11-29-multi-network-release-notes.md` - draft notes for the release
  that ships multi-network membership, with the protocol 2 break.
- `2026-12-14-directory-release-notes.md` - draft notes for the release that
  ships the directory without gossip, with the protocol 3 break.
- `2026-12-20-network-settings-release-notes.md` - draft notes for the
  release that ships the three network questions and the network as its
  principal's key, with the protocol 4 break (re-join remote memberships,
  promote secondary admins again).
- `2026-12-21-network-key-identity-live-run.md` - the network key identity
  run on five sealed local nodes: card, promote and demote, the principal
  away, a ban mid-generation, re-join, backup and restore, and the eight
  defects it found.
- `2026-12-28-held-endpoint-lan-bind.md` - a held endpoint also binding the
  LAN, run on two local nodes (host network and a Docker bridge): path
  switches with and without the pin, the iroh bind order it found, and the
  dial hints a `--no-pkarr` node drops.
- `2026-12-29-visitor-verification-calibration.md` - the token test's
  calibration (CPU, then CUDA on one GPU, one small model): honest greedy
  gaps and sampled z-scores whole, at an f16 and an i4 boundary, against
  answers drawn hotter than claimed; the tolerances per backend, why CUDA
  greedy across a lossy wire has none, and what was not measured.
- `2026-12-10-first-outside-pull-requests.md` - the review of the first
  outside pull requests (engine routes, model packages, an ARM fix): the
  operator's questions, the security findings and the decisions.
- `pipeline-telemetry.md` - distributed pipeline telemetry: the
  `outside-node` math, the missing second peer in decode and the
  `remote-stream` instrumentation.

## subsystems/

The permanent runtime guides. Beyond what their titles say:

- `p2p-network.md` - discovery, identity, TLS, the iroh endpoint's protocols for process
  logs and audit replicated between admins, and the network Chat (endpoint
  protocol, validation and relay by the principal, authenticated switch
  ratchet, inference tunnel priority over chat traffic). Tests use
  `Network::testkit` on loopback with an injectable announce target and no
  global broadcast; authenticated cluster policy probes use real listeners in
  the testkit and walk gateway candidates when a ghost address answers
  401/403.
- `security-model.md` - the overview of who may do what: roles, admin roster,
  admission list and bans, mutual TLS, route scopes and node-local API
  keys. `http-api.md` stays the route reference.
- `slicing.md` - required tensor selection, the real cost of repeated heads,
  rebasing layer metadata to local numbering and header-only catalog reads,
  including for the selected model.
- `parallelism.md` - pipeline versus tensor parallelism, WAN costs and how to
  read the matching telemetry.
- `build-and-run.md` - also the compile-time generation of the MTP list from
  the local `llama.cpp` fork, the conditional sccache helper, the shared
  target measurement and the release/source modes of the development Docker.
- `inference.md` and `web-ui.md` - the Chat's observed RTT, directional RTT per
  edge, effective placement and configuration per peer, the second MTP context
  reservation and its fallback to RAM. In `inference.md` the main model fit is
  authoritative: the MTP reservation only joins a combined attempt that cannot
  reduce its layers. `inference.md` also records the known causes of session
  state loss, MTP availability in `/health`, the Kimi-K3 snapshot rollback and
  the observability task recommended to tell them apart in the field; section
  2.1.1 records the advertised address regression of 2026-09-04.
- `deployment.md` - `tp_parts` selection, `1ofN` ranks, sending the `.pom`
  before the weights file, several ranges per machine with full global
  coverage, and the analytical capacity preview without calling the native
  fit. Together with `http-api.md` and `web-ui.md` it details the incremental
  deployment topology flow, mixed mode and the versions created when machines
  are added or removed. `deployment.md` and `inference.md` keep the contract
  that `idle` deployments stay selectable by name, even with no advertised
  capacity, so the first request can wake them.
- `web-ui.md` - also the administrative exposure choice, the human token
  separate from the `connection_key`, the `admin` profile authority over adding
  machines and undeploying, the TLS guidance in Preferences, how validation
  shows in the Deploy screen, how the map shows hops and directional RTTs and
  how the Inference profile narrows the view without creating authorization in
  the backend.
- `http-api.md` - also that the advertised address is a local mutation open to
  every profile, that the federated public directory only accepts signed
  records, that the UI fallback does not intercept methods of concrete
  administrative routes, and the HTTP contract of the chat history.
- `enterprise-licensing.md` - the license contract per independent
  `plugin_code` (no static catalog of installable plugins), entitlement of the
  audit screens, the `pom`/`pom-plugin-host` boundary, the `enterprise.db`
  plugin and the remaining P2P/release limits. The `/plugins` showcase crosses
  the public catalog with the node's local plugin state (open to every
  profile), local development installs without license activation, and sends
  purchases to the public store by `plugin_code`. With `http-api.md` and
  `build-and-run.md` it documents the POM release check (GitHub releases,
  then the site), applied only after explicit authorization in the UI; it is
  not a plugin and lives in `crates/node/src/pom_core_update.rs` with its own
  routes (`/api/ui/pom-update/*`).

## superpowers/specs/ and superpowers/plans/

Specs are the "why" and "what" before any code: context and measurements that
shape the design, architecture decisions, explicit invariants and a final "Out
of scope" section. Plans are task-by-task TDD implementations (failing test ->
minimal implementation -> passing test -> commit) with the code embedded in the
file; each plan cites its spec in the header and `- [x]` marks a finished step.
Files and lines cited are from when the plan was written - check `file:line`
before relying on them, the code moves.

Notable pairs:

- `2026-05-24-pkarr-discovery-design.md` and
  `2026-05-25-dcutr-nat-traversal-design.md` - internet discovery under libp2p,
  the basis of `pkarr_node.rs`; the transport has since moved to iroh (see
  `subsystems/p2p-network.md`, section 3).
- `2026-08-07-principal-node-architecture-design.md` - setup mode and the
  connection key.
- `2026-08-13-rota-dinamica-e-implantacao-incremental-design.md` and its plan -
  dynamic route and incremental deployment; carries the laptop/CUDA server p50/p95
  table (9.6 vs 7.2 ms) behind the 25% / 2 ms switch margin.
- `2026-08-20-batching-continuo-inferencia-distribuida-design.md` - local
  scheduler, multi-item frame and batch sync in Tensor Parallelism.
- `2026-08-24-chat-telemetria-design.md` - wire inventory and the decision to
  keep the data in `x_pom`, `/health` and an authenticated RTT route.
- `2026-08-26-auditoria-de-requisicoes-design.md` - persistent prompt audit in
  SQLite, the non-secret key identity, FTS5 and the two-step record cycle.
- `2026-08-26-protecao-termica-gpu-design.md` - deployment thermal protection:
  temperature policy and hysteresis machine.
- `2026-09-02-pom-db-unificado-design.md` - the unified local store: one shared
  SQLite connection per process, explicitly serialized mutations, timeout only
  as a safety net.
- `2026-09-02-rdma-wizard-primeiro-acesso-design.md` - the first access wizard.
- `2026-09-08-inferencia-trace-outside-node-design.md` - per-inference trace,
  local clocks, parallel span math and the `outside-node`/TTFT breakdown.
- `2026-09-23-docker-prebuilt-llama-design.md` - Docker mode with prebuilt
  libraries from the fork.
- `2026-11-08-gpu-work-metering-design.md` and its plan - paying for GPU work:
  signed work receipts, gateway bundles, TOPLOC proofs, challenges and sampled
  re-execution per payout cycle; why zero-knowledge proofs were rejected.
- `2026-11-09-visitor-charging-design.md` and its plan - charging visitor
  networks with prepaid credit through member entry nodes.
- `2026-11-10-validators-design.md` - validators (workers that re-run sampled
  work, several per sample, paid a share) and keeping the first and last
  layers on trusted machines so other machines see no prompts.
- `2026-11-28-multi-network-membership-design.md` - the own network always
  on plus many remote memberships (visitor or worker) without restart or
  standby; `model@network` selection and no transitive access.
- `2026-11-29-single-network-workers-design.md` - proposed: a machine serves
  layers for one network only (own or one remote worker membership), while
  visitor and validator memberships stay unlimited; what of the multi-network
  line it removes; decisions taken, ships with protocol 2. Its plan:
  `plans/2026-11-29-single-network-workers.md`.
- `2026-12-01-need-to-know-workers-design.md` - proposed: a worker membership
  only serves (no catalog, dashboard, inference or map of other workers); a
  worker uses the models only when the network's `workers_consume` setting
  allows every worker to; successor-only routing and
  worker announces off the shared topic; admins alone unlimited.
- `2026-11-27-plugin-sandbox-design.md` and its plan - every plugin in its
  own sandbox on Linux, macOS and Windows, applied by `pom-plugin-host`: the
  manifest's `sandbox` section, the shared workspace and plugin-to-plugin
  messages through `host_api`.
- `2026-12-21-shared-voice-design.md` - proposed: the Whisper plugin as the
  ear of every voice assistant (targets any plugin registers, wake word and
  voice per target) and the TTS plugin as the mouth (`tts.say` from any
  plugin), meeting on the browser's `pom-voice` channel; Hermes profiles as
  assistants without the Jarvis. Supersedes decision 2 of
  `2026-12-07-voice-assistant-design.md`.
- `2026-12-28-visitor-verification-design.md` - proposed: a visitor holding
  the same model re-runs its own answers and checks every output token
  against the model's distribution under the sampling that ran (a hidden-state
  proof alone lets a cheap model's tokens pass); each answer carries a signed
  stamp from the admin entry node, the material is asked for at random later;
  a failed check is reported to the principal, which re-runs it by hand
  before blocking a machine (no dispute, no refund); a visitor's models must
  stay private; the admin opts in and the network's signed card shows it to
  visitors before and after joining. Proposed in place of validators. Its
  plan: `plans/2026-12-29-visitor-verification.md` (phases 1, 2, 4 and 5
  done, CPU and CUDA calibrated; a substitution run and the Metal and ROCm
  measurements open).
- `2026-12-09-engine-operations-design.md` - proposed: operations an
  inference engine plugin declares beyond generation, served at
  `/v1/engines/<code>/<operation>` with media allowlists, key scopes,
  per-operation metering and routing between machines; model package folders
  (`pom-model.json`) in the catalog.
- `2026-12-13-directory-without-gossip-design.md` - proposed: no periodic
  republishing; inside a network the admins push the member directory over
  the membership feed (liveness is the feed), and public networks are kept
  by volunteer directory hosts found through a Mainline DHT rendezvous and
  synced by digest, with a per-machine `directory_host` opt-out (and, since,
  `directory_services` switching each part a host serves); the shared
  gossip topic was retired with protocol 3. All four phases shipped.
- `2026-12-18-network-privacy-design.md` - shipped (section 11 lists the
  differences): members report only to
  their network's admins (announce targets per network, receivers check the
  caller, no announce on UDP), pkarr on the DHT first and only for a network
  that needs it, falling back to pkarr relays that directory hosts run when
  the DHT is unreachable, public roles and relaying on admins, `members` as
  the relay default and no built-in third-party relay.
- `2026-12-20-lan-discovery-design.md` - shipped (section 8 lists the
  differences): mDNS off by default and switched per network by the
  principal (off, a time-boxed pairing window, always), live; only admins
  advertise, under a service name derived from the principal's key, members
  and joiners only listen; joining by LAN address as the fallback. Its
  setting and screens were replaced by the remodel below.
- `2026-12-20-network-settings-remodel-design.md` - shipped (section 8 lists
  the differences): Network
  settings as three questions (who sees it: private / hidden, listed on the
  LAN / public; who joins: closed / ask / automatic; how machines connect:
  direct / own relays / any relay), LAN browsing and direct connect for
  hidden networks, the UDP auto-discovery and the old fields deleted with
  no compatibility (protocol 4). Replaces the LAN discovery spec's setting
  and screens.
- `2026-12-20-network-key-identity-design.md` - proposed: the network is its
  principal's node key; the trust document, `cluster_id`, principal transfer,
  manual anchoring, vouches and members' revocation ledgers are deleted;
  admins are one `AdminRoster` the principal signs, the public settings one
  signed `NetworkCard`; members ask an admin whether a caller is a member,
  once per connection; what admins share is one SQLite file per network
  synced by the node with signed rows (why not LiteSync and the like is in
  4.6); a passphrase-sealed machine backup with a restore at first run;
  ships inside protocol 4, remote memberships re-joined.
  Its plan: `plans/2026-12-20-network-key-identity.md`.

Plans worth knowing: `2026-09-12-windows-crash-root-cause.md` (`model_loaded`
tracing and the native `/health` boundaries),
`2026-09-14-reload-idle-runtime-v2.md` (reload after idle-unload),
`2026-09-15-hybrid-memory-decode-segv.md` (recurring Kimi-K3 rollback),
`2026-09-15-moe-freetoken-performance.md` (heterogeneous CUDA hot path of the
own MoE executor, since removed: llama.cpp runs every model),
`2026-09-16-enterprise-heartbeat-schema.md` (rich heartbeat contract),
`2026-09-21-docker-backend-variants.md` (CUDA, Vulkan and CPU image variants).

Naming: `specs/YYYY-MM-DD-<slug>-design.md` and `plans/YYYY-MM-DD-<slug>.md`.
One exception, `2026-08-12-inferencia-pela-internet-mudancas.md`, is a
proposal written before the convention ("no decision taken").

## Defects noted

None open. The root `README.md` is presentation: for architecture, the root
`AGENTS.md` and `docs/subsystems/*` are authoritative.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.
