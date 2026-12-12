# Jupyter GPU lease in the POM core - Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A deployment option "Yield the GPU to Jupyter" and a per-card GPU lease a plugin reports, so a lent card's LLM unloads and leaves the route while the lease holds.

**Architecture:** The Jupyter plugin on the GPU machine reports leased card ids to its own node through a new `host_api` route. The node keeps the leases with a TTL in `gpu_arbiter.rs`; when one covers a card of this node's deployment and the deployment allows it, the runtime unloads when quiet, announces `lent`, and refuses to wake until the lease ends. Planners skip `lent` peers.

**Tech Stack:** Rust (crates/node, axum, tokio), React/TS (apps/frontend).

**Spec:** `docs/superpowers/specs/2026-12-07-jupyter-remote-gpu-design.md` (sections 5.5, 5.8)

## Global Constraints

- Compatibility: every new field is optional with `#[serde(default)]`; older nodes ignore `lent` and `yield_gpu_to_jupyter`. No `NETWORK_PROTOCOL` bump.
- `yield_gpu_to_jupyter` defaults to `false` for every engine.
- Leases are per physical card id as `gpu_identity.rs` produces it (NVIDIA UUID, or AMD PCI slot + boot id).
- Lease TTL 30 s; the plugin renews every 10 s; an expired lease is released as if `active: false`.
- Route tests use `gateway::testkit`, never real UDP.
- Docs in English, no em dash, no absolute local paths; update the folder `AGENTS.md` and `deployment.md`, `plugins-ui.md`, the settings guide (en and pt-BR) in the same commits.

## Review Focus

- A request in flight when the lease arrives: the LLM must not unload mid-generation; it unloads after `GRACE` quiet (A3 test `lease_waits_for_quiet`).
- The plugin crashes with a lease active: the lease expires after 30 s and the deployment becomes wakeable (A2 test `expired_lease_releases`).
- A lease on a card this node does not use: no effect (A2 test `lease_on_other_card_is_ignored`).
- Yield off with a lease active: the LLM stays loaded and routable (A3 test `no_yield_keeps_serving`).
- A request routed to a `lent` idle peer: the gateway plans around it instead of trying to wake it (A3 test `lent_peer_is_not_a_candidate`).

---

### Task A1: The `yield_gpu_to_jupyter` deployment setting

**Files:**
- Modify: `crates/node/src/backend/webui/jobs.rs` (beside `yield_gpu_to_images`, ~line 229, defaults ~385, mapping ~452)
- Modify: `crates/node/src/inference/runtime.rs` (`NodeConfig` ~399, mapping ~491)
- Modify: `apps/frontend/src/lib/types.ts` (~184, ~2547)
- Modify: `apps/frontend/src/components/DeploymentInspector.tsx` (two toggles beside `yield_gpu_to_images`, ~862 and ~1058)
- Modify: the i18n catalogs holding the `yield_gpu_to_images` label and hint
- Modify: `docs/guides/settings/pom-settings.md` and `pom-settings.pt-BR.md`

**Interfaces:**
- Produces: `RuntimeParams.yield_gpu_to_jupyter: bool` and `NodeConfig.yield_gpu_to_jupyter: bool`, both `#[serde(default)]`.

- [ ] **Step 1: Failing test** in `jobs.rs` tests: `yield_gpu_to_jupyter_defaults_off_and_maps` - a `RuntimeParams` deserialized from `{}` has `yield_gpu_to_jupyter == false`; one from `{"yield_gpu_to_jupyter": true}` maps to a `NodeConfig` with `true`.
- [ ] **Step 2:** `cargo test -p node yield_gpu_to_jupyter` - FAIL (no field).
- [ ] **Step 3:** Add the field in both structs and the mapping; add the toggle "Yield the GPU to Jupyter" (pt-BR "Ceder a GPU ao Jupyter"), hint: "While a Jupyter session uses one of this deployment's cards, the model unloads and leaves the route; it returns when the last session ends." Guide entry in both languages.
- [ ] **Step 4:** `cargo test -p node yield_gpu_to_jupyter` PASS; `cd apps/frontend && npm run build` succeeds.
- [ ] **Step 5:** Commit `deploy: the Yield the GPU to Jupyter setting`.

### Task A2: Leases reported by a plugin

**Files:**
- Modify: `crates/node/src/gpu_arbiter.rs` (lease registry + pure decision)
- Modify: `crates/node/src/plugin_host_api.rs` (route + module doc)
- Modify: `docs/subsystems/plugins-ui.md` (host_api list), `crates/node/src/AGENTS.md` or the folder `AGENTS.md` that lists `gpu_arbiter.rs`

