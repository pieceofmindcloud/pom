# pom-plugin-jupyter - Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A POM plugin that serves Jupyter Notebook on a member's machine, with notebooks on that machine's disk, and runs the kernels in isolated sessions on a GPU machine an admin lends, always through an admin proxy.

**Architecture:** One plugin, two sides. Client side: a pinned local Jupyter Server in gateway mode, shown through `ui.upstream`, whose gateway URL is a loopback emulator of the Jupyter Gateway kernel API that relays to `peer.relay` on an admin. Admin: checks the lending policy and forwards to the GPU machine. GPU side: per-session working copies, `ipykernel` processes under a stacked Landlock/seccomp layer (or rootless containers), a ZMQ bridge served as long-poll peer ops, per-card leases reported to the node, usage records.

**Tech Stack:** Rust `cdylib` from the `creating-pom-plugins` template; `zeromq` (pure Rust), `landlock`, `seccompiler`, `ureq`, `rusqlite` (recipe M); `uv` + Python + `notebook` 7 / `jupyter_server` / `ipykernel` downloaded pinned (recipe C); React UI.

**Spec:** `docs/superpowers/specs/2026-12-07-jupyter-remote-gpu-design.md` (POM repository). Depends on `docs/superpowers/plans/2026-12-07-jupyter-gpu-lease-core.md` (task A2) for leases only.

## Global Constraints

- Repository `git@github.com:pieceofmindcloud/pom-plugin-jupyter.git`, checked out next to the other `pom-plugin-*`; `plugin_code` `jupyter`; entry `pom_jupyter_plugin_v1`.
- Scaffold with `.claude/skills/creating-pom-plugins/scripts/new-plugin.sh`; keep every rule in that skill's SKILL.md ("Rules every plugin keeps").
- Release `sandbox`: `{"network": "internet", "listen": "loopback", "gpu": true, "tmp": true}`.
- A visitor never calls the GPU machine: the client calls only admins (`peer.relay`); the GPU side accepts session ops only from `caller.role` `principal`/`admin` (or `caller.local`), with `on_behalf_of` naming the member.
- `query` returns within 3 s: `peer.kernel_recv` holds at most 1 s on the GPU side so the admin hop fits.
- Peer bodies at most 256 KiB: file and message chunks of 192 KiB.
- Session files: `<plugin dir>/sessions/<member node_id>/<session_id>/work` and `.../env`; client work folders under `workspace_root/.jupyter/<name>`.
- Conflict copies are named `<stem> (gpu).<ext>`.
- Container runtime: rootless Podman or rootless Docker only; a rootful socket is refused with the message "Only a rootless container runtime can be used: a rootful one gives this plugin root on the machine."
- Kernels get outbound internet; the host's local network is blocked only where an unprivileged network namespace is available, and the lending screen says which applies.
- Every screen has en and pt-BR strings and a guide.

## Review Focus

- The admin goes away mid-session: the client shows "the admin is unreachable", keeps local files, and resumes on another admin when one is live (B6 test `relay_falls_back_to_another_admin`).
- A notebook writes a 20 GB checkpoint: the session disk cap stops it and the user is told, the GPU machine's disk is not filled (B3 test `disk_cap_stops_writes`).
- Two members pick the same notebook file name: sessions never share a folder (B3 test `sessions_never_share_folders`).
- The user edits a file locally while the kernel rewrites it: both versions are kept (B9 test `conflict_keeps_both`).
- A session idles out while a cell is queued but not running: queued counts as executing, the session stays (B7 test `queued_cell_is_not_idle`).

---

### Task B1: Scaffold the repository

**Files:** the whole template tree in `../pom-plugin-jupyter`; `release/manifest.json` (sandbox above); `ui/manifest.json` (two screens: `jupyter` "Jupyter", all roles; `jupyter-lending` "GPU lending", roles principal/admin/worker); `AGENTS.md`, `README.md`.

- [ ] **Step 1:** `git clone git@github.com:pieceofmindcloud/pom-plugin-jupyter.git ../pom-plugin-jupyter`, then run `new-plugin.sh ../pom-plugin-jupyter --code jupyter --name "Jupyter"` into it.
- [ ] **Step 2:** Edit the manifests as above; remove the demo `rpc.*`.
- [ ] **Step 3:** `scripts/build-ui.sh && POM_UI_REQUIRE_DIST=1 cargo test --locked && cargo clippy --locked --all-targets -- -D warnings && tests/test_ci_plan.sh` all pass.
- [ ] **Step 4:** Commit `scaffold the Jupyter plugin` and push `main`.

### Task B2: Lending policy and admission

