# Subsystem: UI provided by plugins

A plugin can ship, together with its backend, its own menu, screens, routes,
profiles and texts. POM only implements the generic mechanism (the
`pom-plugin-ui/v1` contract); the frontend knows no specific plugin. The native
routes `/logs` and `/statistics` remain as **advertising fallbacks** of
`EnterpriseFeatureShowcase`, but a manifest can declare one of them to replace
the screen at that URL. Other plugin screens live under each `plugin_code`'s
namespace. The real code of Request Logs and Statistics lives in
`pom-plugin-logs`, not here.

## How it reaches the browser

1. The plugin artifact (the same binary verified by SHA-256 at install time)
   carries the manifest, the JS/CSS bundle and the i18n catalogs. The plugin
   host answers the `ui.manifest` and `ui.asset` operations of the generic
   `query`. Nothing changes on the license server, and manifest and backend
   never drift in version.
2. `crates/node/src/plugin_ui.rs` validates the manifest
   (`PluginUiManifest::parse`) and serves:
   - `GET /api/ui/plugins/ui` - `{plugins: [{code, version, manifest}]}` only for
     **active** plugins with a running host and a valid manifest. Inactive,
     missing or invalid = not listed = only the fallbacks.
   - `GET /api/ui/plugins/:code/assets/*path` - only what the manifest lists in
     `assets`; content type from a closed list, `nosniff`, `no-cache`. This
     includes the menu PNG and documentation Markdown. i18n catalogs go through
     `validate_catalog` before leaving.
   Both sit under `/api/ui/plugins`, open to every profile
   (`RouteScope::LocalOnly`, since plugins are local to each node: no other
   node reaches them, signed or not); the authorization of the data the screen
   reads stays in the plugin's routes (for example `/api/ui/requests`, where
   only an admin of the chain reads other nodes' requests).
3. The frontend (`usePluginUi`) stores the result in `lib/pluginUi.ts`. The menu
   (`components/nav.ts`), the profile guard (`lib/access.ts`), text loading
   (`lib/pluginI18n.ts`) and the router (`App.tsx`) all read the same validated
   registry. The Plugins screen invalidates that query after activation,
   install, update or deactivation actions, so navigation follows the change as
   soon as the node confirms it; the 30 s polling covers changes made outside
   this tab.

## Manifest (`pom-plugin-ui/v1`)

| Field | Rule |
|---|---|
| `schema`, `plugin_code` | `pom-plugin-ui/v1`; the code must be the installed plugin's |
| `icon_image` | optional; path of a `.png` asset. The frontend uses it in the menu and falls back to `menu[].icon` when the image fails or is missing. It replaces the icon of every menu entry of the plugin |
| `app_icon` | optional; path of a declared `.png` asset: the app's own icon on Services and Plugins, apart from the menu (a plugin with several entries keeps their Lucide icons). Without it those screens use `icon_image`; the store's icon, when the store lists the plugin, comes first |
| `display_name` | optional; the product's name per language (`en` required, up to 60 bytes each): what Services, notices and loaders call the plugin, instead of its first menu label. The store's name, when it lists the plugin, comes first on Services |
| `lifecycle` | optional; `resident` (default, the process starts with POM and the heartbeat restarts it, unless the operator closed it) or `on_demand` (see "On-demand processes"). Any other value refuses the manifest |
| `surface` | optional; how the plugin appears in the shell. `app` (default, the behaviour of hosts before this field) pins the plugin as an app icon on the dock and Pieces. `service` keeps the process running but hides the app icon: the dock draws a settings gear for it that opens the configuration window declared in `menu`/`routes`. A `service` requires a `resident` lifecycle (`surface: "service"` with `on_demand` refuses the manifest). The field is additive: an older host ignores it and the plugin still works as an app |
| `description` | optional; short text per language (`en` required, up to 2000 bytes each), shown on the Plugins screen card |
| `screenshots` | optional; up to 8 images (`.png`, `.jpg`, `.jpeg`, `.webp`, `.gif`) as paths relative to the root of the plugin's GitHub repository or `https://` URLs without credentials. They are not assets and the node never serves them: relative paths become `https://raw.githubusercontent.com/<owner>/<repo>/HEAD/<path>` and the browser loads them straight from GitHub |
| `menu[]` | `id` (unique in the manifest, including children), `label` per language (`en` required), `icon` (a known name, otherwise generic), `to`, optional `roles` (`admin`/`worker`/`visitor`) or legacy `profiles`; both fields are validated and retained for compatibility, but do not restrict plugin UI visibility in the current POM. `group` is accepted but does not organize items. Optional `section: "settings"` puts a leaf item inside POM's Settings section, before About (older hosts ignore it and keep it at the root) |
| `menu[].children[]` | optional; submenus with `id`, `label`, `icon`, `to` and optional role metadata. With children, the item becomes an expandable section of the sidebar; the parent's `to` is still required for hosts without submenu support |
| `routes[]` | `path`, `screen`, optional `roles` (`admin`/`worker`/`visitor`) or legacy `profiles` (`admin`/`worker`/`visitor`, non-empty), `full_bleed`; role metadata is validated and retained, but does not restrict plugin routes in the current POM |
| `screens{}` | `module` (ES asset), `export` (default `default`), `styles[]` |
| `i18n{}` | language -> JSON asset; if present, `en` is required |
| `documentation` | optional; current format with `guides[]` and `reference[]`, each entry with `id`, a localized `title` (with `en`) and a relative Markdown asset under `docs/`; a published list of `docs/*.md` paths is also normalized into guides |
| `assets[]` | closed list; relative paths, no `..`; everything screens, documentation and i18n mention must be here |

A manifest that also publishes documentation uses this format. The plugin
keeps the files inside the package's `docs/` folder; POM does not write or move
them into the workspace.

~~~json
{
  "icon_image": "ui/icon.png",
  "documentation": {
    "guides": [
      {
        "id": "getting-started",
        "title": {"en": "Getting started", "pt-BR": "Primeiros passos"},
        "asset": "docs/guides/getting-started.md"
      }
    ],
    "reference": [
      {
        "id": "configuration",
        "title": {"en": "Configuration"},
        "asset": "docs/reference/configuration.md"
      }
    ]
  },
  "assets": ["ui/icon.png", "docs/guides/getting-started.md", "docs/reference/configuration.md"]
}
~~~

The `/admin-ui/documentation` screen adds the guides and reference of active
plugins to the system documentation. It downloads each Markdown file through
the assets route only when the person opens it; an inactive plugin or an
invalid manifest publishes no pages. A page may come in Portuguese too: when
the manifest's `assets` also lists `docs/guides/x.pt-BR.md` beside the declared
`docs/guides/x.md`, the Portuguese interface reads that file instead. An image
the Markdown links by a relative path (`![...](../images/en/screen.png)`) is
resolved against the page's own folder and fetched through the same assets
route, so it must be declared in `assets` and served as `image/png` or
`image/svg+xml`. The pages are plain Markdown: the `:::` blocks of POM's own
guides (`apps/frontend/scripts/guides-md.mjs`) are not available to plugins.
The `logs` plugin (`pom-plugin-logs`) documents its screens this way.

The host normalizes each `menu[].to` and `routes[].path` under
`/<plugin_code>/...` and keeps both in the same registry. So
`plugin_code: "base"` with `to: "/example"` and `path: "/example"` uses
`/base/example` both in the link and in the matcher; in the browser, the
basename adds `/admin-ui`. Repeated and trailing slashes are normalized. A
prefix already equal to the `plugin_code` is not duplicated, which keeps
manifests that already carry that segment working. Paths with `.`/`..`,
encoded separators, an invalid schema, a mismatched code or inconsistent
structures make the host ignore the whole manifest. A menu target must also be
covered by a declared route.

Different plugins can use the same relative path: their targets end up at, for
example, `/base/example` and `/analytics/example`. `/logs` and `/statistics`
are native extension points: if exactly one active plugin declares one of
them, its route and menu use the native URL and replace the matching fallback.
If two plugins claim the same point, neither takes the native URL and both stay
under their namespaces, avoiding a collision. Without a single declaration,
POM's fallback stays available.

