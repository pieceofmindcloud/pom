# crates/node - the pom node

Crate `node` (binary `pom`), the cluster's whole process: P2P, distributed
inference, HTTP gateway, web UI and monitor. It is a single-root binary
(`src/main.rs`) that declares its modules via `#[path]`, with a workspace
`lib.rs` acting as the crate root for the auxiliary modules (`routing-contract`
in `../routing-contract`, empty for the runtime).

## Cargo.toml

- Single binary: `pom` in `src/main.rs`.
- `cuda`/`metal` features passed on to `llama-cpp-sys-2` (GGML compiled with GPU).
  `cuda-no-vmm` enables CUDA while omitting the VMM calls that otherwise link
  `libcuda.so.1` at startup; release Linux CUDA builds use it so the binary can
  start without a host NVIDIA driver. Used by `scripts/build-docker.sh`/
  `POM_BUILD_FEATURES` in the devupdate. The CUDA build keeps CUDA Graphs off by
  default; enabling it with `POM_CUDA_GRAPHS=1` requires rebuilding the binary
  and additional free VRAM.
- Heavy dependencies: `iroh` 1.4 (`unstable-net-report` for the NAT report),
  `iroh-gossip` 0.101, `iroh-mdns-address-lookup` 0.6, `iroh-relay` 1.3 (`server`,
  the embedded relay), `pkarr` 8.1 (8.x is what shares `ed25519-dalek` 3 with iroh),
  `axum` 0.7, `reqwest` (json+stream), `url`, `tokio` full, `clap` 4 (derive),
  `socket2`, `tower-http` (compression-full), `rusqlite` bundled for the
  persistent audit, `arc-swap` for lock-free snapshots of the log capture
  context, `h3`/`h3-quinn`/`quinn` for the optional HTTP/3 of the inference hops,
  `routing-contract` (path).
- On Windows, `windows_firewall.rs` uses COM `INetFwPolicy2` in a UAC-elevated
  helper to keep five idempotent inbound rules: UDP P2P, inference UDP QUIC,
  gateway UDP QUIC, the p2p endpoint (UDP) and the relay server (TCP), both on
  `p2p_port + 10000`. The automatic request happens once per
  effective port and stays in `pom.db`'s `local_settings`; the UI offers a retry
  without blocking the node or `Leave network`.
- The Hugging Face provider uses native HTTP via `reqwest`; there is no `hf`
  executable, Python runtime or external install on the normal path.
- `build = "build.rs"`.

## build.rs

- `build.rs` stamps the `POM_BUILD_COMMIT` fallback into the binary:
  `git rev-parse --short HEAD` + a `-dirty` suffix if `git status --porcelain`
  shows changes → `unknown`. `build_commit()` prefers the runtime variable
  `POM_BUILD_COMMIT` when it is not empty. In Docker, the host's commit is
  exported only in the runtime stage so as not to invalidate Cargo.
- `rerun-if-changed` on `.git/HEAD` and `.git/index` updates the local fallback.
- The comment at the top warns: the UI **is not** embedded here, it is read from
  disk (`webapp.rs` + `config::ui_dist_dir`); `npm run build` in `apps/frontend`
  is a separate step.
- `build_commit()` in `main.rs` is exposed in `/api/ui/node` and used in the
  update check - it identifies a peer or an executable without a local shell.
- `main.rs` reads `POM_DEV_MODE` once at startup; only the exact value `1`
  enables development controls and the local plugin rebuild routes, and
  `NodeInfo.pom_dev_mode` publishes the decision to the interface. The flag does
  not change the licensing policy nor the `RuntimeParams` received over the
  network; the absent mode uses `dense` (`llama.cpp`) as the default.
- The native build automatically prepares the `llama.cpp` fork in a new worktree,
  cloning the fork's `pom` branch when the versioned symlink points at a
  missing tree. `LLAMA_SOURCE` allows reusing a local checkout that contains
  `ggml`; preparation failures show the recovery command. The full procedure is in
  `docs/subsystems/build-and-run.md`, section "Preparing a local worktree".
- During the build, `llama-engine`'s `build/mtp_arch.rs` (repository
  `pom-plugin-llama.cpp`) reads the fork in read-only mode: it discovers the
  effective `LLM_GRAPH_TYPE_DECODER_MTP` checks in `src/models`, pairs each check
  with its `build_arch_graph`, crosses the class with `llama-model.cpp` and
  resolves the GGUF name in `llama-arch.cpp`. It generates
  `OUT_DIR/mtp_graph_architectures.rs`; a missing fork, an empty extraction, fewer
  than thirteen entries or an inconsistent mapping stops the build. The extractor's
  rules have unit tests in the file itself; the build therefore depends on a
  complete checkout of the fork.
- With the `cuda` feature, `build.rs` compiles the MoE kernels with `CUDACXX`; in a
  validation on the CUDA server, `CUDAARCHS=120` pins the architecture and
  `CCACHE=ccache` wraps the `nvcc`. The procedure and the separate target are in
  `docs/subsystems/build-and-run.md`.
- On the macOS target, `build.rs` compiles `src/macos_status.m` and links only the
  system's AppKit, WebKit, Security, AVFoundation and Speech frameworks. Linux and Windows do not get that bridge.
- `macos_status.m` opens the file panel for `<input type="file">`, which WebKit
  does not do alone, holding the transient popover open meanwhile. The `pomDictation`
  bridge dictates with `SFSpeechRecognizer`, on the device whenever the system
  supports that language there and on Apple's servers otherwise. It is registered
  only when `Info.plist` declares both permissions, because asking without them
  kills the process.

## src/main.rs - startup flow and CLI

Responsibilities: CLI parsing, startup orchestration, bringing up the HTTP
gateway and the inference server (Rust, in-process) and spawning the background
tasks. **The model never comes from the command line**: it is deployed by the
interface, and on a restart it comes back through the slice's journal
(`lastslice`).

**Flags (clap derive, `Args`):** `-p/--port` (42777), `-b/--bootstrap`,
`--advertise-addr`, `--ollama-url`, `--gateway-port` (8080),
`--pkarr-peers`,
`--public-addr`, `--relay-peers`, `--serve-relay` (relay for everyone: a
public relay), `--no-cluster-relay`, `--no-relay-transfers` (the three are the
`relay` section of the config file, see `p2p-network.md`),
`--no-default-relays`,
`--no-discovery`, `--no-pkarr` (no pkarr client: a network without internet
access), `--no-iroh` (iroh as a whole off: no gossip, no relay client or
server, no tunnels, no pkarr publication - the node speaks and is reached on
its announced addresses only, spec 2026-11-15; refuses `--serve-relay` and the
saved `relay.everyone`. The My machine screen saves the same switch to
`Config.no_iroh`; the flag or the file turns the mode on, never back off, and
the mode of a run is decided when the node starts),
`--no-tls` (remote HTTP for browser/client requests behind an HTTPS
proxy; peer mTLS remains on).
`--relay-peers` (relay URLs) adds to the `pom.json`'s `relay_peers` (`merged_relay_peers`,
config first); `--no-default-relays` drops n0's public relays, as `--bootstrap` does to `bootstrap_nodes`. There is no flag for
model, memory, layer range, sampling or inference port: that comes from the
deployment (`runtime::NodeConfig`) and from the `pom.json` (`inference_port`,
default 8181; `slot_save_path`, default `~/.pom/kv-slots`).

