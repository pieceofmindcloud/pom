# Web UI

POM's administrative web UI, a React 18 + TypeScript + Vite SPA in
`apps/frontend/`. It is the product's interface: every node serves the UI
together with the API on the gateway port (`--gateway-port`, 8080 by default),
under the `/admin-ui/` mount; the root only redirects to it. The panel can start
`localhost`-only or be exposed to the network with a token and a server
session, while the inference routes stay dual-stack for the pipeline's HTTP
fallback.

UI labels are quoted below in English (the `en` locale); the Portuguese
labels live in `apps/frontend/src/i18n/messages.csv`. Route paths keep their
Portuguese names (`/deploy`, `/models`, ...) because they are part of the
URL contract.

The name and logo the screen shows come from the root `brand.json`, copied
into the bundle by `scripts/build-brand.mjs` - the same file the binary embeds.
`Logo.tsx` draws the mark from `/brand/pom-mark.png` and writes name and slogan
from it; the tab title and icons enter `index.html` through the `brandHtml`
plugin in `vite.config.ts`. Neither has the name written by hand.

## How the UI comes up

- **The bundle is read from disk on every request**, not embedded in the
  binary (`crates/node/src/backend/webapp.rs`). `cargo build` never touches
  this directory; editing the UI only needs `npm run build` in `apps/frontend`
  (and reloading the browser). The comment at the top of `build.rs` records the
  same split: UI build and Rust build are independent steps.
- The directory is decided by `config::ui_dist_dir()`
  (`crates/node/src/utils/config.rs`): `$POM_UI_DIST` if set, otherwise
  `<project_root>/apps/frontend/dist`. The Docker image uses the variable
  because `POM_HOME=/data` is not the image's `/app`; a developer who keeps the
  bundle elsewhere points it there directly.
- Without `index.html` in the directory the node starts normally and answers
  **500** on the UI routes, with a message saying where it looked and the fix
  (`npm run build` or pointing `POM_UI_DIST`). `dist/` and `dist-release/` are
  local artifacts ignored by git.

### Compact Chat in the macOS menu bar

The macOS bundle keeps the Rust process as the owner of the gateway and adds an
`NSStatusItem` in `crates/node/src/macos_status.m`. A click opens the same SPA at
`/admin-ui/chat`, without sidebar or topbar, in a `WKWebView` of 390 x 844
points - the logical screen of an iPhone 14/15. On a screen that cannot fit
that height the panel shrinks to what fits; the 390 width is fixed. The
`Larger window` button only shows up when the WebKit bridge exists, and asks
the native process for a resizable 1120 x 880 points window, larger than the
panel on both axes. In a regular browser that button is not rendered.

The larger window title and its menu-bar tooltip use the display name from
`brand.json`; the packaged app's Dock label uses the same name. The bundle also
installs the macOS menu bar in AppKit: the application menu with About and Quit
(Cmd+Q), an Edit menu (Undo, Redo, Cut, Copy, Paste, Select All) and a View
menu with Reload (Cmd+R). The Edit menu is what makes Cmd+C/Cmd+V work: AppKit
delivers those shortcuts through the menu bar's key equivalents to the first
responder, the focused web view, and without the menu they do nothing. The app is a regular one (Dock
icon, menu bar, full screen); closing the window only hides it and the app stays
in the menu bar. Besides the menu bar:
- a right click (or Control-click) on the status item opens a menu with
  "Open POM", "Reload" and "Quit POM";
- right-clicking the Dock icon offers Quit;
- the `pomQuit` WebKit bridge, behind a power button in the top bar
  (`QuitNativeAppButton`), rendered only inside the macOS app.

Reload exists because a WebKit window has no browser reload button, and a
screen that stopped working had no way back. On the interface it reloads the
current page from the origin, fetching its code again; while a native loading or
"could not reach the gateway" page is showing, it goes back to waiting for the
gateway instead. The menu bar's Reload acts on the open panel, else the window;
the status item's acts on both.

The window renders in the system WebKit, so the interface must parse on the
oldest macOS the app supports: macOS 11/12 ship Safari 14/15, which has no regex
lookbehind (`(?<=`, `(?<!`). One in any chunk is a `SyntaxError` that kills the
whole screen importing it ("Invalid regular expression: invalid group specifier
name"). The `noRegexLookbehind` plugin in `apps/frontend/vite.config.ts` fails
the build when a shipped chunk carries one.
Quit calls the standard application termination and ends the whole process,
including the Tokio service on the background thread.

Rust chooses the dimensions and the address (`macos_status.rs`) and hands them
to Objective-C at startup: the native side does not know the node's
configuration, and duplicating the numbers on both sides would invite drift.

When the Rust service ends, the bridge stops and wakes the AppKit loop without
ending the process. So `macos_status.rs` can wait for the service thread and
return to the shell the message and exit code of an invalid configuration,
instead of exiting silently with status 0.

### Windows window and tray

On Windows, the same binary uses `windows_subsystem = "windows"`, so the UI
does not open a separate console. `crates/node/src/windows_status.rs` creates a
Tao window and a real WebView2 through Wry, loading the same `/admin-ui/chat`
and the port chosen by Rust. The notification area icon uses the POM art
embedded in the binary; the `Open POM` menu restores and focuses the window.

The window's X does not end the process: it hides it in the tray, keeping the
gateway and the administrative session alive, like the macOS status item. The
`Quit POM` menu is the terminal exit and ends the whole process. The WebView2
runtime is a dependency installed on Windows, not a helper executable shipped
by POM.

The address is `https://127.0.0.1:<gateway_port>/admin-ui/chat` (plain `http` only when the node could not make its certificate), with the port
from `pom.json`, `--gateway-port` as a fallback and 8080 as the default - the
panel never hardcodes 8080. Both WebViews use
`WKWebsiteDataStore.defaultDataStore`, so they share cookies with the panel
itself and with each other; the route sits **after** the access gate in
`App.tsx` and uses the same `HttpOnly` cookie session as the browser, with no
parallel credential. If the gateway does not answer, the native delegate shows
a localized unavailability page with a retry button, instead of leaving the
panel empty. That page's texts live in
`assets/brand/macos/{en,pt-BR}.lproj/Localizable.strings`.

On Windows, the Tokio service sends a signal after the gateway listener accepts
the port; only then does `windows_status.rs` build the WebView2. That keeps a
slow start, especially with `RUST_LOG=debug`, from opening the page before the
gateway is listening and leaving `ERR_CONNECTION_REFUSED` stuck in the window.

The item's icon is a **template image**: AppKit discards the color and paints
the alpha channel with the bar's color, which solves light and dark themes at
once. That is why it cannot be the mark as it is - `pom-icon-src.png` is an
opaque blue square, and alpha 255 everywhere would become a solid black
rectangle in the bar. `scripts/derive-macos-status-icon.py` extracts the white
stroke as alpha, drops the wordmark (unreadable at 18 points) and writes
`assets/brand/macos/pom-status-template{,@2x,@3x}.png`. The three go in as
representations of the same 18-point `NSImage`.

### GPU temperature

Both cards show **one line per GPU**: the Flow card used to show only the
machine's highest reading and the VRAM gauge of the first card, so on a box
with two cards half of the hardware vanished from the screen - and the second
one could be boiling with nobody seeing it. The mini card's VRAM is the **sum**
of the cards that report it (`lib/gpu.ts`), and cards with the same name get
`#index`. A node whose deployment runs on chosen GPUs (`config.gpus`, as an
instance usually does) shows only those boards in both cards and in their sum
(`servedSystem`, `lib/gpu.ts`), so two nodes of one machine do not show each
other's cards. The normal, attention and critical bands use the existing `aqua`,
`amber` and `rose` tones; machines without a GPU omit the temperature section,
while a GPU whose sensor does not answer shows "temperature unknown" and
"sensor unavailable". The `GET /api/ui/node` API carries the thermal policy
together with the machine, and `GET/POST /api/ui/thermal` reads or writes its
three values.

The thermal protection panel lives in Settings > Preferences. The backend
validates the policy before persisting, requiring a minimum cutoff of 70 °C and
a maximum cooldown of 60 seconds, and the node's own runtime applies the
hysteresis and the cooldown. When the model is paused for heat, the server
state shows up as "waiting to cool down", distinct from an unavailable peer or
a failure.

### Routing in axum (`webapp.rs`)

The bundle is mounted last in the router under `/admin-ui/`; `/` redirects to
that mount and no old path needs to expose the shell. A real file wins (with
`mime_guess`), a miss with an extension is 404 ("asset not found") and an SPA
route gets `index.html`, so reloading the browser at
`/admin-ui/config/keys/api` works. `resolve()` rejects `..`, absolute paths and
`Prefix` (there is a test). Cache: `index.html` with `no-cache` (it is the only
file that changes under a fixed name), content-hashed assets `immutable` for 1
year. In localhost mode, the gateway boundary refuses root, mount and assets
coming from outside with a self-contained 403 HTML page; `/v1/**`,
`/api/generate`, `/health`, `/peers` and the other pipeline routes stay outside
the boundary.

## Build and development

- `package.json` scripts: `dev` (`vite --port 5199 --strictPort`), `build`
  (`tsc -b && vite build`, type-check through project references), `preview`
  (`vite preview --port 5199 --strictPort`), `test` (`vitest run`).
- Vite 6 + `@vitejs/plugin-react`; Tailwind 3.4 through PostCSS; React 18;
  TypeScript 5.7. `cacheDir` is pinned to `node_modules/.vite` because Vite's
  fallback silently loses the config (no PostCSS, no proxy) when a
  `git rebase`/branch switch restarts the dev server in the middle of the
  rewrite.
- **There is no sample backend**: every screen reads a real node. In
  development the dev server forwards `/api`, `/v1`, `/admin`, `/peers`,
  `/health` and `/generate` to `VITE_API_TARGET` (default
  `http://127.0.0.1:8080`; point it at a real node, e.g.
  `VITE_API_TARGET=http://<node-ip>:8090`). A detached node (`--no-discovery`)
  is the legitimate development target.
- Vitest 3: no config file; tests that need a DOM opt in per file with
  `// @vitest-environment jsdom`.

## Menu and routes

Pieces (`routes/Pieces.tsx`, `/pieces`, below Plugins in the main menu;
`/config/services` and `/config/background-services` redirect, and the dock
of open apps floats over every screen, `components/pieces/Dock.tsx`) shows every plugin as an app, the
open ones on a dock-like shelf and the stopped ones in a folder, and closes or
opens the on-demand ones; it is not on the user surface (`USER_ROUTES`).
The dock starts with POM's own screens as apps (`components/pieces/systemApps.tsx`):
the menu's entries as `navForProfile` gives them to this profile, with the same
options as the Sidebar, so it opens nothing the menu hides. Each gets an app icon
(a tile in its own colour with the menu's glyph); a section with children opens
its first child. A plugin's menu entries are not POM screens: its app on the dock is the
plugin's tile, and a plugin with several entries (the logs plugin's Logs,
Statistics, Quota, Metrics and its Authentication setting) opens one window
listing them on the side (`usePluginApp`, `SettingsWindow.tsx`, the window
URL's `pom-app=plugin:<code>`). POM's own Logs (the console and the engines'
logs) is a dock app of its own only without the business pack; with it, Logs
is one of the business pack's pages and the dock shows that app alone. The network Chat is a tab of Networks, not a dock icon
of its own; the Networks icon carries a red count of the unread Chat and
lobby messages. Pieces leads the dock and its tile goes to the Pieces
screen itself. The operator drags the icons into any order within each group
(POM's screens, resident apps, closable apps); the order is kept in
`localStorage` (`<slug>.dock.order`). On a desktop the top bar ends with the date and time, which open the
Notification Center (`components/pieces/NotificationCenter.tsx`): translucent
widgets for the language and theme, this node's usage, the bell's activity and the apps running in the
background; a phone keeps the usage popover and the bell. Before them, on
every width, a machine in at least one network besides its own gets a networks
icon (`components/pieces/NetworksMenu.tsx`, plan task 6.2): a wifi icon, crossed
with an amber dot while a membership is not connected, whose popover lists the
own network and each membership (`GET /api/ui/memberships`) with its role, link
state (connected, connecting, unreachable) and peers, and Leave behind a
confirmation (`DELETE /api/ui/memberships/{id}`); a row's name opens that
network's settings page. The role is the one this machine holds there, not
the one it was admitted with: a worker that network promoted reads
"Secondary admin" (`MembershipsPanel.membershipRole`), here, on the joined
networks list and page and on the pickers below.

**Administering a joined network.** A secondary admin of a network this
machine joined runs it from its own panel. The Dashboard's network picker
shows that network's admin Dashboard (Details, Add, Undeploy, Remove), and
Deploy and History get a picker of their own under their tabs
(`components/NetworkPicker.tsx`, `DeployTabs`) listing the own network and
the networks this machine administers; while it serves one of those, that
one is the default, so the "serves another network" notice no longer hides
the studio. The choice lives in `?network=` and every call below carries the
network header (`lib/networkScope.tsx`); image and audio models stay on the
own network. The joined network's page adds a grant row for it and
"Deploy on it" (`/deploy?network=`). A scoped call sends this node's
connection key, which the node trades, with the operator's panel session,
for that network's access (`http-api.md`, "Calls from a membership's
nodes"). The Chat's model picker
lists other networks' models as `<network> - <model>` (unreachable ones
disabled) and sends `model@network`; the network Chat gets a network choice
that reads and posts with `?network_id=` (plan task 6.3). The Networks
screen's menu and dock entry is "<brand> Cloud" (`nav.cloud`, plan task 6.4).
Over its list sit a totals strip and a world map of the public networks
(`components/CloudTotals.tsx`, `components/CloudMap.tsx`): the outline is
bundled (`lib/worldOutline.ts`, Natural Earth 1:110m, public domain), so it
draws with no tiles; dots are sized by machines, coloured by the latency the
node measured, and this machine is a "You" pin linked to its memberships.
The map zooms (wheel, +/-) and pans, and merges close networks into a
numbered cluster. On a wide screen the list stands beside it - your networks
first, then compact rows of the others, sortable - and a row and its dot mark
each other; hiding the map brings back the full table. A Models tab
(`components/CloudModels.tsx`) answers "where can I run this model?":
models grouped with the networks serving them, machines and best latency.
A network's models are what it publishes (`public_stats`), and for a network
this machine joined also what `/v1/models` names of it (`model@network`,
`x_pom.network_id`), so a private or imported one is listed too, and one the
directory does not list gets a row of its own;
"Use in Chat" opens `/chat?model=` through the own network or a membership,
or the best network's lobby. The Chat takes `?model=` once and clears it.
Joining, the joined networks and leaving them live on that screen too.

**Unsaved changes.** A settings form's only Save is its `SaveBar`
(`components/ui.tsx`), shown while the form differs from what is saved, and
every shown bar counts itself in `lib/unsavedChanges.ts`. While one does,
`components/UnsavedChangesGuard.tsx` asks before a move to another page
(Stay keeps the page, "Leave without saving" goes) and the browser asks before the
tab closes or reloads. The app's `BrowserRouter` and the inline windows'
`MemoryRouter` are not data routers, so React Router's `useBlocker` is not
available: the guard wraps each router's navigator (`push`/`replace`/`go`),
and one is mounted in the shell, in a window frame and in each inline window.
A change of the query on the same page passes. Closing a dock window, or
sending an open one to another screen, asks the same question from the page:
each window's guard publishes a handle (`lib/unsavedChanges.ts`: an inline
window's under its key, an iframe window's on its own `window`, read through
`iframe[data-window-key]`) that `WindowsProvider` reads in `close` and `open`.
Not guarded: the browser's Back button (the history moves before anyone can
ask).

