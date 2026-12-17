# Plugin sandbox - plan

Spec: `docs/superpowers/specs/2026-11-27-plugin-sandbox-design.md`.

## Phase 0 - spikes (no product code)

- Linux: a test program that does the spec's namespace + Landlock + seccomp
  sequence, run on a stock Ubuntu 24 desktop, inside the published Docker
  image, and on the cluster machines; record the kernel's Landlock ABI and
  whether user namespaces work. Run vLLM and ComfyUI under it with the GPU.
- macOS: the SBPL profile around the llama.cpp and ComfyUI plugins with Metal.
- Windows: AppContainer start with ACL grants, loopback to the node, CUDA.
- Output: `docs/reports/2026-12-xx-plugin-sandbox-spikes.md` and the answers
  to the spec's open questions.
- [x] Linux probe on the host and in Docker, GPU included:
  `docs/reports/2026-11-27-plugin-sandbox-linux-spike.md`.

## Phase 1 - contract

Delivered 2026-11-27, with backward compatibility (spec decision 1: a release
without `sandbox` is a legacy plugin and runs as before).

- [x] `crates/enterprise-protocol`: `PluginManifest.sandbox` (optional,
  omitted when absent), validation, defaults, unknown values read as the
  narrowest, `sandbox_widens`. The GitHub manifests ignore unknown fields.
- [x] The node keeps each install path's declaration; `PluginStatus.sandbox`
  and `sandbox_enforced` (false until phase 2).
- [x] Plugins screen: Not sandboxed / Sandbox declared / Sandbox badge,
  permissions in the install dialog, an update that asks for more marked in
  the dialog and in the updates list; i18n and the screen guide.
- [x] `host_api`: `POST /api/plugin-host/message`, `POST /api/plugin-host/notify`,
  native `plugin.message` event, browser event, `plugin.notice` in the bell.
- [x] `host_api` over a Unix socket (`host_api.socket_path`), for plugins in
  their own network namespace.
- [x] The plugin template's package metadata carries `sandbox`.
- [ ] The license server must carry `sandbox` from the package metadata into
  the signed `PluginManifest` (outside this repository); until then a
  licensed release reads as legacy.

## Phase 2 - Linux

Delivered 2026-11-27 for files and processes; the network is the open step.

- [x] `crates/plugin-host/src/sandbox.rs`: Landlock ABI 6 + seccomp +
  `no_new_privs` before `dlopen`; the PID/mount/IPC namespaces as the extra
  layer behind a forked probe; the level in `ready`.
- [x] The node resolves the declaration (`plugins::sandbox_launch`): home,
  workspace and model folders, install folder and `read_paths`, `HOME` and
  `TMPDIR` in the home, the database moved home behind a symlink; passes it in
  `POM_PLUGIN_SANDBOX`; `sandbox_enforced` and `sandbox_level` from `ready`.
- [x] Refusal `sandbox_unavailable:` below Landlock ABI 6; dev switch
  `POM_PLUGIN_SANDBOX=off` with `POM_DEV_MODE=1`.
- [x] `tests/sandbox.rs`: the real host with the fixture's `probe` (legacy
  unconfined; baseline refuses secrets, other homes, signals, ptrace; the
  extra layer is PID 1 and sees at most 2 processes).
- [ ] Network: a network namespace in the extra layer, the node over
  `host_api.socket_path`, the plugin's loopback servers bridged for the UI
  proxy (`ui.upstream`) and for the node's engine calls.
- [x] The AppArmor profile (`userns,`) for `pom-plugin-host` is
  `packaging/apparmor/pom-plugin-host`; the Docker opt-in is documented in
  `packaging/docker/README.md`. Shipping the profile inside the Linux packages
  is still to do.
- [x] A live run of sandboxed plugins on a cluster node, 2026-11-28:
  `docs/reports/2026-11-28-plugin-sandbox-live-run.md`.

## Phase 3 - macOS

Delivered 2026-11-28 for files and processes; the network stays open, as on
Linux.

- [x] `crates/plugin-host/src/sandbox.rs` `macos`: SBPL generation and
  `sandbox_init` before `dlopen`, level `baseline`; the node resolves the
  policy on macOS too (`TMPDIR` fallback `/private/tmp/pom-<code>`).
- [x] `tests/sandbox.rs` runs on macOS (the fixture's `probe` builds there).
- [ ] A real plugin with Metal through a node built for macOS.

## Phase 4 - Windows

Delivered 2026-12-17 for files, processes and the loopback exemption, straight
to code (operator decision: no separate spike; the CI runner measures).

- [x] `crates/appcontainer`: profile, ACL grants with a record, revocation,
  loopback exemption, start inside an AppContainer.
- [x] `crates/plugin-host/src/sandbox.rs` `appcontainer`: the host grants and
  runs itself again inside; level `app_container`.
- [x] The node resolves the policy on Windows (`sandbox_launch`), asks for the
  loopback exemption through UAC (`plugin_sandbox_windows.rs`), takes the
  grants back on uninstall (`forget_sandbox`); the Plugins card names the level.
- [x] `tests/sandbox.rs` on Windows, the loopback both ways included, in
  `.github/workflows/plugin-sandbox-windows.yml` with a Windows `clippy` of
  the node.
- [x] A green run of that workflow: files, processes and loopback both ways;
  the inbound side needed POM's WFP permit (the exemption is outbound only).
- [x] The 25 `pom-plugin-*` repositories reviewed for Windows: no plugin
  change needed. What they share (a home derived from `POM_PLUGIN_DB`,
  runtimes downloaded into it, `TEMP` and the `uv` folders inside it) works
  once the database keeps that home (`database_beside_home`).
- [ ] A live run of real plugins on a Windows machine (a desktop with UAC,
  not the CI's administrator).
- [ ] CUDA inside an AppContainer on a real NVIDIA GPU.

## Phase 5 - plugins

- [x] The `creating-pom-plugins` template declares a sandbox; its reference
  documents the section and the rule to pass `TMPDIR` to child processes.
- [x] Sandbox sections committed: base, goose, harness, openmausbot,
  code-server, hugging-face, ghostly, deepseek-harness, jev, hermes,
  imagestudio.
- [ ] vllm, avalon and strata: their development runtime needs `read_paths` to
  the mounted source; the released section goes without it.
- [ ] logs: `logs.db` must move into the plugin's home first.
- [ ] qdrant, llama.cpp, metering.
- [ ] A release of each, after the POM release of phase 6 (released nodes
  refuse a manifest with `sandbox`).

## Phase 6 - release

- [x] Draft of the release notes: `docs/reports/2026-11-28-plugin-sandbox-release-notes.md`.
- Release notes with the breaking change; `enterprise-licensing.md`,
  `plugins-ui.md`, `security-model.md`, `crates/plugin-host/AGENTS.md` and the
  Plugins screen guide updated.