**Every flag has an environment variable** (`ARG_ENV`, name by `brand::env_var`:
`--gateway-port` → `POM_GATEWAY_PORT`), applied by `cli_command` with clap's
builder, because the derive only accepts a literal. The flag beats the variable,
which beats the default; the booleans use `BoolishValueParser`. The variable beats
the `pom.json`: `apply_env_overrides` swaps the written `p2p_port` and
`gateway_port` when `parse_args` saw the value come from the environment
(`ValueSource::EnvVariable`). On the command line those two keep yielding to the
config - they only count while there is no `pom.json`, and that is what keeps a
port change made through the interface after a respawn, which repeats the argv.

There is no additional absolute ceiling in the `pom.json`. The output capacity is
derived from the effective `n_ctx` each runtime confirms and aggregated across the
live peers; `max_new_tokens` stays only the size of one leg. Consult `/v1/models`
after every peer confirms its runtime. The full operational step is in
`docs/subsystems/deployment.md`, section 1.3.

**Startup flow (`main`):**

Before the UI or service starts, `instance_lock::acquire` takes the project
root's instance lock (waiting `RESPAWN_GRACE` for a respawning predecessor to
exit). A root another process holds is never a second node: the Linux desktop
window opens on the running one's recorded port, every other build stops with
an error naming that port. The Windows supervisor skips the lock; its child takes it.

Then, if no `pom.json` exists, `initial_ports::select` probes the implicit
default gateway/P2P port set. It checks the HTTP gateway and its derived
inference port, P2P UDP, both QUIC UDP ports, and the endpoint's UDP port with
the relay server's TCP port (`p2p_port + 10000`). Occupied implicit defaults
move to available ports; CLI/environment choices stay fixed. The new values
flow into local-network creation and are persisted with the new configuration.
With a `pom.json`, the desktop builds (`DESKTOP`) run the same probe from the
saved ports (`move_busy_saved_ports`) and save the moved ones; environment ports
stay fixed. A server never rewrites its saved ports: they are part of the
cluster's configuration, so a busy one is a startup error that names the port.
The native windows load the port the gateway reports through
`GatewayReadySender` after binding, never one computed beforehand.

1. `respawn::remember_argv` + tracing.
2. Without `pom.json`, or with `Config.setup_pending` (the preference shell
   left by leaving a network), `webui::bootstrap_local_network` creates a
   local network and the node goes on as a configured one. The network is
   the node key (`network_authority::ensure_own_network`, called for any
   configured node at startup), so two machines that share a hostname never
   share a network id. A failure there is a startup error. When there was no config at all, `first_run_guide` is set
   so the interface shows its first run hints. Without a config the ports come
   from `--port` and `--gateway-port`, which lets a second local node be
   isolated. **The setup wizard is deprecated and unreachable.**
   `start_setup_mode`, `force_setup_if_requested`, `force_setup_mode` and
   `WIZARD_FORCED` stay in `main.rs` under `#[allow(dead_code)]` and nothing
   calls them; `--setup`, `--wizard`, `--setup-bind`, `POM_FORCE_SETUP` and
   `POM_SETUP_BIND` no longer exist. Do not wire them back.
3. With a config: validates the interface port and runs the availability
   preflight; the P2P, HTTP and inference ports come from the config.
4. `start_node`, the only path of a configured node:
   - Identity `Identity::load_or_create` (`.pom-node.key`, resolved against
     `config::project_root()`): the node's only key, from which come
     `node_id`, the endpoint id, the pkarr key and the authority key.
   - Bootstrap = config + `--bootstrap`, both going through
     `config::normalize_peer_addr` in `merged_bootstrap_nodes`; relays =
     `relay_peers` + `--relay-peers` (relay URLs). `--advertise-addr` beats `--public-addr`,
     which beats the config.
   - `start_p2p_stack`: `Network::new` receives the initial TLS policy and the
     admission ratchet before `start` (receive, gossip 5 s, route measurement
     30 s) and `bootstrap_discovery`. A private network proves the
     `connection_key` through `/handshake`; a public network requires a
     `net_id` and a member of the network authority in
     `.<slug>-authority.json`. This guarantees that the first probe uses the same
     scheme the UI announced and that no unauthenticated Announce enters
     `peers`; the public network still keeps a local `connection_key` for the
     administrator's UI, but it is not shared nor used in admission;
     `--no-discovery` → `detach`.
     `Discovery::new` (the iroh endpoint on UDP+10000, under the node key) + a
     publish task on gossip every 5 s (`Network::gossip_announce_bytes`, the same `self_announce` as the
     UDP, with or without assignment).
   - pkarr: `PkarrPublishHandle::spawn_republisher` always publishes (with
     `r` equal to `--serve-relay`, the path of a dedicated relay,
     `examples/relay-node/`) and republishes when the endpoint addresses change;
     every 30 s `spawn_pkarr_bootstrap` resolves by key and hands to
     `Discovery` `--pkarr-peers` and the networks' principals
     that are not alive yet, each key that stays out backing off up to
     10 min (`pkarr_bootstrap_wait`). `--no-pkarr` skips all of it; without it, a failed
     publication backs off from 15 s to 30 min and only warns at the 1st, 2nd,
     4th... consecutive failure. The Mainline DHT used by pkarr keeps an actor on
     its own thread; on Windows the socket's idle read timeout shows up as
     WSAETIMEDOUT (10060) every 50 ms in the dependency, and
     `application_log_filter` hides only that expected warning.
   - `ClusterLogs` starts the bounded capture and the best-effort tasks; the
     history uses `INFO` as the minimum level by default and accepts
     `cluster_logs_min_level` in the `pom.json`; `attach_plugins` hands the batches
     an admin accepts to the logs plugin, which stores and prunes them. The
     `Discovery` keeps the logs request/response behaviour separate from the
     inference tunnel and only sends batches to the principal.
   - The `NodeRuntime`'s thermal monitor, then `GatewayState` +
     `start_gateway_with_ready` spawned (every node serves HTTP/UI). The capacity
     preview route does only an analytic estimate, with four admissions per
     process and an immediate `429` when all are occupied.
   - Only with the gateway up does it inspect the slice's persistent journal
     (`lastslice::inspect()`) and restore only `Serving` or `Idle`. A `Pending`
     slice counts attempts on disk and, after `MAX_PROCESS_RESUMES` (3, or 1 on Windows), comes
     up empty with `note_unloadable_slice`. The deployment through the UI calls
     `NodeRuntime::apply` with its `NodeConfig` (it brings up the Rust inference
     server **in-process** and supervises it); the `NodeConfig` also carries the
     configurable reserve of the automatic memory fit, and the VRAM query and the
     application live in the engine's `llm` module (`llama-engine`, re-exported
     by `main.rs`). A GPU above the limit removes the
     assignment and the `thermal` state waits for the configured cooldown. A lock,
     a fit or a model load cannot close the control port.