**Settings with several networks.** The settings menu separates what governs
the own network from what governs this machine: My Network holds the own
network's pages (information, participants, administrators, connection key,
payments, credit), and This machine (`nav.thisMachine`) holds My machine,
Joined networks and API keys. Under each settings screen's header
`components/SettingsScope.tsx` says which: an own-network screen names the
network ("Network: X, this machine's own network", with a link to Joined
networks when there are any), a machine-wide screen (Preferences, Storage,
Providers, MCP servers, My machine) says it applies in every network, only
when the machine is in more than one. Joined networks (`/config/networks`,
`routes/JoinedNetwork.tsx`) lists the networks this machine joined
(`components/MembershipsPanel.tsx`, plan task 6.5) with role, link state and
credit; each opens its page (`/config/networks/:networkId`): what its
principal published (`GET /api/ui/memberships/{id}/network`), what its rules
give this role (using the models, every deployment or only those it serves,
the network Chat for a visitor, metering, payments), this machine's link to
it, its timeline, a link to its Dashboard (`/?network=`) and "What it may use
here": the disk limit for the worker and validator memberships and the
delegation for the one network the machine works for (marked "serving", also
in the networks icon), saved with a `SaveBar`, with the credit left and spent
there; earnings are not recorded locally and show as unknown. My machine
shows the same list, and its admin delegation panel (a worker's own
`Config.admin_delegated`) names the own network. A machine serves one network: while it works for
another, the Deploy screen shows a notice instead of the studio, and a worker
join that would unload the own slice asks first (spec
`2026-11-29-single-network-workers-design.md`). Visitors are not part of the cluster: the node lists them apart in
`/api/ui/cluster` (`visitors`) and `/api/ui/connection` (`visitors`), and
`lib/visitors.ts` keeps an older node's stray ones apart too. The Dashboard's
map, details, coverage and machine count, the top bar's count,
`lib/networkStats.ts` (the network's machines and VRAM) and the numbers a
network publishes to the directory (`webui::lobby::network_info_from_cluster`)
leave them out; the Dashboard and the top bar count them apart, and
Participants lists them in a panel of their own. Settings > Appearance (`routes/Appearance.tsx`, `/config/appearance`, every
profile) picks the Pieces wallpaper: the puzzle animation, an Unsplash photo
by category (searched from the browser with the operator's own Unsplash
Access Key, credited on the desktop), a random photo of a category
(`unsplash_random`, a new one on every load or every N minutes, the current
pick kept in `localStorage` per browser) or images the operator adds. Pieces
holds a dark loading desk until the choice is known and its image decoded. The choice,
the key and the images live on the node (`/api/ui/appearance`, see
`http-api.md`), so every browser sees the same desktop; `lib/wallpaper.ts`
reads them and tells the panel's other pages of a change through a `storage`
event. The desktop mode (`DesktopMode` in `windows.tsx`, picked with
`DesktopModeButton` beside the language, saved in `localStorage`) decides how
the dock and the POM menu open an app: `full` navigates to its route as a
whole page (open windows wait, unshown), `tiled` opens windows that tile
themselves, `custom` opens windows that stay where they are put; moving or
resizing a window while tiled switches to `custom`. No window is placed or
zoomed over the dock's band (`DOCK_SPACE`). In `full`, Settings and a plugin
with several pages still list their pages on the side (`SettingsWindow`
wraps the shell's `main`, keyed by the app the dock opened, `lib/activeApp.ts`). In `tiled`, windows tile themselves as they open and close (one fills the
layer, two split it, then two per row with an odd last one across the bottom),
and a minimized window shrinks into its dock icon. The open windows are kept in
the browser's `localStorage` (best effort), so a reload brings them back with
their frames; the dock gives them back their icons. The top bar is a thin
translucent strip like the macOS menu bar, over the top of the content column,
with the language and the theme beside the quota and notifications on a
desktop. At its top left the POM menu (`components/pieces/PomMenu.tsx`), drawn
with the macOS menu bar glyph (`brand.json` `menubar`), opens Pieces, Plugins,
Settings, Documentation and About like the Apple menu: Pieces on the desktop,
the rest in windows, each only for a profile that may open it. From `lg` (1024 px) up the panel is a desktop: the Sidebar is not
drawn (the dock and the top bar replace it) and a visit landing on `/` opens
Pieces (`DesktopHome` in `App.tsx`), when the profile may see it. Below `lg`,
on a phone, the Sidebar is the menu, opened as a drawer from the top bar, and
keeps the language and theme at its foot. Each dock icon shows its name above
it on hover. My Network, This machine and Settings are one app, Settings: its window
(`SettingsWindow.tsx`) lists the pages of the three menus on the side, grouped by
menu, like the macOS System Settings, and turns the list into a picker in a
narrow window. A divider separates them from the plugin apps.
A click on the dock opens the app in a window over the current screen
(`components/pieces/windows.tsx`): the screen fills it and its translucent title bar only shows while
the pointer is near the top edge (the window controls stay, faint until the pointer comes their way, and the
frame's `WindowLeadInset` pads the screen's top tab row or header past them);
it drags by its title bar, resizes by any
edge or corner, has close, minimize and full screen controls of its own (three separate puzzle pieces at the top left, in traffic-light colours; green turns full screen mode on with the window's screen as the page, and the top bar then shows the same pieces beside the PoM menu to go back to windows) and comes to the front
when clicked; one window per app, several open at once. The window draws the
same screen the shell draws in `<main>` (`RouteContent` in `App.tsx`, with the
profile guard and the plugin routes). POM's main screens (Cloud, Dashboard, Chat,
Models, Deploy, Deployments, Logs, Statistics: `INLINE_ROUTES` in
`windows.tsx`) are drawn inline, in the same page and query cache, under a
router of their own so a link inside moves only that window. The build turns
every width media query into a container query (`postcss-container-screens.js`,
with the media query kept under `@supports` for browsers without container
queries), `body` and each inline window are size containers, so a screen's
breakpoints read the window it is in. The other screens, and every window in a
browser without container queries, are an iframe of the panel opened with
`?pom-window=1` (`lib/windowFrame.ts`), where the shell draws that screen alone;
the iframe is the window's size, and each loads the panel again with its own
query cache. The right-click menu's "Go to screen" still
navigates the page.

`src/components/nav.ts` holds the menu as data (`NAV`: sections and leaves with
`labelKey`, route and `end`), consumed by the Sidebar and by the router in
`src/App.tsx`. `Deploy` (`nav.deployments`) is a single entry to `/deploy` with the rocket
(`Rocket`). The History (`/deployments`) has no menu entry: the deploy screen
opens it from the History button to the left of Deploy. `Models` is one entry with no submenu; the
search is the Hugging Face plugin's own `Search Models` entry. The side menu can be minimized: in
that state it only shows icons, with a 64px brand header to line up with the
toolbar. Sections with leaves show a submenu on hover, focus or click; picking a
leaf navigates to its route. In the minimized state, navigation uses
`overflow-visible` without `overflow-y-auto`, because that combination makes the
browser compute horizontal overflow as auto and clips the submenus; `z-index`
does not get past that clip. The minimized choice is persisted in the browser.
`App` has no setup branch: `useAdminSurface()` probes `/api/ui/node` with
`auth: false` and only chooses between the panel, the password gate and the
local-only notice. Routes:

- `/` -> Dashboard; `/chat` -> Chat (outside `<Routes>`/the transition because
  it owns a live stream and the scroll; unmounting it to animate would drop
  tokens); `/network-chat` is the network Chat on its own page, with the same
  visual pattern as the AI Chat, and follows the end of the history when the
  person is at the bottom; `/admin-ui/chat` is the compact alias used by the
  macOS menu bar app and renders the same Chat without the administrative
  chrome. The two Chat surfaces are reached from the Sidebar's nav entries
  (`nav.ts`: `nav.chat` to `/chat`, `nav.networkChat` to `/network-chat`), and
  `NetworkChat.tsx` uses `Tabs` (`components/ui.tsx`) to switch between the
  network room and the lobby, which only an admin sees: one thread per
  candidate, picked from the candidates list, with the selected one outlined
  and named above its messages, next to Approve / Decline. A visitor sees the entry only
  when the network opens its Chat to visitors (`chat_visitors`). The
  `Network Chat` entry shows the
  number of messages received since the last read, and entering the screen
  clears the badge. On a mobile viewport, online users start hidden and show up
  through the `See online` button. The AI/NETWORK tabs are the first strip of
  the content on both chat screens, above the header and the conversation.
- `/models` -> WholeModels; `/models/remote` redirects to the Hugging Face
  plugin's Search Models, or to `/models` without the plugin; and
  `/models/slice` -> SliceModels (tensor parallel shards, development mode,
  off the menu and no longer linked from WholeModels), with the jobs panel embedded
- `/shards` and `/shards/deploy` -> redirect to `/models` and `/deploy` (old
  links; the Shards screen was removed)
- `/models`, `/models/slice` and `/transfers` are
  full screen (`isFullBleed` in `App.tsx`), under the same contract as
  `/deployments`/`/deployments/logs`: a fixed header
  (`FullBleedHeader`/`FullBleedToolbar`, `components/ui.tsx`) and a table or
  its own content scrolling inside, instead of the central column with
  `max-w-[1400px]`. `WholeModels` is a full-width table. The vision / MTP link editor
  (`SidecarLinkEditor`): two pickers over the compatible sidecars of every
  machine, each option naming its machines and the full path on each, saved on
  the principal. `WholeModels` keeps the catalog's projector column and opens
  the same editor in a window. The model table keeps a multipart GGUF as one
  logical row and expands it into its physical `multipart_parts`, showing each
  one-based part number, full path and byte size with an individual delete
  action. The Image tab lists discovered image-model files; the separate
  `Vision (mmproj)` and `MTP drafts` tabs list the local catalog's `sidecars`
  by kind, including path, GGUF metadata, size and individual deletion. File
  deletion begins in the shared in-app `Confirm` dialog; if the node returns
  409 warnings for an active model/multipart part, projector/draft, transfer or
  Ollama blob, a second dialog lists the reason and requires explicit
  destructive confirmation. The deploy inspector offers the same pickers
  (head projector, tail MTP draft) prefilled from the link, and says whether
  the target already has the file or will copy it. With a plugin's inference
  service, the draft picker only shows for a model of its
  `draft_architectures`: another engine would ignore the choice.
- `/deploy` -> DeployModel (a top-level entry to put slices into service)
- `/deployments` -> Deployments (the record of deployments, activating the
  default one, versions per `deploy_id`, redeploying by version or by new
  parameters, and undeploying). Full screen, like Logs, and clicking a
  version's row opens on the right the **same** inspector as the deploy screen,
  read-only, with the parameters that version started with
- `/deployments/logs` -> redirects to `/logs/console` (the Cluster console
  tab, filterable by `deploy_id`); not to be confused with the request audit
  at `/logs`. The
  history is capped on the principal at the last seven days or 500,000
  records, whichever comes first; `cluster_logs_min_level` in `pom.json`
  controls the minimum captured level and defaults to `info`.
- `/transfers` -> Transfers, which also holds the send panel (one menu entry);
  `/transfers/send` redirects there, keeping `?filename=`
- `/logs` and `/statistics` -> `EnterpriseFeatureShowcase`, the sales page
  of the logs plugin (Request Logs, Statistics and Quota, one purchase; public
  catalog, purchase on the site in a new tab; a running promotion shows the
  full price struck through beside the discounted one, and a plugin the
  console sells by contact shows no price and "Talk to sales"), when no active
  plugin declares the target. While neither is declared the menu shows one "Business Pack"
  entry (to `/logs`) in place of the whole Logs section and Statistics, since
  the deployment logs are kept by the same plugin. The desktop shells
  (WebView2, WebKitGTK, the macOS panel) open any link to another host and any
  new window in the system browser (`crates/node/src/utils/external_links.rs`,
  `macos_status.m`). A single manifest declaration replaces
  the fallback at that URL, including for Enterprise. Other plugin screens come
  from `pom-plugin-ui/v1` and live under `/<plugin_code>/<manifest path>`; for
  example, `plugin_code: "base"` and `/example` open at
  `/admin-ui/base/example`. Menu and matcher use the same normalized table; new
  menus show up in manifest order, right after that plugin's other entries or,
  without any, before Documentation. If two plugins claim
  `/logs` or `/statistics`, both use their namespaces and the native fallback
  stays. `/logs/statistics` remains a native alias of `/statistics`.
  Plugin menus and screens are available to all profiles; manifest `roles` and
  legacy `profiles` are validated and preserved but do not gate this POM's UI.
  Native route restrictions remain in force, so `visitor` cannot open
  `/deployments` (deployment logs included), even when a plugin claims an
  extension point. `/logs` and `/statistics` open to a `visitor` only when an
  active plugin serves them: its own node's requests, never the fallback.
- `/plugins` -> Plugins, the showcase of publishable items returned by the
  license server's `/v1/plugins`, read through the node, crossed by `code` with the
  local license and install state. Open to every profile: plugins are local to
  each node, so `admin`, `worker` and `visitor` can activate licenses, add GitHub
  repositories and install plugins on their own machine. The browser reads the
  public catalog through `GET /api/ui/plugin-catalog` on its own node, which
  sends the store no credential, and the client only accepts plugins
  with valid releases. The screen shows icon, up to four screenshots,
  description, price and release when the server provides them; missing fields
  and images have a visual fallback. The description uses the pt-BR version if
  it exists, otherwise the English one. Up to four screenshots can be enlarged
  in a full-screen dialog, with Escape and focus returned to the control that
  opened it. Expiry and activation usage per plugin come from the authenticated
  state published by the node, never from the public catalog. Plugins active on
  the node stay listed even when missing from the public catalog, with local
  actions preserved. When the required license is not active, Buy redirects to
  the public store with the `plugin_code` encoded by `lib/pluginPurchase.ts`;
  for a plugin sold by contact the card reads "Pricing on request" and the
  button, "Talk to sales", opens the site's contact form about it. A running
  promotion tags the card and strikes the full price beside the discounted one.
  Active plugins show license expiry, last install/application and last update
  check as distinct dates; the screen reads those times from the state
  persisted by the node. The activation key shows up when any public entry that
  needs a license is not active in the local state, even if another plugin is
  already active or there is license context; missing local status, expiry and
  revocation keep the form visible. It disappears when every known licensable
  plugin is active. The `License active` badge reflects the license state, not
  the host's readiness; `active` only enables plugin actions when the host is
  ready. An install failure shows on the card with the detail of
  `PluginStatus.installation_error`; when the activation POST fails, the screen
  rereads the local status to show that diagnosis. Deactivation asks for
  confirmation. The route uses `FullBleedHeader` and internal scrolling like
  `/models`; the Plugins panel uses `overscroll-y-contain` so scrolling at the
  edge does not propagate to the page. The document stays without scrolling;
  the inner areas define their own limits. Loading, error and empty catalog
  have their own states. On `admin`, when `pom_dev_mode=true` in `/api/ui/node`,
  the column also queries the local development sources and offers
  build/install even for a plugin that has never been activated; those controls
  do not show up for other profiles or for nodes without the flag. A
  development-only install grants no licensed features, while rebuilding an
  existing licensed or GitHub install preserves its entitlement. That endpoint
  is PrincipalOnly and the UI only gets success or the step/exit code, not compiler
  logs. The
  GitHub release flow stays separate. See `docs/subsystems/plugins-ui.md`,
  section "Local rebuild in development".
- `/documentation` -> Documentation (full screen; see its own section below)
- `/public-networks` -> PublicNetworks, a full-bleed catalog of public networks
  discovered through the pkarr layer. The list is paged and searched on the
  node, over its table of every network it has heard of
  (`GET /api/ui/networks/known`, `http-api.md`): the screen paints from that
  table at once and, when the live listing (`GET /api/public/networks`, which
  records what it finds) answers, reads the page again; a row the live
  listing did not return says when it was last seen. The screen has one
  header, a search box with its own Search button and the filters folded
  behind a "+"; on a phone the table becomes a list of cards. The search box, the
  country, city and distance filters and the order (distance, name) go to the
  node; latency is measured in the browser and reorders the page. Each name
  is preceded by its listing icon (public globe, private eye-off), the same Network settings and the quick setup
  draw. Above the rows, "On this LAN" (`components/LanNetworks.tsx`) lists
  the networks whose admins advertise on this local network
  (`GET /api/ui/lan-networks`, polled every 10 s only while the screen is
  open; each read keeps the node listening for a minute), leaving out those
  this machine belongs to; "Talk" opens that network's lobby, which dials the
  admin's LAN address the node heard, with no internet. A listed network
  shows there and not again in the rows. Clicking a
  row selects it (iris band) and opens a side panel drawn like the
  Dashboard's property inspector, in small print: the network's name, whether
  it takes new members (each role, network node and inference node, with its
  icon, name and state), description, channels (links) and rules (always
  open) - nothing the row already shows, and no keys or fingerprints - with
  the network's actions at the bottom (quick setup, ask to join, lobby,
  leave, more details, the card export, remove). "More details" opens a near full-screen window with every field,
  technical ones included. A network whose record says `lobby_chat` (its
  Chat is on) offers "Talk" and a "Lobby" button. Every lobby
  (`LobbyChat` with `layout="page"`) replaces the list and the page header on
  the same screen; open lobbies stay in the same folder tabs as Network Chat,
  shown over the list and over every lobby ("Networks" is the way back, each
  lobby tab has its own close button), and keep polling, so several
  conversations run at once. Without
  `lobby_chat` there is nothing to talk in: the button is "Ask to join" and
  the full-screen lobby shows only the hardware card and the request. "Ask to join"
  opens that request alone in a dialog, without a tab. A network whose lobby
  answers `lobby_disabled` refuses admission as well, so the dialog or tab
  shows only the notice that it cannot be reached for admission now. Two
  kinds of rows stay at the top of every page whatever the order, filtered
  client-side by the same search, country, city and distance as the list
  (`GET /api/ui/networks/pinned`): the
  network this machine is in, tagged "Your network", shown even when it is
  not public; then the private networks added on this machine, tagged
  "Private - added here" with an amber band. "Add network" in the header
  imports one from its card file, a JSON the network's machines export
  (`POST /api/ui/networks/custom` with `{card}`), and an added row can be
  removed from the list. Only the row of this machine's own network exports its
  card (`GET /api/ui/network/card`, saved under the file name it answers),
  the file another machine imports; another network's card is not offered
  for download. While the own network is
  not public, its principal (`authority_level: primary` and `can_edit`) gets
  "Quick setup" in the header, on the row and in the side panel:
  `components/NetworkQuickSetup.tsx`, a step-by-step window asking the three
  questions (who sees it, who joins and the accepted roles, how machines
  connect), then information, location on a public network, this machine's
  relay and a review, saved through `POST /api/ui/network/settings` like
  Network settings. An added network is joined like a public one, through
  its lobby; its admin only needs an admission other than "Closed", since a
  closed network's lobby is off. The network Chat is not
  needed to ask for admission; without it the lobby window shows no
  conversation, only the hardware card and the request panel. Network
  settings asks the quick setup's questions in its order and drawing
  (who sees it, with "Show on this LAN for N minutes" under the three
  choices as an option of its own, held in the draft and sent by the Save
  after the settings, locked unless the draft's listing is private - the pairing window, `components/LanWindowControl.tsx`,
  `POST /api/ui/network/lan-window` -, information, who can join, how
  machines connect, location, then this machine's relay and directory
  hosting, held in the same draft and sent by the same Save),
  with plain text fields and no Markdown preview. The quick
  setup also has the relay step, suggesting "Relay for any network" to
  strengthen the distributed network; it is saved after the network. Both
  leave the relay out while the relay report says `reachable: false`: behind
  a NAT the machine cannot relay for anyone. A visitor also gets "Relay
  anonymously for this network" (`relay.anonymous`, see `p2p-network.md`), and
  an admin sees how many visitors relay that way, even behind a NAT. "Who
  can join" offers Closed, Ask an admin and Automatic (`automatic`, which
  admits every request on arrival and carries its warning in the choice);
  "Accepting new members" is hidden on a closed network. "How machines
  connect" offers Direct only (with the NAT warning), this network's relays
  (with "Workers relay for the members too") and any relay. The location (city, pin, geographic
  label) is shown only on a public network. The table groups by country/city and sorts
  by the approximate distance authorized in the browser; it shows the computed
  metrics when the local cluster matches the network and marks as unavailable
  what the public catalog does not provide. The join button asks admission in
  the network's lobby; a public network hands out no secret. On the row of the network this node
  already belongs to, Join is replaced by "Leave network" for a member and by
  no action at all for the principal. A network whose `accepted_enrollments`
  is empty shows a disabled "Closed" button; with a partial list Join stays
  enabled and the join dialog disables the roles that are not
  accepted. The principal edits the list in Network settings ("Accepting new
  members"). Every listed network gets a button that opens
  `components/LobbyChat.tsx`: that network's lobby through this node, with
  the hardware card the network will see and the admission request. The
  conversation is shown only when that network has its Chat on; otherwise the
  window is just the card and the request. The same component
  is used by the deprecated setup wizard, whose join step lists the federated directory
  (`PublicDirectoryPanel`), so a machine that has joined nothing can ask first;
  the list comes from the installation's relays and from the relay key or
  node address typed in the panel.
  Members read and answer in the "Lobby" tab of `/network-chat`, which lists
  each candidate with its declared hardware (`LobbyHardwareCard`). The switch
  is "Lobby chat" in Network settings. A network with `public_stats` fills the
  nodes, VRAM and models columns of a row this node is not a member of
  (`lib/publicStats.ts`, asked from that network's principal through this
  node); latency stays unavailable there. The switch is "Published stats" in
  Network settings. The menu entry and the screen are now called "Networks".
  Joining is asked, not taken: the row's main button opens the lobby window,
  whose side panel has "Request admission" with the role to join as (a worker
  may check a box, off by default, to be delegated: the admins may then
  download models, send files and manage plugins on it, `security-model.md`), shows the
  request's state, and offers "Join now" (behind a confirmation) once an admin
  approved. The bell lists machines asking to join this network, with role,
  delegation, direct or relayed connection, latency and hardware, and a link to that
  candidate's thread, where an admin approves or declines after talking;
  once decided, the candidate's window hides the conversation; on the candidate it lists the answer, with "Join now" when approved.
  After "Join now" the node restarts into the network and, until an admin's
  feed confirms it as a member, has no models to show. The interface says so instead of
  "the network serves no model": `GET /api/ui/connection` gives the phase
  (`discovering`, `authenticating`, `connected`, or `standalone` for an admin),
  a "Connecting…" badge sits in the top bar and on this machine's row here,
  and the Chat shows "Connecting to <network>" with the steps (find the
  network, get access, see the models). A step that lasts 60 s says why it may
  be stuck, with the admin's last refusal. Once in, the Chat stays on "see the
  models" for up to 90 s, polling the models every 3 s, and the badge stays on
  a worker or visitor: how many machines it sees, amber when no admin is among
  them, or "Network out of sight" when it sees none. The same happens after a
  member reboots.
- There is no `/setup` route: the address falls to the not-found page. See
  "First access wizard" below.
- `/config/network` -> NetworkSettings; `/config/network/participants` -> the
  participant list for `admin` and `worker`; `/config/preferences` ->
  Preferences; `/config/providers` -> Providers (`routes/Providers.tsx`: the
  commercial model providers' API keys and the fallback model, open to every
  profile and to a signed-in user outside demo mode, `crate::providers`); `/config/preferences/admin` -> administrative preferences;
  `/config/about` -> About, the last item of Settings, with links to the
  repository's MIT `LICENSE` and the Open Source Initiative page, an LGPD
  privacy/security notice and site links, a contact form
  (`https://pieceofmind.cloud/contact.html`) and official repositories; it also
  shows the running POM release and the on-demand check of POM's GitHub
  releases (the site as fallback). When an update is available, the screen
  itself offers to apply and restart, or says why this node cannot (a
  container, a download that still needs an invitation); it also shows the catalog of everything a build ships (frontend packages and Rust crates, transitive ones included, plus the native libraries in `NATIVE` of `scripts/build-licenses.mjs`) grouped by license;
  `/config/keys/connection` shows the connection key to an admin;
  `/config/keys/api` -> TokenKeys; `/config/storage` -> ModelPaths
  (`/config/folders` remains an alias). The slice folder is not on the screen
  any more (virtual slices serve ranges from the whole model; a received file
  lands in a model folder). When `POM_MODEL_DIRS` sets the folders
  (`model_dirs_env` in `/api/ui/paths`), the field is locked, with the variable's name in a badge and a note:
  editing there would have no effect. Saving a folder that does not exist yet
  creates it (absolute paths only); a path to a file is refused. The setup wizard does not show up in the
  menu, although its test route stays available.
- `*` -> NotFound

On a public network, the local `NetworkSettings` is a read-only replica for
`worker` and `visitor`. The entry directory only carries the data needed to
discover the network; after the principal's authenticated `Announce` arrives,
the backend fetches the full document, including name, organization,
description, rules, channels and listing. The screen must not treat
capabilities announced during boot as a ready pipeline: the catalog only marks
full coverage when each peer confirmed `/health` or is `idle`.

On the `visitor` profile, the Sidebar stops being a list of screens:
`ChatSessionList` takes the main menu with `New conversation` and the saved
conversations. The new button stays outside the scrollable area, the list uses
`min-h-0` + `overflow-y-auto` and the active session gets a highlight and
`aria-pressed`; so many conversations neither hide the network nor make the
menu grow past the window. The network is the only extra main destination.
Documentation and Settings (the API key allowed to infer) are footer
projections next to the flags. `ChatSessionProvider` keeps the Sidebar's
selection and the Chat in the same session. Administrator and node still get
the normal `NAV` projection.

### First access wizard

**This wizard is deprecated and unreachable.** It is not the first run wizard
("First run wizard and guide" below), which runs on a configured node. A node
without a network creates a local one and serves the interface, and that is
the only way to start.
`App.tsx` neither imports nor routes `routes/Setup.tsx` or
`routes/SetupWizard.tsx`, the shell probe has no "setup" answer, and the node
never starts the `/api/setup/*` router (`http-api.md`, "Setup routes are not
served"). The files and their tests are kept until the wizard is removed for
good; the rest of this section describes that dormant code. Do not link to it.

`routes/Setup.tsx` was the real wizard, served by the loopback router
`/api/setup/*`. It only asks what cannot be decided later
(`routes/setupWizardFlow.ts`):

- **Administrator, 3 steps:** Start (role and machine name, with a hardware
  summary), Network (name and **Private** or **Public**; the location only
  for public, because it goes to pkarr and the directory) and Invitation
  (connection key, when private, and the `trust.json` to download or copy). The
  preferred address is optional, starts empty under "Advanced" and is only a
  hint (IP or DNS name); `trust.json` carries no IP - a joining node finds the
  primary by its key through pkarr. There is no
  "local-only network" or "who can access" question: private requires the key
  and the `trust.json`, public requires the `trust.json`.
- **Node and inference, 2 steps:** Start and Join. Join looks for the
  administrator through local discovery and receives the root and the key
  without typing anything; pasting the `trust.json` and the key stays collapsed
  as an alternative. The city of a public network comes in the `setup` block of
  `trust.json`.
- **Local discovery during the invitation (optional):** while the
  administrator is on the invitation step, each computer looking for the
  network shows up with an animation and what it reported about itself - name,
  system, IP, CPU, RAM, GPUs and VRAM - and goes from "joining" to "connected"
  when it receives the root. Finishing with nobody is normal.
- **Defaults instead of questions:** model and slice folders, disk space,
  RAM/CPU reserves and the thermal limit come from the machine; the UI is open
  to the network with the password `admin`; the workspace is `~/pom_workspace`.
  Everything can be adjusted later, inside POM. While the password is the
  default one, the gate does not ask for it (`useAdminSurface` logs in with it
  when `/api/access` says `default_password`) and the bell
  (`Notifications.tsx`) carries a notice (which does not spell the default
  out) leading to `/config/password`: `components/ChangePassword.tsx`, a
  screen in the wizard's look that replaces the shell on every profile. With
  the default in force it asks only the new password twice; afterwards the
  current one too. The new one needs 10 characters and three of lowercase,
  uppercase, digits and symbols, never the default, checked as it is typed
  and again by the node. Preferences links to the same screen; the exposure
  of the interface is a separate setting there.
  The notice is sent once per start of the node (`boot_id` of `/api/access`,
  state in `lib/defaultPasswordNotice.ts`): opening the bell reads it, it can
  be dismissed, and it comes back unread after a restart. Ignoring it blocks
  nothing.

The shell uses `.pom-login*` and `.pom-setup*` (`index.css`): the floating dark
panel with the `assets/pom-mark-dark.png` mark, the `BrandLanguageSwitch`
language selector and the step track drawn as connected nodes with a pulse of
light traveling - the same animation as the gate, which is also the loading
indicator. Inside the panel the dark theme tokens always apply
(`.pom-setup-scope`).

The wizard does not require HTTP(S) ingresses of the federated directory for a
public network. When configured through `POM_PUBLIC_DIRECTORY` or later in
administration, they are persisted in the network settings.

`routes/SetupWizard.tsx` and `components/setup-wizard/*` are still only the
visual reference mock. They are not used by the real first access.

### Searching and downloading models (the Hugging Face plugin)

Searching Hugging Face, the downloads and the token are not POM screens: they
are the Search Models screen of the Hugging Face plugin
(`pom-plugin-hugging-face`, `plugin_code` `huggingface`, route
`/huggingface/models`), a menu entry that only exists while the plugin is
installed. Its three tabs (Search, Downloads, Settings) call the node's own
routes with the panel's session through the host SDK: `api.get` for
`/api/ui/model-provider/*` and `/api/ui/jobs`, and `api.post` (host version 8)
to start, cancel, retry or dismiss a download and to save the token. The
backend did not move: the provider, the downloads persisted as jobs, the
remote machines (`node_id`) and the token stay in the node, and the deploy
screen's **Download here** keeps using them without the plugin.

Without the plugin, `/models/remote` (an old link) lands on Models, the Chat's
"download a model" step and the first run guide's download step point at
Plugins (`lib/modelSearch.ts`, `modelSearchRoute()`), and `/transfers` is out
of the menu, kept for an older admin's file transfers.

### Profiles: what each one sees

The node announces a profile persisted in `pom.json`: `admin`, `worker` or
`visitor`. The administrator operates the cluster; the worker takes care of its own
machine; `visitor` has a reduced view to talk to the models, read the
documentation, manage its own API key and ask to join the network's processing.
Any of the three can activate and install plugins on its own machine.
`GET /api/ui/node` is the source the browser uses and the toolbar shows the
label through i18n. The same snapshot carries `pom_dev_mode`, true only when the
process was started with exactly `POM_DEV_MODE=1`. `DeployModel` and History
completely hide `Configurações POM (DESENV)` ("POM settings (DEV)", idle
unloading) when the flag is false; the whole sampler
(min-p, frequency, DRY), the seed and where MTP runs are default settings
shown to everyone, in the deploy inspector and in History's redeploy panel
(the same inspector, editable, on the right side of the list). This is only local visibility: the UI and the
backend keep the deployment values received over the network, even when the
node cannot edit them.

On the Dashboard, the reading is split by responsibility. The `admin` sees the
cluster aggregates, such as coverage, machines, active model and in-flight
load. The `worker` and `visitor` profiles only see the local machine's facts:
served model, layer range and in-flight requests. For `visitor`, global coverage
is not an operational indicator of its screen, so it is not rendered as a
pipeline alarm. If `/api/ui/node` is unavailable, those fields show
unavailable; missing data never becomes an empty model, an incomplete pipeline
or zero. The top bar keeps the same split: the machine count with the layer
coverage is the operator's summary, so a `visitor` is not shown it - the visitor
view (`Network::hides`, `p2p-network.md`) leaves it knowing the admin entry
nodes and itself, and a count over that narrowed view reads as a network of one
machine. What a member of any profile gets in the top bar instead is the
connection badge, which says how many machines of the network it sees.

"Requests on this node" measures the number of inference requests currently in
flight in that machine's `LoadTracker`. Zero is a valid measurement only when
the machine itself answered zero; a read failure stays unknown. Likewise, a
peer's load on the deployment map comes from that peer's own `/api/ui/node`, not
from the coordinator's tracker.

`src/lib/access.ts` combines the native routes with the profiles from the
plugin registry (`lib/pluginUi.ts`); a native route missing from the table is
open to `admin` and `worker`. Today `/deploy` and `/deployments` are
administrator only. A plain node keeps the Models section (search, full
models, slicing, shards) for its own files, but deploys nothing, not even a
full model on itself: to deploy, it returns to its own network, where it is
the admin. The native showcases `/logs` and `/statistics` stay
reachable for discovery; plugin screens follow the profiles declared in the
manifest. For `visitor`, the list of allowed and denied native routes lives in
`INFER_ROUTES` and `INFER_DENIED_ROUTES`. In the Chat, run telemetry and its
summaries are also hidden. The key matches a **whole segment**, so `/logs` does
not cover `/logs-antigos`.

In the Chat, `visitor` gets its own slice through
`GET /api/ui/infer/heads?model=...`: the **Inference entry** box shows the
selected head and the other ranges starting at L0, with RTT, age and in-flight
load. If the candidate's live read does not arrive, the load shows as
unavailable, not zero. The policy is written on screen: coverage first, a
weighted score of fresh RTT and load, and a tie-break by id. An RTT without a
fresh measurement shows up as a fallback, and a model without a head or without
a complete path produces a readable warning instead of a raw failure. That
slice does not open the general peer list nor offer control authority. When the
combo changes, the Chat sends the chosen `node_id` as `inference_head` on the
next request; the pipeline and telemetry use that head, instead of reapplying
the RTT/load score.

`Logs` queries `GET /api/ui/requests` with the operator's connection key. The
compact bar applies filters by the API key's non-secret identity, prompt text,
node and period, lists the most recent entries first in pages and loads the
next one when the sentinel enters the viewport. The statistics screen queries
`GET /api/ui/requests/stats`, which accepts the same filters, including the
user label and the model, and aggregates on the server by token, node, day and
peer, plus input/output tokens, inference, TTFT, prefix cache and terminal
states. Clicking any non-interactive area of a row opens the inspector, keeps
the magnifier and highlights the selected row with an accent color distinct
from hover. The inspector's header repeats the row's details. SENT shows the
last user message as the new prompt and the rest of the history as context,
including assistant/tool answers that show up after it, in two rendered
Markdown surfaces of split height; Response uses the same read-only viewer,
without an edit bar, HTML, images or links with an unsafe protocol. The
displayed content is capped at 64 KiB to keep responsiveness. The global
preference between rendered Markdown and raw JSON lives in `localStorage` and is
restored on future visits. The Statistics screen uses the same aggregated
source, but is not a tab inside Logs. Each Markdown area also has an icon-only
expand button in the top right corner; reading opens in a large window,
follows the global toggle and keeps the same sanitization and credential
redaction. REQUEST and TELEMETRY keep the full JSON; TELEMETRY shows the request path,
the plugin's visual telemetry panel (the same one the Chat opens) and the raw
JSON. The loading indicator takes a slot to the left of the errors badge,
keeping the badge fixed on the right. Copying redacts credentials, including
the `key` of records in `api_keys` when the value has a known secret format,
without hiding innocent `key` fields. `in_progress`, `incomplete`, `partial`,
error and abandonment get distinct visual states. The identity shown is the id
and label configured for the key; no secret is asked from the endpoint or
rendered in the browser.

**A single table, read in two places.** `App.tsx` queries it to block the route
(`Forbidden` in place of the screen) and `navForProfile` (`components/nav.ts`)
to prune the menu. Two separate lists would give the two classic defects: a menu
offering what the route refuses, or a route open to a typed address the menu
already hid. A section with leaves disappears when **no** leaf is left - "Logs"
disappears entirely for the `worker` profile, "Settings" would stay up if only
one leaf closed.

**This is not the only authorization.** The profile comes from the node in
`pom.json` and the browser uses it for presentation and navigation; the backend
enforces the same profile table (`ROUTE_RULES`, see `http-api.md`) and the
credential is still checked at the gateway (see *Authentication*). The backend
also enforces `visitor`'s local view: `/api/ui/cluster` and
`/api/ui/cluster/models` do not fan out to peers, `/admin/nodes` answers 403 and
another machine's details answer 403. There is no profile switch in the UI.

On the `/config/network` screen, a `visitor` sees its own machine's data. Nothing
changes a role in place, in the interface or on the node: the role is decided
when the network admits the machine, so the card only explains that serving
models takes leaving and asking for admission again as a network node. A
`node` likewise has no way to step down to `visitor` without rejoining. The principal
administrator (a secondary admin sees this screen and the rest of the
interface as a node does, plus the deploy screens: the profile context
carries `secondary`, and principal-only controls check it) can promote a
node (never an inference node, which the
candidate list leaves out; the participants list shows each machine's
`<roster seq>.<card seq>`, amber when it differs) with
`POST /admin/nodes/{id}/promote-admin`; the gateway requires effective
principal authority, and the target checks the admin roster the network key
signed. The `connection_key` stays only the
transport credential between nodes.



`/config/administration` shows the principal, the secondary admins and the
promotion chain. Only the principal can promote or demote. There is no
principal transfer and no resignation: the network is the principal's node
key, kept with a machine backup. The page consumes a presentation contract,
without carrying key, signature or roster storage decisions. There is no
trust root screen either: the network is founded with the machine's key at
first start, and a joining machine checks what it is handed against the key
of the card or listing it asked admission from.

The `Topbar` header keeps the node's identification, profile, notifications and
the native window shortcut; the `This node` button is not rendered. The node's
short id is not shown there: in its place an amber "Behind NAT" badge appears
only while some peer is reached through a relay that carries the traffic, the
hole punch it coordinated having failed (`ClusterView.relayed_peers`, from
`Network::peer_route` kind `relayed`). Being behind a NAT whose hole punch
worked shows nothing. A click opens a dialog naming those machines and their
relay kind, what it costs (a detour, about 2 MB/s on public relays) and how to
give the machine a direct path (`components/NatBadge.tsx`). The
Sidebar's TLS indicator (`components/TlsIndicator.tsx`) is also hidden for
every profile. The policy is still available in Administrative preferences; no
TLS configuration or behavior changed.

On the `TokenKeys` screen, node and infer only see their own node's keys, do not
pick another node and keep creation tied to that identity. The admin can pick
the node when creating, sees its full tokens and gets other nodes' tokens
masked. The admin's tokens come first in the table. On infer, generating a new
key uses the current endpoint and then revokes the previous one.

Sidebar and Topbar live in their own `ErrorBoundary`, so a broken screen does
not take down the menu. The Sidebar's **header** only carries the brand lockup,
in an edge-to-edge band (`LogoFull variant="band"`) closed by a divider line.
The **footer** carries the language as **flags** (`brand.flags`, from
`brand.json`) instead of "EN"/"PT-BR" - with the language name in
`aria-label`/`title`, because a flag is not a language for a screen reader -,
the POM release the node runs (`NodeInfo.pom_version`, `v0.5.6` as GitHub tags
it; `· <build_commit>` after it only with `pom_dev_mode`) and the light/dark
theme. When `/api/ui/pom-update/status` reports a newer release the version
turns amber and a "New version" link above the row names it and opens About,
where it is installed or told why it cannot be. My Network > Participants shows
each machine's announced `pom_version` (amber when it differs from this node's,
"version unknown" for a node that announces none; the build only in development
mode). The PipelineRail is still rendered hidden on
the Dashboard (`hidden`, for a future surface).

On `visitor`, the footer puts Documentation and Settings next to the flags; the
main network item stays in the history column to keep access to the request to
join processing. Those positions are `NAV` metadata, not a second list of
routes.

## Frontend architecture

`src/` has four subfolders, each with its own `AGENTS.md` (authoritative map):

- **`src/lib/`** - HTTP client, react-query hooks, `localStorage`
  persistence, chat stream/state, formatting, toasts and all the types.
  `api.ts` is the only fetch path: a **relative** path (the node serves API and
  UI on the same port, the browser never learns a peer address), signed with
  `Authorization: Bearer <connectionKey>`, and also the SSE reader
  (`streamSse`). `api.getConditional()` keeps the snapshots of
  `/api/ui/cluster`, `/api/ui/jobs` and `/api/transfer/offers` by `ETag`,
  accepting 304 without reparsing JSON. `queries.ts` concentrates the polled
  reads: `useNode` 4s (keeps the `connection_key`), `useCluster` 5s, local
  catalog 30s, cluster catalog 60s, `useJobs` 2s while a job is running and 10s
  when idle, `useTransfers` 2s, `useOffers` 2s while there is an offer and 10s
  when empty, admin nodes 8s, request log 3s. The catalog polls every 2s while
  `metadata_complete` is false, then goes back to the normal interval.
  `optional()` only swallows 404 (an old node without the route is not an error
  to show). `types.ts` is the single source of the shapes the node serves
  (comments point to the Rust).
- **`src/components/`** - chrome (`Sidebar`, `Topbar`, `Notifications`, `nav`)
  and shared widgets. `ui.tsx` is the design system in one file on purpose
  (panels, buttons, inputs, badges, meters, states) with CSS token classes, no
  runtime styling. Cluster visualizations: `ModelNetworkCanvas` (a pan/zoom SVG
  graph with RAM/VRAM/load and main/parallel/inactive edges, positions
  persisted per deployment fingerprint; the card also summarizes how many layers
  landed on the GPU and how many stayed on the CPU) and `PipelineRail` (the path
  the request travels). Guards for remote/destructive actions:
  `Confirm`/`Modal`, `ReleaseSlice`, `RemoveNode`, `LeaveNode`,
  `UndeployPipeline`, `AddNodeDialog`.
- **`src/i18n/`** - en + pt-BR in `locales.ts` (a flat table with
  `Message = (values, locale) => string`, pluralization through
  `Intl.PluralRules`). `provider.tsx` exposes `useI18n().t` and the
  `LanguageSelect`. `index.html` has a pre-paint script that stamps `lang` from
  the stored locale/the browser locale, so the first render is already in the
  right language. Text written by the node (errors, refusal reasons, job
  steps) is English at the source and is shown as it arrives, in both locales.
- **`src/routes/`** - one screen per route, all through react-query talking to
  the node's HTTP gateway; none keeps cluster state in the browser. The main
  screens are described below.

## Authentication

Before reaching the handlers, the gateway applies the administrative gate to
`/api/ui/**`, `/api/transfer/**` and `/admin/**`, and the browser sends the
person's token to all three (`isAdminSurfacePath`): the session cookie is only
written when a session is issued, so a session older than a cookie path never
reaches it, and the transfer polls failed with "missing administrative access
password" while the rest of the screen worked. In local mode it checks the connection's real
address and only accepts loopback; in network mode it requires
`X-POM-Access-Token`. The person's token is different from the
`connection_key`: the first opens the administrative UI, while the second
authenticates nodes and pipeline clients. Control calls between nodes use the
second with an internal marker of their own, which the browser never sends.

`GET /api/ui/node` only returns the `connection_key` for private networks,
after the gate. Inference exclusively uses the dedicated API key
`pom-[node_id]`, obtained at `POST /api/ui/chat-key` and sent as `X-API-Key` on
each `/api/generate` or `/v1` call. If it is revoked, the next attempt creates a
replacement and repeats the message once. The first access uses the setup
router (no `pom.json`), which serves hardware, models, the administrative root
preview, the administrative password, root installation, checks and
`POST /api/setup/save`. The save installs the separate trust root and writes
`pom.json` before the respawn. The respawn creates an independent session on
Unix, inherits the original arguments and redirects stdout/stderr to
`<project_root>/pom.log`, so a startup failure after the save can be
diagnosed. On Windows the binary creates no console, so tracing also opens
`<project_root>/pom.log` directly; the PowerShell `*> file` redirection is not
the reliable source in that mode. For a native reproduction, use
`RUST_LOG=debug` and collect that `pom.log` together with
`infer_server_<port>.log`. The wizard neither suggests nor requires
`advertise_addr`: the interface enumeration (`preferred_local_advertise_ip`)
only reports whether there is a public IPv6 (`public_ipv6_available`), and the
announcement keeps redetecting the addresses on every cycle. A configured node's answer publishes
`addr_candidates`, `endpoint_id` and the tunnel capabilities, used by the TP
deploy to carry the right address to each rank.

`GET /api/public/networks` combines the federated directory's cache and
ingresses with pkarr discovery when the active network is public. The
canonical geo label (`com.<country>.<city>.<node>`) is a field of the record,
never the pkarr key. The local index persists labels already observed and
accepts `geo_prefix`/`geo_suffix`, allowing candidates to be filtered before the
HTTP probes. The `/public-networks` page is full-bleed, like Logs, and shows a
table with name, organization, place, reachability, nodes, latency, VRAM and
models. The place (city, state, country) is **not** what the network wrote: the
node looks up the coordinates each listed network publishes in its own offline
city database (`gateway::resolve_places`, `geo::resolve`) and rewrites the
fields before answering, so the country and city filters work on those names
and a network without coordinates is listed without a place. The discovery
label stays in the details window. The toolbar sorts by distance (default),
by latency or by name and filters by distance (100, 500 or 2000 km).
Distances are computed in the browser from this network's own location, or
from the browser's location after the operator presses "Use my browser's
location" - the screen never asks for it by itself and the position never
leaves the browser. Latency is measured only on request ("Measure latency",
or choosing the latency order): the node asks each listed network twice
through the lobby connection (`GET /api/ui/network-chat/lobby/latency`) and
the column shows the smaller round trip, "no answer" for a network that stayed
silent, and the average between its own machines for the local network. **No IP is listed**: reachability comes from
`GET /api/public/networks/locate`, which the node resolves from the publisher's
key through pkarr (`direct`, `relayed` or `unresolved`). A check that could not
be made - the node refused the key or did not answer - shows as "Could not
check" (`unknown`), never as a network missing from the DHT. The details show the
publisher key and the dedicated relays (`relay_hints`). The local cluster's metrics are computed from
`ClusterView` when the network matches; the other fields show as unavailable
because the current public catalog does not provide them. The network's signed
card travels inside the signed federated record for a join without a secret. A
private node queries the directory over outgoing HTTP(S), but does not use the
private network to look for candidates. Joining a public network ends the current private network; two
simultaneous P2P networks are not supported in v1.

The UI **profile** (*Menu and routes*) is not part of this math as a
credential: the browser uses it for navigation, and the backend enforces the
same profile table independently. The administrative routes use the connection
key; `/api/generate` and `/v1` exclusively use the dedicated inference API key,
whatever the profile on screen.

The network Chat generates message and typing ids with `src/lib/id.ts`. It uses
`crypto.getRandomValues` when `crypto.randomUUID` does not exist, so the
composer keeps working on a LAN HTTP deployment, without depending on a secure
context. The message window follows new entries when it is close to the end;
when scrolled up, it keeps the position until the person goes back to the
bottom.

The Dashboard keeps the indicators and actions in the compact top bar. When
there is an active deployment, the properties button is only an icon inside the
map, in the top right corner, lined up with the zoom and Fit controls.

With several models live, the model picked in the map's bar is the one the top
bar's Add and Undeploy act on, and the one the properties panel shows: the
Dashboard owns that choice (`ModelNetworkCanvas` `model`/`onModelChange`,
resolved by `selectedCanvasModel` in `lib/networkGraph.ts`). Before, both
buttons always acted on the node's active model, whatever the map showed.

## Modal windows: portal and Esc stack

`Modal`/`Confirm` (`src/components/Confirm.tsx`) go through `createPortal` to
`document.body`. It is not a preference: `position: fixed` stops being relative
to the window when some ancestor has `transform`, `filter` or `backdrop-filter`
(that ancestor becomes the containing block); the top bar and the Dashboard
header have `backdrop-blur`. `Modal` keeps a stack of the open ones and only the
top one answers Esc, because one window can open another (the leave-the-network
confirmation is born inside the card). There is a test (`Confirm.test.tsx`) that
asserts the cause (the window is a child of `body`) because jsdom does not
compute layout.

## The Dashboard: pipeline speed and cost

In the Flow view, each machine card shows, besides the edges' RTT, the slice's
measured TPS - decode and prefill -, read from `peer_perf` of
`/api/ui/chat/telemetry` (the same 15 s query that brings the RTTs). The
gateway box, at the end of the pipeline, adds network and compute for one token
per route and shows the equivalent tok/s of the best route; while some peer of
the route has no measured speed, the total is only the RTT, as before. The
numbers come from the speed test each peer runs when it starts serving and
from the average of real traffic (see `parallelism.md`, "Choosing the pipeline
by delivery time").

## The Dashboard: Flow and Details show the same machine

`PeerDetailCard` (`src/components/PeerDetailCard.tsx`) is the card of one
machine, and there is **only one**: the Details tab stacks one per machine and
double-clicking a card in Flow opens the same component in a
`PeerDetailDialog`. Duplicating the presentation in both places is what is
being avoided.

The card also carries the machine's **KV cache** (`components/KvCache.tsx`):
the disk its snapshot directory uses and the number of snapshots
(`node.kv_cache`), the host-memory cache when a model is loaded
(`cache_ram` from `/health`), and "Clear cache", which empties both on that
machine only through `POST /api/ui/kv-cache/clear` after a confirmation. The
disk line shows with or without a loaded model, because snapshots of models no
longer served are exactly what accumulates. A node that does not publish the
field yet draws nothing.

That card is **the administrator's**, and `canSeePeerDetails`
(`src/lib/access.ts`) says who sees it. It carries each machine's internal
state and the actions on it - release slice, remove from the pipeline, take off
the network -, which are cluster operations and not the node's own. Outside
`admin` only Flow remains, and that is why **the view selector does not show up
either**: where there is a single view there is nothing to choose. Both doors
close together - `ViewSwitch` disappears from the Dashboard and double-clicking
the canvas card stops opening `PeerDetailDialog` -, because hiding the selector
and still opening the card through the drawing would be the same screen in two
states. The rule sits next to the route table because it is the same question:
what this profile sees. For the admin, without `ClusterView.active_model` the
initial view is Details and the Add button does not show up; with an active
model, the initial view is still Flow. A manual view choice wins over that
default.

Details lists the **whole network**, not the pipeline: `networkPeers`
(`src/lib/networkPeers.ts`) separates who serves the active model in layer
order (`pipelinePeers`) from who is connected without a slice (`others`, by
name). A machine without a slice has an empty `model` with zeroed
`total_layers` (`hasSlice`), **not** a "0-0" range, and the card writes no range
at all in that case.

The machine's actions live in a **toolbar at the top of the card**, next to the
MTP badge: free memory (`ReleaseSlice`, only on the machine itself),
`RemoveNode` (leaves the model, only when it serves) and update/restart when the
peer announces `dev_update`. Leaving the whole network is not offered on the
card: the machine does that from its own My Machine screen. They
used to be scattered across the bottom of the card, one per section, and
restarting a machine meant scrolling to the end of everything it reports.

The `AddNodeDialog` queries `POST /api/ui/deploy/node/options` after each
machine change. So the selector shows the slices and the whole model the target
really has, plus the controls for layers on the GPU, the KV-on-GPU-versus-RAM
boolean and that machine's K/V types. The vision switch appears when the
machine holds a compatible projector or the deployment runs with one; it starts
on when the deployment reads images and is disabled, with a notice to copy a
projector there, when the machine has none. POM does not expose an exclusive GPU
selection for the KV: when on, it follows the device of the weights' layer.
Confirming calls `POST /api/ui/deploy/node` only on the target and keeps the
other peers' inference. With an active `deploy_id`, the change creates a new
version; selecting a whole GGUF next to slices produces the `mixed` label in
History and two possible entry heads.

`RemoveNode` also gets the `deploy_id`. A partial removal creates a version
with the remaining machines and keeps the deployment active. The last removal
creates an empty version, which stays in History for auditing, but no longer
shows up as a serving deployment.

The card is dense on purpose, to fit one screen: what is useful without having
to be always visible lives behind an `[i]` (the reason for "no slice", the
`gpu_note` warning, the fit note, the model path, pid and restarts), and
"llama.cpp load parameters" and "Processes on the GPU" are closed blocks that
open. Disks are **one gauge per mounted partition** (`disks` from
`/api/ui/cluster`), because a machine with NVMe and HDD, or with separate `/`
and `/data`, showed up as a single volume - and whoever decides where a 40 GB
GGUF fits did not see the disk where it would fit. A node that does not publish
the list yet falls back to the project volume. Another member arrives already trimmed (`webui::catalog::shared_system`, applied when `/api/ui/node` is asked by a node, signed or marked internal): one volume with no mount point, the space of the volumes holding its model and slice folders, labelled "Model storage", and only POM's GPU processes by binary name, the rest as one `pid` 0 entry labelled "Other processes". This node's own card keeps every volume and process, with a lock note (`SharedSummaryNote`) under the disks and in the GPU processes saying the other machines see only the summary. Next to "Add node" there is
`UndeployPipeline` when a model is live, but both controls are only mounted
when `/api/ui/node` reports the `admin` profile. The server also refuses
`POST /api/ui/deploy/node`, `POST /api/ui/deploy/node/remove` and
`POST /api/ui/undeploy` for the `worker` and `visitor` profiles, with the message
localized by the UI. `PipelineRail` still exports `pipelinePeers`/`trackOf`,
used by the Dashboard and DeployModel.

On a serving machine, the card also carries **"How the model was loaded"**
(`ModelPlacement.tsx`): a strip with one cell per layer - green fully on the
GPU, amber split, grey on the CPU (the colors come from the product's tokens;
the strip came out invisible while it asked for `bg-lime-400`, which does not
exist in this palette) -, the weights on each side in bytes, where the KV cache
ended up and the output head. It is the measured answer, not the
configuration: a layer counts by its **bytes** in each buffer, so the experts of
a MoE pushed to the CPU show up as a split layer instead of an offloaded layer.
The data comes from `/api/ui/peer/:node_id/runtime`, which forwards that
machine's `/health`, and the fetch only happens with the card mounted
(`usePeerRuntime(nodeId, enabled)`) - the Dashboard reloads on a short cycle,
and one `/health` per peer on every cycle would be expensive for a section that
is almost always closed. A node that does not report the placement makes the
section say it does not know. See `inference.md`, "Where the layers ended up".
The same card carries "llama.cpp load parameters" (`LoadParamsSection`), which
shows the parameters that machine's context started with: Flash Attention,
`n_batch`/`n_ubatch`, total and per-sequence `n_ctx`, KV sequences, threads,
layers on the GPU and KV cache type. It serves whoever wants to compare the node
with an `llama-cli` command line without opening `/health` by hand. The values
come from `/health`'s `load_params`, read from the peer's live context; a node
whose `/health` does not carry the field simply does not show the section.
Flash Attention tells "on (auto)" from "on (requested)", because llama.cpp's
default is to probe the backend, and shows "unknown" when the diagnostic bridge
did not answer - never "off". When the fit changed the values, a note says they
may differ from the requested ones. See `inference.md`, "Flash Attention and
the load parameters".

When the machine's configuration asked for MTP, the same card shows whether the
`nextn` head became active. If creating the MTP context fails, it shows "MTP
unavailable" and the `mtp_unavailable_reason` returned by `/health`; the
operator does not need to infer the degradation from missing logs.

## Settings / Network and Preferences

`/config/network` gathers the Network Information: public name, organization,
description, rules, channels, listing and location. Node and infer get read
only, while admin can edit. The same screen computes nodes, average latency, known VRAM and models from
`ClusterView`.

### Network location

A network declares where it is so the Networks screen can sort by distance.
The declaration is the principal's, made in `LocationEditor` (Network settings
and the setup wizard), and it follows four rules:

- **The browser's location is asked only on request.** The dialog has a "Use
  my browser's location" button; nothing calls `navigator.geolocation` before
  it is pressed. Browsers share a location only on HTTPS or on localhost, so
  on a plain `http://<address>` panel the button explains that and the
  administrator places the point on the map or picks a city by name.
- **The city is never typed.** It is a row of the offline database embedded
  in the node (`crates/node/src/utils/geo.rs`, the unmodified cities export
  of the Countries States Cities Database, ODbL 1.0, about 150 thousand
  places). Placing a point asks `GET /api/ui/network/geo/nearest`, which
  answers the closest cities by distance to each city's reference point (not
  by boundary, so the administrator chooses among the nearest); the search
  asks `/geo/cities?country=&q=`. The settings carry the row's `city_id`, and
  the node rewrites country, state and city names from that row on every save.
