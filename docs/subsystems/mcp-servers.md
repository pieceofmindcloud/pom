# Subsystem: remote MCP servers, web tools and the Chat's file viewer

## 1. Remote MCP servers

The node's operator registers remote MCP servers (a streamable HTTP URL, plus
optional HTTP headers such as `Authorization`) in Settings -> MCP servers, or
by asking the Chat (`pom.add_mcp_server`). The node's own `/mcp`
(`crates/node/src/mcp.rs`) then offers each server's tools as one more tool
group, `mcp-<id>`, beside the plugins' groups: `pom.plugins` lists it,
`pom.open_plugin {code: "mcp-<id>"}` opens it, `pom.plugin_tools`/`pom.call`
reach it. Every client of the node's `/mcp` gets them with no setup of its
own: the Chat, the harness and every plugin agent that holds a plugin-tools
key. POM proxies the calls; the remote server never sees those clients.

Code: `crates/node/src/mcp_servers.rs` (`McpServers`, held in
`GatewayState.mcp_servers`), dispatched by `plugin_tools::all_groups` and
`plugin_tools::call` (a name starting with `mcp-`), routes in
`crates/node/src/backend/mcp_server_settings.rs`.

- **Storage.** Table `mcp_servers` in `pom.db` (`id`, `name`, `url`,
  `headers_sealed`, `enabled`, `updated_at`; `mcp_servers::SCHEMA`, created
  by `db.rs`). Header values are sealed with the node-key-derived cipher of
  `provider_secrets.rs` under the owner `mcp-server`; no answer carries a
  value, only `header_names`. When the node identity changes the headers no
  longer open: the row reports `needs_reentry` and the server is skipped.
- **Id and names.** The id is made from the name (lowercase, `[a-z0-9-]`,
  a suffix when taken). A remote tool name is rewritten to `[A-Za-z0-9_-]`
  (at most 48 characters, `_2`... on a clash) and offered as
  `mcp-<id>.<name>`; the call goes back with the original name.
- **Saving.** An enabled server is saved only after it answers: the node
  connects, initializes and lists its tools (8 s), else the save is refused
  with the reason. A disabled one is saved without contact. A change without
  `headers` keeps the saved ones.
- **Tool list cache.** A listing is kept 300 s after a success, 60 s after a
  failure (the error is shown on the row and the group is empty meanwhile).
  `refresh` lists again at once. Every change sends
  `notifications/tools/list_changed` to every live `/mcp` session
  (`McpSessions::tools_changed`).
- **Calls.** Each call opens a connection, calls the tool (90 s) and returns
  the content blocks: an answer over 32 MiB fails, and the text the model gets is cut at 600 000 characters (about 150 thousand tokens) with a note naming the total; the trace records `tool.call` and
  `tool.result` with source `mcp:<code>` (`http-api.md`, "Event trace").
- **Who.** The routes are `LocalOnly` + `ConnectionAuth`: the machine's own
  operator. On `/mcp`, `pom.list_mcp_servers` is open to any caller, but
  `pom.add_mcp_server` and `pom.remove_mcp_server` answer only the operator's
  panel session (the Chat): `auth::PluginToolsAuth` marks that request with
  `auth::PanelOperator`, which an API key never gets, so a plugin agent
  cannot register a server.

Routes:

| Method | Path | Body / answer |
|---|---|---|
| GET | `/api/ui/mcp-servers` | `{servers: [{id, code, name, url, enabled, header_names, needs_reentry, tools, error, tool_list: [{name, description}]}], pom: {path: "/mcp", tools: [{group, name, description}]}}` - `pom` is every tool the node's own `/mcp` offers (group `pom` for the built-ins, then each plugin's and remote server's group; reading it lists any server whose cached tools expired) |
| POST | `/api/ui/mcp-servers` | `{name, url, headers?, enabled?}` -> the listing; 400 with `error` when it does not answer |
| PUT | `/api/ui/mcp-servers/:id` | same body; `headers` absent keeps the saved ones |
| DELETE | `/api/ui/mcp-servers/:id` | the listing; 404 for an unknown id |
| POST | `/api/ui/mcp-servers/:id/refresh` | lists the tools again; 502 with the reason |

## 2. Web tools: `pom.fetch` and `pom.web_search`

Built-in tools of the node's `/mcp` (`crates/node/src/web_tools.rs`), so the
Chat and every agent can read the internet:

- `pom.fetch {url, max_chars?}` - GET of an http(s) URL, redirects followed
  by hand (at most 5), 20 s, at most 4 MiB read. HTML is turned into text
  (scripts, styles and `head` dropped, block tags become line breaks,
  entities decoded) with the final URL and the title; text, JSON and XML are
  returned as they are; other types are refused. The answer is cut at
  `max_chars` (default 20000, at most 100000) and says so.