On macOS, `main` resolves the gateway port, moves the Tokio service to a
background thread, and gives the main thread to the status item (`macos_status.rs`
+ `macos_status.m`), because `NSApplication` must run there. The item opens
`/admin-ui/chat` in a 390 x 844 point popover and a 1120 x 880 point window;
Rust passes dimensions, URL, and `brand::name()` through the ABI instead of
hardcoding them in Objective-C. Both WebViews use WebKit's default data store
and therefore share the frontend session.
The AppKit application menu contains About and Quit, plus an Edit menu (Undo,
Redo, Cut, Copy, Paste, Select All - without it the web view ignores Cmd+C/V)
and a View menu with Reload (Cmd+R); the status item's context menu also offers Reload. Reload
re-fetches the current screen, or goes back to waiting for the gateway when a
native loading/unavailable page is showing. Quit uses the standard
`terminate:` action and ends the process after the event loop returns, because
the long-running Tokio service does not yet have a cooperative cancellation
channel. When the service ends on its own, the bridge only stops the event loop
and wakes it; it does not end the process, because the Rust `join()` must
propagate the message and the exit code of failures such as an invalid
`pom.json`. That makes a failed startup exit on its own without swallowing the
error. Outside macOS the entry point stays a normal CLI Tokio, with no graphical
interface dependency.

On Windows, `main.rs` marks the executable with `windows_subsystem = "windows"`
so the process does not create a console. `windows_status.rs` moves the Tokio
service to a background thread, waits for the signal sent after the gateway
bind, and only then drives the Tao window on the main thread; Wry loads
`/admin-ui/chat` in the system-installed WebView2 and `tray-icon` registers the
notification area menu. Tracing also writes `<project_root>/pom.log`, because
PowerShell's stdout/stderr redirection is not reliable for a GUI binary. Closing
the window hides it in the tray, while `Open POM` restores it and `Quit POM`
terminates the whole process.

The QUIC server keeps the bind on `[::]`, but creates the `UdpSocket` with
`socket2::Socket::set_only_v6(false)` before handing it to Quinn. That way the
same endpoint accepts IPv4 and IPv6 on Windows, Linux and macOS; Quinn's client
constructor already applies the same option.

`start_setup_mode` (dead code, see above) and `start_node` live in `main.rs` (not
in a separate module). `--ollama-url` is a local setting only: it feeds
`OllamaClient` (model resolution and `ollama_available` in `/health`). It is not
announced to peers - nothing in the cluster dials a peer's Ollama, and the
`Announce` never carried a port for it.

On Windows, the parent process supervises the native child: an abnormal exit
relaunches the POM, but `Quit POM` returns exit code zero and does not relaunch.
A failure before the gateway is ready (`windows_status::report_startup_failure`)
shows the error in a dialog with the `pom.log` path and exits with
`STARTUP_FAILED_EXIT_CODE`, which is not relaunched: the GUI binary has no
console, and retrying it every second was an invisible loop. The WebView2 is
built without a URL and loads the interface only after the certificate handler
is registered; the first navigation used to meet the local certificate before
the handler existed, so without the CA trusted no interface appeared.
`pom undeploy` writes a persistent block to prevent automatic resumptions of a
troubled deployment.

## src/ subfolders

- `home_statement.rs` - home statements: a compact token
  (`<slug>-home-network/v1`) signed by a node's home principal naming the node,
  which a network that charges visitors uses as the visitor's account
  (`net:<principal key>`). Self-signed by a principal (a day); issued to an
  admin or admitted, unbanned worker (a day) at home by
  `POST /api/internal/home-statement` and while visiting through the lobby
  (`LobbyRequest::HomeStatement`); `spawn_keeper` keeps it in `pom.db`. See
  `docs/subsystems/payments.md`.
- `payments/` - prepaid credit for visitor charging: the x402 core
  (`book.rs` balances and holds, `ledger.rs` the `x402_*` tables, `pricing.rs`,
  `x402.rs` the gate and the 402 envelope, `account.rs` account ids) and
  `runtime.rs` (the process-wide book, settlement, leases with their expiry and
  return, the Payments and Credit routes, credit requests, income by cycle).
  See `docs/subsystems/payments.md`.
- `relay_pass.rs` - relay passes: the admin-signed token a visitor's relay
  admits by, naming the network, the relay URL and an expiry, never its
  holder; it shares the compact-JWT helpers of `membership.rs`
  (`sign_compact`/`open_compact`) under a header of its own, so no other
  credential of the node can stand in for it.
  `PassLedger` binds a pass to the first endpoint that used it. Design:
  `docs/superpowers/specs/2026-10-23-anonymous-visitor-relays-design.md`.
- `initial_ports.rs` - selection of available gateway, inference, P2P, QUIC
  and endpoint/relay ports: on the first boot, and on every desktop boot whose
  saved ports are busy.
- `network/` - P2P UDP + iroh/pkarr. See `crates/node/src/network/AGENTS.md`.
- `routing/` - the pipeline planner. See `crates/node/src/routing/AGENTS.md`.
- `utils/` - config, respawn, sysmon. See `crates/node/src/utils/AGENTS.md`.
- `models/` - model profiles and the GGUF catalog: `model.rs`
  (`ModelProfile`, `LayerAssignment`), `catalog.rs` (scan of
  `model_dirs`; the fast scan publishes roots and files without computing a
  SHA-256 of whole models, leaving the `pom_id` validation to the enrichment),
  the engine's `gguf` module (header/tensor table reader, in `llama-engine`), `plan.rs`
  (slicing by budget/size), `splitter.rs` (split and merge),
  `lastslice.rs` (slice annotated with the Pending/Serving state),
  `ollama.rs` (`OllamaClient`), `provider.rs` (provider-agnostic contract) and
  `huggingface.rs` (`HuggingFaceProvider`, native HTTP).