- **The administrator chooses what is published** (`location_precision`):
  `approximate` (default) snaps the point to a grid of about 10 km and
  declares `accuracy_m` 10000, `city` publishes the city's reference point,
  `exact` publishes the point as placed. The node applies this before storing
  anything: a more exact point than the chosen one is never written to
  `pom.json`, sent to members or published. The point reaches the node in the
  save and in the nearest-city lookup, which stores nothing.
- **The location is not part of the card's identity.** Country, city,
  coordinates and the discovery label are settings the principal changes at
  any time; they travel to members with the other network settings and to
  everyone else in the signed directory record. The location is declared, not
  verified: nothing proves a network is where it says.

The map is Leaflet with OpenStreetMap tiles, loaded only while the dialog is
open; those tile requests are the one thing in this flow that leaves the node,
and the dialog says so. Without internet the map stays empty and the button
and the search still work. The Networks screen computes distances in the
viewer's browser, never sends the viewer's position anywhere, and writes
"about N km" for a network whose `accuracy_m` is a kilometre or more. The
About screen credits both data sources.
`/config/network/participants` reuses the known nodes card and is available to
admin and node. Each peer shows the **route in use**, not the address it
announces: a badge (Direct, Direct (P2P), Direct (hole punch), Via relay, No
route) and that route's address - the relay's, when the hole punch did not
close. The announced one stays in the row's `title`. See `p2p-network.md`,
"Diagnosis".

