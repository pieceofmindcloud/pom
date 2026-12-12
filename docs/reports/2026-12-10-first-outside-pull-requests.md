# The first outside pull requests (2026-12)

The record of how the project reviewed its first pull requests from an
outside contributor: the questions the operator asked, what was checked, the
security findings and the decisions. The policy it produced is
`docs/architecture/outside-pull-requests.md`; the design is
`docs/superpowers/specs/2026-12-09-engine-operations-design.md`.

## The pull requests

| Pull request | What it did |
|---|---|
| POM #80 (issue #78) | Plugin engine routes: an inference service lists `routes`, served at `POST /v1/engines/:code/*path`; the node finds the machine serving the `model` and relays the body to the plugin's `/pom/route/<path>`, between machines through a signed internal route. |
| POM #81 (issue #79) | Model package folders: a folder with a `pom-model.json` descriptor listed by the catalog for a plugin engine; the downloader accepts `.onnx`. |
| pom-plugin-llama.cpp #1 | A portable `c_char` cast for aarch64. |

All three serve the contributor's library, s1s2: a JavaScript library (MIT,
alpha) that runs small decision models in the browser or Node with ONNX
Runtime and other runtimes, answering typed questions (`predicate`, `choice`,
`score`) from label logits or from heads over hidden states. It runs its own
inference and has no setting to run it on a remote route: a custom backend
must return a prefill's last logits and hidden states, which the POM does not
expose.

## The questions, in order

1. **What do they do, and what are the security problems?** Answered with the
   findings below.
2. **Do the tests pass?** Built in worktrees: #80 2519 passed, 0 failed;
   #81 node 2513 passed, brand 2/2, frontend `tsc` clean and 1254 vitest
   tests passed. Two traps: a shared Cargo target kept a stale artifact of
   the other branch, and the frontend needed its generated files first.
3. **Are the decision routes a standard, or invented by the contributor?**
   The POM's own typed decisions route (`/v1/systemone`, alias
   `/v1/decisions`) predates the pull requests; s1s2's `decide` follows the
   same question shape.
4. **What is s1s2, and could it run on `/v1/decisions`?** Partly: the POM
   builds its own prompt and reads label logits, so models trained on an
   exact prompt and the hidden-state heads do not fit.
5. **Could it be a plugin, like the decisions plugin, without the core?**
   Mostly yes (own process, MCP tools, peer operations, a screen), but it
   loses the Deploy screen, the routing between machines, the metering and
   the audit, and peer operations cap bodies at 256 KiB.
6. **Can an inference engine plugin have its own routes?** Yes, and that is
   the right shape: engine plugins already deploy through the POM and are
   routed by the gateway; what is missing is operations beyond generation and
   a catalog format for their models. That is what #80 and #81 do.
7. **One plugin for s1s2 or one for ONNX?** For s1s2: the library defines
   what an operation means; ONNX Runtime only runs a graph and has no API the
   POM could expose. ONNX Runtime stays an internal detail, pinned by version
   and hash (its GitHub repositories were briefly private in November 2026,
   which broke builds from source).
8. **Why did the POM not have plugin routes before?** Plugins were designed
   as a process boundary in a sandbox that only asks the core; billing counts
   tokens; and every raw route is a security decision nobody needed yet.

## Security findings

**#80, engine routes**

- The plugin's status and `content-type` were relayed as is, on the panel's
  origin, with no allowlist, `nosniff` or sandbox CSP: a plugin could serve
  HTML or script where the admin session cookie lives.
- Admitted with zero tokens: GPU work outside the metering and the visitor
  credit gate.
- Every declared route open to any API key, with no scope.
- A 64 MiB body copied whole in memory.
- Plugin error strings relayed to the client.

**#81, model packages**

- An ONNX file's external data `location` could point outside the folder,
  worse once the downloader accepts `.onnx`.
- The descriptor read with no size limit.
- An invented layer count.

**pom-plugin-llama.cpp #1**: safe; merged with a merge commit.

## Decisions (the operator's)

- Pull requests go to `develop`; #80 and #81 were retargeted from `main`.
- The team implements the spec on the contributor's branches, commits on
  top, merge commits, and comments at the end with what changed.
- Operations are declared in the plugin's **manifest** and shown in the
  install dialog; the running plugin may only repeat them.
- Every call to a plugin route is **audited, with no exception**, bodies
  included; the only exception is keeping a media input (audio, image,
  video), declared and shown at install.
- **The engine chooses the usage unit** of each operation (GPU
  milliseconds, input and output tokens, or a unit of work it names); the
  node always measures wall time and bounds GPU time by it. Charging is free
  by default, visitors allowed; the plugin or an admin price may charge.
- A package is never sliced but gets a layer count (the descriptor's, else
  1), because the Dashboard and the map read coverage from it; it appears in
  the Models screen tab its `kind` names.