- `inference/` - the Rust server and the wire format: `infer_server/`
  (inference routes, local scheduler + `should_draft`/`kv_can_shift`), `runtime.rs`
  (`NodeRuntime`/`NodeConfig`, in-process supervision + slice annotation),
  `wire.rs` (single initial frame `[len][JSON][items][tensor]`, f16/f8/i4
  groupwise and validated batch), `relay.rs` (chain relay + grouping by next hop),
  `prefill.rs`, `llm.rs`, `scheduler.rs`, `session.rs`, `spec_lab.rs`, `mtp.rs` +
  `llama_mtp_shim.cpp` (multi-token prediction through the model's `nextn` block -
  another mechanism, and another key, than the lookup speculation).
- `backend/` - HTTP and state: `gateway/` (`start_gateway_with_ready`, the
  `AdminAuth` boundary for `/api/ui/**` and `/admin/**`, and the port preflight),
  `generate_stream_with_stops` and the aggregated summary of TTFT, prefill,
  generation and total), `webapp.rs` (serves the UI from disk), `webui/`
  (the `/api/ui/*` routes), `auth.rs` (`ApiKeyAuth`, connection key), `admin.rs`,
  `deploy/`, `transfer.rs` (slices over HTTP Range), `devupdate.rs`
  (update/restart), `openai.rs` (OpenAI-compatible routes), `messages.rs`,
  `reqlog.rs`, `session.rs`, `tool_call.rs`.

- `macos_status.rs` and `macos_status.m` - the macOS-specific bridge for the bar
  item, the compact popover and the WebKit window; they carry no credentials and
  do not implement a parallel API.
- `windows_status.rs` - the WebView2 window and Windows tray, with the testable
  policy of hiding to the notification area on close and really quitting.
- `trust_store.rs` - puts the local CA (`network/web_ca.rs`) in the system
  trust store: the macOS login keychain (`security add-trusted-cert`, the
  system asks for the password), the Windows current user's root store
  (`certutil -user -addstore Root`, Windows' own confirmation) and on Linux
  only the user's NSS databases of Chrome and Firefox (`certutil`, no
  prompt). The Linux system store is shared by every user of the machine, so
  it is used only with `--trust-ca-system-wide`, under `pkexec`
  (`update-ca-certificates`/`update-ca-trust`); without the flag nothing asks
  for root and `state` ignores that store.
  `auto_install` runs only at the start of the Linux desktop shell (not macOS
  nor Windows, whose stores always show a dialog; there only the Preferences
  button installs it) and never asks
  again for a CA the person refused (`.pom-ca.declined`); `install` is also
  behind `POST /api/ui/tls/ca/install` (`backend/webui/https.rs`).
- The three native windows load `https://127.0.0.1` (`main::gateway_url`,
  plain `http` only when TLS could not start) and accept, besides a CA the
  system trusts, exactly the certificate of the persisted web key on loopback:
  WebKitGTK through `load-failed-with-tls-errors` +
  `allow_tls_certificate_for_host`, WebView2 through
  `ServerCertificateErrorDetected` (`webview2-com`), WKWebView and the gateway
  probe's `NSURLSession` through their authentication challenge, which asks
  Rust (`pom_macos_is_local_web_certificate`).
- `linux_window.rs` - the WebKitGTK window of the `desktop` feature (the
  AppImage). The view is built into the window's GTK box (`build_gtk`), not as
  an X11 child window, which painted nothing - and does not exist under
  Wayland. Closing the window ends the process; `show_running` opens a window
  on a POM already running from the same root. `available` is false with
  `POM_HEADLESS` on or with neither `DISPLAY` nor `WAYLAND_DISPLAY`: then
  `main` runs the service with no window, as a server build does.

`profile.rs` is the single source of the node's persisted profile (`admin`,
`worker` or `visitor`) and of the visibility/promotion capabilities and deployment
management. `ProfileAction::ManageDeployment` limits adding a machine and
undeploying to the `admin` profile; removing one's own machine stays a local
action of the other profiles. The profile does not replace `Role`, which keeps
describing authentication and topology.

`machine_backup.rs` is the sealed machine backup (Argon2id +
XChaCha20-Poly1305, `version: 1`, header bound as associated data, KDF
costs capped on open): the node key, the own network's authority and shared
database, the connection key, name and settings; `write_restored` puts them
back with a card one `seq` newer. Routes in `backend/webui/backup.rs`.

`network_authority.rs` is what a network is and who governs it (spec
`docs/superpowers/specs/2026-12-20-network-key-identity-design.md`; the trust
chain file `admin_trust.rs` it replaced is gone): `NetworkKey` (the
principal's key; `NetworkId::of_key` is the old anchor fingerprint's value,
and `memberships::NetworkId` is that same id), `AdminRoster` (the admins
besides the principal, signed by the key, highest `seq` wins), `NetworkCard`
(the public name, organization and three questions, signed by the key, never
an address), `AuthorityDocument` with the free checks (`is_admin_key`,
`control_issuer_is_admin`, `effective_authority`; the principal is matched by
its key alone, a roster admin by its whole entry), the v2 `ControlEnvelope`
(`net` + `roster_seq`; a receiver behind gets `RosterBehind`) and
`NetworkAuthority`, the persisted state (`found`, `adopt`, `reconcile`,
`adopt_roster`, `adopt_card`, `refresh_card`, `add_admin`, `remove_admin`,
`version` = `<roster seq>.<card seq>`). The own network's file is
`.<slug>-authority.json` (`config::authority_path`, `$POM_AUTHORITY`); a
membership's is `networks/<id>/authority.json`. At startup
`retire_old_trust_files` removes the old chain and its ledgers, and
`ensure_own_network` founds the own network on the node key and signs its
card from the saved settings. A saved card that no longer verifies is
dropped on load (`load_or_empty`) and the roster kept, so that signing
replaces it; a roster that does not verify refuses the whole file. It also keeps the local replay ledger
beside the file (`<file>.replay.json`) and writes through `persist_json`
(temporary file and rename). The revocation and vouch ledgers were deleted
with the network key identity: a ban is a status of the admission row in
the admins' shared database, and a member asks an admin about a caller
(`Network::is_member_key`).

`network_db.rs` is what the admins of one network share (same spec, 4.6;
opened and synced by `backend/webui/network_sync.rs`): one SQLite file per network and per admin,
one `rows` table of signed rows (`SharedRow`: table, key, JSON value,
`updated_at` in ms, author, signature). `may_write` is the rule - the
admission list any admin's, `roster`/`card`/`settings`/`sidecar_links` the
principal's; `verify_row` adds the signature and refuses a row from the
future; `merge` keeps the newer per key, the author key breaking ties;
`digest`, `versions`, `newer_than`, `wanted_from` and `rows_for` drive the
exchange. `local_seen` holds this admin's own `last_seen_at`, never synced.
Typed access: `admissions`, `set_admission`, `singleton`, `set_singleton`,
`sidecar_links`, `set_sidecar_links` (a removed link, like a removed
admission, is written as `null`). `SharedStore` is one admin's handle: the
database, the network's live authority and this node's key; it writes the
admission list a `NetworkChat` holds (`store_admissions`), the sidecar links
and, on the principal, the roster and card rows (`publish_principal_state`),
queues what it wrote for the sync (`take_outbox`) and merges another
admin's rows, adopting a newer roster or card first (`merge`).