`/config/preferences` holds the administrative exposure, the `ThermalPanel`
and the link to storage (the Hugging Face token is the plugin's Settings tab).
`/config/preferences/admin` keeps the administrative preferences for TLS,
QUIC, process logs between nodes, network chat and local discovery. The split
reorganizes the same operations and keeps the existing authorization.

The exposure is persisted in `pom.json`: localhost is the installed default,
and the network uses a password separate from the `connection_key`; only the
Argon2id hash is persisted, and the previous password is required to change it.
Switching to localhost clears the password. An old token is migrated to
Argon2id on the first load, keeping its value as the password. The port is
validated before saving and a collision is reported without starting on another
port. The `ThermalPanel` reads and writes the policy at
`GET/POST /api/ui/thermal`.

## Settings / Preferences: no TLS switch

TLS between nodes is always on, so the preferences have no panel for it and
the Sidebar no TLS icon (`p2p-network.md`, section 5). The QUIC panel
(`QuicPanel`) is always shown on the administrative preferences route, and the
local discovery switch takes its authority from `NodeInfo.quic_authority`,
which is the same principal check. The interface on `http://localhost` stays
plain HTTP; from another machine the browser is sent to `https://`, and warns
about an unknown issuer until that machine trusts the node's local CA. The
Preferences screen has the "Node certificate" panel
(`components/HttpsCertificatePanel.tsx`, `GET /api/ui/tls/ca`): whether this
computer trusts the CA, its fingerprint, the `.crt` download, the manual steps
per system and for harnesses (`NODE_EXTRA_CA_CERTS`, `SSL_CERT_FILE`), and
"Install on this computer", offered only to a request from the node's own
machine, since the trust store is that machine's.

## Settings / Administrative preferences: QUIC transport

The "QUIC transport" panel (`QuicPanel`) sits next to TLS on the administrative
route. The switch is disabled outside the principal; the server also answers
403 if another node tries `POST /api/ui/network/quic`. The change does not
restart the model: new hops prefer HTTP/3 over QUIC, and a failure falls back to
the HTTP/HTTPS of the TLS policy. The telemetry card shows `http`, `https` or
`quic` according to the transport that really carried each hop, and marks the
fallback.

## Deployment process logs

`LogsConsole.tsx`, the Logs screen's Cluster console tab at `/logs/console`,
is the terminal console of the cluster's process and not the request audit
of `/logs`. Each line carries the machine name, level and origin time, in
arrival order, polled every second, and the deployment selector sends
`deploy_id` (History opens it filtered). It is one screen for both sources:
with the logs plugin active it reads the plugin's persisted history
(`/api/ui/cluster-logs`), without it the core's in-memory tail
(`/api/ui/cluster-console`); the panel says which. `/deployments/logs`, the
old plugin-only screen, redirects there keeping the query. The terminal is
the shared `ClusterConsole`, the same the Dashboard's dock draws. While
`NodeInfo.cluster_logs_enabled` is false the console and the dock show
"Collection off" instead of "Live", since no new line arrives.

`Preferences.tsx` shows the "Process logs between nodes" panel to every
admin, with or without the logs plugin (a secondary admin's change is passed
on to the principal): collection feeds the core's cluster console, and the
plugin, when active, also keeps the history. State and authority come from `GET /api/ui/node`; the change
uses `POST /api/ui/network/logs` and needs no restart. The counter of entries
dropped by the bounded queue shows above the terminal, so the screen does not
present an incomplete view as if it were the full stream.

On the Dashboard, any admin can open `DeploymentLogDock` (the cluster
console) at the bottom, with no plugin. The
collapsed bar takes a single line; open, it grows upward to half of the panel,
queries `GET /api/ui/cluster-console` (the core's in-memory tail) in real time and follows the end while the
reader stays at the bottom. The deployment's active version is available in an
inspector on the right, read-only, using `DeploymentInspector` and the same
fields as the original configuration. Node can also read the versions through
`GET /api/ui/deployments`, but still without the administrative actions.

### Logs

The Logs entry is the POM's, for every admin and worker, with or without the
logs plugin (`lib/logsHub.ts`, `components/LogsTabs.tsx`). Its tabs:
Request logs (`/logs`, only when a plugin serves that route), Cluster console
(`/logs/console`, admins: the network's process lines, the core's live tail,
`routes/LogsConsole.tsx`), one tab per log source (`/logs/source/<code>`,
`routes/LogSource.tsx`: llama.cpp, Discovery - the machine's pkarr, relay
and directory events, `p2p-network.md` "Seeing discovery at work" - and every
plugin service that publishes a log, `plugins-ui.md`). A worker sees its own machine's sources; an
admin sees every machine's and picks the machine in the tab (`?node=`), read
through `GET /api/ui/logs/read`. An inference engine's tab shows its facts
above the log (model, context, requests in flight, runtime). Without a plugin serving `/logs`, the entry
lands on the console (admin) or the llama.cpp tab (worker); Statistics is then
the Business Pack advertising entry. A plugin's `/logs` claim never takes the
hub's own routes: plugin routes match by prefix, so `App.tsx` and
`lib/access.ts` resolve `/logs/console` and `/logs/source/*` as native first
(`isLogsHubPath`), and `/logs` goes to the plugin only for the profiles it
serves (`pluginServesLogs`). Every log is drawn by the shared
`components/Terminal.tsx`, which plugins get as `components.Terminal`.

A machine whose load failed shows it on its card, from `RuntimeStatus.failure`
in its own status (no plugin, every machine for the admin): a rose line at
the foot of the Flow card (an alert icon on a compact card) and at the top of
the details card, with Details opening `EngineFailureDialog` - the engine,
attempts, the whole message, the engine's last log lines and a copy button
(`components/EngineFailure.tsx`). See `deployment.md`, "Why a load failed".

## Branding (Business Pack)

An operator with the Business Pack (the logs plugin, licensed with its
`request_logs` feature) can show a machine's panel under their own identity:
the logs plugin's Settings > Branding screen saves a product name, a tagline,
a square mark and a logo per theme on the node (`webui/branding.rs`,
`http-api.md`, `branding`). The node serves them at `GET /api/public/branding`
only while the license is active, so the gate is the node's, not the screen's:
without the license every page draws the product's own identity, and what was
saved stays on disk for when the license comes back.

The panel applies it before its first render (`main.tsx`, `lib/brand.ts`):
the browser's last copy at once, or the node's answer within 1.5 s, and a
changed branding remounts the app. Under a branding:

- `brand.name`, `brand.tagline`, the logos and the mark are the operator's
  (`applyBranding`), and so are the tab title and favicon. The slug is not:
  it names the browser's saved preferences.
- Every message names the branded product: `i18n/locales.ts` reads POM and
  PoM as `{brand}` in each template (plugins' catalogs included).
- The sign-in, password and first run screens, the Chat's opening screen, the
  missing-piece puzzle, the network backdrop and the POM menu draw the
  operator's art (`brandArt`, `brandMarkImage`); the Chat's opening line is
  the tagline instead of the P-O-M phrases.

The binary, the configuration file, the environment variables, the GGUF
metadata, the network's records and the desktop apps keep `brand.json`'s
identity: branding is a property of one machine's panel.

## Chat

### Talking to an ACP agent

When a plugin of this machine serves an ACP agent (`GET /api/ui/chat/agents`,
polled every 15 s), the Chat answers through that agent - the first one listed -
with no picker and no screen of its own: the same composer, attachments, `@`
plugins, dictation, Think toggle and conversation list. The `visitor` profile
and user sessions get no agent (the list is empty for them), so they keep the
model.

`lib/acp/agentChat.ts` keeps one ACP connection per agent, shared by every
conversation: it opens a stopped on-demand plugin
(`POST /api/ui/plugins/<code>/open`) and waits for `ready`, then speaks ACP with
the generic SDK (`@agentclientprotocol/sdk`, `lib/acp/connection.ts`) over a
WebSocket on the node's own origin through the plugin proxy (the session cookie
authenticates it; no token in the URL). A turn runs under the Chat's stream
controller (`StartChatStreamOptions.agentTurn` in `lib/chatStore.ts`), so Stop
sends `session/cancel` and the reply is persisted like a model's. The
conversation keeps the agent's session id (`ChatSession.agent`); a turn on a
connection that has not seen it loads it first (`session/load`, the replay
ignored) or starts a new one in the machine's workspace (`cwd` of the agent
entry).

What the turn sends (`agentPrompt`): the text, images as image blocks, files
already inlined as text, and - when the conversation opened plugins with `@` - a
first text block naming them. The agent reaches those plugins' tools through
its own MCP connection to the node's `/mcp` (the Goose plugin registers it as the
`pom` extension with the node's per-plugin MCP key): `pom.plugin_tools` and
`pom.call`, which need no MCP session (Goose speaks the sessionless revision). The Chat's model is set as the agent's model when the agent
offers it (`configOptions`, category `model`), and Think maps to a
`thought_level` option when the agent offers one.

What comes back is folded by the pure reducer (`lib/acp/session.ts`) and
written into the reply (`replyOf`): the agent's text as the answer, thoughts
and plans as reasoning, tool calls as tool runs. A permission request uses the
Chat's tool confirmation card (allowed at once with Auto-approve on; allow picks the first `allow*` option, refuse
the first `reject*`). The agent's earlier sessions (`session/list`) that this
browser does not hold appear in the conversation list as "<agent> session";
opening one loads its replayed history into a local conversation
(`messagesOf`).


