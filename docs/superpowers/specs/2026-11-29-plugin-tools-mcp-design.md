# Plugin tools over MCP - design

Date: 2026-11-29. Status: implemented.

## Intent

Any agent - the POM Chat, an external harness such as Claude Code or
opencode, or another plugin - can call what the plugins installed on a
machine offer, and hear what they report, through one standard door. The
POM Chat is only one caller among others. The harness plugin is the first
plugin to offer tools: talk to its pi and opencode agents, open a tab in
herdr, send a message to an agent and follow the work in progress, so one
chat can coordinate several agents.

## Goals

- The node serves MCP (Model Context Protocol, streamable HTTP) at `/mcp`.
- A plugin offers tools; the node lists them and forwards each call to it.
- A plugin's tools reach the model's context only when that plugin is
  mentioned (`@harness`) or the model opens it - never all at once.
- A plugin can push an event (an agent finished, a build failed) that MCP
  clients hear as a notification.
- Plugin-to-plugin calls go through the same registry.

## Non-goals

- Tools across machines (a plugin on another node). Later, on top of the
  peer calls that exist.
- MCP resources and prompts. Tools and notifications only.
- A plugin running its own MCP server (approach B, rejected).

## Anti-goals

- A context flooded with every installed plugin's tools.
- A door that bypasses the node's authentication or the sandbox.
- A change that breaks released POM or released plugins.

## Constraints

- Tools are **declared in the release manifest** (`tools` section). Released
  POM refuses unknown manifest fields, so a plugin release that declares tools
  needs a POM that knows the section: a breaking change written in the
  release notes, like the `sandbox` section - POM ships first, then the
  plugin releases. A plugin without the section offers no tools.
- Plugins are a process boundary: a call reaches a plugin only through
  `pom-plugin-host` and the existing C ABI operations.
- `/v1` routes accept only API keys minted by this node; `/mcp` is stricter
  (see Security): a key needs the `plugin_tools` permission.

## Approaches

- **A. MCP server in the node, tools offered by the plugins (chosen).** One
  protocol every agent already speaks; authentication, filtering and
  notifications live in one place; reuses the plugin RPC and messages.
  Costs the MCP session and notification work in the node.
- B. One MCP server per plugin, aggregated by the node. Rejected: one more
  listening port per plugin inside the sandbox, auth and filtering spread
  out, and the node ends up a proxy anyway.
- C. Extend POM's own `/v1/pom/tools` without MCP. Rejected: external agents
  would need an adapter, against "any agent calls".

## Design

### Plugin side (a manifest section, one operation, one host route)

- Release manifest `tools`:
  `{ summary, list: [{ name, description, input_schema, destructive? }] }`.
  `summary` is one line saying what the plugin can do (shown while closed).
  Tool names are short and local (`send_message`); the node exposes them as
  `<code>.<name>` (`harness.send_message`). The license server carries the
  section into the signed manifest, like `sandbox`; the dev rebuild reads it
  from the source's manifest.
- `rpc.tools.call` (on the existing `rpc.<op>` path, which already reaches a
  plugin through the host) `{ name, arguments }` -> `{ content: [...], is_error? }`
  (MCP content blocks: text, or an image/resource link).
- `POST /api/plugin-host/event` `{ type, payload, notify? }` (host token, payload
  <= 64 KiB; `notify` also shows a notice or confirmation in the bell and
  answers `{notice_id}`): the node fans it out to MCP sessions that opened that plugin, as
  `notifications/message` with `{ plugin, type, payload }`. The existing
  `plugin.message` (plugin to plugin) stays as it is.

The node reads the section on install and update; a tool is offered only
while the plugin's host is ready.

### Node side

- `crates/node/src/mcp.rs`: the `/mcp` route (streamable HTTP: JSON-RPC over
  POST, SSE for server messages), `initialize`, `tools/list`, `tools/call`,
  `notifications/tools/list_changed`, `notifications/message`. Bearer auth
  with a node-minted API key, as `/v1`.
- A tool registry (`plugin_tools.rs`) keyed by `plugin_code`, filled from
  the manifests, cleared when a plugin stops.
- **Per-session filter (the context rule).** A new session sees only:
  - `pom.plugins` - lists installed plugins with tools, one `summary` line each;
  - `pom.open_plugin {code}` / `pom.close_plugin {code}` - adds or removes
    that plugin's tools in this session and sends `tools/list_changed`;
  - `pom.plugin_tools {code}` - describes that plugin's tools (exposed name,
    description, destructive flag, pretty JSON input schema) without opening
    it; an unknown or not-running plugin is `isError`;
  - `pom.call {tool, arguments}` - calls `<code>.<name>` like a direct call
    (same `plugin_tools::call`, caller and `isError` mapping) without opening
    the plugin or touching the open set; `pom.*` names are refused. Together
    with `pom.plugin_tools` it serves clients that do not reread the list
    after `list_changed`: `pom.plugins`, then `pom.open_plugin` (clients that
    refresh) or `pom.plugin_tools` + `pom.call` (any client).

  A client that wants a plugin open from the start passes it on the URL
  (`/mcp?plugins=harness`). Calling `harness.x` while closed opens it.
- Plugin-to-plugin: a plugin calls the same tools through host_api
  (`POST /api/plugin-host/tools/call {name, arguments}`), no MCP session needed.

### POM Chat

- The Chat becomes an MCP client of its own node. Typing `@harness` (with
  autocomplete from `pom.plugins`) opens that plugin for the conversation;
  the open set is saved per chat session.
- Without a mention only `pom.plugins` and `pom.open_plugin` are sent, so the
  model can still discover a plugin when the user asks in words.
- Events from open plugins appear as small cards in the conversation.
- `/v1/pom/tools` (image tools) keeps working; its tools join the registry as
  the built-in `image` group.

### Harness tools (first plugin)

Kept few (about six): `list_agents`, `start_agent {kind: pi|opencode, task}`,
`send_message {agent, text}`, `read_agent {agent, since?}` (status and the
latest output), `open_herdr_tab {agent}`, `stop_agent {agent}`. Events:
`agent.finished`, `agent.needs_input`, `agent.failed`.

## Security

- `/mcp` opens only to this machine's operator: a key minted with the
  `plugin_tools` permission (off by default, set on the keys screen) or the
  operator's panel session cookie (in local mode, a loopback request from the
  panel). Inference keys, the connection key, the password header and any
  other node get 403. Profiles keep their rules (a tool call runs as the
  plugin, inside its sandbox).
- A plugin's tool runs in that plugin; the node never runs tool code.
- A tool marked `destructive: true` in the manifest asks for confirmation in
  the POM Chat (other clients follow MCP's own annotations).
- A plugin that needs a human decision raises a confirmation through
  `POST /api/plugin-host/event` with `notify.actions`; the operator answers
  from the bell (`POST /api/ui/notifications/:id/answer`, panel only) and the
  plugin receives `notification.answer {notice_id, action, by}`, or
  `expired`.

## Left to the builder

- The MCP library (a Rust crate such as `rmcp`, or a small hand-written
  JSON-RPC layer) and session storage.
- Exact event card look in the Chat.
- Timeouts and limits per call: a tool call answers within 10 s (the `rpc.tools.call` IPC query also 10 s, since the plugin host serves one IPC request at a time); long work returns a handle and is polled. Results at most 1 MiB.
- Phasing: 1) registry + `/mcp` + filter; 2) harness tools; 3) Chat
  mentions and event cards; 4) plugin-to-plugin calls.
