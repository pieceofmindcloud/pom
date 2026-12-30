# plugin-host

Auxiliary binary `pom-plugin-host`, responsible for loading the `cdylib` of
ONE plugin in a separate process and exposing the host's framed JSON IPC. It
validates the absolute path, the manifest, the hash, the ABI version and the
callbacks before creating the handle. The `pom` process must not import
`libloading` or load the library directly. Besides `ready`, `ingest` and
`shutdown`, the IPC exposes `query` with a safe copy of the buffer returned by
the library and a shared 16 MiB limit defined by
`enterprise_protocol::MAX_IPC_FRAME_BYTES`.

Each instance of this binary serves one plugin only; nothing here is global or
a singleton (no process state, no fixed-name socket), so
`crate::plugins::PluginManager` (in `crates/node`) can already keep one
concurrent instance per active `plugin_code`, each with its own
`POM_PLUGIN_DB` and its own stdin/stdout pipes. The second argument of the
process is the `plugin_code` validated in the manifest; it resolves the symbol
`pom_<plugin_code>_plugin_v1`, without coupling the host to a specific product.

Everything a plugin starts ends with its host (`src/tree.rs`). On Linux the
host is a child subreaper, so an orphan anywhere below it (a daemon that
called `setsid` and double-forked, an agent pane, a headless browser) is
reparented to the host instead of init. When the host leaves, after the
plugin's `shutdown` (or a failed load), it sends SIGTERM to every live
descendant, waits 2 s, SIGKILLs the rest and reaps them; macOS runs the same
walk without a subreaper, so a process that detached there escapes. POM waits
10 s for that exit (`SHUTDOWN_TIMEOUT` in `crates/node/src/plugin_host.rs`).
While the host runs, an orphan that exits stays a zombie under it until the
host leaves: a reaper during the run would steal the exit status of the
plugin's own children. Windows uses POM's kill-on-close Job Object instead.
Only the plugin mode does any of this.

A plugin whose release declares a sandbox runs inside one (`src/sandbox.rs`).
The node hands the resolved policy in `POM_PLUGIN_SANDBOX`
(`enterprise_protocol::HostSandboxPolicy`, built by
`crate::plugins::sandbox_launch`); without it the host runs the plugin as
before. On Linux, before `dlopen`: the extra layer when a forked probe shows
user namespaces are allowed (user, PID, mount and IPC namespaces, a fork so the
plugin side is PID 1, a fresh `/proc`, private `/tmp` and `/dev/shm`), then
`no_new_privs`, Landlock ABI 6 (the policy's files, system folders read only,
`/dev/shm` read-write, the signal and abstract-socket scopes) and a seccomp
filter (`ptrace`, cross-process memory, `unshare`, keyrings, modules). A kernel
below Landlock ABI 6 is a refusal (`sandbox_unavailable:`); refused user
namespaces only lower the level, logged on stderr. The network is not filtered.
`ready` answers `sandbox: {level: baseline|pid_namespace}`. On macOS the
policy becomes a Seatbelt profile (`sandbox::macos::profile`: deny by default,
the system and the policy's read-only folders readable, its read-write folders
writable, signals and process information only inside its own sandbox, the
network, Mach services and IOKit open for Metal) applied with `sandbox_init`
before `dlopen`; the level is `baseline`. On Windows (`sandbox::appcontainer`,
with `crates/appcontainer`) a process cannot move itself into an AppContainer,
so the host the node started creates the plugin's profile (the policy's
`app_container.name`), gives its SID access to the policy's folders and to
`pom-plugin-host.exe` alone (never its folder, which is POM's home with
`pom.json` and the key), recording each grant in `app_container.grants`
(normally the node did all of it before starting the host, and a grant the
record marks finished costs one ACL read), then starts a copy of itself inside the AppContainer with the same
arguments, in the plugin's home, inheriting only its standard handles, waits
and exits with its status. The copy sees from its token that it is inside and
goes on as the host; the level is `app_container`. Both stay in the node's
kill-on-close Job Object. The network is open (client, server and private
network capabilities); before it starts the host the node has the
AppContainer exempted from the loopback block (outbound) and given POM's
inbound loopback permit (`pom_appcontainer::allow_inbound_loopback`), so the
node also reaches the plugin's loopback servers. `tests/sandbox.rs` (Linux, macOS
and Windows, where `.github/workflows/plugin-sandbox-windows.yml` runs it) runs
this binary with the fixture's `probe` entry point, from a copy of the fixture
in an install folder of its own; `POM_TEST_PLUGIN_HOST` points it at a copy an
AppArmor profile allows user namespaces for, to exercise the extra layer.

`pom-plugin-host --apply-update <plan.json>` is a second, unrelated mode
(`src/update.rs`): the node's POM update (`crates/node/src/pom_core_update.rs`)
stages a release, writes the plan (the node's pid, each staged entry and what
it replaces, a backup folder, the program and arguments to start, the log) and
starts a copy of this binary from the staging folder, detached. The host waits
for the node to exit, swaps every entry with a backup, puts everything back on
the first failed move, and starts POM again either way. It loads no plugin.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.