`src/routes/Chat.tsx` talks to the cluster through `POST /v1/chat/completions`
with `stream: true`, like any harness - what shows up there is what a harness
would get. The history belongs to the browser (`chatStore`, `localStorage`, a
cap of 50 sessions, synced between tabs), not to the node. `ChatSessionProvider`
also keeps the stream and accumulates deltas in memory, publishing and
persisting the partial on a 50 ms window and flushing immediately at the end or
on interruption. So leaving the route does not interrupt generation: on coming
back, the conversation shows the text already received and the live state
without forcing a re-render per token. Only the stop button or sending a new
message aborts the previous request. The conversation keeps three things
besides the turns:

- While an answer has not started, `ChatWaitingLine` shows a line that
  changes every few seconds (`lib/chatWaiting.ts`, texts under `chat.wait.*`).
  The sets follow the wait: `wake` while `chat/capabilities` reports
  `asleep` - a machine of the pipeline unloaded its model for idleness or is
  loading it again - then `pieces`, `assemble` and `long` as the seconds pass.
- The single file field reads `GET /api/ui/chat/capabilities?model=<chosen>`,
  which aggregates the chosen model's head and coverage without reusing the topology the `visitor`
  profile cannot query. It accepts any file type, button and drag and drop.
  Images require `vision: supported`; `unsupported` keeps the model without
  vision and `unavailable` says the read was refused or could not finish,
  without inventing an empty model. Images are resized in the browser to fit the
  effective budget before becoming base64 in the request: the estimate keeps
  four bytes per token, reserves 10% for safety and tries JPEG quality and
  resolution up to 2048 px on the longer side, without going over 512 px for
  normal images. The aspect ratio is kept, and the bubble and the pending
  attachment show "Resized automatically" when the image was changed. Sent images
  stay whole in the bubble, with a caption and alternative text.
