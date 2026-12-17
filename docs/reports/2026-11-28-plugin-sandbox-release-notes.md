# Plugin sandbox - release notes (draft, 2026-11-28)

Text for the notes of the POM release that ships the plugin sandbox. It goes
out before any plugin release that declares a sandbox.

## Plugins can run in a sandbox

A plugin whose release declares a `sandbox` section now runs isolated on Linux,
macOS and Windows: it reads and writes only its own folder, the shared workspace and
the model folders, cannot reach the node's configuration, keys or database,
cannot read other plugins' folders, and cannot signal, trace or read the
memory of processes outside its own tree. Its network is not isolated yet.

The Plugins screen shows each plugin's state: **Not sandboxed** (a plugin that
declares nothing, which runs as plugins always have), **Sandbox declared**
(declared, not applied here: a plugin still running the process it had before
its update until it is opened again) and **Sandbox**. Installing or
updating a plugin from GitHub lists what it asks for, and an update that asks
for more is marked.

On Linux, where unprivileged user namespaces are allowed, a sandboxed plugin
does not even see other processes. Ubuntu 23.10 and later need the AppArmor
profile in `packaging/apparmor/pom-plugin-host` for that; Docker needs the
opt-in in `packaging/docker/README.md`. Without either the plugin still runs
in the baseline sandbox.

On Windows each sandboxed plugin runs in an AppContainer of its own. The first
time one starts, Windows asks for an administrator's permission (UAC) so that
it can keep talking to POM on the same machine; without it the plugin does
not start, and it is asked again a few minutes later. Uninstalling the plugin
takes back the access it was given to its folders.

## Compatibility

- **Plugins that declare no sandbox run exactly as before.** Nothing changes
  for them.
- **Breaking: a plugin release that declares a sandbox does not install on an
  earlier POM.** Releases before this one refuse manifest fields they do not
  know. Update POM first; plugin releases with a sandbox come after.
- From this release on, the GitHub manifests ignore fields they do not know,
  so later additions do not repeat this.
- A sandboxed plugin's database moves into its own folder on its first
  sandboxed start, with a symlink left where it was.

## For plugin authors

Declare what the plugin needs in `release/manifest.json`:

```json
"sandbox": { "network": "internet", "listen": "loopback", "gpu": true, "read_paths": [] }
```

`HOME` and `TMPDIR` point inside the plugin's folder: never hard-code `/tmp`,
and pass `TMPDIR` to every child process started with a cleared environment.
The `creating-pom-plugins` skill has the details.