New menus are shown as top-level items right after the entries the same plugin
already holds (the logs plugin's Quota follows its Statistics), or before
Documentation when the plugin holds none, in the order they appear in the
manifests and in the plugin list. An item with `children`
becomes an expandable section, like Models or Network, with one submenu per
child visible to the profile; the section disappears when no child is left. The
`group` field still has no effect. Older hosts ignore `children` and only show
the parent's `to`, which is why the contract is still `pom-plugin-ui/v1`. The
registry normalizes each target once and both navigation and the router
consume that same path. The `/admin-ui` basename is still applied by
`BrowserRouter`, including on direct reloads and browser history navigation.

Every active plugin menu and route is available to `admin`, `worker` and `visitor`
profiles. Each node owns its installed plugins, so manifest `roles` and legacy
`profiles` are validated and preserved for compatibility with older hosts but
do not gate this POM's plugin UI. The POM's native route restrictions still
apply: for example, `visitor` cannot open `/deployments` (deployment logs
included), even when a plugin claims an extension point. `/logs` and
`/statistics` open to a `visitor` only when an active plugin serves them, and
show the requests that entered through that node; the advertising fallback is
not shown to it. Plugin APIs and
sensitive operations must enforce their own authorization on the backend.

The registry lives in `lib/pluginUi.ts`: `setPluginUi` validates and installs a
manifest, `resolvePluginRoute` resolves a declared target (including the single
native claim of `/logs` and `/statistics`), `pluginRouteProfiles` and
`pluginMenuItems` answer what the router and the menu may show, `pluginLabel`
resolves `pluginDisplayName`, `pluginAssetUrl` resolves a declared asset, and
`pluginSlot(id)` returns the first active claimant of a native slot. The
registry knows no specific plugin.

## Screens

`components/PluginScreen.tsx` imports the asset module (same origin, the
session applies) and mounts the declared export as a React component of the
app's own tree, with an `ErrorBoundary`; a failure becomes an error card. The
host remounts the screen when the normalized route changes, including between
targets of the same `plugin_code`, so an internal navigation does not retain
the previous route's component. The plugin does not bundle another React:
`lib/pluginHost.ts` exposes on `globalThis.__POM_HOST__` React, ReactDOM, the
JSX runtime, React Query, the design kit (`components/ui`), `format`,
`useI18n`, `useTheme`, `useCluster`, `api.get`, `api.post`, `Modal`, `TelemetryLine`,
`ExecutionTelemetry`, `Markdown`, `Terminal` and `storageKey`. The plugin swaps those
imports for reads of that object when bundling; hooks and contexts are the
application's. The surface is versioned (`PLUGIN_HOST_VERSION`) and only grows
compatibly. Version 2 added `context()` (current language and theme), `events`,
`protocol` and `plugin(code)`, the door to the event protocol described below.
Version 3 added `TelemetryLine` (the basic one-line telemetry) and the
`chat.telemetry` slot; the detailed telemetry view left the POM, so
`ExecutionTelemetry` is kept only for bundles built against version 2 and now
renders that basic line. Version 4 added `plugin(code).rpc`. Version 5 added
`ui.Tabs`, the panel's tab row: folder tabs over the content below, the chosen
one marked by a teal line on top, drawn from the theme's `--tab-*` tokens
(`--tab-bar`, `--tab-ink`, `--tab-ink-on`, `--tab-line`, `--tab-card`,
`--tab-accent`, `--tab-icon`, full colours in both themes). Version 6 added
`ready()`, the screen's "finished rendering" signal described below. Version 7
added `plugin(code).loader`, POM's loader and installer over the screen (below,
"POM's loader and installer"). Version 8 added `api.post`, a same-origin POST
to the node's API with the panel's own credentials (the connection key and the
admin access token the tab holds), so a screen can act on the node routes it
draws; the Hugging Face plugin starts downloads and saves the token with it.
The node still authorizes every call. Version 9 added `components.Terminal`,
the panel's log terminal (`components/Terminal.tsx`, the one the cluster
console and the Logs screen draw): `lines` are strings or
`{ key?, source?, time?, level?, text }`, with `loading`, `error`, `notice`,
`empty{title, hint}`, `compact`, `copyLimit`, `className` and `testId`; it
follows the bottom while the reader stays there and copies the last lines. A
plugin that shows its engine's or service's output draws it with this instead
of a terminal of its own, falling back to its own markup on an older host.
Version 10 added `plugin(code).window.setActions(actions, onAction)`: up to
four icon buttons `{id, label, icon?, active?}` (`icon` one of `settings`,
`sliders`, `pencil`, `server`, `plug`, `phone`, `smartphone`, `key`, `info`,
else the settings icon) on the right of the screen's window title bar, of the
top bar in full screen mode, and of the top bar on a phone. `onAction(id)`
runs on a click; the call returns the function that removes the buttons
(only if no newer call replaced them), which the screen calls on unmount.
A screen in a dock window's iframe registers through the top window's store
(`lib/windowActions.ts`). A screen's preferences go there instead of floating
over its content; on an older host it keeps its own buttons.
Version 16 adds `plugin(code).engine.call(engineCode, path, body, {signal?})`
and `plugin(code).engine.models(engineCode)` (`lib/chatEngine.ts`). Calls post
JSON through the node's `/v1/engines/:code/*path` with the panel's chat key;
models lists the `/v1/models` ids whose `x_pom.engine` or `x_pom.engines`
includes `engineCode`. Non-2xx route answers reject with the node's message.
For a logged-in panel user, the server's live session chat key carries exact
route scopes from installed plugin manifests; the chosen model must still be
served by that engine, and the serving plugin must declare the route in its
installed manifest and running service. Route limits, quota and audit remain
server-enforced. Other inference API keys still require an explicit
`engine_scopes` grant.
Version 17 adds `api.del(path)` and `api.postRaw(path, blob)` (a file as the
request body, same credentials as `api.post`) and `branding` (`current()`,
the name and tagline on screen and whether a branding is applied; `reload()`,
which reads `/api/public/branding` again and redraws the panel when it
changed). The logs plugin's Branding screen uses them (`http-api.md`,
`branding`; `web-ui.md`, "Branding").

The plugin's CSS uses the same color tokens (CSS variables) as POM.

## A plugin's log on the Logs screen

The Logs screen (`lib/logsHub.ts`, every admin and worker, no plugin needed)
has one tab per log source: llama.cpp, and each plugin service that publishes
a log. A service publishes one by answering `host.services` with
`"logs": true` (any kind: an image studio, a vector database) and handling
`rpc.logs`: params `{ service, lines }` (the service id and the most lines the
screen shows, 500), reply `{ lines: string[] }`, oldest first. The query
carries `profile`, which is `admin` when another machine's admin reads the log
through this node (the node already proved the caller is an admin) and the
local profile otherwise. A service of kind `inference` gets its tab even
without `logs`: the node reads the `log` array its `rpc.status` returns, which
is what the engine plugins released before this contract answer. The node
reads every source through `GET /api/ui/logs/read` (`http-api.md`), and an
admin reads another machine's by `node_id`.

## Opening a plugin screen

Importing the module and mounting it is not having the screen on screen: the
first page of the audit or the first insights answer is still on its way, and
showing the screen that early is a page that fills in front of the person. So
`PluginScreen` keeps the puzzle animation of `components/PluginLoading.tsx` -
the same three pieces the Chat draws when the network serves no model
(`MissingPiece`, `variant="loading"`, its fourth piece hovering over the slot)
- and takes it away on the first of two things:

- the plugin calls `__POM_HOST__.ready()` (host version 6) once its own content
  is on screen; or
- `PLUGIN_READY_GRACE_MS` (2 s, `lib/pluginReady.ts`) ends.

The screen is mounted from the moment its module arrives, under the animation
and out of sight (`.pom-plugin-pending` in `index.css`: laid out for real, so
its charts and tables measure a real box, but invisible, `aria-hidden` and
unreachable). It has to be mounted to be able to give the signal. When the gate
opens the wrapper becomes `.pom-plugin-open` (`display: contents`), so the
screen sits exactly where it would without the wrapper and is never remounted.

The gate is armed by the mount and disarmed when it goes away, so a `ready()`
from a component the host is not waiting on - a slot inside a native screen,
for example - resolves nothing. **The signal is never required**: a plugin that
does not know it is opened by the wait, and a plugin built for an older host
simply has no `ready` to call. POM owns no plugin's decision about when its own
content is complete.

The same animation also covers the moment before the node answers
`GET /api/ui/plugins/ui`: while that answer is on its way the registry cannot
know whether a plugin claims `/logs` or `/statistics`, so `App.tsx` draws the
pieces instead of the advertising card of `EnterpriseFeatureShowcase` - the
fallback would otherwise flash in front of the plugin that is about to take the
screen.

### POM's loader and installer

A plugin that has work to do before its screen is usable - installing a
runtime, starting a process - does not draw a loading screen of its own: it
asks POM to keep the cover and says what is happening (host version 7,
`lib/pluginLoader.ts`, drawn by `components/PluginLoader.tsx`). The commands
ride the `pom-plugin-events/v1` command channel (below), as `CustomEvent`
`pom:plugin-request`, same-origin `postMessage` or
`__POM_HOST__.plugin(code).loader.*`:

| Type | Payload | Effect |
|---|---|---|
| `loader.show` | `{title?, message?}` | the generic pieces, no bar |
| `loader.progress` | `{title?, message?, progress}` | installer: bar, integer percentage, message |
| `loader.error` | `{title?, message, retry?}` | the fourth piece rose, the message, "Try again" unless `retry: false` |
| `loader.success` | `{title?, message?}` | the puzzle completes; the screen opens after `LOADER_SUCCESS_MS` (1 s) |
| `loader.hide` | `{}` | the screen opens now |

- `title` <= 200 and `message` <= 2048 characters, trimmed; `progress` must be a
  finite number, clamped to 0..100 and rounded; anything else is answered
  `request_invalid`. Without `title` POM writes its own ("Opening X",
  "Installing X", "Could not install X", "X installed").
- The bar never moves backwards on screen (a lower `progress` keeps the bar and
  updates the message); a progress after an error starts afresh.
- **While the plugin holds a loader state the screen stays covered** whatever
  the ready gate says: `ready()` and the 2 s grace do not take an installer or
  an error away; only `loader.hide` or the end of `loader.success` do. A
  `loader.*` command after the screen opened covers it again. A plugin that
  never sends one opens exactly as described above.
- The loader belongs to the mounted screen: `PluginScreen` arms it in an effect
  of its first commit (never while an on-demand plugin is stopped), which is
  always before the screen module, imported asynchronously, can mount and
  report; unmounting forgets the state. A command for a plugin whose screen is
  not mounted is answered `failed` with `screen_not_mounted`. Loader commands
  skip the bridge executor's catalog check: the mounted screen is what proves
  the plugin. The SDK path needs no bridge at all; the DOM and `postMessage`
  channels are the ones `PluginBridge` listens on, as for every command.
- "Try again" puts the generic pieces back and publishes `loader.retry` to that
  plugin only; the plugin starts over and reports again.

## On-demand processes

A plugin whose manifest declares `"lifecycle": "on_demand"` keeps its license
and installation, but its host process runs only while the operator has it
open. The node does not start it at boot, and the heartbeat does not restart
it; the node reads the flag from the last `ui.manifest` it saved in `pom.db`
(`plugin_ui_manifest:<code>`), so the decision holds before any process exists.
A resident plugin behaves as before.

An inference engine may be on demand (vLLM and Avalon are, with no menu
entry): Settings > Services starts and stops it, marked as an
inference engine, with the model it serves. `plugin_engine::run` opens an
on-demand engine before `engine.load`, so a deployment or a restart that
resumes a slice starts it. The node saves the inference services an
on-demand plugin publishes while it runs (`plugin_inference_services:<code>`
in `pom.db`) and keeps publishing them while it is stopped with status
`stopped` (`PluginManager::with_saved_inference_services`), which the deploy
screen counts as usable. `POST /api/ui/plugins/<code>/close` on the engine
this machine serves its model with releases that model first (as
`/api/ui/unload`), or the supervisor would open the engine again. A POM
older than this never starts an on-demand plugin by itself, so an on-demand
engine needs a node that has it.

- The menu keeps listing the plugin with its saved manifest while the process
  is stopped (`GET /api/ui/plugins/ui` returns `on_demand` and `running`).
  Its labels, icon and documentation load too: `GET
  /api/ui/plugins/<code>/assets/<path>` serves the i18n catalogs, the
  `icon_image` and every declared asset under `docs/` (the guide and reference
  pages, their `.pt-BR.md` variants and their images) from the copy the node
  keeps in `pom.db` (`plugin_ui_asset:<code>:<path>`), written from every live
  `ui.asset` answer and copied from the running host once per manifest, and
  checked like a live answer. A plugin must run once after it is installed or
  updated for that copy to exist. Any other asset still needs the process.