- A PDF becomes text in the browser before it is attached (`lib/pdfDocument.ts`):
  text pages are read as they are, and a page with almost no text goes through
  OCR, in Portuguese and English, only that page. The attachment is that text,
  so the context check measures the text and not the file. Limits: 100 MB, 1000
  pages and 100 scanned pages; above them, or for a protected or unreadable PDF,
  the file is refused whole with the reason. The composer shows the reading with
  a Cancel and does not send meanwhile, and an attachment with pages read from
  images carries an `OCR` mark because it can hold misread words. Other binary
  formats are not converted.
- The dictation button only renders when the browser exposes Web Speech or the
  macOS app offers its native bridge, and it dictates in the interface's locale.
  A failure shows the reason in a toast; silence does not.
- The `Think` button uses the `thinking` field of the same capabilities read
  and only shows up when the head's global `no_thinking` is off. The choice is
  sent as `thinking_enabled` on each Chat call and stays in the `ChatSession`
  persisted in `localStorage`, so it carries across messages of the same
  conversation until the user changes the toggle. The head still enforces the
  global off, even if an old session carries `true`.
- A model's thinking is shown closed: one line, "Thinking" with pulsing dots
  while no answer text arrived and "Thought" after, with the count of thinking
  tokens (one per stream delta that added to the reasoning,
  `ChatStreamState.reasoningTokens`, kept as `ChatMessage.reasoningTokens`).
  The text opens only on a click.
- **Generate image** (`ImageMenu` in `routes/Chat.tsx`, a menu like the RAG
  one) shows when `chat/capabilities` reports `image: supported`: the mode
  (`ChatSession.imageMode`: `auto`, the default, offers the LLM the
  `generate_image` tool of `lib/chatImageTool.ts` in its own request, and a
  call streamed in fragments is reassembled by `chatStore` and run on the same
  reply with the prompt the LLM wrote, kept as `ChatMessage.imagePrompt` and
  shown under the images; `always` sends every message straight to the
  workflow; `text` offers nothing), the workflow (`imageWorkflow`, default the
  first) and the image size (`IMAGE_SIZES`, `imageSize`; it wins over the
  tool's `aspect`). An image attached to the message is sent as the base of
  image to image (`image`) when the workflow lists `image` in its `inputs`, and
  refused otherwise. In `auto` the request also offers one `wf_<slug>` tool per
  published workflow with `params` (`workflowTools`; never named
  `generate_image`), and a call runs that workflow with its arguments
  (`workflowCallOf`; `use_attached_image` sends the attachment as its image
  parameter). The menu's Functions section opens `components/WorkflowForm.tsx`
  for one of them: a field per parameter prefilled with the defaults; running it
  adds a user turn naming the workflow and its values (`describeRun`) and a
  reply with the outputs. With a
  workflow chosen, a message goes to `POST /api/ui/chat/image`
  (`lib/chatImage.ts`) instead of `/v1/chat/completions`: the reply shows the
  progress, then `ChatImageGrid` (thumbnails read by hash from
  `/api/ui/chat/image/:hash` with the Chat key, a full-size dialog with
  Download, and "no longer on this node" on a 404; video and audio outputs
  get a player and Download). The message keeps only
  `images: [{hash, ext, kind?, width, height}]`, never the bytes, since
  `localStorage` cannot hold images. A network that serves only image models
  still opens the composer.
- While the network serves no model, the Chat draws no composer and no RAG
  menu: an empty conversation shows `components/MissingPiece.tsx`, three
  puzzle pieces in the brand colours locking together around an empty,
  pulsing slot, under the POM mark, with "One piece is missing". A profile
  that may open `/deploy` gets the next steps (download a model, deploy it,
  talk): the local catalog (`/api/ui/models`, asked only on that screen)
  decides whether downloading is done and deploying is the current step;
  any other profile is told to ask an administrator. "How POM works" opens
  the documentation, and "See earlier conversations" reopens the latest
  conversation with turns, drawn only when one exists. A conversation with
  turns keeps them and puts that line in place of the composer.
- An empty conversation opens like other chat tools: no title bar, only the
  POM mark (`components/ChatHero.tsx`, the site's mark for the active theme,
  rising from below after a short pause; the line and the nodes follow it),
  a line that opens "P O M" into PIECE OF MIND, PLACE OF MIND, POWER OF
  MACHINES and PLATFORM OF MIND in turn, the access gate's three linked nodes,
  and the composer centred under them, drawn larger there. The composer is
  one element with a framer-motion `layoutId`: the first message carries it to
  the bottom bar of the conversation. Its placeholder is one of the
  `chat.prompt.*` lines, in the tone of the waiting lines, chosen from the
  conversation id (`promptPlaceholderKey`) so it does not change while typing;
  the network Chat keeps "Write to the network". While no conversation has
  messages, the conversation list and its New chat are not drawn beside the
  Chat, nor in the infer menu while the route is `/chat`. On any other route the
  infer menu keeps New chat (with the empty list), since that menu has no other
  way back to the chat once every conversation was deleted.
- Text files are still refused before sending when the estimated size exceeds
  the model's effective context: first `context_length` from `/v1/models`, then
  the active node's `n_ctx`. Images use the same budget, but are reduced before
  validation; only an image that does not fit even at 512 px gets refused. The
  textual content and the multimodal parts stay in `requestContent`, so the
  history resends the same structured request. Each pending attachment can be
  removed without erasing the draft.
- The microphone button only shows up when `SpeechRecognition`,
  `webkitSpeechRecognition` or the app's `pomDictation` bridge exists; the bridge
  comes first (`lib/nativeDictation.ts`). The transcription uses the UI locale
  when possible and goes straight into the text field.

`ChatSessionProvider` shares the active session and the actions between the
Chat and the Sidebar. On `visitor`, the Sidebar uses `ChatSessionList` as the main
menu: the history list has internal scrolling limited to the available space,
highlights the active conversation and keeps `New conversation` fixed above it.
Switching or deleting a session does not abort a generation in progress;
deleting the session only keeps the stream from recreating it when it ends.

That menu is seen from **every** route, so picking a conversation or starting a
new one **navigates to `/chat`** besides switching the active session. Without
that, a click made from settings or documentation changed the shared state and
left the screen where it was - the menu looked like it had stopped responding.
Whoever is already in the chat is not sent again, so equal entries do not pile
up in the browser history.

- **Each answer shows one telemetry line** (`components/TelemetryLine.tsx`):
  generation speed and tokens, TTFT, end-to-end total, prompt tokens and their
  processing speed, and the pipeline. That is the whole open-source telemetry.
  When an active plugin claims the `chat.telemetry` slot
  (`docs/subsystems/plugins-ui.md`), its component is mounted at the end of the
  line with the trace, timings, origin and the captured environment, and
  provides the detailed view (in the enterprise plugin: a side panel that opens
  a full dialog, with the animated pipeline, request waterfall, per-phase
  breakdown, findings and JSON/AI export). The network RTT and runtime queries
  for that environment run only while a plugin claims the slot.
  At the end of the stream, `Bubble` temporarily uses the trace, timings and
  origin from `telemetryCapture` when the final capture arrives before the
  message's immutable update. `telemetrySnapshots` keeps the full capture per
  `messageId`, so earlier messages keep their own line and slot props.
  Once the history gets `message.trace` and `message.timings`, they stay the
  preferred source; that transition keeps the footer visible without reloading
  the page.
- **Switching models midway becomes an event in the flow** (`role: "event"`,
  which `turnsOnly` filters before the conversation travels in the request).
  The selector sits below the text field. `lib/chatModels.ts` removes from that
  selector the ids with the `@d-<deploy_id>` deployment selector; the backend
  catalog and the deployment management screens still see the full ids.
- **The title is edited by clicking it** and is saved (`titled` keeps the first
  message from overwriting the chosen name).

`chatStream` appends structured `reasoning_content` directly and keeps the
`<think>` splitter as a legacy fallback without leaking delimiters between
chunks; `finishChatStream` records the summary of TTFT,
prompt preprocessing speed, output generation speed and end-to-end total, plus
the per-hop trace. The Chat shows the basic numbers in the telemetry line; the
remaining fields (`server_ttft_ms`, `engine_ttft_ms`, `client_ttft_ms`, network
time) travel in the trace to the `chat.telemetry` slot. During the SSE, the browser measures first chunk,
first token, duration, end of the last token, chunks and bytes with
`performance.now()`; the `Date.now()` attached on receipt only serves to
correlate with the peers' wall timestamps. No clocks of different machines are
subtracted. If `/v1/chat/completions` sends an SSE frame with the OpenAI error
envelope, `streamErrorMessage` keeps the real message even when there is
already text in the answer; it shows up in a block that wraps lines, allows
selection and offers a copy button. The generic empty answer message only shows
up when the stream ends with no tokens and no error. Each phase also shows the
hidden-state bytes sent and received in the crossing and the `dtype` actually
used. In decode, the backend line separates the readiness observed by the
scheduler, the wall time of `ggml_backend_tensor_get` and the capture's
post-processing. Telemetry tells apart the peer's and the client's f32/f16
conversions, the f8 conversion and the residual frame serialization; the
conversion times are subsets of the overall encode/decode. The old capture
total stays identified as compatible; `tensor_get` may include the D2H copy and
the CUDA backend's internal sync. The QUIC transport table also shows the wait
in `send_data` and `finish`, separate from the wait for headers and the RTT.
When the stream ends, the Chat asks for a snapshot of `/api/ui/chat/telemetry`
for the trace's adjacent pairs and `/api/ui/peer/:node_id/runtime` for each
machine of the trace. The panel shows the total observed RTT of the calls, the
RTT of each edge with the origin -> target label, capacity and requested
configuration, effective placement by GPU/CPU/mixed buffers and each peer's own
`POM_PROFILE_SYNC`. The placement is not derived from `n_gpu_layers`, and the
sync state is not deduced from a zero time. If the collection fails, the screen
says unavailable or not measured instead of filling in zero. In a one-machine
pipeline, it explains that there are no edges between peers.

### Widgets in answers (OpenUI)

An answer can carry widgets - cards, tables, charts, metrics, steps, tabs,
forms and follow-up buttons - drawn by OpenUI
(`https://github.com/thesysdev/openui`, MIT) with its chat component library.
Nothing on the node changes: the widgets are text the model writes and the
browser draws.

- **The prompt.** With a conversation's **Widgets** switch on (the default,
  `ChatSession.widgetsEnabled`, absent means on), each `/v1/chat/completions`
  turn starts with one `system` message that teaches the OpenUI Lang
  (`lib/chatWidgetsPrompt.generated.ts`, ~23k characters). The model answers in
  Markdown and adds at most one fenced ` ```openui-lang ` block where a layout
  reads better than prose; it is told never to invent data for one. The node
  takes the `system` part as the shared prefix of the prefix cache, so after
  the first conversation the prompt costs little prefill. An ACP agent's turn
  gets no prompt and the switch is not drawn for one.
- **The library.** `lib/chatWidgetsLibrary.ts` is OpenUI's `openuiChatLibrary`
  less images (an image would be a request to an address the model wrote) and
  the rarer components, to keep the prompt small. The prompt is generated
  from it and committed; `chatWidgetsLibrary.test.ts` fails when they differ
  (`UPDATE_WIDGET_PROMPT=1 npm test -- chatWidgetsLibrary` rewrites it) and
  parses every example of the prompt against the library.
- **Drawing.** `components/Markdown.tsx` hands a ` ```openui-lang ` fence to
  `components/ChatWidget.tsx` only inside the Chat (`ChatWidgetContext`,
  provided by `Bubble`); anywhere else it stays a code block. The widget is
  drawn inline, in the answer's flow, while it streams (OpenUI re-parses the
  growing block; forms wait for the end). OpenUI's tokens point at the panel's
  CSS variables, written to the widget's own wrapper (`.pom-openui`), so the
  theme follows the panel and nothing outside the widget changes. A widget
  that cannot be drawn shows its source. Smaller models sometimes write the
  program without its fence: inside the Chat, `chatWidgets.ts`
  `fenceBareWidgets` puts a run of `name = ...` lines holding a
  `root = Component(` line into a fence before rendering, and never touches
  text already inside a fence.
