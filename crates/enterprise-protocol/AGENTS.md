# enterprise-protocol

Shared crate of the plugin licensing client contract. Defines the licensing
JSON DTOs and the C ABI v1 used exclusively by `pom-plugin-host`; it does not
load a dynamic library, do networking or persist a license. The crate name
stayed as it is for git history - the contract is per `plugin_code`, not tied
to a single product: `ActivationPayload`, `ActivationResponse` and `GrantBody`
carry `plugin_code`, and one key can grant several. The DTOs must stay
compatible with the server at `license.pieceofmind.cloud`, including the
envelope, signed manifests/grants and lease states.
Authenticated responses also carry granted plugins, candidates with an
activatable release, expiration and activation usage per `plugin_code`; POM
keeps this data in the local status without exposing tokens.
`PluginManifest.preferences` is optional and typed to preserve older responses;
it only defines the schema of the local preferences interface and is never an
entitlement. `PluginManifest.sandbox` (`src/sandbox.rs`) is optional the same
way: absent is a legacy plugin, run without a sandbox; present, it declares
network, listening, GPU and extra read-only paths, ignores unknown fields and
reads an unknown value as the narrowest one, so a newer release installs on an
older node. `sandbox_widens` decides whether an update asks for more.
`HostSandboxPolicy` is what the node hands `pom-plugin-host`; on Windows its
optional `app_container` (`AppContainerPolicy`) names the profile
(`app_container_name`: `pom.<code>.<hash of code and home>`, at most 64
characters, one per plugin and per node), the home and the grants record, and
the host reports the level `app_container`.
`PluginManifest.tools` (`src/tools.rs`) is optional too: the MCP tools the
release offers (`summary`, and `list` of name, description, object
`input_schema`, `destructive`). `PluginTools::validate` refuses a bad name
(`[a-z][a-z0-9_]{0,47}`, at most 48 characters), a duplicate, a summary over 200 characters, a non-object
schema or more than 16 tools; the node refuses to install a release that
fails it. `PluginManifest.engine_routes` (`src/engine_routes.rs`) is optional
as well: the routes an inference engine serves beyond generation, each with
its path, description, `max_body_kb`, `accept` and `produce` media types (from
allowlists; never a type a browser runs), `timeout_s`, `usage` unit (`gpu_ms`,
`tokens`, a named `work`) and `log_input`. `EngineRoutes::validate` refuses a
section that breaks those rules; the node refuses the release then.

It also publishes `MAX_IPC_FRAME_BYTES`, the shared limit for JSON frames in
the local stdin/stdout communication between `pom` and `pom-plugin-host`.

The `pom_core` update notice **does not** live here: it left this crate with
the plugin pivot and is an internal type of `crates/node/src/pom_core_update.rs`,
because the `pom` binary is not a plugin and its update is not part of the
license contract. The architecture reference and the remaining limits are in
`docs/subsystems/enterprise-licensing.md`.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.