**Interfaces:**
- Produces:
  - `POST /api/plugin-host/gpu/lease` body `{"gpu_ids": [String], "active": bool}` -> `{"ok": true}`; 400 when `gpu_ids` is empty or over 16 entries.
  - `pub(crate) fn set_lease(plugin_code: &str, gpu_ids: Vec<String>, active: bool, now: Instant)`
  - `pub(crate) fn leased_cards(now: Instant) -> HashSet<String>` (entries younger than `LEASE_TTL = 30 s`)
  - `pub(crate) enum LeaseAction { Serve, Hold }`
  - `pub(crate) fn lease_action(yields_to_jupyter: bool, deployment_cards: &[String], leased: &HashSet<String>) -> LeaseAction` - `Hold` only when yields and the sets intersect.

- [ ] **Step 1: Failing tests** in `gpu_arbiter.rs`: `lease_holds_a_yielding_deployment` (cards `["GPU-a"]`, leased `{"GPU-a"}`, yields -> `Hold`), `no_yield_keeps_serving` (same, yields false -> `Serve`), `lease_on_other_card_is_ignored` (leased `{"GPU-b"}` -> `Serve`), `expired_lease_releases` (`set_lease` at t0, `leased_cards(t0 + 31 s)` is empty), `inactive_lease_releases_at_once`; route test with `gateway::testkit`: `lease_route_needs_the_plugin_token` (401 without it) and `lease_route_records_cards`.
- [ ] **Step 2:** `cargo test -p node lease` - FAIL.
- [ ] **Step 3:** Implement the registry (a `Mutex<HashMap<(plugin_code, gpu_id), Instant>>`), the pure function and the route, authenticated like the other `plugin-host` routes (the plugin's `host_api` token identifies `plugin_code`).
- [ ] **Step 4:** `cargo test -p node lease` PASS.
- [ ] **Step 5:** Commit `gpu arbiter: plugins report per-card GPU leases`.

### Task A3: The runtime holds a lent card and the planners skip it

**Files:**
- Modify: `crates/node/src/inference/runtime.rs` (a lease watcher beside `yield_for_images` ~1229, `wake_from_idle` ~1139)
- Modify: `crates/node/src/network/network.rs` (`PeerInfo.lent` beside `idle` ~1054, the announce field, `set_lent`/`is_lent` beside `set_idle` ~3044)
- Modify: `crates/node/src/backend/gateway/state.rs` (`admission_candidate` ~1788)
- Modify: `crates/node/src/backend/gateway/generation.rs` (idle wake ~101, ~247)
- Modify: `docs/subsystems/deployment.md` ("Sharing a GPU with an LLM"), `p2p-network.md` (announce fields), the folder `AGENTS.md` files touched

**Interfaces:**
- Consumes: `gpu_arbiter::leased_cards`, `gpu_arbiter::lease_action` (A2); `NodeConfig.yield_gpu_to_jupyter` (A1).
- Produces: `PeerInfo.lent: bool` (`#[serde(default)]`), `Network::set_lent(bool)`, `NodeRuntime::yield_for_jupyter(&self) -> bool`, `Wake` error text `"the GPU is lent to Jupyter"`.

The deployment's cards: the `gpu_identity` ids of the devices its config names, all of this node's cards when it names none.

- [ ] **Step 1: Failing tests:** `lease_waits_for_quiet` (runtime with a request in flight: `yield_for_jupyter` returns false and state stays `Ready`), `lease_unloads_and_announces_lent` (quiet, yields, leased -> state `Idle` and `net.is_lent()`), `wake_refused_while_lent`, `release_clears_lent_and_stays_idle`; in `state.rs`: `lent_peer_is_not_a_candidate` (`idle: true, lent: true` -> false); in `generation.rs`: `lent_idle_peer_is_not_woken`.
- [ ] **Step 2:** `cargo test -p node lent` and `cargo test -p node lease_` - FAIL.
- [ ] **Step 3:** A watcher task (spawned where the idle evaluator starts, ticking every 2 s, off the hot path) computes `lease_action`; on `Hold` it calls `yield_for_jupyter` (the `yield_for_images` path with `yield_gpu_to_jupyter` and detail "model lent its GPU to Jupyter", requiring `GRACE` quiet) then `set_lent(true)`; when the action returns to `Serve` it calls `set_lent(false)` and leaves the deployment `Idle`. `wake_from_idle` bails while `is_lent()`. `admission_candidate` and the idle-wake lookups exclude `lent`.
- [ ] **Step 4:** `cargo test -p node` PASS (whole crate: the announce change touches many tests).
- [ ] **Step 5:** Commit `runtime: a card lent to Jupyter unloads the model and leaves the route`.