- **What a widget can do.** `@ToAssistant` becomes the Chat's next turn: the
  person sees the button's message, the model also gets the form's values
  (`lib/chatWidgets.ts` `widgetTurn`). `@OpenUrl` opens only an http(s)
  address in a new tab with `noopener`. No tool provider is given, so
  `Query`/`Mutation` reach nothing. Form values are not saved with the
  conversation.
- **Loading.** OpenUI is two lazy chunks (`ChatWidget`, `chatWidgetsLibrary`,
  about 620 KB gzip with its CSS), fetched the first time an answer carries a
  widget; sending a turn loads only the prompt's small chunk.
  `vite.config.ts` keeps OpenUI's nested copies of lucide-react and the
  markdown packages out of the shared vendor chunks.
- **Install telemetry.** `@openuidev/lang-core`'s `postinstall` reports each
  `npm install` to its authors unless `OPENUI_TELEMETRY_DISABLED=1` (or
  `DO_NOT_TRACK=1`) is set; the Dockerfile, the workflows and the release
  scripts set it. Its runtime telemetry is opt-in and never runs in a browser.

## Documentation: two audiences on the same route

`apps/frontend/src/routes/Documentation.tsx`, with the tabs in `?tab=`.

- **Guides** - the half written for humans: markdown files under
  `docs/guides/` (how it works, one guide per screen with screenshots and
  videos, the deployment settings) and `docs/human/` (the logic of a source
  folder, beside its `AGENTS.md`), one file per language. The build parses them
  into block data that `GuideView` renders: animated SVG diagrams, timelines,
  headline numbers, checklists, expandable questions, screenshots and embedded
  videos. The animations are CSS (`guide-*` in `index.css`), so
  `prefers-reduced-motion` freezes them and each drawing still reads static. It is the default tab: a human must not land on
  `AGENTS.md - crates/routing-base/`. No number shows up there unless it is in
  the reference - when they diverge, the reference wins. The format and the list
  of guides are in `apps/frontend/src/guides/AGENTS.md`. Both tabs carry a
  search box, and a reference page with a `HUMAN.md` links to it.
- **Reference** - the repository's living markdown, written for agents,
  embedded in the bundle by `apps/frontend/scripts/build-docs.mjs` (there is no
  route on the node; the screen reads `manifest.json` + `import.meta.glob`).

Four decisions that are not cosmetic:

- **The screen is full width** (`App.tsx` lists `/documentation` next to `/` in
  `isFullBleed`) and scrolls inside: the navigation column and the reading
  column are flex children with `min-h-0`, each with its own scroll. Without
  that `min-h-0` the child grows with the content and overflow never kicks in -
  that is how the search ran off the screen without a scroll bar.
- **File names do not show up in the navigation.** The manifest carries `label`
  (a short human name) and `kind`: a folder's `AGENTS.md` is **the overview of
  that section**, so the section header is what opens it (clicking "docs/"
  shows `docs/AGENTS.md`) and it is never listed as a leaf. The reader also
  drops the document's own `# `, which would only repeat the header's title in
  other words.
- **Collapsing works.** The chevron toggles, the label opens the overview, and
  the section containing the open document is no longer forced to reopen - that
  was the defect: a category that always stayed expanded.
- **On a phone it is two screens with a single address.** Below `sm:` the
  navigation column takes the full width and the reader is hidden
  (`mobileReaderOpen`); picking a guide or document opens the reader full screen
  with a Back button fixed at the top (it only exists mounted while that view is
  open). Back only touches that local state - `?doc=`/`?guide=` stay intact, so
  reloading the page does not lose the place. A deep link that already arrives
  with `?doc=`/`?guide=` in the URL counts as the same selection and opens
  straight in the reader. From `sm:` on the two columns live together again,
  regardless of that state.

## The UI with the cluster on TLS

With the policy on, opening `http://<peer>:8080/` returns **301 to `https://`**
on the same port, and the panel works normally from there. The certificate the
browser gets is a self-signed ECDSA one, different from the Ed25519 one the
peers get - a browser does not verify Ed25519. See `p2p-network.md`, "Two
certificates on the same port".

**The browser warns about an unknown issuer** until the computer trusts the
node's local CA (Preferences, "Node certificate", or the desktop app's prompt at
start). The certificate keeps its key across restarts, so an accepted warning
does not come back after a restart. See `p2p-network.md`, "Two certificates on
the same port".

## The Flow card says how much of the model fit on the GPU

A layer on the CPU is orders of magnitude slower than on the GPU, and that is
the first reason for a sluggish inference. The Flow card shows the split
(`LayerPlacementMeter`, in `ModelNetworkCanvas.tsx`) in the same shape as the
VRAM and RAM gauges, right below the layer range: an amber bar and
"12 GPU · 10 CPU" when layers are left on the CPU, a neutral bar and "22 on GPU"
when none are. Double-clicking still opens the full detail; this is a summary,
not a replacement.

The number does **not** come from `NodeConfig.n_gpu_layers`. That is the
*request*, and the request is almost always the sentinel 99 ("offload
everything"); llama.cpp's `fit` decides, lowering the number until it fits in
VRAM. Deriving the split from the request answers "all on the GPU" exactly when
some are not - the only case the operator needs to see. What counts is
`RuntimeStatus.reported_gpu_layers`, which the node reads from the inference
server's own `/health` `n_gpu_layers_effective`, in the same 3s poll that
already gives it `reported_total_layers`. No new call: `/api/ui/cluster` already
fetches each peer's `/api/ui/node`.

That fetch has two error outcomes, and the screen separates them. `unreachable`
is the peer that answered at the announced address and whose read broke - a
dead end, a pink dot, and the message states the error. `rediscovering` is the
peer whose addresses all stopped answering and whose current address the node
already asked the network for: a pulsing amber dot and "Rediscovering this
node", because temporary IPv6 addresses rotate on their own and the state
resolves on the next gossip round. Saying "nothing below can be read" in that
case sent the operator after a defect that fixes itself - but the promise has a
90 s deadline, after which the card goes back to `unreachable`, because a peer
that announces and does not answer exists. In both cases the peer's layers
still count for coverage - its inference server may be perfect and only the
control address died - so the card says so, and the "Coverage" card at the top
loses the "complete" green and shows `dashboard.coverageUnconfirmed` while the
active model's `model_inventory[].unreadable_nodes` is not empty.

Without an engine report the line does not show up. `layerPlacement`
(`src/lib/layerPlacement.ts`) returns `null`, and the screen stays silent
instead of guessing - saying "all on the GPU" without knowing would be worse
than silence. Negative means "all" in llama.cpp's convention, and read as zero
it would say the whole machine runs on the CPU.

## The Flow canvas: arrangement by layers

`ModelNetworkCanvas` draws the network, and `lib/networkLayout.ts` decides where
each card goes. The rule is **one column per pipeline stage, in pipeline order**
(`autoLayout`). A card's column is the longest chain of ranges that end before
it starts, so ranges that start at the same layer share a column even when they
end at different layers: with 0-15, 16-30, 31-40 and 16-40, the column after
0-15 holds 16-30 and 16-40, and 31-40 comes after it. Inside a column, the
replicas of the first range (lowest end layer) are centered on the axis - the
route that goes straight on - and the alternative ranges stack below it. That
is what makes a fork look like a fork and an edge become a short line.

The precedence is: dragged position > computed arrangement > grid
(`fallbackPosition`, only left for a card the arrangement does not know).
**A new deployment is already born arranged**, without anyone clicking
anything.

Two buttons, and the difference between them matters:

- **Arrange** (`LayoutGrid`) - applies the arrangement by layers **keeping what
  the operator dragged**. A hand-made arrangement is a decision, and a button
  that erased decisions would be the button nobody presses.
- **Reset** (`RotateCcw`) - discards everything, including the drags.

The stack uses each expanded card's **measured** height (a `ResizeObserver`
on the card; `offsetHeight` ignores the zoom transform) and adds the height of
the plugin service badges hanging under a card (`SERVICE_TETHER_HEIGHT`), so
Arrange/Reset never put a card on top of the one above or of its badges. The
badges are icon-only in the Flow and open to name and kind on hover or focus.
The engine badge follows what serves the machine's model (`servicesInUse`):
llama.cpp gets its own badge, and an installed inference plugin that is not the
engine in use (Strata on a llama.cpp deployment) is not drawn.

The Deploy Studio's map uses `deployLayout` instead: a multi-stage plan keeps
the columns, a single stage (a whole model or replicas of one range) is laid
side by side, and machines on the map without a range yet sit side by side in
a row under the plan instead of stacking in the column of a range they hold.

`autoLayout` is stable with respect to input order (tie-break by
`start_layer`, `end_layer`, `id`): the peer list reorders on every cluster
poll, and an arrangement that depended on it would shake on screen.

**Fixed defect:** `deploymentLayoutKey` used to include each peer's
`changed_at`. It changes on every node restart, which changed the key, which
made `readPositions` return empty - the operator's arrangement was not
rearranged, it was **lost**, and the screen fell back to the grid every time a
machine restarted. Today the fingerprint is only model + set of ranges.

## Slicing, deploying and transferring on screen

- **Tensor parallel shards** (`SliceModels`, `/models/slice`): the Shards
  screen and pipeline slicing were removed once every pipeline deploy serves
  ranges straight from the whole model; slices already on disk keep serving
  and show as a legacy deployment. The screen is out of the menu and is
  reachable through its route only, drawn only with `NodeInfo.pom_dev_mode`;
  WholeModels no longer offers a Slice button. Without development mode the
  screen says tensor parallel needs development mode and plans nothing. It
  picks a whole model and 2..64 ranks,
  previews one full range per rank (`1of2`, `2of2`), posts
  `POST /api/ui/slice/plan` with `mode: "tensor_parallel"` and `tp_size` (260
  ms debounce) and starts with `POST /api/ui/slice`. The activity panel keeps
  finished and failed jobs with phase, bytes and partial outputs. An
  incomplete multipart source shows its reason and the start stays disabled. The preview and the job start repeat the GGUF
  preflight for the head the loader requires. In `deepseek4`, an intermediate
  range copies the real head weights the loader requires, and the preview shows
  the additional payload repeated in each one; if the tensor table does not
  allow the copy, the refusal lists the concrete reason. The final range is only
  offered when the table contains the full head.
