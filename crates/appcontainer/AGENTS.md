# appcontainer

`pom-appcontainer`: the Windows half of the plugin sandbox
(`docs/superpowers/specs/2026-11-27-plugin-sandbox-design.md`, "Windows").
`plugin-host` uses it to create a plugin's AppContainer profile, grant its SID
the policy's folders (`policy_grants`, `grant_all`: an inheritable ACL entry
added to each, never a relabel, so other programs keep their access; the
record marks a grant finished only after Windows walked the whole folder, so
a walk cut halfway is done again and a finished one is not repeated); the
node does the same grants first, outside the time it waits for the host and start itself inside (`spawn`: the AppContainer SID, the
internet client, server and private network capabilities, only the standard
handles inherited). The node uses it to check and add the loopback exemption
(`loopback_exempt`, `add_loopback_exemption`, which needs an administrator)
and, on uninstall, `remove`: revoke every grant the record lists, delete the
record and the profile.

The grants record (`read_record`, `record_grant`, a JSON list of path,
access and `applied`) and the command line quoting (`push_quoted`) build and are tested on
every system; the Win32 code (`src/imp.rs`) only on Windows, where
`.github/workflows/plugin-sandbox-windows.yml` runs it through
`crates/plugin-host/tests/sandbox.rs`.

## Open items

- CUDA inside an AppContainer is not proven yet (no GPU on the CI runner).
- `NetworkIsolationGetAppContainerConfig`'s list is never freed: Windows
  documents no deallocator; the node reads it once per sandboxed start.
- The loopback exemption stays after an uninstall: removing it needs an
  administrator again.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.