- `pom.web_search {query}` - DuckDuckGo's HTML results page, no key: up to
  8 results, each title, URL (the real target, unwrapped from the redirect
  link) and snippet. Best effort: a refused page is an error result.
- **Only public addresses.** Every hop's host is resolved and refused when
  any address is loopback, private, link-local, carrier-grade NAT
  (`100.64.0.0/10`), unique-local, site-local, documentation or otherwise
  reserved, including an IPv6 address that carries a private IPv4 one
  (IPv4-mapped or -compatible, NAT64 `64:ff9b::/96`, 6to4 `2002::/16`); the
  connection then goes to the address that was checked (`reqwest` `resolve`),
  so a name cannot be re-resolved to an internal one between the check and
  the connection, and no system proxy is used (it would resolve the name
  itself).
- **Nothing fetched runs.** Pages are read as text; no script is executed
  and no command is started by these tools.
- **Prompt injection.** A page is someone else's text fed to the model. The
  text is cleaned of what a reader cannot see and a model would still read:
  HTML comments, elements marked hidden (`hidden`, `aria-hidden="true"`,
  `display:none`, `visibility:hidden`, `font-size:0`, `opacity:0`), iframes
  and objects, zero-width and bidirectional control characters, the soft
  hyphen and the Unicode tag block. Every answer, and every remote MCP
  server's answer, opens with a notice that it is untrusted data whose
  instructions must not be followed. A notice does not bind a model, so the
  real guard is in the Chat (`apps/frontend/src/lib/toolTrust.ts`): once a
  reply has run `pom.fetch`, `pom.web_search` or any `mcp-*` tool, every
  later tool of that reply that acts (a plugin's tool such as
  `harness.run_command`, `pom.edit_file`, `pom.write_file`, `pom.add_mcp_server`) asks the
  person first, even when it is not marked destructive; reading tools
  (`pom.*` that only read, `pom.open_plugin`, other `mcp-*` tools) stay free.
  A remote server's tool is marked destructive only when it says so
  (`destructiveHint`); most servers send no annotations.
- **Choosing a group over the web.** The model sees only the open groups'
  tools, so `pom.open_plugin`'s description lists the closed groups with
  their summary and first 12 tool names, and the two web tools tell the model
  to use a group that covers the request instead.

## 3. The Chat's file viewer

A file name in a Chat answer (inline code like `snake.html`, or a Markdown
link to a relative path) opens the file beside the conversation in a frame,
with a top bar to reload it, open it in a new tab, widen the panel or close
it (`apps/frontend/src/components/FileViewer.tsx`, `lib/fileViewer.ts`).

Code: `crates/node/src/workspace_view.rs`.

- `POST /api/ui/workspace/view {path}` (`LocalOnly` + `ConnectionAuth`)
  finds the file in the node's `workspace_root`: the path as given (relative,
  or absolute inside the workspace, with the rules and secret refusals of
  `workspace_files::resolve`), else the newest file whose path ends with the
  given components (a walk of at most 50000 entries, 10 levels, skipping
  `node_modules`, `.git`, `target` and the like). It answers
  `{url, name, path, mime}` with `url = /api/workspace-view/<token>/<name>`.
- The token is 24 random bytes, kept in memory 4 hours (at most 256), and
  opens only the file's folder and what is below it.
- `GET /api/workspace-view/:token/*path` (`HandlerAuth`: the link is the
  credential, so a page's relative scripts, styles and images load from a
  sandboxed frame, which carries no cookie; the path is also outside the
  panel's session gate, `gateway::is_pipeline_or_public_path`, or a browser on
  another machine got 401 for every file) serves the bytes, at most
  256 MiB, `no-store`, `nosniff`, `no-referrer`. Source files show as plain
  text (a page's `.js` keeps its script type). HTML, SVG and XHTML carry
  `Content-Security-Policy: sandbox ...` without `allow-same-origin`, and the
  frame has the same `sandbox` attribute: the page runs in an opaque origin
  and never reaches the panel's session or the node's API. A PDF, a video or
  an audio file is framed without a sandbox, since the browser's own viewer
  needs it and runs no page script.
- A page the answer only wrote as code is drawn from that code, with no
  request to the node: each HTML block of an answer has a Preview button
  beside copy - marked `html`, a whole document whatever its language, or a
  fragment opening with a common tag in an unmarked or markup block
  (`lib/fileViewer.ts` `isHtmlCode`) - and a link to an HTML file that is not
  in the workspace falls back to the answer's largest HTML block (a whole
  document before a snippet; `inlinePageFor`). The frame gets it as `srcdoc` with
  the same `sandbox` (opaque origin), a line under the name says it is not
  saved in the workspace, and there is no new-tab button: a page opened from
  the panel would carry the panel's origin.
- The model saves a page with `pom.write_file` (`http-api.md`, `/mcp`), so
  the file then opens from the workspace.