`memberships.rs` holds the networks a node joined besides its own (spec
`docs/superpowers/specs/2026-11-28-multi-network-membership-design.md`):
`RemoteMembership` (network id = the network key's id, role
`visitor`/`worker`, that network's connection key and settings, delegation,
quotas), the join rules (`check_join`: never the own network, one membership
per network), the delegation limit and the labels that disambiguate
colliding names. `Config.memberships` persists them; each one's roster and card
lives under `<root>/networks/<id>/`. At startup `webui::standby::migrate_into_memberships`
moves a node saved by an earlier release (own network in standby) onto them;
it runs on a copy of the config, and a standby file it cannot read is left in
place with a warning instead of stopping the start. `NodeProfile` and
`EnrollmentRole` still read the names before the 2026-10-17 rename (`node`,
`infer`) and write only `worker`/`visitor`.
Work in progress on `feat/multi-network-membership`: nothing runs a remote
membership yet (plan phases 2-3).

`frame/v1-batch` is the official inference contract, and released nodes speak it:
change it only in ways they still read (an optional field, a new capability
announced beside it), never by breaking it (root `AGENTS.md`, compatibility
policy). The v1/v2 formats from before the launch never shipped and get no
fallback or adapter.

The startup creates the `NetworkChat` next to the `Discovery`, using its own
endpoint protocol (ALPN) separate from the inference tunnel. The `GatewayState` shares the service
with the `/api/ui/network-chat` routes; the cluster policy is applied by the
`network_chat_policy` ratchet.

`src/plugins.rs` manages licensed plugins and independent local installs.
`BUNDLED_PLUGINS` (today the Hugging Face plugin) are kept installed and current
by `spawn_bundled_plugins` (started in `main.rs`): 20 s after start, then every 6 h
(15 min after a failure), `ensure_bundled_plugin` registers the public repository,
refreshes it and installs its newest non-prerelease release for this platform,
silently. It skips a code held by a license, a local build or another repository,
and one the operator uninstalled (`plugin_bundled_declined:<code>`, written by
`deactivate`).