- Clicking the menu item calls `POST /api/ui/plugins/<code>/open`, which starts
  the process, and then opens the screen. Reached by address while stopped, the
  screen shows the puzzle of `components/MissingPiece.tsx` with its fourth
  piece paused, "The <name> piece is paused", why (closed, it uses no memory,
  processor or GPU, and keeps its settings), that it can be closed again with
  the X, and an "Open <name>" button.
- **Pieces** (`routes/Pieces.tsx`, `/pieces`, a main menu entry below
  Plugins; `/config/services` and `/config/background-services` redirect)
  shows every
  plugin as an app icon with its name (the store's name and icon first, then
  `display_name` / `app_icon`) on a desktop: the POM pieces animate on a dark
  sky behind it, the stopped apps are free icons the operator drags anywhere
  (kept in the browser), and the open ones sit on the POM's dock, which floats over every screen
  (`components/pieces/`),
  resident ones pinned before a divider and closable ones after it. An
  open on-demand app closes from its X (confirmed, then `/close`); a click on
  the icon opens the app's settings window: open or close it, its memory, and
  how it loads on this machine. It is the only place to close a plugin with no
  menu entry (`pom-plugin-goose`, the engines).
- **The operator picks how a plugin loads.** `POST /api/ui/plugins/<code>/lifecycle`
  `{lifecycle: "on_demand" | "resident" | null}` saves the choice for this
  machine (`plugin_lifecycle:<code>` in `pom.db`), over the manifest's
  `lifecycle`; `null` gives it back. `PluginRuntime::on_demand` reads the
  choice first, so boot, heartbeat, open and close follow it; turning a plugin
  always on starts it at once. `GET /api/ui/plugins/ui` reports
  `lifecycle_default` (the manifest's) and `lifecycle_override`. The logs
  plugin (the business pack) is always on (`ALWAYS_ON_PLUGINS` in
  `plugins.rs`): `on_demand` is false whatever is saved, the route refuses
  `on_demand` for it, and the panel offers no choice.
  `GET /api/ui/plugins/ui` adds `memory_bytes` to a running plugin: the
  resident memory of its host's process tree (`process_memory.rs`, `/proc`
  on Linux; omitted elsewhere or when unmeasurable).
- A running on-demand plugin shows an X badge in the menu; `POST
  /api/ui/plugins/<code>/close` stops the process and leaves the plugin
  installed and licensed.
- A resident (always on) plugin can be closed too, from the same X (the
  Notification Center, the dock, the right-click menu, its settings window):
  always on is how it loads when POM starts, not a lock. The runtime marks it
  stopped by the operator (`operator_stopped`, in memory only): boot, the
  heartbeat and restore do not start it again and it stays `active`, until
  `open` (by hand, or a caller that needs it, as an on-demand one) or the next
  start of POM. Only `ALWAYS_ON_PLUGINS` refuse `/close` (409); `/open` on a
  running resident plugin changes nothing. Both routes are same-origin only.
- Installing a plugin still starts its process, as before. A plugin whose
  manifest has never been saved has no menu entry until it runs once; the
  saved manifest is what keeps the menu after a restart.
- While the process is stopped, the plugin's services and inference engine are
  unavailable to the cluster, the same as any stopped host.

## Plugin RPC

A plugin screen that needs more than reading (saving settings, a directory,
custom queries) calls `__POM_HOST__.plugin(code).rpc(op, params)` (host
version 4). It posts to `POST /api/ui/plugins/<code>/rpc/<op>`; the node
forwards `{params, profile, node_id}` to the plugin's `query` as operation
`rpc.<op>` and returns the plugin's JSON reply as is. The node knows no
operation and checks only the name, the size (256 KiB), the same origin and
that the plugin is active. `profile` is the node's persisted profile
(`admin`, `worker` or `visitor`) and `node_id` its own id, so the plugin
decides who may call each operation and what each profile sees; the logs
plugin, for example, lets only `admin` edit its directory and rules, and keeps
any other profile to the requests this node received, since its store can hold
rows from a time the node was an admin. On the browser side the helper is
`scopedPluginApi(code).rpc(op, params)` (`lib/pluginEvents.ts`), which posts to
that route for one plugin only.

## Slots inside native screens

`slots` maps a slot id (lowercase, dots, dashes or underscores, up to 64
characters; at most 16 per manifest) to a key of `screens`. Both
`plugin_ui.rs` and `lib/pluginUi.ts` reject a manifest whose slot names an
undeclared screen. A host screen that offers a slot asks
`usePluginSlot("<id>")` (`components/PluginSlot.tsx`) and renders `PluginSlot`
with its own props; the first active plugin in the node's order that claims the
id wins. Loading or render failures show the slot's fallback instead of an
error card. Hosts ignore slot ids they do not offer.

