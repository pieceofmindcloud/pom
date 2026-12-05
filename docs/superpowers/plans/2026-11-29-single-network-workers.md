# Plan: workers serve one network, validators may serve several

Spec: `docs/superpowers/specs/2026-11-29-single-network-workers-design.md`
(decisions in its section 9). Ships with multi-network membership, under
network protocol 2. Each task: failing test, code, passing test, docs in the
same commit.

## 1. Model and join rules

- [x] **1.1 Validator per membership.** `RemoteMembership.validator: bool`
  (`serde(default)`), set from `AdmissionGrant.validator` in
  `lobby::join_network`; `registry::membership_config` sets
  `Config.validator` and the attached context `set_validator`. A validator
  membership keeps `role: worker`.
- [x] **1.2 `serving` worker.** `Memberships::worker()` - the one remote
  membership with `role: worker` and `validator: false`, if any.
- [x] **1.3 `check_join` rules.** New refusals: `already_a_worker` (a second
  serving worker), `own_network_has_members` (worker join while the own
  network has members besides this machine), `own_network_serving` (worker
  join while the own runtime serves, without the confirmation). Inputs the
  pure function cannot read (own members, own serving, confirmation) come in
  a small `JoinContext`.
- [x] **1.4 Development state.** On load, a `pom.json` with two or more
  serving workers keeps the first joined and turns the others into visitors,
  with a warning (spec section 7).

## 2. Joining and serving

- [x] **2.1 Join with confirmation.** `POST /api/ui/network/join` takes
  `unload_own: bool`; with it, the own runtime stops before the membership
  starts. The lobby's join path passes it through.
- [x] **2.2 The own network stops serving.** While a serving worker
  membership exists, an own-network deploy or apply is refused with
  `409 serving_elsewhere` naming that network; the own slice journal is not
  restored at start.
- [x] **2.3 Runtimes only for the worker.** `registry::start_membership`
  builds a `NodeRuntime` and inference server only for the serving worker
  membership; visitor and validator memberships get none.

## 3. What goes away

- [x] **3.1 VRAM quota and no-preemption.** Remove
  `memberships::vram_quota_refusal`, `blocked_by_remote`, the checks in
  `jobs_apply`, `MembershipQuotas.vram_bytes` handling and their tests and
  docs. Keep `POST /api/ui/memberships/{id}/unload` as "stop serving".
- [x] **3.2 Delegation limit.** Remove `delegation_limited`,
  `RemoteManagement.delegation_limited`, `serving_delegation_limited` and the
  UI line.
- [x] **3.3 Inference ports.** `inference_port` is allocated only for the
  serving worker; `assign_inference_ports` gives it to that one only.

## 4. Validators

- [x] **4.1 Announce per context.** A validator membership announces
  `metering/validator-v1` in its network only; the planner there never
  places inference on it (already true for the capability).
- [x] **4.2 Re-execution within free memory.** Where the node runs a
  re-execution for a validator membership, refuse the sample when the model
  does not fit in the free memory beside the serving slice (never unload the
  slice), so the ledger hands it to another validator. Locate the call site
  in `backend/metering.rs` / the metering plugin contract first; if the
  re-execution lives in the plugin, the node exposes the free-memory check
  and the plugin side is its own task.
  Done for llama.cpp re-execution (`metering_verify::does_not_fit`, the
  model file plus a tenth against free RAM and VRAM). A plugin engine's
  audit (`start_plugin_audit`) runs in the plugin and is not checked yet.
- [x] **4.3 Disk.** `OwnedFiles` and the disk quota stay, applied to
  validator downloads.

## 5. Interface

- [x] **5.1 Join.** POM Cloud and the lobby: worker join disabled with the
  reason when refused by 1.3; when the own network serves, a confirmation
  that unloads it (2.1).
- [x] **5.2 Networks icon and My Machine.** A "serving" mark on the worker
  membership; My Machine shows the serving network and keeps disk limit and
  credit for the others; the VRAM limit field and the delegation-limit line
  go.
- [x] **5.3 Own deploy screen.** A notice instead of the map while another
  network is served.
- [x] **5.4 Guides.** My Machine, POM Cloud, networks icon. The My Machine
  screenshot and the networks icon one were retaken (fixture data, as in the
  first guides).

## 6. Verification and notes

- [x] **6.1 Live run.** The sealed three-node run of
  `docs/reports/2026-11-29-multi-network-live-run.md`, now with m as a
  visitor in B, a worker in C (own slice unloaded on join) and a validator
  membership refused as a second worker; a second worker join refused.
  Passed; second section of that report, with three defects fixed.
- [x] **6.2 Release notes.** Rewrite "Workers in several networks" in
  `docs/reports/2026-11-29-multi-network-release-notes.md`.