`PluginManager` creates a `PluginRuntime` for codes granted by a license or when a
local GitHub release is installed. Licensed runtimes persist in
`plugin_license:<code>` and keep their license/heartbeat cycle. Every persisted
install carries the machine fingerprint; without `/etc/machine-id` its machine
component is `stored_machine_id` (`.<slug>-machine-id` in the project root), so a
recreated container keeps its plugins. Registered GitHub
repositories live in `plugin_github_repositories` in the `pom.db`; the POM reads a
`manifest.json` at the root or, in its absence, a `ui/manifest.json` of the
`pom-plugin-ui/v1` contract, always directly from GitHub and without consulting the
license server or checking `requires_license`. That second form uses the release
manifests `pom-plugin-<os>-<arch>.json` to discover and validate the binary. A
public install persists separately in `plugin_public_install:<code>`, without a
lease or `licensed_plugins`. The repository's manifest declares `plugin_code`, ABI,
features, preferences, optional screenshots and the asset names per platform; the
operator chooses which release to install. `GithubRepository` also carries
`description` per language and `screenshot_urls` already resolved to
`raw.githubusercontent.com/<owner>/<repo>/HEAD/<path>`, which the browser loads
directly from GitHub. Saving preferences creates the missing absolute storage
directory and sends the host the native `host.event` (`preferences.changed`, the
`pom-plugin-events/v1` envelope assembled by `plugin_event_envelope`).
`PluginManager::publish_event` keeps node events in a short queue
(`GET /api/ui/plugins/events`) and delivers them through `host.event` to every
running host: `deployment.started` comes from the deploy and redeploy handlers,
`model.serving`/`model.stopped` from `spawn_serving_watcher`. `plugin.installed`/`plugin.updated`/`plugin.removed` come
from `spawn_installed_watcher` (a 5 s diff of `installed_summaries`, so every
install path is covered), and `plugin_host_api::plugins` serves the same summary
to plugins at `GET /api/plugin-host/plugins`. `PluginManager::send_plugin_message`
(`POST /api/plugin-host/message`) delivers `plugin.message` to one running
target only, natively and in the queue with that `target`; `plugin_confirm`
(`POST /api/plugin-host/notify`) queues a `plugin.notice` the interface shows
in the bell, with optional confirmation buttons (`actions`,
`expires_in_s`) kept in `PluginManager.confirms` (`Confirms`, open ids also
persisted per plugin and flushed as `expired` when the host starts after a
node restart; operator session only) until the first
`answer_notice` (`POST /api/ui/notifications/:id/answer`,
`plugins::answer_plugin_notice`) or the expiry task delivers
`notification.answer` to the plugin. `POST /api/plugin-host/event` forwards a
plugin's event to its open MCP sessions (`McpSessions::publish`) and, with
`notify`, raises the notice too; `POST /api/plugin-host/tools/call` calls
another plugin's tool through `plugin_tools::call` with `caller_plugin` set
(its own tools are 409). `plugin_host_api::routes` is every `host_api` route; on Unix
`main` also serves it on `<project root>/.pom-host-api.sock` (0600,
`spawn_unix_server`), named to plugins as `host_api.socket_path`. Each install state keeps the release's `sandbox` declaration
(`PluginStatus.sandbox`, the running artifact's: a development build wins);
`sandbox_enforced` is `true` once the running host reported a level. On Windows
`sandbox_launch` adds the plugin's AppContainer and grants record
(`<data dir>/<code>.sandbox-grants.json`) to the policy and moves the database
to `<data dir>/<code>.sandbox/` (`database_beside_home`: granted read and
write, with a directory junction `<code>` to the home, since every plugin
derives its home as `<folder of POM_PLUGIN_DB>/<code>`; `POM_PLUGIN_DB` names
the new path; `unsandboxed_database` finds it for a later unsandboxed start); before the host starts,
`plugin_sandbox_windows::prepare` creates the AppContainer profile and grants
its folders (outside the 30 s the node waits for `ready`: a first grant walks
the whole folder), and `ensure_loopback` asks through UAC
(`pom.exe --plugin-loopback-helper <name>`: the loopback exemption and POM's
inbound loopback permit; one prompt at a time, a declined plugin not asked
again for 10 minutes; `<code>.sandbox-grants.loopback` marks it done, since the
permit cannot be read without an administrator) and refuses the start
(`sandbox_unavailable:`) without them; `deactivate` then
`forget_sandbox` revokes the grants and deletes the profile. An install
starts the new host through `start_host_in` with the release's own `sandbox`,
because `start_host` reads the stored state, which still names the previous
artifact at that point (a fresh GitHub install used to run unsandboxed until the
node restarted). The same states keep the release's `tools` section
(`enterprise_protocol::PluginTools`, from the release manifest, the GitHub manifest or the development source's `manifest.json`/`release/manifest.json`); install and the
development rebuild refuse a section that fails `PluginTools::validate`. `PluginManager::acp_agents` merges the live `acp_agent`
services with the ones saved under `plugin_acp_agents:<code>` for stopped
on-demand plugins (`plugin_services::chat_agents`); `deactivate` forgets them. `plugin_ui::chat_agents`
serves them at `GET /api/ui/chat/agents` (empty for a user session), and
every agent plugin seen is noted in `user_session::agent_plugins`, which keeps
its proxy off the demonstration user surface. `process_memory.rs` sums `VmRSS` over a
process tree from `/proc` (Linux; `None` elsewhere) for the `memory_bytes` of
running plugins in `GET /api/ui/plugins/ui` (`PluginManager::memory_bytes`,
`PluginHost::pid`). Batch license
activation validates once, then activates/installs each granted code separately.
Plugin features come from the manifest, NOT from the license. The server's public
catalog remains the commercial storefront; `GET /api/ui/plugins` publishes the local
states the node knows.
`PersistedPluginState.installed_release_id` (JSON key `plugin_release_id`, kept for
compatibility) only advances when a download is actually installed
(`activate_and_install`/`apply_update`) - the heartbeat does not write into it, it
only uses its own `release_changed`/`available_release_id` to trigger
`detect_update` and feed `status.available_update` (2026-09-21: the heartbeat wrote
there directly and corrupted the base `detect_update` compares against the manifest,
making "Update" never show the real update). `PluginStatus.update_checked_at` only
advances when the manifest query finishes successfully; `installed_at` only advances
when the host is ready after an install or an apply. `active` means a ready host,
not just a valid license; `state` preserves the license validity and
`installation_error` publishes the actionable install/handshake failure, persisted
per plugin. Those fields have `serde(default)` for existing states and are not
derived from `last_success_at`, which the heartbeat updates. `public_install`
identifies a GitHub host without a lease and `PluginStatus.licensed_plugins` stays
empty in that case. `PluginStatus.license_expires_at` is the LICENSE validity
(`GET /v1/licenses/status`, queried in `restore()` and on the manual "Update" click
through `refresh_license_status`), never the technical `lease_expires_at` -
confusing the two already leaked into the UI once, see
`docs/subsystems/enterprise-licensing.md`. GitHub repositories are an independent
local source: `plugin_github.rs` validates the root manifest or the UI manifest
`ui/manifest.json`, the ABI, the target, the SHA-256 digest and the size of the
selected asset. Installing the chosen release does not query the catalog or the
license server and creates no lease; a local `plugin_code` conflict with a licensed
installation prevents a host from being replaced silently.
`src/plugin_dev.rs` discovers direct child sources under
`/opt/pom/dev-plugins` whose names match `pom-plugin-*`; it derives each
`plugin_code` from valid, agreeing root/UI manifests and rejects unsafe codes.
It canonicalizes source and build roots before checking that neither contains
the other, including macOS paths that resolve through `/private`. It validates
the package's single `cdylib`, then runs fixed `cargo metadata`/`cargo build`
arguments. Cargo artifacts go to
`<project_root>/.pom-dev-plugin-builds/<repository>`, outside the source mount,
so read-only source binds work. The cluster development image exposes Cargo to
its non-root node user and points `CARGO_HOME` to a writable cache in the
project data volume.
PrincipalOnly routes work only with `POM_DEV_MODE=1`; a build may install a local
plugin without a license or prior installation,
persisting its binary and state in `plugin_dev_install:<code>` without granting
licensed features. If a licensed or GitHub installation already exists, the
local artifact replaces its binary without changing entitlement. The flow
restarts only the plugin host and does not query GitHub/licenses or restart the
node.
The manifest's optional preferences are kept locally by
`plugin_preferences:<code>`, outside the snapshot/license.
The `PluginStatus` also publishes the expiry, the granted plugins, candidates with
an eligible release and authenticated usage per `plugin_code`, preserved from
validation/activation/heartbeat. `GET /api/ui/plugins` is open to every profile;
that JSON does not include license tokens. The commercial catalog stays public and
separate. Every SUCCESSFUL heartbeat updates the license validity and calls
`ensure_host_running` (the same logic as the boot restore): if that plugin's host is
`None`, it tries to bring it up again without waiting for a full restart of the
`pom` process. Only a host that completes the handshake makes `PluginStatus.active`
true; a failure keeps the license state separate and publishes `installation_error`,
which the Plugins screen shows. `ingest_audit_event` logs a warning when it drops an
event for lack of a host.

The boot restore (`PluginRuntime::restore`) is a concurrent task that overwrites the
in-memory state with the database's and may reattach the host on its own. That is why
`from_catalog` takes `restore_on_boot`: production passes `true`, and the test
constructors pass `false`. A test that builds state by hand loses the race against it
in a non-deterministic way - that is what made
`heartbeat_success_restarts_the_stopped_plugin_host` fail sometimes for a missing
`plugin_path`, sometimes for a host revived after the revocation.

On-demand plugins (`lifecycle: "on_demand"` in the `ui.manifest`, see
`docs/subsystems/plugins-ui.md`) do not get their host started at boot, by the
heartbeat or by restore: `PluginRuntime::on_demand()` reads the flag from the
last manifest saved in `plugin_ui_manifest:<code>`, and `open_on_demand` /
`close_on_demand` start and stop only the process, without touching the license
or the installation. `close_on_demand` also stops a resident plugin (all but
`ALWAYS_ON_PLUGINS`), marking it `operator_stopped` in memory so boot, the
heartbeat and restore leave it down (`stopped_by_choice`) until
`open_on_demand` or the next start of POM. While the host is stopped, `ui_manifest()` returns the saved
manifest so the menu keeps listing the plugin, and the assets route serves
the i18n catalogs and the menu icon (`PluginUiManifest::shell_assets`) from
the copy kept in `plugin_ui_asset:<code>:<path>`: written from every live
`ui.asset` answer and, once per manifest, copied from the running host. The plugin's own manifest decides
the flag, never a list in the code.

`plugin_host.rs` (`PluginHost`) is the `pom`'s only adapter to the auxiliary
process `pom-plugin-host` - it already supports several concurrent instances, one
per active plugin. `PluginHost::start` passes the `plugin_code` to the auxiliary
binary, which resolves `pom_<plugin_code>_plugin_v1` and uses `POM_PLUGIN_DB`.
`PluginRuntime::plugin_database_path` derives the file from the POM's database
directory: `enterprise` gets `logs.db` (in Docker, `/data/logs.db`) and other
plugins get `<plugin_code>.db`; there is no separate Enterprise volume or
variable. The host uses `kill_on_drop` and kills the process explicitly when the
`ready` handshake fails or exceeds the 30 s timeout - without that, a slow
handshake (a machine still recovering from an OOM) left `pom-plugin-host` orphaned
in the OS while the `PluginRuntime` stayed without a host, and the audit fell to
the legacy fallback with no warning. The host keeps a persistent stdout reader and
correlates answers by request ID; a timeout removes only the pending record, and a
late answer is consumed without shifting the next call's frame.
`enterprise_p2p.rs` signs fingerprint proofs by nonce (a generic use, not specific
to one plugin). The `GatewayState` exposes the `PluginManager` to the backend,
`webui` publishes list/activation/per-plugin update and `reqlog` routes events and
queries to the `enterprise` plugin specifically. Both sides of the IPC use the
shared limit `enterprise_protocol::MAX_IPC_FRAME_BYTES` of 16 MiB.

`src/plugin_tools.rs` is the registry of the MCP tools plugins declare in their
release manifest (`tools`, persisted with the plugin's state): `groups` lists the
active plugins' tools by code, and `call` resolves `<code>.<name>` (split on the
first `.`), starts an on-demand plugin if needed and forwards the call as
`rpc.tools.call` with `params {name, arguments}`, `profile` and, for a plugin
caller, `caller_plugin` (10 s timeout, the `rpc.tools.call` IPC query also 10 s through `query_audit_with_timeout` while other host queries keep 3 s; 1 MiB limit on the serialized content; a
reply that is not `{content}` becomes one text block). `call` returns a
`ToolOutput {content, is_error}` (the plugin's blocks verbatim and its own
`is_error` flag); `ToolError` is only the node's side: not found, not running,
timeout, failed. `PluginManager::tools_changed()` fires on activation,
deactivation, update, installation and a failed heartbeat (which may stop the host).

`plugin_tools::all_groups` adds the remote MCP servers' groups
(`src/mcp_servers.rs`, `GatewayState.mcp_servers`) to the plugins' ones, and
`call` sends a `mcp-<id>.<name>` tool to that server (`call_remote`, traced
with source `mcp:<code>`). `src/web_tools.rs` is `pom.fetch` and
`pom.web_search` (public addresses only, `utils/public_ip.rs`), and `src/workspace_view.rs` the
Chat's file viewer links. See `docs/subsystems/mcp-servers.md`.

`src/providers/` and `src/provider_secrets.rs` are the commercial model
providers: per-owner API keys sealed with a key derived from the node
identity, `<model>@<provider>` entries in `/v1/models`, chat requests sent
from this node only and never logged, and the fallback model for when POM
serves nothing; `GatewayState.providers` holds them. See
`docs/subsystems/providers.md`.

`src/mcp.rs` is the node's MCP server at `/mcp` (`GET`/`POST`/`DELETE`, merged
in `gateway/http.rs`), built on the official Rust SDK `rmcp` (streamable HTTP,
`LocalSessionManager`, 30 min idle expiry). `mcp_route` checks
`auth::PluginToolsAuth` (a key minted with `plugin_tools`, or the operator's
panel session through `plugins::operator_panel_request`; never the connection
key, an inference-only key or another node, `local_only`; `/mcp` is on the
gate's pipeline/public list so a harness key reaches it),
puts the `GatewayState` in the request extensions and hands the request to the
one `StreamableHttpService` kept in `GatewayState.mcp` (`McpSessions`). Each
session is a `PomMcp` handler with its own open-plugin set and peer: a new
session lists only `pom.plugins`, `pom.open_plugin`, `pom.close_plugin`,
`pom.plugin_tools {code}` (describes a plugin's tools and schemas, opens
nothing) and `pom.ask_user` (a question to this machine's operator in the bell and the Chat, options, `multiple`, `allow_text`, waits up to 110 s and is re-waited by `notice_id`; `PluginManager::ask_user`/`wait_answer`, origin `CORE_NOTICE_ORIGIN`) and `pom.call {tool, arguments}` (runs `<code>.<name>` through the
same `run_plugin_tool` as a direct call, without opening the plugin; `pom.*`
refused), for clients that do not refresh tools on `list_changed`, and
`pom.read_file {path, start_line?, end_line?}`, which reads a text file of
`workspace_root` through `src/workspace_files.rs` (`resolve`: relative or
absolute inside the workspace, no `..`, canonicalized and still inside, no
secret-looking component; `read`: no binary, 16 MiB cap, numbered lines,
256 KiB per answer); `edit`, behind `pom.edit_file`: the same
rules, then a string replaced once - it must be unique - or everywhere with
`replace_all`; `write`, behind `pom.write_file`: a new text file and its
missing folders, `resolve_new` applying the same rules to the deepest folder
that exists, an existing file only with `overwrite` and through `resolve`),
`pom.list_models`, the `/v1/models` rows from
`openai::model_rows` as text lines, `pom.fetch`/`pom.web_search`
(`web_tools.rs`) and `pom.list_mcp_servers`/`pom.add_mcp_server`/
`pom.remove_mcp_server` (the closed groups, with their tools, are listed in
`pom.open_plugin`'s description by `list_tools`), the last two only for a request
`auth::PluginToolsAuth` marked `auth::PanelOperator` (`from_operator`)).
`McpSessions::tools_changed` tells every live session the list changed (a
remote MCP server added, changed or removed). The built-in
tool descriptions guide clients from `pom.plugins` to either `pom.open_plugin`
(for clients that refresh) or `pom.plugin_tools` + `pom.call` (any client).
Opening a plugin (the tool, `?plugins=a,b` on `initialize`, or calling one of
its tools) adds its `<code>.<name>` tools and sends `tools/list_changed`, as
does `tools_changed` for every session with an open plugin. Tool and node
errors are `isError` results with the reason text; `destructive` becomes
`annotations.destructiveHint`. `McpSessions::publish(plugin, kind, payload)`
sends a `notifications/message` (`logger` = plugin, `data {plugin, type, payload}`) to
the sessions that have the plugin open; failed sends are dropped. Only the
protocol versions with an `initialize` handshake (up to 2025-11-25) are
offered, since the open set lives in the session. `Caller.profile` is this
node's own profile (the API key carries none). An open set keeps a stopped
plugin's code, so its tools come back when it restarts. Notifications are
spawned with a 2 s timeout and dropped on timeout.

`src/plugin_ui.rs` is the interface provided by plugins: it validates the
`pom-plugin-ui/v1` manifest a plugin returns in the `query` operation's
`ui.manifest` (`PluginUiManifest::parse`, `validate_catalog` for the i18n
catalogs), and serves `GET /api/ui/plugins/ui` (only active plugins with a valid
manifest) and `GET /api/ui/plugins/:code/assets/*path` (only listed assets, via
`ui.asset`). The manifest accepts `surface`: `"app"` (the default) pins the
plugin as an app icon in the dock/Pieces, `"service"` keeps the process running
but hides the app icon (the shell draws a settings gear for it); `service`
requires `lifecycle: "resident"` - the parser refuses `surface: "service"`
with `lifecycle: "on_demand"`. The manifest may declare `icon_image` as the menu's PNG,
`documentation` with guides and Markdown reference under `docs/`, `description`
per language, `screenshots` (repository paths or `https://`, never served by the
node) and `menu[].children` for submenus; MIME types and declarations are checked
before serving.
Menus and routes accept `roles` and `profiles` as validated metadata preserved in
the manifest; the POM frontend does not use them to restrict plugins, which are
available in every profile. The POM's native access restrictions stay independent.
`PluginRuntime::ui_manifest` reuses `query_audit`. The full contract is in
`docs/subsystems/plugins-ui.md`.

Every plugin host receives the node's context through the `query` operation's
`host.configure`: `{"gateway": {"openai_base_url", "api_key"}, "mcp?": {"url", "api_key"}, "workspace_root": "..."}`.
`workspace_root` is the absolute writable root shared by projects and plugins'
namespaced dynamic data. `plugins::spawn_host_context` (started in `main.rs` when
the gateway is assembled) assembles that JSON with
`http://127.0.0.1:<gateway_port>/v1` and the node's chat key
(`admin::node_chat_key`, the same one the interface's Chat uses, because it is the
only key class a node without authority registers on the principal). For the
plugins whose installed release asks for it (`sandbox.mcp`, `PluginManager::mcp_requests`; revoked by `admin::revoke_plugin_mcp_key` when it no longer does) it also provisions a
dedicated `plugin_tools` key and a loopback `/mcp` URL; `plugin_host_context`
selects only the key for the matching plugin, leaving the shared model key
inference-only. It stores the secrets in `local_secrets`, never returns them by
RPC, and re-evaluates the context every 10 min, or every 30 s while a key does
not come out, and at once when a plugin is installed, updated or removed
(`PluginManager::tools_changed`).
`PluginManager::set_host_context` re-delivers it to running hosts when the context
changes, and `PluginRuntime::start_host` hands it to every host that comes up. A
plugin that does not know the operation answers an error, and that is ignored. None
of this goes by environment variable or argv.

`src/plugin_proxy.rs` is the reverse proxy `/api/ui/plugins/:code/proxy/*` of the
web interfaces a plugin serves on loopback: it asks the host `ui.upstream`
(`{"status":"ready","port","token"}`), forwards HTTP in streaming and upgrades
(WebSocket; that is why `serve.rs` uses `serve_connection_with_upgrades`) to
`127.0.0.1:<port>` with `x-pom-plugin-token` and `x-forwarded-prefix`, and never
passes a cookie, `Authorization` or `x-pom-access-token` nor accepts a `Set-Cookie`
from the plugin. The authorization is the administrative surface's (open to every
profile), cross-site forgery is blocked by `same_origin`, and calls between nodes
are refused.

