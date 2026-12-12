# Engine operations - design

Date: 2026-12-09, revised 2026-12-10 with the operator's decisions. Implemented on the two pull requests' branches with the contributor's names: the manifest section is `engine_routes` (a `list` of routes), the service field is `routes`, the engine path is `/pom/route/<path>`, the key field is `engine_scopes`, the package field is `folder_formats` (matched by the descriptor's `format`) and a package's count is `total_layers`. Not built yet: the per-route `roles`, the deployment's price per unit (Part 2, POM charging), the package `kind` and the per-file `sha256` list (Part 4). Status: proposed, design for review. It answers two outside
pull requests (plugin engine routes, `/v1/engines/:code/*path`, and model
package folders with a `pom-model.json` descriptor) and keeps their intent.

## Intent

An inference engine plugin today serves exactly one kind of request: text
generation, `POST /pom/generate` on its `engine.upstream` (`inference.md`
7.1). Some engines are not text generators: decision and classification
engines (typed questions answered by label logits or by heads over hidden
states), embedders, audio or image scorers. Their authors want:

- the POM's Deploy screen to place their models, as it does for GGUF and
  Hugging Face folders;
- the POM's network to route a request to the machine that serves the model,
  with the same keys, roles, mutual TLS and audit as `/v1`;
- the operations themselves (`decide`, `readout`, `embed`, ...) to live in
  the plugin, not in the core.

The core gains one generic piece: an engine **declares** its operations with
their limits, and the gateway authenticates, meters, routes and relays them.
The core knows no engine and no operation by name.

## Non-goals

- A raw proxy to a plugin. No undeclared path is ever reached.
- Tensors over the public API. An operation's input and output are the
  engine's own JSON (or a declared media type), never a generic tensor
  interface.
- Engine-specific code in the core (no s1s2, ONNX or decision code).
- Changing `/pom/generate`, `/v1/chat/completions` or `/v1/systemone`.

## Part 1 - Declared operations

### Declaration (manifest, then service)

An engine declares its operations **in its manifest**, in a new optional
`engine_operations` section, so the operator sees them before installing
(below). At run time the inference service repeats them in an optional
`operations` array in `host.services`; the node serves only operations that
appear in both, with the manifest's limits, so a running plugin can never
open a route the operator did not see. Older nodes ignore both fields; older
plugins do not send them.

```json
"engine_operations": [
  {"name": "decide",
   "max_body_kb": 256,
   "accept": ["application/json"],
   "produce": ["application/json"],
   "stream": false,
   "timeout_s": 60,
   "roles": ["admin", "worker", "visitor"],
   "usage": {"unit": "gpu_ms"},
   "log_input": true}
]
```

| Field | Rule |
|---|---|
| `name` | `[a-z0-9][a-z0-9._-]{0,47}`, may contain `/` between segments, no `..`, at most 32 operations per plugin. |
| `max_body_kb` | 1..4096. The node refuses a larger body with 413 before reading past the limit. Default 256. |
| `accept` | Request media types, from an allowlist: `application/json`, `audio/wav`, `audio/ogg`, `audio/webm`, `image/png`, `image/jpeg`, `image/webp`, `video/mp4`, `video/webm`. Default `application/json`. |
| `produce` | Response media types, from an allowlist: `application/json`, `text/event-stream`, `audio/wav`, `audio/ogg`. Never `text/html`, `text/javascript`, `image/svg+xml` or anything a browser executes. |
| `stream` | `true` lets the answer be `text/event-stream`, relayed as it arrives. |
| `timeout_s` | 1..600, default 60. The node cancels the upstream call and answers 504. |
| `roles` | Which roles may call it, a subset of the deployment's own access rules. Default: the same roles that may use the model on `/v1`, visitors included. |
| `usage` | How the operation is metered, chosen by the engine (Part 2): `{"unit": "gpu_ms"}`, `{"unit": "tokens"}` (input and output tokens, priced apart) or `{"unit": "work", "name": {"en", "pt-BR"}}` (a unit the engine defines: decisions, images, audio seconds...). Default `gpu_ms`. |
| `log_input` | Whether the request body is kept in the audit (Part 5). Default `true`. Only an operation whose `accept` holds no JSON type (audio, image, video) may set `false`. |

An invalid entry drops that operation only, with a line in the plugin's log
and on the Services screen.

### Install and update confirmation

The Plugins screen's install dialog already shows what a release's sandbox
asks for (`Plugins.tsx`, `install-sandbox-note`). It gains a second note,
**Routes this plugin registers**, read from the release manifest's
`engine_operations`: one line per operation with its public path
(`POST /v1/engines/<code>/<name>`), the media it takes and returns, the
roles that may call it, how it is metered, and whether its input is kept in the audit. An
update whose manifest adds an operation, widens `roles` or `max_body_kb`, or
changes `usage`, or turns `log_input` off is marked as widening, in amber, like a sandbox that
asks for more. The plugin's card on the Plugins screen lists the same routes
after install.