- **Deploy** (`DeployModel`): opens the Deploy Studio on a wide screen. The
  mode bar offers **Pipeline** (a whole model, served in ranges from each
  machine's own copy through virtual slices) and **Image model** only: slice
  sets, Whole model and Tensor are not modes any more, and the Simple/Complete
  strategies and "Back to the node's plan" are gone. Beside it: the engine, the
  technical model, the operational name and Deploy. **The plan is surveyed once
  per model** (`POST /api/ui/deploy/plan` with `whole_ranges: []`, which asks for
  the machines, the valid cuts in `layer_options`, the default settings and the
  capabilities without naming a range); map edits never query the node, so the
  map does not redraw or re-validate while the operator works. The map draws
  the rows on screen (`canvasPlan` builds its steps from them). **Deploy
  validates the map once** (`checkAndDeploy`): it posts the plan with the rows,
  and a `blocked` plan, a step `problem`, a machine without the model (a
  `slice` copy) or an unsupported engine open a window listing every reason,
  with nothing deployed; a plan that leaves layers without a machine asks
  before going ahead, then the machines already in service are named
  (`inServiceAsked`), then `POST /api/ui/deploy`, which re-surveys the cluster
  itself. There is no capacity projection on the cards: the analytic preview
  did not count that the model a machine serves now is released by the deploy.
  The map opens on the remembered deployment, or on the machines that hold the
  model with the layers split over them; the hops between stages show the RTT
  measured between the machines (`useNetworkRtt`), and a machine serving layer 0
  carries the Head badge. Every other peer shows up in the bottom strip and can
  be dragged onto the map, joining without a range. Split the layers works on
  the marked machines (a box per machine, or Shift+click on a card). In the
  Globals tab, the inspector also lets you pick `cache_type_k` and
  `cache_type_v` for the installation; each change of the combos is applied
  through `POST /api/ui/cache-types`, with no save button, subtitle or `global`
  badge. The **Machines** tab lists every machine on the map in pipeline order
  (`MachinesTab`), without GPU/RAM/disk/RTT, with what the operator edits: each
  range on a `LayerRangeSlider` (two thumbs that stop only at the valid cuts,
  `rangeBounds`), **Whole model**, **+ Range** (the first stretch no machine
  serves) so one machine can serve several ranges, a per-range remove,
  **Split the layers over N machines** (`evenSplit`) and the per-machine GPU
  layers and KV-on-GPU (llama.cpp only). When every row's machine holds the
  whole model and a row is partial, the plan and the deploy send the rows as
  `whole_ranges`. The coverage bar in the footer shows missing and overlapping
  layers. The inspector is its own component
  (`components/DeploymentInspector.tsx`), and it is **the same** one History
  uses read-only: a single property list, not two copies that diverge on the
  first new field. It has three categories, and the boundary between them is
  whose parameter it is - *Default settings* (what llama.cpp already has:
  context, sessions, max tokens, batch, prefill chunk, sampling, the
  installation's K/V cache, MoE experts in RAM and the GPU expert cache,
  disabling thinking/embeddings and the speculation choice), *POM settings*
  (fit to memory, chunks in flight, the automatic prefill chunk, merging
  neighboring slices and hidden-state precision; its *Beta* group for settings
  still being measured is commented out while it has none) and *POM settings
  (DEV)* (per-peer idle unloading). Default settings and
  POM settings each carry a help button by their title that opens their guide
  from Documentation in a dialog (`components/GuideDialog.tsx`, guides
  `default-settings` and `pom-settings`, written in `docs/guides/settings/` and
  named in `guides/deploySettings.ts`). The DEV section only
  shows up when `NodeInfo.pom_dev_mode` is on; without the flag the UI removes
  its controls from the DOM. The `[i]` comes **before** the name, not after:
  with names of different widths, icons to the right of the text came out
  jagged, and before the name they form a straight column from top to bottom
  of the panel. The engine combo does not offer "Automatic" and assumes
  `llama.cpp` on mount - a presentation choice; the backend still accepts
  `auto` only when the request states it explicitly. Without a value, the
  default is `llama.cpp` (`dense`). Each parameter of the
  right panel has an `[i]` that opens on hover/focus/touch with what it means
  and how it affects inference; when the node reports a doubtful or limited
  capability, the same spot in the column shows the amber triangle with the
  reason. The hidden-state precision
  (f32/f16/f8/i4g64/i4g128) only shows up when the state crosses a peer boundary
  - two distinct ranges on the map; for a whole model on one range the state is
  never serialized and the selector would be inert. f16 is still the default;
  f32 is a lossless option with four
  bytes per value, while f8 and i4 are lossy. In the globals, the
  execution section has one **Speculation** choice - None, MTP or lookup -
  because the gateway never runs both in the same round (with both stored, MTP
  wins); MTP's numbers and where it runs only show with MTP chosen. A new
  deployment starts with MTP on (`RuntimeParams` default, used only when the
  plan supports it) and the minimum probability at `0.75`, a field the operator
  can still edit. The vision projector and the MTP draft show one summary line;
  the path on every machine opens in a "More info" window; while the survey
  names no head, the projector list comes from the catalog. There is no
  inference engine selector: llama.cpp runs every model. Tensor Parallelism of a
  model whose GGUF reports more than one expert is not supported; the reason
  stays visible and Deploy names it in its window. The conditional options get `DeployPlan.capabilities`
  from the backend: `no_thinking` uses `tokenizer.chat_template` and the GGUF
  vocabulary, MTP uses the selected file's `nextn` metadata/tensors, and lookup
  uses the runtime capabilities of every target. Proven absence in the model hides the option;
  `unknown` keeps it visible and actionable, with source, reason and risk. The
  `no_embeddings` switch stays visible: on, provably unsafe peers refuse the
  deployment by name and atomically. The map uses the same primitives as the
  Dashboard canvas: dots in the background, draggable cards, zoom, Fit,
  Organize and Reset. Only a card the operator dragged keeps a stored position,
  per topology (machines and ranges); every other card follows the
  arrangement, recomputed when a machine or a range changes, so a machine that
  gets a range moves into the pipeline without Reset; Organize drops the
  dragged positions too. The inspector is 19rem wide and can be collapsed from
  its left edge. Peers already on the map no longer show up in the bottom bar.
  Under an inference service the whole model stays on one machine (unless it
  declares the prefill/decode role) and a second one is refused with a warning.
  GPU, RAM and load are updated by the cluster view every 5 seconds; the
  Dashboard map shows the last effective RTT and transport observed in the
  inference run for each edge and, at the Gateway, every complete route of the
  model. A missing GPU shows as `no GPU`, without an indeterminate bar.
  Coverage is reduced to the footer next to the peer bar. The last
  deployment of each model stays in `localStorage` (`deployMemory`) and comes
  back filled in after the first plan, pruned against what still exists. The catalog's initial answer may only contain name,
  path, size and manifest data, while the node reads the GGUF headers in the
  background. The screen shows the inventory right away. The catalog only reads
  the KV header and `stat` of the parts in the fast scan: it does not walk the
  tensor table, does not hash whole models and does not map the weights. The
  enrichment task can validate a source's `pom_id` to inherit a projector,
  after the inventory was already published. The run button and endpoint only
  check the metadata needed for the current selection: for a pending whole
  model, the planner sends its already listed path to
  `POST /api/ui/model-metadata`, which enriches that item without waiting for
  the neighbors. Another model still being enriched, a silent peer or an old
  peer without `metadata_complete` does not block. When the selection itself
  cannot be resolved yet, the plan returns a single `blocked` naming the
  pending range or model. Enrichment logs its start and completion; a terminal
  error stays in the model's `metadata_error` and does not stop the others,
  while `metadata_complete` becomes `true` when the pass ends. The published
  answer is reused by the requests. The first call installs a placeholder and
  shares the single scan in flight, so F5 and repeated combo changes do not
  stack scans or enrichments. If the refresh changes the inventory, the backend
  reconciles the result by `path + size + mtime` and keeps the models already
  read; only a new or changed file goes back to the header. A new attempt only
  happens on a TTL refresh or invalidation, and dropped tasks are logged.
  **Deploy is grey only while the map is empty**, and `whyNot` says so next to
  it; every other refusal comes from the one validation Deploy runs. The
  planner accepts several ranges on the same machine, but keeps `blocked` for
  global gaps, overlap and other real problems. The map shows consecutive hops only forward, adds a virtual Gateway
  at the end with the return leg when the tail is not the gateway yet and shows
  every candidate route, highlighting in the total the one with the lowest RTT.
  Internal scrolling on a narrow viewport neither cuts cards nor creates page
  overflow.
- **Deployments** (`Deployments`): one row per `deploy_id`, "live" separate
  from "default", sorted by creation. Each row expands and lists that
  `deploy_id`'s versions (the history of `RuntimeParams` already run under the
  same id), with the active version marked. "Redeploy this version" sends
  `{ version }`; "Redeploy with new parameters" opens the form seeded from the
  active version's `RuntimeParams` and sends `{ params }` - the backend reuses
  the version with equal parameters or appends a new one to the same id.
  Redeploying the same shape from the Deploy Studio (same proven model, same
  machines and ranges) also lands on the same `deploy_id`; changing machine or
  range mints a new id. See `deployment.md` §7.1.
- **Transfers** (`Transfers`, off the menu, and `Notifications`): the model downloads
  moved to the Hugging Face plugin's Downloads tab; what stays is pending offers
  from an older admin (accept/refuse straight from the bell), active transfers (bytes, speed,
  ETA, cancel) and finished ones. Nothing offers sending any more: the send panel, the
  slices screen's "Send to..." and the full models screen's Send were removed with deploy
  copies. `POM_DEV_AUTO_ACCEPT_TRANSFERS=1` still accepts every offer without a click (dev
  only). Offers, active and finished transfers in `Transfers`
  are each a full-width table (it used to be a list of cards), with the
  accept/refuse/cancel action in the last column.

### Network information and joining materials

`/config/network` fetches `GET /api/ui/network/info` and shows the same card to
every profile. Node and infer see name, description, rules, organization,
channels, listing, country, city and location read-only. The authorized
administrator edits those fields and saves through
`POST /api/ui/network/settings`; the backend writes the local configuration,
propagates the signed mutation to the peers and republishes the public geo
label.

Below the metrics, the "NAT traversal" panel (`TraversalPanel`) shows the
`traversal` field of `GET /api/ui/cluster`: the NAT report state, the published
direct addresses and relay URLs (split by `isRelay`), the relays connected and
the hole punch count. It exists because two nodes behind NAT that do not see
each other fail at one of a few steps, and before it finding out which one
required `RUST_LOG=debug` on the right machine. An old binary's node does not
send `traversal` and the panel simply does not show up.

My Machine's "Back up this machine" card and the first run wizard's "Restore from a backup" are `components/MachineBackup.tsx` (routes in `http-api.md`, content and guards in `security-model.md`).

The network's card is exported from the Networks screen (Share on the own
row) and the connection key is on `/config/keys/connection`, an admin's.
`SetupWizard.tsx` is still only the visual prototype and takes no part in
these calls.

The panel also exposes `Forget network`, with a destructive confirmation. That
action calls `POST /api/ui/network/leave`, which ends this node's remote
membership without a restart (the own network keeps serving; with several
memberships the route needs a `network_id`, which the screen does not send
until the memberships interface lands). It is deliberately different from `Leave network`, in the
`This machine` panel, which calls `POST /api/ui/leave` and only takes the
machine out of the cluster without erasing its local configuration. That action
is also available to a node profile without administrative authority and does
not depend on a loaded model or a Ready state: the handler stops the runtime,
clears the deployment journal and unannounces the machine before answering.

## First run wizard and guide

A machine that starts with no configuration creates its local network, and
its operator is walked through the first things to do: a wizard on a screen
of its own, then hints on the panel. Both are one list of steps kept by the
node (`GUIDE_STEPS` in `webui/guide.rs`), and only the `admin` profile sees
them.

### The wizard

`components/FirstRunWizard.tsx` replaces the whole shell, past the access
gate, while the current step is one of its two (`useFirstRunWizard` in
`App.tsx`). It asks nothing about the kind of network: the network is the
machine's own, and joining another one comes later, from the Networks screen.

1. **Name** (`names`) - one field, given to the machine and to its network:
   at this point the network is the machine's own, so two names said the
   same thing twice. It is pre-filled with the name the machine goes by (the
   system hostname until it is given one) under a warning that the name is
   advertised to everyone if the network is made public, and saved with
   `POST /api/ui/network/node-name` and then `POST /api/ui/network/settings`
   (`public_name`, the rest of the settings untouched). The step is reported
   only after both saves; either name can be changed later in My Network.
2. **Welcome** (`bootstrap`) - no field: a "Welcome to POM" animation (the
   mark grows in, the greeting settles, a bar fills, `.pom-welcome*` in
   `index.css`) for `WELCOME_MS` (3.6 s), after which the step is reported by
   itself and the panel opens. A failed report keeps the screen with the error
   and a Start button.

The field has a "Random" button that fills in a random name of two words and a
number (`lib/randomName.ts`). The name may not be empty and a failed save keeps
the operator on the screen with the error. A reload resumes at the first step
not done. The wizard draws on the `.pom-login*` / `.pom-setup*` shell of the
access gate, with the language switch in the corner.

### The hints

After the wizard the panel opens and the interface points at the next things
to do, one hint at a time (`components/FirstRunGuide.tsx`):

1. **Download a small model** - Find HF models. The guide fills the search
   with `Qwen/Qwen2.5-0.5B-Instruct-GGUF` (`GUIDE_MODEL_REPO` in
   `lib/guide.ts`) once, on arrival, and the balloon follows the clicks: the
   result row, a file in the details window (Q4_K_M when listed), then the
   confirmation. While the download runs the balloon moves to the corner and
   says to wait. Done when a download of that repository finishes or the
   local catalog holds a file of that model.
2. **Deploy the model** - Deploy to network: "Whole model", then this machine
   in the peer strip, then the Deploy button once it is enabled (and a "loading"
   text while the job runs). Done when the
   cluster reports an active model.
3. **Send a first prompt** - Chat, the message field. Done when an answer
   finishes streaming.
4. **Join another network** - the Networks screen, pointing at the first Join
   button. Joining ends the guide; so does "Finish", because staying on the
   machine's own network is a valid choice.

The first three have no save to report them, so the guide watches the node for
their outcome while each is the current step (`DownloadWatcher`,
`DeployWatcher`, `ChatWatcher`). A machine that already has the model, a
deployment or an answer passes the step at once. The download needs the
Hugging Face plugin: with it the step leads to its Search Models screen (which
reads `?q=` and carries the same `data-guide` marks the native screen had);
without it the step points at Plugins, where the plugin is installed.

Each hint is a balloon that floats beside its target, with a ring around the
target. While the operator is on another screen it points at the menu entry
that leads to the step (the link, or the section that hides it); on the
step's own screen it points at the control. A step lists its targets from the
last click to the first, and the first one on screen wins, each with its own
text. The target is found by attribute -
`data-guide-nav` and `data-guide-section` in the Sidebar, `data-guide` (and
`data-guide-repo` on a search result) on the controls - and looked up again
five times a second, since scrolling, menus and windows move it. With nothing to point at (a narrow screen with the menu closed, an
empty list) the same text sits in the bottom right corner. Every balloon
offers "Skip this step" and "Hide these hints", and motion stops under
`prefers-reduced-motion`.

The progress lives in the node, not in the browser: `first_run_guide` in
`pom.json` lists the steps done, and is absent when there is no guide. Only
the startup that created the configuration from nothing sets it; a machine
that left a network and got a fresh local one is not new, and
`Config::prepare_for_setup` (joining or leaving a network) drops it. When the
last step is done or the operator hides the guide the field is removed and
the guide never comes back, and neither does the wizard. A step is reported
through `useGuideActions().complete(...)` (`lib/guide.ts`,
`GET|POST /api/ui/guide`).

## A machine has a single name

`node_name` in `pom.json` is how the operator names the machine, and it is the
name the node announces to peers (`Network::hostname()`). The operator sets it
on the My machine screen ("Machine name", `POST /api/ui/network/node-name`),
with no restart: the next announce carries it. The first run wizard asks for
it through the same route. Without a `node_name` the machine goes by the system hostname. Every
screen reads that
name; the "Send to..." selector of the removed Shards screen used to read `sysmon`, the
operating system's raw hostname, and was the only place in the app that called
the machine by another name. On a machine with two nodes it was worse: both
reported the same OS hostname, the list saw a collision and broke the tie with
the `node_id` prefix. `/api/ui/models` and `/api/ui/cluster/models` answer the
announced name, and a peer that did not answer the survey still carries the
name it announced - without it the screen fell back to the `node_id`, a hex
prefix. The presentation lives in `lib/peerName.ts`.

Note on `AddNodeDialog`: it reseeds the choices **on the transition to open**,
not on every new prop: the Dashboard rebuilds `peers`/`slices` on every cluster
poll, and an effect depending on those arrays discarded the operator's choice
in the middle of editing (the combo "jumped back" to another machine on its
own). A second effect only replaces a choice that disappeared from the list;
the slice is identified by its range (`keyOf`), not by index. Tests in
`AddNodeDialog.test.tsx`.

## Defects noted

- DEFECT NOTED: `LeaveNode` reuses the trigger's label on the confirm button -
  the window shows two buttons with the same text ("Leave network"). Cosmetic,
  but a user can confuse the trigger with the confirmation. The component is no
  longer rendered by the machine card; the note stands for any future caller.
- DEFECT NOTED: in a narrow window (~420 px) the content column overflows
  horizontally and the panels come out cut on the right - `node_id`, help text
  and buttons fall outside the viewport. It is not a single screen: it
  reproduces the same on `/config/network` and on `/config/preferences`, so it is
  the frame's, not the panel's. Checked in a headless capture at 420x900 on
  both screens.