`src/plugin_services.rs` covers what a plugin offers to the cluster: it
validates the optional `host.services` answer of every running plugin into
`NodeInfo.plugin_services` (5 s cache, drawn by the dashboard next to the
machine) and serves `POST /api/internal/plugins/:code/peer/:op`, which forwards
a signed call from a live peer to the plugin's `peer.<op>` operation together
with the caller (`node_id`, `head`). A call without the signed envelope is
refused. A service of kind `inference` may also list the `routes` it serves
beyond generation (`POST /v1/engines/:code/*path`, `src/inference/plugin_engine_route.rs`) and the GGUF
`architectures` its engine runs and the POM deployment settings that apply to
it (`pom_settings`, checked against `POM_SETTINGS`: `prefill_max_inflight_chunks`,
`hidden_state_dtype`, `inference_role`). See `docs/subsystems/plugins-ui.md`, "Services
a plugin offers to the cluster", and `src/inference/plugin_engine.rs` for how
an inference service replaces llama.cpp on a deployment.

`src/rag.rs` is transparent retrieval for `/v1/chat/completions`: it finds
the ready `rag` service of the network (15 s cache, peers asked behind the
request), calls that plugin's `peer.search` within `POM_RAG_TIMEOUT_MS`
(300 ms) along the measured gateway route
(`GatewayState::control_post_json_routed`), and appends the passages after the
conversation. With `"rag": true` it may first run short generations of its own
on the pipeline: a typed yes-or-no decision on whether documents are needed
(reusing `decisions.rs`) and, for a long message, its search terms; both take a
KV session per hop. The retain boundary at the end of the conversation travels as a
label-less `DecisionProbe`, so the prefix cache keeps the conversation and
never the passages. Any failure leaves the request untouched. See
`docs/subsystems/plugins-ui.md`, "Transparent retrieval (RAG)".