### Public route

`POST /v1/engines/<code>/<operation>`, on the gateway port, same
authentication as every `/v1` route: an active API key minted by this node.
The request carries the model:

- JSON body: a top-level `model` string;
- other media types: a `model` query parameter.

The node:

1. Checks the key's scope (Part 3) allows `engine:<code>` or
   `engine:<code>/<operation>`.
2. Resolves the model to a deployment whose service is `<code>` and whose
   service declares `<operation>`; otherwise 404 with a fixed message.
3. Checks the caller's role against `roles` and the deployment's access
   rules and, only when the deployment sets a price (Part 2), the prepaid
   credit gate.
4. Picks the machine with the same planner as generation: a live peer that
   announces `engine/plugin-v1:<code>` and serves the model, least busy
   first, round robin across equals.
5. Relays the body with the limits above (below).
6. Writes one audit record for every call, always (Part 5).

### Between machines

The gateway posts to the target's
`POST /api/internal/plugins/<code>/engine/op/<operation>` over mutual TLS,
signed as every node-to-node call. The target checks the caller is a member
allowed to use its serving routes, checks the operation is declared by its
own running service (it never trusts the caller's copy of the declaration),
applies the same body limit, and posts to its own engine. A new capability
`engine/plugin-ops-v1` marks nodes that take this route; a gateway only picks
a target that announces it, so a mixed network keeps working.

### Plugin side

The node posts to `POST /pom/op/<operation>` on `engine.upstream`, with the
same `Authorization: Bearer <token>` as `/pom/generate` and the request's
`content-type`. The plugin sees loopback only, as today. The node adds who
is calling, so a plugin that charges on its own can do it:
`x-pom-caller-role` (`admin`, `worker`, `visitor`), `x-pom-key-id` (the
key's non-secret id), `x-pom-network` (the network the call came in on),
`x-pom-gateway-node` (the node that took the request) and `x-pom-request-id`
(the audit record's id). The node strips any `x-pom-*` header the client
sent; the plugin trusts these only on its loopback with its token.

### Relay rules (the response)

- The status is relayed only if it is 200, 400, 404, 409, 413, 422, 429 or
  503; anything else becomes 502 with a fixed message.
- The `content-type` must match one of the operation's `produce` types;
  otherwise the node answers 502 and logs the mismatch. The node sets the
  header itself; no other plugin header passes, except `retry-after` on 429
  and 503.
- Every answer carries `x-content-type-options: nosniff`,
  `content-security-policy: sandbox; default-src 'none'`,
  `cache-control: no-store` and `content-disposition: inline` with no file
  name.
- The body is streamed, never buffered whole; a non-streaming answer is cut
  at 8 MiB with a 502.
- An error body from the plugin is relayed only if it is JSON of the form
  `{"error": {"message": string <= 300 chars}}`; anything else becomes a
  fixed message. Node errors never carry internal addresses, paths or peer
  ids.
- A dropped client connection cancels the upstream call on every hop.

### Concurrency

Each machine admits at most `max_sessions` concurrent operations per engine
(the value `engine.load` already gets), queued with the same fair queue the
gateway uses for generation; a full queue answers 429 with `retry-after`.

## Part 2 - Metering

**The engine chooses the unit** of each operation in its manifest (`usage`),
so it is shown at install. Three kinds:

| Unit | The plugin reports, in `x_pom.usage` of its JSON answer or last SSE event (an `x-pom-usage` response trailer for media answers) |
|---|---|
| `gpu_ms` | `gpu_ms` |
| `tokens` | `input_tokens`, `output_tokens` |
| `work` | `work` (a non-negative number of the unit the manifest names) |

What the node always does, whatever the unit:

- measures the call's wall time on the serving machine and records
  `wall_ms`;
- records the reported usage; for `gpu_ms` it records
  `min(reported, wall_ms)`, so a plugin can never bill more GPU time than the
  call took. Tokens and work cannot be checked by the node: they are recorded
  as reported, beside `wall_ms`, so an admin can compare them;
- a missing or malformed report is recorded as `usage_reported: false`, with
  `wall_ms` only, and is never charged.

Charging is optional and never the core's default:

- **Free by default.** Visitors may call an operation whenever the
  deployment's access rules and the operation's `roles` let them; nothing is
  charged.
- **The plugin charges.** With the caller's identity on every call (Plugin
  side) and the recorded usage, a plugin may run its own billing.
- **The POM charges.** An admin may set a price on the deployment in the
  operation's unit (per GPU millisecond; per input and per output token; per
  unit of work). Only then does the visitor credit gate apply: it admits a
  call whose credit covers a ceiling (`timeout_s` of GPU, or a per-call
  ceiling the admin sets for tokens and work) and settles the recorded usage
  after.

The statistics screen shows operations as their own rows, in their unit.
The install dialog shows each operation's unit.

## Part 3 - API key scopes

An API key gains an optional `scopes` list. A key with no `scopes` keeps
today's meaning for every existing route (it is not narrowed, so released
keys keep working) but does **not** open `/v1/engines/*`; engine operations
need an explicit scope:

- `engine:<code>` - every operation of that engine;
- `engine:<code>/<operation>` - one operation.

The API keys screen offers the engines and operations the network serves.

## Part 4 - Model packages in the catalog

So the Deploy screen can place an engine's models, the catalog accepts a
model package folder: a folder with a `pom-model.json` descriptor. This
follows the Basalt pack precedent (`deployment.md`, 1.6.2): a format a plugin
engine runs whole, offered only to a service that names its architecture.

```json
{"format": "package", "kind": "llm", "service": "<code>", "architecture": "<name>",
 "name": "<display>", "layers"?: 24, "size_bytes": 123,
 "files": [{"path": "model.onnx", "sha256": "..."}]}
```

- **Models screen.** `kind` (`llm`, `image` or `audio`, default `llm`) puts
  the package in that tab of the Models screen, beside GGUF and safetensors,
  with a badge naming the format and the engine. It gets no GGUF actions.
- **Layers.** A package is never sliced. The node gives it a layer count so
  every screen that reads coverage keeps working (the Dashboard's coverage,
  the map's `L<covered>/<total>`, the peer card's range): `layers` from the
  descriptor when the author knows it, else `1`. Its deployment covers the
  whole range on one machine, so the Dashboard shows full coverage. The count
  is shown, never used to plan slices.
- The descriptor is read only if it is at most 64 KiB.
- Every `files[].path` is relative, normalized, and must resolve inside the
  folder after symlinks are resolved; a file outside the folder rejects the
  package.
- Formats with external references (ONNX external data `location`, tokenizer
  files) are checked the same way: the catalog walks the references it knows
  and refuses one that leaves the folder; the engine plugin must apply the
  same rule when it loads, because the catalog cannot know every format.
- The Deploy screen offers the package only to a service that lists its
  `architecture` in a new optional `package_architectures` field (beside
  `hf_architectures` and `basalt_architectures`), only on machines that
  publish that service.
- `engine.load.model_path` is the folder.
- The downloader may fetch a package (the descriptor plus its listed files,
  each checked against its `sha256`) and nothing outside that list.

## Part 5 - Audit: every call recorded

The node is the proxy of every declared operation and records every call,
with **no exception**: no local-only, no unlogged mode, no key or role that
skips it. One record per call, in the same audit pipeline as `/v1`
(`backend/reqlog.rs`, read by the logs plugin), with a new kind `engine_op`:

- **Metadata:** time, request id, key id, caller role, network, gateway
  node, serving node, engine, operation, model, status, `gpu_ms`, `wall_ms`,
  bytes in and out, the usage unit and the reported usage.
- **Request body:** JSON kept whole (it is bounded by `max_body_kb`). Media
  bodies (audio, image, video) are kept as an attachment with their type,
  size and SHA-256, unless the operation declares `log_input: false`; then
  only type, size and SHA-256 are kept. This is the only exception, it is
  visible in the install dialog, and it never applies to JSON input.
- **Response body:** always kept. JSON whole; SSE as the array of its
  events, in order; media as an attachment with type, size and SHA-256.
- **Refusals too:** a call refused for scope, role, size, timeout or a
  plugin error is recorded with its reason.
- **Screen:** the logs plugin shows these records with a generic JSON viewer
  and plays or previews kept media; the POM does not interpret the body.

The audit's retention and who may read it are the existing rules of the
request log.

## Compatibility

Every field is optional and new. A node without this design ignores
`engine_operations`, `operations` and `package_architectures`; a plugin without them is served as
today. The internal route is gated by `engine/plugin-ops-v1`. No persisted
format changes; API keys gain an optional field read as absent by older
builds.

## Security summary

| Risk | Answer |
|---|---|
| Undeclared paths reached | Only declared operations, validated names. |
| Active content on the panel's origin | `produce` allowlist, node-set headers, `nosniff`, sandbox CSP. |
| Any key reaches every engine | Explicit `engine:` scopes; unscoped keys do not open engines. |
| Unmetered use | Every call metered in the unit the engine declared, wall time always measured, GPU time bounded by it; charging by the plugin or by a deployment price. |
| Routes the operator never saw | Operations come from the manifest, shown at install; the running service may only repeat them. |
| Silent use | Every call audited, bodies included; only media input may be omitted, declared. |
| Memory exhaustion | Declared body limit enforced while reading, streamed relay, response cap, concurrency per engine. |
| Information leaks | Status and error bodies normalized. |
| A caller forges the declaration between nodes | The target checks its own running service. |
| Path traversal in model packages | Descriptor size cap, contained paths, reference walk, `sha256` per file. |

## Open questions

- Whether the node should measure GPU time from the plugin process (NVML
  per-process accounting) instead of the plugin's report bounded by wall
  time.
- Where media attachments live and how large the audit may grow.
- Whether operations should also be exposed as MCP tools automatically.