| Slot | Where | Props |
|---|---|---|
| `chat.telemetry` | end of the compact telemetry line under each Chat answer (not for `visitor`, not while streaming) | `ChatTelemetrySlotProps` in `lib/chatTelemetry.ts`: `messageId`, `trace`, `timings`, `source`, `environment` (cluster snapshot, network RTT, runtimes - fetched only while a plugin claims the slot), `model`, `onAsk({visibleText, requestContent})`, `askDisabled` |
| `shell.overlay` | over every screen of the shell, mounted once per tab (`components/ShellOverlay.tsx`, never inside a dock window's frame), host version 12 | none. The wrapper is `fixed inset-0` with `pointer-events: none`: the component positions itself and gives its own elements `pointer-events: auto`. The claimant should be `resident`, since the slot mounts on every screen |
| `shell.toolbar` | the top bar, before the date and time (`components/ShellSlots.tsx`), host version 14 | none. Drawn inline at the bar's 24 px height: one or two icon buttons. Claim it from a `resident` plugin |
| `shell.dock` | inside the dock's row, on its right, before the hide chevron (`components/ShellSlots.tsx`), host version 14 | none. Takes no room while the component renders nothing and hides with the dock; keep it about the height of a dock icon |

~~~json
{
  "screens": { "chat-telemetry": { "module": "ui/screens.js", "export": "chatTelemetry", "styles": ["ui/plugin.css"] } },
  "slots": { "chat.telemetry": "chat-telemetry" }
}
~~~

## Release preferences and host context

Local preferences are not part of the `pom-plugin-ui/v1` screen contract
above. The typed schema is optional in `PluginManifest.preferences` in the
release/license contract (`crates/enterprise-protocol`): boolean toggles and an
optional storage directory field. POM validates that schema, applies the
defaults, persists the values per `plugin_code` in `pom.db` and never sends the
values to the license server nor treats them as entitlement. The Plugins
screen edits the values in a modal opened by the gear icon at the top of the
card, only while the plugin is active, and shows the reason returned by the
node when saving is refused. An absolute storage directory that does not exist
yet is created on save. After saving, the node resends `host.configure` and
sends `host.event` with `preferences.changed`.

### Engine routes (`engine_routes`)

An inference engine plugin may declare, in its release manifest, the routes
it serves beyond generation (`PluginManifest.engine_routes`,
`enterprise_protocol::engine_routes`; the contract is in the
`pom-inference-engine` skill's `engine-contract.md` and `inference.md` 7.1).
The install dialog lists them under "Routes this plugin registers"
(`installEngineRoutesNote` in `Plugins.tsx`, `lib/pluginEngineRoutes.ts`):
the public path, what each takes and returns, how it is metered and whether
its input is kept. A trusted plugin that declares routes is not installed
without that dialog, and an update that adds a route, takes a larger body,
changes the unit or stops keeping the input is marked in amber, in the dialog
and in the updates check (`engineRoutesWiden`). The plugin's status carries
the installed release's `engine_routes`.

### Tools (`tools`)

The release manifest may also carry a `tools` section
(`PluginManifest.tools`, `enterprise_protocol::tools`): `{summary, list:
[{name, description, input_schema, destructive?}]}`. `summary` is one line
(at most 200 characters) shown while the plugin is closed; `list` has at most
16 tools; a name matches `^[a-z][a-z0-9_]{0,47}$` and is unique;
`input_schema` is a JSON object (JSON Schema for the arguments);
`destructive: true` makes the POM Chat ask before running it. The node
exposes a tool as `<code>.<name>`. A plugin without the section offers no
tools, and a node released before the section refuses a manifest that has it
(update POM first). A tool is offered only while the plugin's host is ready.

The node forwards a call as the plugin operation `rpc.tools.call` with
`{name, arguments, profile, caller_plugin?}` (`profile` is this node's
profile; `caller_plugin` is set when another plugin called) and the plugin
answers `{content: [MCP content blocks], is_error?}`; any other reply becomes
one text block. **A call has 10 s** (`TOOL_IPC_TIMEOUT`, also the IPC query's
limit, because `pom-plugin-host` serves one IPC request at a time): work that
takes longer starts in the background, returns a handle and is polled by a
second tool. The serialized result is at most 1 MiB. The agent side is `/mcp`
(`http-api.md`); the first providers are the harness plugin (six tools, with
`notify_user`/`ask_user` confirmations) and openmausbot (six tools, calling
and called). Clients that do not reread the tool list after `list_changed`
use the built-ins `pom.plugin_tools {code}` (descriptions and input schemas,
opens nothing) and `pom.call {tool, arguments}` (runs `<code>.<name>` without
opening the plugin). Code: `crates/node/src/plugin_tools.rs`, `mcp.rs`.

The same release manifest may carry a `sandbox` section
(`PluginManifest.sandbox`, `enterprise_protocol::sandbox`): `network`
(`loopback` default, `internet`), `listen` (`loopback` default, `network`),
`gpu`, `read_paths` (absolute or `~/`, no `..`, at most 16) and `tmp` (read
and write in `/tmp`: the plugin's own under the Linux extra layer, the
machine's shared one on the baseline, `/private/tmp` on macOS; for programs
that write there whatever `TMPDIR` says) and `mcp` (the node's `/mcp`: its
own plugin-tools key in `host.configure.mcp`, see below). Absent, the
plugin is a legacy plugin and runs as it always did, with no sandbox; that is
the compatibility rule of the plugin sandbox
(`docs/superpowers/specs/2026-11-27-plugin-sandbox-design.md`). Unknown fields
and values are accepted and an unknown value reads as the narrowest one. The
node keeps the declaration of the installed release (license, GitHub and
development installs, the last read from the source's `release/manifest.json`
or root `manifest.json` at rebuild time) and the Plugins screen shows it as a
badge on the card: "Not sandboxed" for a legacy plugin, "Sandbox declared"
while the declaration is not applied (`POM_DEV_MODE=1` with
`POM_PLUGIN_SANDBOX=off`, or a host started before the release that declared
it: a running plugin keeps its process until it is closed and opened again),
"Sandbox" once the running
host reported a level (`PluginStatus.sandbox_enforced`, `sandbox_level`); the
tooltip lists what it asks for, the level and that the network is not
isolated yet.

The operator may let one plugin run without its sandbox on this machine: the
card's "Run in its sandbox" box (`POST /api/ui/plugins/:code/sandbox`
`{"enabled": false}`, after a warning). The choice is a local setting
(`plugin_unsandboxed:<code>`, `PluginStatus.sandbox_off`), restarts the plugin,
or tries a failed start again, and goes away when the plugin is uninstalled.

On Linux, macOS and Windows the node resolves the declaration into a policy
(`plugins::sandbox_launch`) and `pom-plugin-host` applies it before loading the
plugin (`crates/plugin-host/AGENTS.md`). On Windows that is an AppContainer of
the plugin's own (level `app_container`): the same folders, granted through
their ACLs and taken back on uninstall; no access to processes outside it;
`HOME`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `TMPDIR`, `TEMP` and `TMP`
inside the home; the database moved to `<data dir>/<code>.sandbox/` (a file
symlink needs a privilege few Windows users have), granted too, with a
directory junction `<code>` to the home beside it, so the home a plugin
derives from `POM_PLUGIN_DB` (`<folder>/<code>`) is the one it always had;
`tmp` grants nothing. The first start of each sandboxed plugin asks
the operator through UAC to exempt its AppContainer from the loopback block
and to add POM's inbound loopback permit (the exemption alone lets the plugin
reach the node, not the node reach the plugin's servers), which keeps the
network as open as on the other systems; declined, the plugin
does not start (`sandbox_unavailable:`) and is asked again after 10 minutes, or at once when the operator
installs, activates, updates or presses "Try again" on the card (`POST /api/ui/plugins/:code/retry`). An install or update (GitHub,
licensed or development rebuild) starts the new host with the new release's
own declaration (`start_host_in`), before its install state is stored; a
restart reads it back from that stored state. Landlock and seccomp on Linux, a
Seatbelt profile through `sandbox_init` on macOS (level `baseline`, no PID
namespace; a `TMPDIR` too long for engine sockets moves to
`/private/tmp/pom-<code>` instead of `/dev/shm`). What changes for a sandboxed
plugin (the `/proc`, `/dev/shm` and namespace points are Linux's):

- it reads and writes only its home `<data dir>/<code>/`, the workspace,
  the model folders, `/tmp` when the manifest sets `tmp`, and the inference sessions folder (`strata-sessions`
  under the KV snapshots, the `session_dir` an inference service is handed;
  `plugins::plugin_session_dir`), and reads the system folders, its install folder and its
  `read_paths`; a development build also reads its mounted source folder
  (`plugin_dev::with_source_readable`), where what it prepared (an engine
  runtime) stays; the data folder (`pom.json`, the node's keys, `pom.db`) and
  every other plugin's home are out of reach;
- on an instance (`instances.rs`), its home holds links to the host's
  `<host>/<code>/` entries (`mirror_home`); Landlock grants a path where it
  really is, so the node also grants each link of the home whose real target
  lies inside the host's folder of the same plugin
  (`plugins::instance_shared_plugin_dirs`), and nothing a link points to
  elsewhere
- a sandbox cannot be widened in place: a host started before the node
  context exists (at boot) has no model folders, so when the context arrives
  naming other folders than the ones the running sandbox was started with
  (`plugins::context_folders`), the node restarts that plugin's host instead
  of only handing it the new context (`reconfigure_running_host`)
- its database moves into its home and a symlink stays at `POM_PLUGIN_DB`
  (SQLite follows it and keeps its `-wal` beside the real file); a plain file
  at the old path beside a moved one is a refusal to start, not a guess;
- `HOME` is `<home>/home` and `TMPDIR` `<home>/tmp` (or `/dev/shm/pom-<code>`
  when that path is longer than 60 bytes, for the Unix sockets engines put
  there); on the baseline `/tmp` is not reachable, under the extra layer it is
  a tmpfs of its own;
- it cannot signal, `ptrace` or read the memory of any process outside its
  tree. On the baseline it still sees other processes in `/proc` (their
  command lines included) and shares `/dev/shm`; the extra layer (own PID,
  mount and IPC namespaces) hides them, and needs unprivileged user
  namespaces: an AppArmor profile with `userns,` for `pom-plugin-host` on
  Ubuntu 23.10 and later, and in Docker a seccomp profile that allows
  `unshare`, an AppArmor profile and `systempaths=unconfined`
  (`docs/reports/2026-11-27-plugin-sandbox-linux-spike.md`); the host profile
  is `packaging/apparmor/pom-plugin-host` and the Docker opt-in is in
  `packaging/docker/README.md`;
- the network is not filtered yet: Landlock cannot tell loopback from the
  internet. A network namespace with the node reached over
  `host_api.socket_path` and the plugin's servers bridged for the proxy is the
  next step. `enterprise_protocol::sandbox_widens` (and its
mirror `lib/pluginSandbox.ts` on the screen) tells whether an update asks for
more, leaving the sandbox included. The GitHub install dialog lists what a
release with a sandbox asks for (a POM team plugin that declares one goes
through the dialog instead of installing at once) and, on an update that asks
for more, says so in amber; the "Check for updates" list marks such an update
"Asks for more permissions". A license-server release shows nothing before
install, because the store's listing does not carry the sandbox.

`host.configure` includes the local values under `preferences`, together with
the gateway context, for the active plugin itself. This is IPC between the node
and the local host, not traffic to the license server. The **Add from GitHub**
card sits at the top of the right column, above license activation, and
neither reads nor queries the server catalog. The operator registers any
public GitHub repository; POM reads `manifest.json` from the root or, if
missing, `ui/manifest.json` (`pom-plugin-ui/v1`) and lists the published
releases together with the manifest metadata. In the second format, each
release attaches the per-platform manifest `pom-plugin-<os>-<arch>.json`. The
manifest declares `plugin_code`, name, `plugin_abi`, features, optional
preferences and an `artifacts` map per `<os>-<arch>`. Each repository becomes
(or joins) a plugin card with a select of only the releases compatible with the
node, preselected on the latest, and the Install or Update action; the operator
can pick an older tag. POM validates ABI and manifest, requires the SHA-256
digest from the GitHub API, downloads and verifies the asset and installs the
chosen version without checking whether it needs a license. The repository
list stays local to the node; installing creates no lease, grant or
entitlement. Plugin activation/licensing stays separate. Any profile (`admin`,
`worker`, `visitor`) can register repositories, install and activate plugins on its
own node. See `enterprise-licensing.md` for contract, integrity and
persistence.

The `workspace_root` field of the same contract is the only configurable root
for user projects and dynamic plugin data. Projects live directly under that
root. Each plugin must keep its dynamic state under a hidden directory
namespaced by its own `plugin_code`, for example `.deepseek_harness`;
project-specific data, when needed, lives inside the matching hidden directory
in that project. Runtime and fixed install files stay outside the workspace.
POM neither migrates nor removes existing plugin content: adopting the field
applies to new data and the plugin decides how to preserve its legacy data.

## Local rebuild in development

The local Compose mounts `POM_DEV_PLUGINS_DIR` (default `..`, the workspace directory containing the sibling plugin repositories) at
`/opt/pom/dev-plugins` and enables `POM_DEV_MODE=1`. The optional cluster
overlay in `pom-cluster-config` keeps each source bind read-only and overrides
the build image to `dev-runtime`; that target includes Rust/Cargo and native
tools, exposes the toolchain to the non-root node user and sets `CARGO_HOME`
to a writable cache in the project data volume. The release
`runtime` image still has no compiler. The panel offers the rebuild block on every
profile when `/api/ui/node` confirms `pom_dev_mode=true`.

The backend discovers direct child directories named `pom-plugin-*` under the
source mount; a mounted directory is listed only when its Cargo manifest and
root `manifest.json` or `ui/manifest.json` are valid and all plugin manifests
agree on a safe `plugin_code`. The code-server source uses
`plugin_code: "code_server"`. `GET /api/ui/plugins/dev-sources` lists only
valid mounted sources. The PrincipalOnly route
`POST /api/ui/plugins/dev-sources/:repository/rebuild-install` uses fixed
arguments for `cargo metadata --no-deps --locked` and `cargo build --release
--locked`, requires a single `cdylib` target and checks canonical source and
manifest paths. `CARGO_TARGET_DIR` points to
`<project_root>/.pom-dev-plugin-builds/<repository>`, outside the mounted source,
so read-only source binds are supported; the installed artifact must canonicalize
inside that build directory. There is no shell command and no build argument
taken from the request.

A plugin whose build needs more than `cargo` (a UI bundle, a runtime archive)
declares it in its manifest, and the rebuild runs those steps after
`cargo metadata` and before `cargo build`:

```json
"development": {
  "rebuild": [
    { "run": ["scripts/dev-ui.sh"] },
    { "run": ["scripts/dev-runtime.sh", "--quick"], "os": ["linux", "macos"] }
  ]
}
```

`run` is a script inside the source (relative, no `..`, at most 8 steps of 16
plain-string arguments) and its arguments; `os` (`linux`, `macos`, `windows`)
limits a step to those systems. A `.sh` script runs through `bash`, anything
else as a program, in the source directory, with no input and 20 minutes at
most. The source mount is read-only, so the steps write to
`POM_PLUGIN_OUT_DIR` (`<build directory>/pom-prepare`); they also get
`POM_PLUGIN_PLATFORM` (`linux-x86_64`, `macos-aarch64`, ...) and
`POM_PLUGIN_SOURCE_DIR`, and `cargo build` gets the same three variables, so
the plugin's `build.rs` embeds what the steps produced. Their output goes to
`pom-prepare/rebuild.log`, never to the response; a failed step stops the
rebuild with stage `prepare` and its exit code.

The local build can install a plugin even when it has never been installed or activated. It writes a separate development-install record, starts only that plugin's isolated host, and grants no licensed features or license state. If a licensed or GitHub installation already exists, the local artifact replaces its running binary without changing that entitlement. The operation never activates or renews a license, calls GitHub or the license server, changes the release selection or restarts the POM process. The response exposes success or the step/exit code, never the compiler's stderr. The GitHub release install flow stays independent and unchanged.

## Node context (`host.configure`)

A plugin that calls the node's models embeds neither address nor credential:
the node hands them over through the generic `query`, in the `host.configure`
operation:

```json
{"operation": "host.configure",
 "gateway": {"openai_base_url": "http://127.0.0.1:8080/v1", "api_key": "sk-..."},
 "mcp": {"url": "http://127.0.0.1:8080/mcp", "api_key": "sk-plugin-tools-..."},
 "workspace_root": "/data/workspace",
 "model_dirs": ["/models/full", "/mnt/disk2/models"],
 "host_api": {"base_url": "http://127.0.0.1:8080/api/plugin-host", "token": "<hex>",
              "socket_path": "/data/.pom-host-api.sock"},
 "preferences": {"features": {"capture_headers": false}, "storage_directory": null}}
```

`openai_base_url` is the node's own gateway on loopback (loopback clear text is
always accepted, even with TLS). `api_key` is the node's chat key
(`pom-<node_id>`), the same one the UI Chat uses, so it also works on a node
without administrative authority. The optional `mcp` object is a distinct
node-local key with `plugin_tools` permission. POM provisions one for each
plugin whose installed release asks for it in its sandbox (`"mcp": true`,
which the operator approves with the rest of the sandbox at install, and again
when an update starts asking for it), revokes it when the installed release no
longer asks, stores each secret in its local secret
vault, and selects only the matching key for that plugin's `host.configure`;
the inference-only `gateway.api_key` is never upgraded or reused for `/mcp`.
The node hands the context to every host that starts and again when it changes
(key revoked and recreated, a plugin installed, updated or removed); plugins that
do not know the operation answer with an error, which is ignored.
`workspace_root` is an absolute path visible and writable by the plugin
process inside the container. On a new install the persisted default is
logically `~/pom_workspace`, with no question in the wizard; in Compose the
stable mount is `/data/workspace` and must stay persistent across restarts.
POM checks the path when saving the configuration and resends the context to
running hosts when the root changes.
`model_dirs` lists the node's whole-model folders (`model_dir_paths()`,
without the slice folder and without Ollama stores, the folders the image
catalog reads), so a plugin can store a model file where the catalog finds
it; a plugin that ignores the field is unaffected.

## Services a plugin offers to the cluster

A plugin is local to its node, but what it runs can serve everyone - a vector
database that is the retrieval source of the pipeline, for example. Two generic
pieces, in `crates/node/src/plugin_services.rs`, make that visible and
reachable without the node knowing any plugin.

**`host.services`.** A running plugin may describe what it serves:

```json
{"operation": "host.services"}
{"services": [{"id": "rag", "kind": "rag", "name": "Qdrant",
               "status": "ready", "version": "v1.19.1", "detail": null}]}
```

`id` and `kind` are lowercase slugs, `name` and the optional `version` and
`detail` are short single-line texts, `architectures` is an optional list of
GGUF architecture slugs (up to 16, meaningful for kind `inference`), and `status` is one of `ready`,
`starting`, `installing`, `waiting` or `error`. The node drops an entry that
does not follow the contract (at most 8 per plugin), asks the plugins at most
every 5 s and publishes the result in `plugin_services` of `GET /api/ui/node`.
The dashboard draws each service next to its machine: in the Flow, hanging
under the machine's card with a connecting line, and in the machine's detail
card (`components/PluginServices.tsx`). A plugin that does not know the
operation answers with an error, which is ignored.

A service of kind `acp_agent` announces an agent the Chat can talk to over
the Agent Client Protocol (`pom-plugin-goose` is the first):

```json
{"id": "goose", "kind": "acp_agent", "name": "Goose", "status": "ready",
 "version": "1.57.0", "acp": {"path": "/acp", "protocol_version": 1}}
```

`acp.path` is a path on the plugin's own upstream (`ui.upstream`), reached by
the browser as `/api/ui/plugins/<code>/proxy<path>`: letters, digits and
`/._-`, starting with `/`, no `..` segment, 2 to 128 bytes;
`protocol_version` is the ACP major version (>= 1). An `acp_agent` entry
without a valid `acp` is dropped; `acp` on any other kind is ignored. The node
saves each running plugin's agents (`plugin_acp_agents:<code>` in `pom.db`,
`PluginManager::acp_agents`) so the Chat keeps offering them while an
on-demand plugin is stopped, with `status: "stopped"` (a value only this
listing produces); choosing one opens the plugin. A plugin that is not
installed has no agents, whatever was saved, and uninstalling it deletes the
saved list. The pure merge is `plugin_services::chat_agents`.