`src/pom_core_update.rs` is deliberately SEPARATE from `src/plugins.rs`: the
update of POM itself is not a plugin and needs no license. `PomCoreUpdater`
reads the GitHub releases of the POM repository (the site's listing as
fallback), picks this build's asset (`Target`, `Install`), compares tags with
`POM_RELEASE_VERSION` from `build.rs`, and on an explicit confirmation from the
UI downloads, verifies and unpacks the asset next to the installation and hands
the swap and restart to `pom-plugin-host --apply-update`
(`crates/plugin-host/src/update.rs`). The contract is in
`docs/subsystems/enterprise-licensing.md`, "POM updates".

## Links

- **Depends on**: `routing-contract` and `brand` (sibling crates) and
  `llama-engine` (repository `pom-plugin-llama.cpp`, a git dependency);
  `config` is an internal module of `node`.
- **Called by**: nobody (it is the binary). The inference server and the splitter
  are Rust, in-process.

## Defects noted

- **A development rebuild on the host strands its instances' plugin.** An instance's
  plugin files are symlinks to the host's (`instances.rs`, the links made at creation),
  but each instance keeps its own `plugin_path`. Installing a development artifact on
  the host removes the previous `dev-*.so` (`plugins.rs`, the end of
  `install_development_artifact_inner` and of the public install), so an instance that
  still names that file fails to start the plugin ("the plugin file does not exist",
  then "plugin host ready handshake failed: ... unexpected end of file") until the
  plugin is rebuilt on the instance too. Seen 2026-12-05 with the Strata plugin on a
  machine with one instance.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.