**Files:** Create `src/policy.rs`, `src/store.rs` (recipe M, copy `pom-plugin-logs`'s store pattern). Test in `src/policy.rs`.

**Interfaces:**
- Produces:
  - `struct CardPolicy { gpu_id: String, name: String, lent: bool, vram_total_mb: Option<u64>, vram_session_mb: Option<u64>, compute_pct_total: Option<u8>, compute_pct_session: Option<u8> }`
  - `enum Isolation { Sandbox, Container { image: String } }`
  - `struct LendingPolicy { enabled: bool, cards: Vec<CardPolicy>, allowed_roles: Vec<String>, allow: Vec<String>, deny: Vec<String>, max_sessions: u32, ram_total_mb: Option<u64>, ram_session_mb: Option<u64>, cpu_total: Option<f32>, cpu_session: Option<f32>, disk_session_mb: u64, idle_minutes: u32, isolation: Isolation }` (serde, defaults: disabled, roles `["visitor","worker","admin"]`, `max_sessions` 4, `disk_session_mb` 20480, `idle_minutes` 30)
  - `struct SessionRequest { member: String, role: String, cards: Vec<String>, vram_mb: Option<u64>, ram_mb: Option<u64>, cpu: Option<f32> }`
  - `fn admit(p: &LendingPolicy, open: &[SessionRequest], req: &SessionRequest) -> Result<Limits, String>` returning the effective per-session `Limits { vram_mb, compute_pct, ram_mb, cpu, disk_mb }` (request clamped to per-session caps).
  - `Store::{policy, set_policy, usage_insert, usage_close, usage_list}`.

- [ ] **Step 1: Failing tests:** `disabled_refuses`, `role_not_allowed_refuses`, `deny_wins_over_allow`, `card_not_lent_refuses`, `over_total_vram_refuses` (two open sessions of 8 GiB, total 20 GiB, new of 8 GiB refused), `max_sessions_refuses`, `request_is_clamped_to_session_caps`.
- [ ] **Step 2:** `cargo test policy` FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test policy` PASS.
- [ ] **Step 5:** Commit `lending policy and admission`.

### Task B3: Runtime and isolated kernel launch (GPU side)

**Files:** Create `src/runtime.rs` (recipe C: pinned `uv`, a shared env with `ipykernel` and CUDA PyTorch under `<plugin dir>/runtime`), `src/kernel/launch.rs`, `src/kernel/limits.rs`. Integration tests in `tests/launch.rs` (Linux only; skipped with a printed reason when Landlock ABI < 6).

**Interfaces:**
- Consumes: `Limits` (B2).
- Produces:
  - `fn session_dirs(root: &Path, member: &str, session: &str) -> SessionDirs { work, env }` (member and session ids validated `^[A-Za-z0-9_-]{1,128}$`)
  - `fn launch_kernel(dirs: &SessionDirs, conn_file: &Path, cards: &[String], limits: &Limits, iso: &Isolation) -> io::Result<KernelProcess>`
  - `KernelProcess { pid, kill(), interrupt(), wait_nonblocking() }`
  - `fn gpu_controls() -> GpuControls { mps: bool, mig: bool, cgroup_writable: bool, netns: bool }`
- Sandbox layer in `pre_exec`: Landlock read-write `work`, `env`; read-only the shared runtime and the system folders the host's `SYSTEM_READ_ONLY` lists; signal and abstract-socket scopes; seccomp denying `ptrace`, `process_vm_*`; `CUDA_VISIBLE_DEVICES` = card UUIDs; with MPS, `CUDA_MPS_PINNED_DEVICE_MEM_LIMIT` and `CUDA_MPS_ACTIVE_THREAD_PERCENTAGE`; cgroup v2 `memory.max`/`cpu.max` when writable, else a 2 s RSS watchdog that kills over `ram_mb`; disk cap by a watchdog on `work` + `env` size; network namespace when `netns`.
- The per-user env: `uv venv --system-site-packages` on top of the shared env, in `env`.

- [ ] **Step 1: Failing tests:** `sessions_never_share_folders` (two members, same session name -> different paths; `../x` refused), `kernel_cannot_read_sibling_session` (a launched `python -c` reading another session's file fails), `kernel_writes_its_work_folder`, `disk_cap_stops_writes` (cap 10 MiB, child writes 20 MiB, killed and reported `disk_cap`), `only_lent_cards_visible` (env carries the given UUIDs only).
- [ ] **Step 2:** `cargo test --test launch` FAIL.
- [ ] **Step 3:** Implement; the container path is B10.
- [ ] **Step 4:** PASS.
- [ ] **Step 5:** Commit `isolated kernel launch`.

### Task B4: Kernel bridge

**Files:** Create `src/kernel/bridge.rs`; test `tests/bridge.rs` (`#[ignore]` real-ipykernel test plus unit tests on framing).

**Interfaces:**
- Produces:
  - `struct WireMsg { channel: String, frames: Vec<String> }` (frames base64, the Jupyter wire multipart after the `<IDS|MSG>` delimiter, signatures computed with the session key on the GPU side only)
  - `KernelBridge::start(conn: &ConnectionInfo) -> Self`, `send(&self, msgs: Vec<WireMsg>)`, `recv(&self, max_wait: Duration, max_bytes: usize) -> Vec<WireMsg>`, `alive() -> bool`
  - `fn chunk(msg: &WireMsg, max: usize) -> Vec<Chunk>` / `Reassembler`

- [ ] **Step 1: Failing tests:** `chunks_reassemble_large_output` (a 1 MiB frame through 192 KiB chunks), `recv_returns_by_deadline` (empty queue, 1 s), `signature_added_on_send` (HMAC-SHA256 of the frames with the key).
- [ ] **Step 2:** FAIL. **Step 3:** Implement with the `zeromq` crate on a thread the plugin owns. **Step 4:** PASS, and `cargo test --test bridge -- --ignored` executes `1+1` on a real kernel.
- [ ] **Step 5:** Commit `kernel bridge`.

### Task B5: GPU side peer operations

**Files:** Create `src/gpu_side.rs`; modify `src/lib.rs` dispatch.

**Interfaces:**
- Consumes: B2 `admit`, B3 `launch_kernel`, B4 `KernelBridge`.
- Produces (each `peer.<op>`, params always carry `on_behalf_of: {node_id, role}`):
  `offers` -> `{cards:[{gpu_id,name,vram_free_mb}], limits, isolation, network_isolated}`; `session_open {cards, vram_mb?, ram_mb?, cpu?}` -> `{session_id, limits}`; `session_close {session_id}`; `kernel_start {session_id, kernel_name}` -> `{kernel_id}`; `kernel_stop|kernel_interrupt|kernel_restart {kernel_id}`; `kernel_send {kernel_id, msgs}`; `kernel_recv {kernel_id}` -> `{msgs, more}` (hold <= 1 s); `sync_push {session_id, path, offset, data_b64, total, sha256}`; `sync_list {session_id}` -> `[{path,size,sha256,mtime}]`; `sync_pull {session_id, path, offset}` -> `{data_b64, eof}`.

- [ ] **Step 1: Failing tests:** `visitor_caller_is_refused` (`caller.role: "visitor"` -> `{"error": ...}`), `admin_caller_on_behalf_opens_session`, `member_cannot_touch_another_members_session`, `sync_push_rejects_path_escape` (`../`, absolute), `sync_push_verifies_sha256`, `kernel_recv_holds_at_most_one_second`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS. **Step 5:** Commit `GPU side session and kernel operations`.

### Task B6: Admin proxy

**Files:** Create `src/relay.rs`; modify `src/lib.rs`.

**Interfaces:**
- Consumes: `host_api` `POST /peer` (recipe F, copy `pom-plugin-ghostly/src/node_api.rs`), B2 store (the admin keeps the grants it learned from `offers`).
- Produces: `peer.relay {target: node_id, op, params}`: refuses unless this node is principal/admin and `caller` is a live member; sets `params.on_behalf_of = {node_id: caller.node_id, role: caller.role}` (overwriting anything the caller sent); `target == self` runs the GPU side locally. Client helper `fn call_gpu(api: &NodeApi, target: &str, op: &str, params: Value) -> Result<Value, String>` that picks a live admin from `GET /peers` (principal first) and retries the next admin on transport errors.

- [ ] **Step 1: Failing tests:** `relay_on_a_worker_is_refused`, `relay_overwrites_on_behalf_of`, `relay_falls_back_to_another_admin`, `relay_to_self_runs_locally`.
- [ ] **Step 2-4:** FAIL, implement, PASS. **Step 5:** Commit `admin proxy for Jupyter calls`.

### Task B7: Sessions lifecycle, idle, leases, usage

**Files:** Create `src/sessions.rs`; modify `src/gpu_side.rs`.

**Interfaces:**
- Consumes: A2 route `POST /api/plugin-host/gpu/lease {gpu_ids, active}`; B2 `Store::usage_*`.
- Produces: a supervisor thread that every 10 s renews leases for cards with open sessions (and posts `active: false` when the last closes), closes sessions with no execution for `idle_minutes` (execution = a kernel `busy` status or a queued `execute_request`), records usage `{member, role, session_id, cards, started, ended, exec_seconds, peak_vram_mb, peak_ram_mb, bytes_in, bytes_out}`; `peer.usage` (admins) and `rpc.usage` (local screen) list it; `offers` reports `idle_warning_at` per session for the client.

- [ ] **Step 1: Failing tests:** `queued_cell_is_not_idle`, `idle_session_closes_and_records_usage`, `lease_renewed_while_open_and_released_after_close` (with a fake `host_api`).
- [ ] **Step 2-4.** **Step 5:** Commit `session lifecycle, leases and usage`.

### Task B8: Client gateway emulator and local Jupyter Server

**Files:** Create `src/client/gateway.rs` (loopback HTTP + WebSocket server, recipe A), `src/client/server.rs` (recipe B supervisor of `jupyter notebook --ServerApp.ip=127.0.0.1 --GatewayClient.url=http://127.0.0.1:<gw>/ --ServerApp.root_dir=<work folder> --ServerApp.base_url=<x-forwarded-prefix>`), `src/client/runtime.rs` (pinned `uv`, `notebook`, `jupyter_server`); modify `src/lib.rs` (`ui.upstream`, `rpc.client.*`).

**Interfaces:**
- Consumes: B6 `call_gpu`.
- Produces: the Gateway API subset `GET /api/kernelspecs`, `GET|POST /api/kernels`, `GET|DELETE /api/kernels/{id}`, `POST /api/kernels/{id}/interrupt|restart`, `WS /api/kernels/{id}/channels` (v1 JSON protocol, converted to/from `WireMsg`); `rpc.client.status`, `rpc.client.start {target, cards, folder, limits}`, `rpc.client.stop`.

- [ ] **Step 1: Failing tests** with a fake `call_gpu`: `kernelspecs_come_from_offers`, `post_kernel_starts_remote`, `ws_execute_roundtrip` (an `execute_request` goes out, the `execute_reply` comes back on the socket), `gateway_requires_token`.
- [ ] **Step 2-4.** **Step 5:** Commit `client gateway and local Jupyter Server`.

### Task B9: File sync

**Files:** Create `src/client/sync.rs`.

**Interfaces:**
- Produces: `struct SyncIndex` (path -> sha256, size, mtime), `fn plan(local: &SyncIndex, remote: &[RemoteEntry], last: &SyncIndex, ignore: &Ignore, max_file: u64) -> Vec<SyncAction { Push(path) | Pull(path) | Conflict(path) | Skip(path, reason) }>`; a thread that pushes on change (poll every 2 s), pulls every 10 s and on session close, and before close finishes all pulls.

- [ ] **Step 1: Failing tests:** `new_local_file_is_pushed`, `new_remote_file_is_pulled`, `conflict_keeps_both` (both changed -> local kept, remote saved as `name (gpu).ext`), `pomignore_skips`, `oversize_is_skipped_with_reason`.
- [ ] **Step 2-4.** **Step 5:** Commit `file sync`.

### Task B10: Rootless container isolation

**Files:** Create `src/kernel/container.rs`; modify `launch.rs`.

**Interfaces:**
- Produces: `fn detect_runtime() -> Result<ContainerRuntime, String>` (Podman: `podman info --format {{.Host.Security.Rootless}}` is `true`; Docker: `docker info --format {{.SecurityOptions}}` contains `rootless`); the rootful refusal message from Global Constraints; kernel run with `--device nvidia.com/gpu=<uuid>` per card (CDI), `--memory`, `--cpus`, the session `work` and `env` mounted, `--network` slirp/pasta.

- [ ] **Step 1: Failing tests:** `rootful_docker_is_refused` (parsed `info` fixture), `rootless_podman_is_accepted`, `run_args_carry_only_lent_cards_and_limits`.
- [ ] **Step 2-4.** **Step 5:** Commit `rootless container isolation`.

### Task B11: Screens, guides and release

**Files:** `ui/src/screens/Jupyter.tsx` (pick an offered GPU machine through `rpc.client.offers`, folder and quota, then the notebook through the upstream; idle warning banner; "the admin is unreachable" state), `ui/src/screens/Lending.tsx` (per-card lent switch and limits, roles, allow/deny, isolation with the container warning and the network-isolation status, open sessions with "End session", usage table), `i18n/en.json`, `i18n/pt-BR.json`, `docs/` guides with screenshots, `AGENTS.md`, `README.md`.

- [ ] **Step 1:** Contract tests in `tests/contract.rs` still pass with the new screens (`POM_UI_REQUIRE_DIST=1 cargo test --locked`).
- [ ] **Step 2:** Run in the dev cluster: a visitor opens a notebook against a worker's lent card through an admin, runs `import torch; torch.cuda.is_available()` -> `True`, saves a file and finds it on its disk; with Yield on, the worker's deployment shows `idle` + lent and returns after the session ends.
- [ ] **Step 3:** `scripts/package.sh --platform linux-x86_64 --version 0.1.0` succeeds.
- [ ] **Step 4:** Commit `screens, guides and first release` and push.