A service of kind `audio` (the Whisper plugin's) lists the audio models it
serves, `models: [{deploy_id, name, file, state, in_flight}]`, republished by
the node as `audio_models`, and answers `audio.serve`, `audio.release`,
`audio.status` and `audio.upstream` (`audio.md`).

A service of kind `image` (the ComfyUI plugin's) also lists the image model
components it serves now, `components: [{deploy_id, name, component, files,
status, in_flight?}]`: `component` is `diffusion`, `text_encoder` or `vae`,
`files` holds file names only (never paths), `status` is `ready`, `loading` or
`error`, `in_flight` the calls it serves now (the node picks the least busy of
equally near replicas); at most 64 are read. It may also list `workflows: [{id,
name, deploy_id?, inputs, description?, params?}]` (at most 32, `params` at most
24 typed values, see `http-api.md` "Chat images"; `id` is lowercase with `.` `_` `-`
`:`, `builtin:<deploy_id>` or `pub:<slug>`), the ComfyUI workflows the Chat
may run on that machine; the node runs one through the plugin's loopback
`POST /pom/workflow/run` (found with `ui.upstream`, behind the plugin token),
which streams `{p, of}` and ends with `{"media": [{kind, mime, data, width?,
height?}], "images": [{mime, width, height, data}]}` (an older plugin: `images`
only) or `{"error"}` (`chat_image.rs`, `http-api.md` "Chat images"). `components::network_components` gathers them from this node
and every live peer (`plugin_engine::services_of`) to find who serves what;
LLM planning, `/v1/models` and retrieval never read services of this kind.

**Peer calls.** `POST /api/internal/plugins/:code/peer/:op` lets a peer call
the plugin's `peer.<op>` operation on another machine. The call must carry the
signed control envelope (the shared connection key alone is refused, because it
proves membership and not identity) and its issuer must be a live peer. The
plugin receives who is asking and decides what to hand over:

```json
{"operation": "peer.connection", "params": null,
 "caller": {"node_id": "<node>", "head": true, "model": "<model>",
            "role": "admin"}}
```

`role` is the caller's role as the trust chain proves it
(`plugin_services::caller_role`): `principal`, `admin`, `visitor` or `member`.
The announced profile never makes a caller an admin, so a plugin that shares
something only with the admins answers when `role` is `principal` or
`admin`. `head` is true when the caller announces layer 0 of a model, the
machine every prompt enters through, and is always false for an inference
node. This is how a plugin shares a secret with the heads of
the network and nobody else: the Qdrant plugin answers `peer.connection` with
its port and API key only when `caller.head` is true. The body is capped at
256 KiB and the plugin's reply is returned as is.

The POM itself uses the same route for token budgets: the node that receives
an inference request asks an admin's logs plugin `peer.quota.check` before the
pipeline, and the Usage screen (`/config/usage`) reads `peer.quota.status` (see `http-api.md`,
"Token budgets, checked before the pipeline").

`GET /api/internal/plugins/services` (signed or key-authenticated peer call)
returns the same service list, so a peer can find which machine serves what.

**Inference services.** A service of kind `inference` runs whole models in
place of llama.cpp and lists the GGUF `architectures` its engine runs. It may
also publish `settings`, the engine settings a deployment can set: up to 32
entries of `{key, type, label, description?, min?, max?, options?}`, where
`key` is lowercase words with dots or underscores, `type` is `number`,
`integer`, `boolean`, `enum` (with `options`) or `list`, and `label` and
`description` are texts per language with `en` required. The node checks only
that shape; the deploy inspector draws them, an empty field keeps the
engine's default, and the values travel in `RuntimeParams.engine_settings` to
`engine.load` (`params.settings`), where the plugin validates them. A setting
may carry `placement: "pom"`: the deploy inspector then draws it in the POM
settings card, whatever the slices (whole model or slices), not in the engine's
card; the node passes the field on unchanged. A service
that also runs POM layer slices, one stage per machine, publishes
`stages: true`. When it runs only some of its `architectures` in slices, it
names those in `stage_architectures`: a model of another of its architectures
is offered and deployed on that service as the whole model only
(`plugin_engine::runs_slices`, checked by `deploy_block` at plan, deploy and
add-machine time, and `serviceRunsSlices` on the Deploy screen). Strata
publishes `["qwen4exp"]`, so Qwen3.6 (`qwen35moe`) runs whole on it, while
llama.cpp still slices that architecture. A service whose engine can also cut
a stage from the whole model at run time names those architectures in
`stage_ranges`: a Pipeline deployment then splits the whole model in ranges
over the machines that hold it (`whole_ranges`, `serviceCutsRanges` on the
Deploy screen), `deploy_block` checks each machine with
`plugin_engine::runs_ranges`, the apply keeps the whole file
(`plugin_cuts_range` in `webui/jobs_apply.rs`) and `engine.load` carries
`range: {start_layer, end_layer}` whenever a stage's file is the whole model
(`load_params`). Strata publishes `["qwen4exp"]` on its `pom-whole-range`
branch. A service that runs slices and names no `stage_ranges` (Avalon) also
takes a whole model split in ranges (`plugin_engine::serves_whole_ranges`,
`serviceCutsRanges`): the apply cuts each machine's range from its own whole
file, a header-only virtual slice when the node opts in, a real slice
otherwise, and the engine loads that slice. A service whose engine takes a
drafter file from the deployment names the model architectures in
`draft_architectures`: the Deploy screen then offers the compatible files
(`serviceTakesDraft`), the plan resolves the choice on the stage with the last
layer, and `engine.load` receives it as `mtp_draft_path`. Strata names
`deepseek41`, runs no drafter when none is chosen, and on its other families
uses the drafts it finds itself. The service lists in `pom_settings`
the POM deployment settings that
apply to it, by their `RuntimeParams` name: `prefill_max_inflight_chunks`,
`hidden_state_dtype`, `inference_role` and `prefill_min_tokens` are the known
ones, plus three groups of llama.cpp's defaults the engine takes:
`cache_types`, `batch` and `sampling` (the inspector draws them in the Default
settings card; `engine.load` always carries their values, see below). Any other
name is dropped. The deploy inspector draws only the declared ones, in their own card
(the first two when the slices cross machines, `inference_role` when the model
runs whole on one machine; see `inference.md`, "Prefill/decode split"). Such a
plugin implements four operations the node calls through its own local host,
never from another machine or a browser: `engine.load` (`params`:
`model_path`, `model_label`, `n_ctx`, `max_sessions`, `kv`, `gpus`,
`settings`, for a slice `link`, and for a whole-model machine with a
prefill/decode role other than both, `role`: `prefill`, or `shared` for a
machine that shares the whole model with others),
`engine.unload`, `engine.status` (`state` among `idle`, `installing`,
`preparing`, `loading`, `ready`, `stopping`, `error`, with `detail`, `n_ctx`,
`busy`) and `engine.upstream` (`{status: "ready", port, token}` of a loopback
server whose `POST /pom/generate` takes the rendered prompt and streams NDJSON),
plus `engine.link` (`{status, port?, token?}`) for a service with `stages`: the
loopback port of an earlier stage's link and its secret.
The deployment and generation contract is in `inference.md`, section 7.1, and
`deployment.md`, section 1.6.

## Calling back into the node (`host_api`)

The node reaches a plugin through its `query`; `host_api` is the way back
(`crates/node/src/plugin_host_api.rs`). Each plugin host gets its own random
secret in `host.configure`, new at every start of the node, and sends it in
`x-pom-plugin-host-token` to the loopback routes under `/api/plugin-host/`
(`RouteScope::HandlerAuth`, outside the session gate). The token names the
plugin, so a plugin only ever speaks as itself.

On Unix the node also serves the same routes (`plugin_host_api::routes`) on a
Unix socket, `host_api.socket_path` in `host.configure`: `<project
root>/.pom-host-api.sock`, or `pom-host-api-<hash of the root>.sock` in the
temporary directory when that path is longer than 100 bytes (a socket path is
limited to about 107). Mode 0600, the same token, `http://localhost` as the
host; absent when the node could not bind it. It is the transport for a
plugin whose sandbox gives it its own network namespace, which has no route to
the node's loopback while a socket on a path crosses namespaces; a plugin that
reaches loopback may keep using `base_url`.

| Route | Answer |
|---|---|
| `GET /api/plugin-host/node` | `{node_id, hostname, public_key, did_key, role, principal_node_id}`: the node key in hex and as a `did:key`, the node's role in the trust chain (`principal`, `admin`, `visitor` or `member`) |
| `GET /api/plugin-host/peers` | `{peers: [{node_id, hostname, principal, visitor}]}`: the live peers |
| `GET /api/plugin-host/plugins` | `{plugins: [{code, version, lifecycle, running}]}`: the plugins installed (active) on this machine, the caller included, in code order; no license, path, token or preference. A plugin offers what depends on another one from it (Harness opens its Goose tab only while `goose` is installed) |
| `POST /api/plugin-host/gpu/lease` | body `{gpu_ids: [String], active}` (1 to 16 card ids as `gpu_identity.rs` writes them) -> `{ok: true}`; 400 otherwise. Reports the cards the plugin uses (Jupyter). The lease expires after 30 s unless renewed (the plugin renews every 10 s); `active: false` drops it at once. Recorded per `(plugin_code, card)` in `gpu_arbiter.rs`; the runtime acts on it in a later change |
| `POST /api/plugin-host/peer` | `{node_id, op, params}` runs `peer.<op>` of **the same plugin** on that machine, through the signed peer call above (or locally, with `caller.local: true`, for this node's own `node_id`), and answers `{reply}`; 404 when the node is not a live peer, 502 when its plugin refused |
| `GET /api/plugin-host/catalog/images` | `{image_files, metadata_complete}`: the image model files of this node's whole-model folders (the `image_files` entries of `GET /api/ui/models`), read fresh on each call |
| `POST /api/plugin-host/catalog/refresh` | `{ok: true}` after asking the node to rescan its catalog, so a file the plugin just wrote reaches the screens and the deploy survey |
| `GET /api/plugin-host/components` | `{components: [{deploy_id, name, component, files, status, node_id, hostname, plugin_code}]}`: the image model components served on the network now |
| `POST /api/plugin-host/component/:deploy_id/:component/:op` | runs an op of a network component on the machine that serves it and answers its status and body unchanged; the body is opaque, at most 64 MiB (413 above); 404 when no machine serves it, 502 naming the machine when it does not answer, 400 for an op that is not a short lowercase word. An optional `x-pom-job` header names the ComfyUI generation the call belongs to |
| `POST /api/plugin-host/image-job/begin` | `{job_id, prompt, model, details}`: a ComfyUI generation that uses network components starts (`job_id` is ComfyUI's prompt id). The image budget is checked first (`quota.check` with `images`); a refusal is 429 `{error, retry_after_secs}`, recorded as a refused request. Otherwise one audit record opens (route `/imagestudio/image`, caller `plugin:<code>` labelled ComfyUI on this node, `request_details.kind = "image"`); the same id again is a no-op. Component calls carrying `x-pom-job` add to its telemetry |
| `POST /api/plugin-host/image-job/complete` | `{job_id, status: ok|error|interrupted, error?, images, width?, height?, steps?}` closes the record with `telemetry {kind: "image", images, width, height, steps, components: [{component, deploy_id, name, node_id, hostname, calls, ms, bytes_in, bytes_out}], total_ms}`, the serving hostnames as `hops` and `source` `components:<hosts>`; 404 for an unknown id. A generation left open 30 minutes is closed `incomplete` |
| `GET /api/plugin-host/image-deployments` | the deploy screen's `{deployments: [{deploy_id, name, created_at, components: [{component, node_id, hostname, path, status}]}]}`. This and the next three answer only on a `principal` or `admin` node (403 `{error: "only an admin node deploys"}` otherwise) and act with the node's own authority, as the screen's routes do: ComfyUI's admin-only "Deploy on POM" dialog uses them |
| `GET /api/plugin-host/image-files` | `{machines: [{node_id, hostname, image_files: [{path, name, category}], has_image_service}]}`: the network's image files per machine, so a dialog offers only machines that hold a file |
| `POST /api/plugin-host/image-deploy` | `{name, components: [{component, node_id, path}]}` deploys as `POST /api/ui/image-deploy` does: `{deploy_id}`, 400 for a choice the survey refuses, 502 when a machine could not serve |
| `POST /api/plugin-host/image-undeploy` | `{deploy_id}` releases it everywhere: `{released: [{node_id, ok, error?}]}` |
| `POST /api/plugin-host/sign` | `{statement}` signed by the node key: `{signature, public_key, did_key}` (hex) |
| `POST /api/plugin-host/message` | `{target, type, payload}` delivers `plugin.message {id, from, type, payload}` to another plugin of this machine: to its native backend (`host.event`) and to its screens only (the event's `target` is the receiver). `from` is the caller's token, never a field it fills; `type` is `[A-Za-z0-9][A-Za-z0-9._-]{0,63}`; `payload` at most 64 KiB (413). Answers `{id}`; 404 `not_installed`, 409 `not_running` (an on-demand plugin that is closed), 400 `invalid` (`PluginManager::send_plugin_message`) |
| `POST /api/plugin-host/notify` | `{title, body?, level?}` (`info` default, `success`, `warning`, `error`; title at most 200 bytes, body 4000) shows a notice of the caller in the bell and as a toast, like the screen's `notification.notify` with `scope: "local"`: the node queues a `plugin.notice` that `PluginBridge` turns into the notice (`readNodeNotice`) instead of relaying it to the screens. Answers `{id}` | With `actions: [{id, label}]` (1 to 3, `id` matching `^[a-z][a-z0-9_]{0,31}$`, `expired` reserved, label at most 40 characters) and `expires_in_s?` (1 to 86400, default 900) the notice is a **confirmation**: the bell shows the buttons, the first answer (`POST /api/ui/notifications/:id/answer {action}`) wins, and the node delivers the native event `notification.answer {notice_id, action, by: "operator"}` to the plugin (`host.event`, and the same envelope in the screens' queue). Only this machine's operator answers: the request must have passed the panel's administrative gate (`AdminAuth`, marked `SessionPrincipal::Operator`); and come from the panel itself: a live administrative session cookie, or, in local mode where the gate admits any loopback request, the browser's `Sec-Fetch-Site: same-origin` with a matching `Origin` (`plugin_proxy::same_origin`). With no panel password, local mode trusts the processes of the machine (a local process can forge those browser headers); with a password only the session cookie works. The connection key alone, a peer-signed or node-to-node request, a request carrying a plugin host token and a person's provider session get 403. A plugin's lost `host.event` for an expired-at-restart confirmation is kept and retried at the next host start. `by` is fixed to `"operator"` for now. An action may carry `recommended: true` (marked in the bell); the node's own `pom.ask_user` questions also use `multiple` and `allow_text`, answered with `{actions, text}`, and the event then carries `actions` and `text` (`http-api.md`). A second answer, or one after expiry, is 409; a closed entry is dropped 10 minutes later, after which a late answer is 404. With no answer in time the plugin gets `action: "expired"`, `by: null`. The open ids are kept per plugin in the local settings (`plugin_open_confirms:<code>`): after a node restart they move to `plugin_stale_confirms:<code>` and the plugin gets each one as `expired` when its host next starts. A plugin should still apply its own timeout and never wait on an answer forever (`PluginManager::plugin_confirm`/`answer_notice`, `Confirms`) |
| `POST /api/plugin-host/event` | `{type, payload, notify?}` sends the event to the MCP sessions (`/mcp`, `http-api.md`) that opened this plugin, as `notifications/message` with `data: {plugin, type, payload}` (`McpSessions::publish`, each send bounded 2 s), and answers `202`. `type` is `[A-Za-z0-9._-]{1,64}`, `payload` at most 64 KiB (413). With `notify` (the body of `notify` above, actions included) the node also shows it to the operator through the same path as `notify`, so the plugin decides per event whether the person hears of it, and answers `{notice_id}`; a bad `notify` refuses the whole event (400). Without `notify` nothing reaches the bell: the agent connected over MCP decides what to do with the event |
| `GET /api/plugin-host/tools` | `{groups: [{code, summary, tools: [{name, description, input_schema, destructive}]}]}`: the other active plugins' MCP tools (the caller's own left out), so a plugin offers them as targets, as the Whisper plugin's voice commands do |
| `POST /api/plugin-host/tools/call` | `{name, arguments}` calls another plugin's MCP tool (`<code>.<tool>`, `plugin_tools::call`) with the caller as `caller_plugin` and this node's profile, and answers `{content, is_error}`. A plugin calling its own tools through the node is 409 (it calls them directly; this avoids self loops); 404 unknown tool, 409 `not_running`, 504 timeout, 502 failed call |

The node key also signs announces, control envelopes, grants and the pkarr
record, so `sign` never signs arbitrary bytes: only one line of printable
ASCII, at most 1 KiB, that opens with a known external identity statement
naming **this node's own** `did:key` (today Ghostly's WISP 300 binding,
`Ghostly identity proof v1: I control did:<did:key> and authorize the Ghostly
key …`). Anything else is 403. Each signature is logged with the plugin code.

`pom-plugin-ghostly` is the reference: its principal holds the network's
Ghostly group and hands the link to the other nodes' plugins with
`peer.group_link`, and each profile proves the node key as a `did` identity.

## Transparent retrieval (RAG)

`crates/node/src/rag.rs` adds passages from the network's RAG server to chat
requests. The RAG server is any plugin, on any machine, that publishes a ready
service of kind `rag`; the gateway knows no plugin by name.

- **Finding the server.** The gateway keeps the choice for 15 s. A request
  never waits for the network to find it: this node's own plugins are asked in
  line, peers are asked behind the request (`/api/internal/plugins/services`),
  so with the server on another machine the first request after startup goes
  out without context.
- **Whether to search at all (optional, off by default).** With
  `POM_RAG_DECISION=1`, when the request asked for retrieval with
  `"rag": true`, the gateway first asks the pipeline a typed yes-or-no
  decision (`decisions.rs`, the same mechanism as `/v1/systemone`): would the
  user's stored documents help answer this message? It costs one token; the
  last peer reports the probability of each label, and below 0.3 for "yes"
  (`POM_RAG_DECISION_MIN`) nothing is searched and nothing is added. The
  question's head is fixed and kept by the prefix cache, and the decision
  reads only the last 600 characters of the message, never the conversation:
  a 30 thousand token prompt is not sent twice. It is still an extra pass
  through the pipeline for those characters, so it only pays for itself when
  a good share of the messages sent with retrieval on turn out not to need
  documents; without it, the search score (`POM_RAG_MIN_SCORE`) is what keeps
  irrelevant passages out, at no pipeline cost. A decision that fails does not
  stop the search. The audit records the probability as
  `rag.needed`, and `rag: {skipped: "not_needed"}` when the search was skipped.
  Like the query rewrite below, the decision is a request of its own and takes
  a KV session on every hop.
- **The query.** A message of up to 400 characters
  (`POM_RAG_REWRITE_MIN_CHARS`) is searched as written. A longer one is reduced
  to search terms first: when the request asked for retrieval with
  `"rag": true`, by a short generation on the pipeline itself (at most 32
  tokens, no thinking, 8 s, reading the first 400 and the last 1100 characters
  of the message); otherwise, or when that generation fails or
  `POM_RAG_REWRITE=0`, by dropping stop words and repeats and keeping the last
  24 significant words. The short generation is a request of its own and takes
  a KV session on every hop: with `max_sessions = 1` it displaces the retained
  conversation, which comes back from the host-memory cache or is prefilled
  again. The audit records the query and how it was obtained
  (`rag.query`, `rag.query_source`: `message`, `model` or `words`).
- **Searching.** `POST /v1/chat/completions` takes the text of the last
  message when a person wrote it (role `user`; a tool result or an assistant
  turn at the end is an agent in its loop, not a question) and calls the
  plugin's `peer.search` - directly when the plugin is on this node, through
  the peer route otherwise. The call goes along the route already measured to
  that machine (`GatewayState::control_post_json_routed`): the pinned address,
  or the p2p tunnel alone when that is what reaches a peer behind NAT,
  instead of walking every announced address. The whole search has 300 ms
  (`POM_RAG_TIMEOUT_MS`, 20 to 5000); past it, or on any failure, the request
  goes on unchanged. Retrieval never fails a request.
- **What is added.** One passage by default (`POM_RAG_PASSAGES`, up to 20),
  of at most 1500 characters, scoring at least
  0.8 (`POM_RAG_MIN_SCORE`), in the order the plugin ranked them - its ranking
  may use more than the similarity it reports as `score` -, appended after the whole conversation as a
  "Retrieved context" block naming each source. `x_pom` is unchanged; the
  request audit gets `rag: {node_id, plugin, passages: [{path, score}]}`,
  never the text.
- **The prefix cache survives.** The passages change with every question, so
  they must not be part of the retained KV. The request carries a retain
  boundary at the end of the conversation (`DecisionProbe.retain_prefix_bytes`
  with no labels; see `inference.md` 3.9) and the cache key stays the
  conversation alone. The next turn's prompt starts with exactly what was
  kept. A request with this boundary is not batched with other prefills on the
  head, like every probe request.
- **Collections.** `"rag_collection": "<name>"` in the request keeps the search
  to one collection of the server (letters, digits, `_` and `-`; anything else
  is ignored); without it the plugin searches every collection it has a folder
  linked to. The gateway reads the names with the plugin's `peer.collections`
  (same route and timeout as the search, cached 15 s) and publishes them as
  `rag_collections` in `GET /api/ui/chat/capabilities`. The audit records the
  collection as `rag.collection`.
- **Turning it on and off.** A request without the `rag` field retrieves;
  `"rag": false` does not. The Chat has a database icon next to the model
  picker (shown only while `GET /api/ui/chat/capabilities` reports
  `rag: "supported"`); its menu offers no search (the default), every
  collection, or one collection, and the Chat always states the choice,
  `true` or `false`. `POM_RAG=0` turns retrieval
  off on the gateway.

`/v1/messages`, `/v1/completions` and `/api/generate` do not retrieve.

## Speech to text and the Chat from a screen (host version 11)

`plugin(code).audio.models()` lists the network's ready audio models and
`plugin(code).audio.transcribe(blob, {model, language?})` transcribes a file
(WAV, MP3, FLAC, Ogg) on one of them, through `POST /api/ui/chat/transcribe`
with this node's chat key (`lib/chatAudio.ts`, `audio.md`), answering `{text,
language, duration}`. `plugin(code).chat.send(text, {submit?})` hands text to
the POM Chat (`lib/chatInbox.ts`): with `submit` (the default) the Chat sends
it as a turn, otherwise it lands in the message box; the inbox lives on the
panel's top window, so a screen in a dock window's iframe reaches the main
Chat, and a message waits (the Chat screen is opened) until the Chat is
mounted. Text beginning with `@<code>` is routed by the Chat like a typed
mention. The Whisper plugin's voice commands use the three.

From host version 14 a submitted `chat.send` resolves with the reply,
`{text, error?}`, once the turn's stream ended (its tool rounds included), and
takes `instruction`: text added to the turn's request content and not shown
(the voice assistant asks for short spoken replies there). The turn is the
Chat's own, in its open conversation, with its model, plugin tools and events;
it leaves the person's draft and attachments alone. A turn waits its time in
the Chat, one at a time and each after the previous one's reply: while the
Chat answers, has no model yet or has not read its plugin tools (it was just
opened). After two minutes still waiting it resolves with an `error`. `onProgress` hears the reply's text so far while
it is written, across its tool rounds (the voice assistant says each step the
model announces). The voice assistant asks the model to mark its spoken text
between `[voice]` and `[/voice]`; the Chat draws those parts as a Voice chip
above the answer, never as text with the tags (`lib/chatVoice.ts`). `chat.onReply(handler)`
hears the Chat's later replies to events of a conversation the plugin sent a
turn in (`followUp: true`), so a voice assistant can say that an agent it had
started finished. `routes/Chat.tsx` reports the turn (`chatTurnStarted`, or
`chatEventTurnStarted` for an event turn) and hands the reply back when the
stream ends (`chatTurnsSettled`).

From host version 15 a submitted `chat.send` takes `said`: what the person
said when `text` is a request made on their behalf (a voice routine's step).
The Chat shows `said` as the person's message and folds `text` into a closed
chip under it ("Request sent by <code>", `ChatMessage.delegated`), while the
model still receives `text`; an empty `said` leaves only the chip, for a
second routine run by the same phrase. Without `said` the turn shows `text`,
as before. The same version adds `onTool`: it hears each tool call of the
turn (`{name, arguments}`, the OpenAI name such as `harness__read_agent`) as
the Chat starts it, before it runs (`chatToolsStarted`), so a voice assistant
can say what is being done without asking the model to announce it.

## The voice assistant's calls (host version 12)

`plugin(code).chat.ask(text, {model?, signal?})` runs a turn without the Chat
screen and resolves with `{text, model, session}` once the reply ends
(`lib/chatAsk.ts`): it streams `/v1/chat/completions` with this node's chat
key, on the model asked for, else the model of the latest conversation if the
network still serves it, else the first of `/v1/models`. The turns are kept
in one conversation of the Chat history per plugin (`ChatSession.askedBy`,
titled `<code>: voice`), whose last 12 turns go with the next question; an
open Chat on that conversation follows the writes (`saveChatSession`
dispatches a same-tab event `useChatSessions` listens to). A failure rejects
with the node's reason, which also stays on the reply. Host version 14 adds
`system`: an instruction sent as the first message of the turn and never
kept in the conversation (the assistant asks for short spoken replies).

Slots of one plugin load the same module URL, so `shell.overlay`,
`shell.toolbar` and `shell.dock` share the module's state: the assistant keeps
one listener for its three places.

`plugin(code).voice.leader(onChange?)` answers `{leading, unsubscribe}`:
whether this tab is the one of the browser that may listen to the microphone
(`lib/voiceLeader.ts`). The tab focused last leads; the others hear its claim
on a `BroadcastChannel` and step down, a new unfocused tab leads only when no
leader answers within 300 ms, and a leader that closes hands over to a visible
tab. `shell.overlay` (the slot table above) is where an assistant draws itself.

## The network's voices (host version 13)

`plugin(code).speech.voices()` lists the voices the network offers
(`[{id, engine, name, lang, gender, machines}]`) and
`plugin(code).speech.speak(text, {voice, speed?, signal?})` resolves with a WAV
blob (`lib/chatSpeech.ts`, this node's chat key); a refusal rejects with the
node's reason. The voices come from the TTS plugin's `speech` service
(`speech.md`).

## Plugin inference engine routes (host version 16)

`plugin(code).engine.call(engineCode, path, body, {signal?})` posts a JSON
request to `POST /v1/engines/:code/*path` with the same chat key used by
`plugin(code).audio` and `plugin(code).speech`. It resolves to parsed JSON;
route refusals reject with an `Error` containing the server's message. The node
checks that the model is served by `engineCode`, both the installed manifest
and its running inference service declare `path`, and applies the route's body,
media and timeout limits, quota and audit. `plugin(code).engine.models(engineCode)`
returns the listed model ids whose `x_pom.engine` or `x_pom.engines` in
`/v1/models` includes the engine code, for a settings picker.
`plugin(code).llm.turn(body, {signal?})` runs one micro-turn of a full-duplex
voice call on the model the Chat would use (`chatAsk.ts` `pickModel`: the
last conversation's model while served, else the first served one), whatever
engine serves it: it posts to `POST /v1/turn` (`http-api.md`) and resolves
the parsed answer. The route scopes
on panel chat tokens and the unchanged route checks are described in
`http-api.md` and `security-model.md`.

## Events and notifications (`pom-plugin-events/v1`)

POM and plugins talk through a single protocol. Every event uses the same JSON
envelope, whatever the channel:

```json
{"protocol": "pom-plugin-events/v1", "id": "<hex>", "type": "theme.changed",
 "target": "*", "source": "pom", "at": "<RFC 3339>", "payload": {"theme": "light"}}
```

`target` is `*` (all plugins) or a `plugin_code`. Events POM sends:

| Type | Payload | When |
|---|---|---|
| `locale.changed` | `{locale}` | language change and once when the shell mounts |
| `theme.changed` | `{theme}` | theme change and once when the shell mounts |
| `preferences.changed` | `{preferences}` | the plugin's preferences were saved (native channel) |
| `notification.received` | `{message_id, plugin_code, title, body, level, sender_node_id, sent_at}` | a plugin notice arrived over the network |
| `notification.response` | `{request_id, kind, action, error?}` | answer to a plugin command |
| `deployment.started` | `{kind, deploy_id, job_id, model, nodes, deployment_name?, reused?, version?}` | a deployment (`kind: "deploy"`) or redeployment (`"redeploy"`) started on this node |
| `model.serving` | `{model, deploy_ids, node_ids}` | a model starts being served by the network (enters `/v1/models`) |
| `model.stopped` | `{model}` | a model stops being served |
| `plugin.installed` / `plugin.updated` | `{code, version}` | a plugin was installed on this machine, or its version changed |
| `plugin.removed` | `{code}` | a plugin was uninstalled from this machine |
| `loader.retry` | `{}` | the person clicked "Try again" on the plugin's loader error (to that plugin only) |
| `plugin.message` | `{id, from, type, payload}` | another plugin of this machine sent one (`POST /api/plugin-host/message`), to the target only, on both channels |
| `notification.answer` | `{notice_id, action, by}` | the operator answered one of this plugin's confirmation notices from the bell, or it expired (`action: "expired"`, `by: null`), to that plugin only, on both channels; the bell also drops the buttons in every tab |

Browser channels (`lib/pluginEvents.ts`, fed by `components/PluginBridge.tsx`):

- SDK: `__POM_HOST__.plugin(code).events.subscribe(type | "*", handler, {replay})`;
  `replay` immediately delivers the last `locale.changed`/`theme.changed`;
- DOM: `CustomEvent("pom:plugin-event", {detail: envelope})` on `window`, for
  code without the SDK, such as a third-party application embedded in a screen
  (the harness case, which does not use POM's React hooks);
- iframes: `postMessage(envelope)` to `iframe[data-pom-plugin="<code>"]` of the
  same origin.

Native channel: the node calls the host's `query` with
`{"operation": "host.event", "event": <envelope>}`
(`PluginRuntime::send_host_event`, envelope built by `plugin_event_envelope`).
It carries `preferences.changed` to the plugin itself and, to every running
plugin, the node events published by `PluginManager::publish_event`:
`deployment.started` (emitted by `deploy_endpoint` and `redeploy_endpoint`) and
`model.serving`/`model.stopped` (`spawn_serving_watcher`, which every 5 s
compares the served models, the same as `/v1/models`; the first snapshot is
only the baseline). `plugin.installed`/`plugin.updated`/`plugin.removed` come from
`spawn_installed_watcher`, which every 5 s compares the installed plugins
(`PluginManager::installed_summaries`) whatever path installed them; its
first snapshot is the baseline too, so a plugin that starts later reads the
current state from `GET /api/plugin-host/plugins`. The node events also sit in a sequenced queue of 100, read
by the UI at `GET /api/ui/plugins/events?after=<seq>` (open to every profile,
like the rest of `/api/ui/plugins`); without `after`, the response only carries
the current sequence. `PluginBridge` polls the route every 3 s and forwards the
envelopes to the screens over the browser channels, keeping `id` and `at`
(`forwardNodeEvent`). A plugin that does not know the operation answers with an
error, ignored as with `host.configure`.

In the other direction, the plugin sends commands through the SDK
(`plugin(code).notifications.notify|confirm`, which return the answer) or
through
`CustomEvent("pom:plugin-request", {detail: {protocol, id, type, plugin_code, payload}})`
and same-origin `postMessage`. `runPluginCommand` validates protocol, active
plugin and payload, and always answers with a `notification.response`
addressed to the plugin. A plugin screen in a dock window runs in an iframe
of the panel with no executor of its own: its commands go to the top
window's runner (`window.__pomRunPluginCommand`, same origin), so the bell,
dialogs and toasts are the shell's, and the answer is published in the
window where the plugin listens:

| Command | Payload | Result |
|---|---|---|
| `notification.notify` | `{title, body?, level?, scope?}` | `delivered` or `failed` |
| `notification.confirm` | `{title, body?, acceptLabel?, cancelLabel?, tone?, display?}` | `accepted` or `cancelled` |

`scope: "local"` (default) shows a toast only on this UI and leaves the notice
in the bell. `scope: "network"` publishes a `plugin_notice` through the network
Chat (see `p2p-network.md`, "Plugin notices"): it requires the network Chat to
be on, stays 24 h in memory on each node and shows up in the bell and as a
toast on the other UIs, and as `notification.received` for plugins. In the
bell, a notice is only a message, without buttons: it counts as unread until
the person opens the bell, when it becomes read (read ids stay in
`localStorage`, so a network notice still present in the snapshot does not come
back as new after a reload), and it can be removed. `notification.confirm` puts
the request in the current user's top bar notification bell, with Accept and
Refuse, like a transfer offer (`lib/pluginInbox.ts`, this tab only), and
announces it with a toast; `display: "dialog"` opens a modal dialog right away.
The answer goes back to the plugin's window. `pom-plugin-base` is the
reference: its Plugin screen demonstrates the three commands and lists the
events received by the screen and by the native backend.

## Web UI served by the plugin (`/api/ui/plugins/:code/proxy/*`)

A plugin screen can depend on an HTTP server the plugin itself runs on
loopback - for example a whole web application. The plugin announces where it
is through the `ui.upstream` operation:

```json
{"status": "ready", "port": 43127, "token": "<secret of 16 to 512 ASCII bytes>"}
```

(`{"status": "starting"}` and `{"status": "error", "error": "..."}` become
503.) `crates/node/src/plugin_proxy.rs` mounts that server on the same origin
as the UI and explicitly matches `/proxy`, `/proxy/` and `/proxy/*path`. Both
root forms reach the upstream `/`. The explicit `/proxy/` route is required
because Axum catch-all routes do not match an empty path remainder. The trailing
slash keeps relative code-server assets under the proxy prefix. The proxy
forwards:

- HTTP with streaming bodies in both directions, and upgrades (WebSocket);
- the path after the prefix, byte for byte, and the query intact;
- `x-pom-plugin-token: <token>`, so only the node reaches the plugin's server;
- `x-forwarded-prefix`, `x-forwarded-host` and `x-forwarded-proto`, so the
  plugin builds URLs under the prefix.

The session cookie, `Authorization` and `x-pom-access-token` never reach the
plugin, and the node drops `Set-Cookie` from responses. The route is open to
every profile (plugins are local to the node) and uses the administrative
surface authorization, because the browser's scripts, WebSockets and
`EventSource` do not carry the UI's `Authorization`; in exchange, it refuses
(403) an `Origin` other than the node itself, a `Sec-Fetch-Site` other than
`same-origin`/`none` and calls between nodes.

## Plugin i18n

Each plugin carries its own texts: `{"<plugin_code>.key": "ICU text"}` per
language. `lib/pluginI18n.ts` loads the **selected** languages (the active one
and `en` as a floor, only those the manifest declares and POM supports),
validates them again in the browser (keys only in the `<plugin_code>.`
namespace, string values, ceilings) and hands them to `setPluginMessages`
(`i18n/locales.ts`), which puts them in the same `formatMessage` map without
ever overwriting a POM key and removes them when the plugin leaves. A missing,
unreadable or invalid catalog is dropped with a warning: it falls back to `en`
or the key. **POM owns no plugin text.** `syncPluginCatalogs` is what installs
the catalogs of every active plugin in the selected locales.

## Tests

- Rust: `cargo test -p node --bin pom plugin_ui` (manifest, paths, profiles,
  catalogs, the real manifest of the `enterprise` plugin and the
  `ui/manifest.json` of `pom-plugin-base`, including list-form documentation);
  `plugin_proxy` (`ui.upstream`, origin barrier, filtered headers, HTTP and
  WebSocket against a real server); and
  `plugins::tests::host_context_and_ui_proxy_reach_a_real_plugin_host`
  (`host.configure` on start, on change and on restart of a real host, and the
  proxy through the UI router).
- Rust: `plugin_ui::tests::menu_children_description_and_screenshots_are_validated`,
  `plugin_github::tests::finds_ui_manifest_and_installs_the_selected_platform_release_manifest`
  (description and `screenshot_urls`) and
  `network_chat_tests::plugin_notices_are_validated_kept_in_memory_and_never_persisted`.
- Frontend: `lib/pluginUi.test.ts` (registry, namespaces, collisions, paths,
  profiles, menu and submenus), `lib/pluginEvents.test.ts` (envelope, SDK, DOM
  and iframe channels, replay, commands and refusals), `lib/pluginI18n.test.ts`
  (install, selected languages, missing/invalid), `lib/pluginReady.test.ts`
  (the gate: signal, wait, no gate without a mount, re-arm),
  `components/PluginScreen.test.tsx` (the pieces while the screen opens, the
  screen mounted out of sight under them, the signal opening it early, the wait
  opening a plugin that never signals), `routes/Plugins.test.tsx`
  (immediate manifest invalidation after lifecycle actions, GitHub card above
  activation, compatible releases with the latest preselected, preferences
  through the gear and the refusal reason), `App.test.tsx` (fallback, screen by
  profile, two equal relative routes and a direct URL under `/admin-ui`).
- Manual end-to-end done at delivery: the real `cdylib` loaded by
  `pom-plugin-host` answering `ui.manifest`/`ui.asset`, and the real bundle
  rendered in POM's `App` with the plugin's pt-BR catalog.
