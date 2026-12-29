# components/

Reusable UI building blocks, split into two kinds. The small primitives live in
`ui.tsx` (the design system: panels, buttons, inputs, badges, meters, states,
formatters) and everything is composed from them. The bigger pieces are the
app chrome (`Sidebar`/`Topbar`/`Notifications`/`nav.ts`), the cluster
visualizations (`PipelineRail`, `ModelNetworkCanvas`, `DeployNetworkCanvas`), and the dialogs/guards
for destructive or remote actions (`Confirm`/`Modal`, `ErrorBoundary`,
`AddNodeDialog`, `ReleaseSlice`, `RemoveNode`, `LeaveNode`,
`UndeployPipeline`), and `PeerDetailCard`, the one card for a machine shown in
the Dashboard details tab and in the window the Flow canvas opens. `EngineFailure`
shows `status.failure` when a load failed as one rose line (top of this card,
foot of the Flow card; an alert icon on a compact card) with Details opening
`EngineFailureDialog`: engine, attempts, message, the engine's last log lines
and a copy button (no plugin; the admin sees every machine's). Test files
present: `AddNodeDialog.test.tsx`, `Confirm.test.tsx`, `DeploymentInspector.idle.test.tsx`,
`EngineFailure.test.tsx`, `GpuTemperature.test.tsx`, `LeaveNode.test.tsx`, `UndeployPipeline.test.tsx`,
`ModelNetworkCanvas.test.tsx`,
`PeerDetailCard.test.tsx`. Fake peers for these tests come from
`../test/fixtures.ts` and must have the *full* shape the node serves. A partial
`node` can slip past one component's `?.` and crash the next:
`PeerDetailCard.tsx` still reads `n?.status.state`, which guards `n` but not
`status`.

## Chat head choice

- `InferenceHeadChoice.tsx` - in the Chat, on any profile, it shows nothing
  when there is a single head available; with two or more it uses the same native combo as the model
  selector to inspect the layer-zero candidates. The options carry the name,
  id, RTT and freshness, the in-flight load, the range, the capacity and the mark of the chosen
  one; the criterion, the fallback and the incomplete pipeline stay in the menu's disabled
  options. An unknown load appears as "unavailable", never zero. With no candidate it
  keeps a clear warning. The component presents no peers outside that cut.
  The choice is controlled by the `ChatScreen`: `onChange` returns the selected `node_id`
  and the next call sends that value in `inference_head`.

- `setup-wizard/` - the reusable visual components of the first-access wizard: a layout with
  progress and actions, the intention, hardware, node, model and network cards, plus each
  step's screens. The navigation and the state live in
  `../routes/SetupWizard.tsx`; the components only receive state and callbacks.

Per-file list:

## First access

- `GpuTemperature.tsx` - a shared GPU temperature badge used by Flow and machine
  details. One machine may have more than one board: both cards show **one
  row per GPU**, named by `gpuDisplayName` (which appends `#index`
  when two boards have the same name, the case of a server with two RTX 5060 Ti).
  It uses `SystemLoad.gpu_kind` as the source of truth: `none` returns
  no markup, while a real GPU with a missing reading shows only the unavailable
  sensor message. Flow and machine details pass through this component so the
  no-GPU guard cannot be forgotten by a caller. Normal, attention, critical and
  unavailable-sensor readings use the existing design-system tones.

## Design system

- `ui.tsx` - the design system in one file on purpose. `Panel`/`PanelHeader`/
  `PageHeader` (surfaces), `Button` (4 variants, sizes, loading spinner),
  `Input`/`Select`/`Field`, `Badge`/`Dot`/`Progress`/`Meter` (the shared `Tone`
  palette: neutral/iris/aqua/amber/rose/sky/lime), `Empty`/`Skeleton`/
  `ErrorState` (renders the error message as the node wrote it),
  `Mono`/`ScrollX`/`Footnote`/`KeyValue`, `SaveBar` (a settings form's
  only Save, kept in reach: sticky at the bottom of the scroll area, inside its panel,
  while the form is dirty, with an optional Discard; a shown bar counts itself in `../lib/unsavedChanges.ts`, so leaving the page asks first). Everything is token-based class names
  (e.g. `bg-iris`, `border-line`) with `clsx`, no runtime styling.
  `FullBleedHeader`/`FullBleedToolbar` are the shared contract for a
  full-viewport table screen (the one `Deployments`/`PublicNetworks`/
  `DeploymentLogs` already used before these existed): a fixed edge-to-edge
  header bar and, optionally, a filter strip under it, above a body that
  scrolls on its own. `WholeModels`, `SliceModels`
  and `Transfers` (`../routes/`) all build on these two instead of
  repeating the bar's markup; `Deployments`/`PublicNetworks` keep
  their own hand-written bar and were not touched, since refactoring a
  screen nobody asked to change is its own risk.
  `Tabs` is the one tab row (POM-JEV's folder tabs, theme tokens `--tab-*` in
  `index.css`, classes `pom-tab*`); every `role="tablist"` in the panel uses it
  (`fill` spreads the tabs over the row), and plugins get it as `ui.Tabs`. An
  `actions` puts controls at the right end of the row (the tabs scroll, the
  controls stay). An
  item with `onClose` gets a close button beside the tab (`pom-tab-closable`,
  siblings, never a button inside a button). A label that can be longer than a
  `fill` tab (the machine name in the Deploy inspector's tab) goes in `MarqueeText`:
  clipped to the tab, it scrolls right to left in a loop only when it does not
  fit, rests at the start of each lap, pauses under the pointer and stays still
  with an ellipsis under reduced motion (`pom-marquee*`; the rest is
  `MARQUEE_REST`, in step with `@keyframes pom-marquee`).
- `AlertTooltip` (ui.tsx) - `compact` makes the icon the size of the `[i]`, without
  a frame, so it fits in the `DeploymentInspector`'s icon column; `Meter` and
  `KeyValue` gained `compact` for the same reason in the machine card. It is the compact
  warning used in the inspector: the amber icon is
  focusable and triggerable by focus or click, and the full text is rendered in a fixed
  portal, with an explicit word break for long messages and for ids without
  spaces. `InfoTip` is the neutral version (an `[i]` icon, without the weight of a warning) for
  explaining a parameter on hover/focus/touch; the two share
  `usePositionedPopover` (state + positioning of the portal bubble), and so
  does `IconTip`, whose trigger is the icon it explains (a click on it does
  not reach a clickable row). `Field`
  gained `tip?: string` - it renders an `InfoTip` glued to the label's line,
  **outside** the `<label>` (a `<button>` inside a `<label>` breaks the control's accessible
  name), so the `<label>` keeps wrapping only text and control. `hint` (visible text) keeps
  existing for the other screens.
## Plugin screens

- `EnterpriseFeatureShowcase.tsx` - the advertising fallback of `/logs` and
  `/statistics` **when no active plugin provides them** (rendered outside
  `<Routes>` in `App.tsx`, like the chat). It receives `kind: "logs" | "statistics"`.
  It is the sales page of the logs plugin (Request Logs, Statistics and Quota, one purchase, aimed at the network's admins) in the pieceofmind.cloud look (the
  `.pom-store*` styles in `index.css`): the name, description,
  icon, official screenshots and price come from the license-server's public catalog
  (`usePublicPluginCatalog`), with local SVG text and previews when it does not
  answer; the price is formatted in the interface's language
  (`lib/pluginPricing.ts`) and follows how the site sells the plugin: with a
  running promotion, the full price struck through above the discounted one,
  a "Sale -N%" tag and the promotion's terms; with `sales_mode: "contact"`
  ("talk to sales", set in the license server's console), no price, the
  first step reads "Talk to our team", and the button opens the site's
  contact form about the plugin (`/contato/?plugin=`) instead of the wizard.
  "Buy now" and the footer link open the site's purchase wizard (`/comprar/`,
  Paddle) in a new tab with the plugin, the billing period and `lang`; sold by
  contact, the footer link goes to the plugin's card in the site's store. While no plugin
  serves `/logs` or `/statistics`, `nav.ts` folds the Logs section and
  Statistics into one "Business Pack" entry. Tests in `EnterpriseFeatureShowcase.test.tsx`.
- `PluginBridge.tsx` - mounted once in the shell (`App.tsx`). It publishes A node notice with an `approve` action that the Chat's Auto-approve answered enters the bell answered and read with no toast; with Auto-approve on, the toast of such a notice waits `AUTO_APPROVE_TOAST_GRACE_MS` (4 s) and is dropped once the notice is answered.
  `locale.changed`/`theme.changed`, forwards the node's events read every 3 s
  in `GET /api/ui/plugins/events`, runs the plugins' commands (a local toast, a `plugin_notice`
  warning to the network through the network Chat, a confirmation in the bell or in a dialog with
  `display: "dialog"`) and turns the plugin warnings received in the network Chat's snapshot into
  a toast and a `notification.received`. See `lib/pluginEvents.ts`.
- `PluginScreen.tsx` - loads the ES module of a plugin screen (an asset served
  by the node) and mounts it in POM's tree, with the plugin's styles and an error card
  if the loading or the rendering fails. The normalized route is part of the
  mount's identity so switching between screens of the same plugin does not keep the previous
  component. The screen is mounted under `PluginLoading` and stays out of sight
  (`.pom-plugin-pending`) until the plugin signals it finished rendering -
  `__POM_HOST__.ready()`, `lib/pluginReady.ts` - or the short wait ends; the
  wrapper then becomes layout-neutral, so the screen is never remounted. A plugin
  without the signal is opened by the wait. While the plugin holds a state in
  POM's loader (`lib/pluginLoader.ts`, armed in an effect of the first commit, before the
  screen module can mount) the screen
  stays covered whatever the gate says, and `PluginLoader` draws that state.
  See `docs/subsystems/plugins-ui.md`.
- `PluginLoader.tsx` - POM's loader and installer over a plugin screen, in the
  state the plugin asked for: the generic pieces (`PluginLoading`, with the
  plugin's title and message when it sent them), a `progressbar` with the
  percentage and an `aria-live` message, the error (`MissingPiece
  variant="failed"`) with "Try again" that publishes `loader.retry`, and the
  success (`variant="done"`). Tests in `PluginLoader.test.tsx`.
- `PluginUpdatesDialog.tsx` - the Plugins screen's "Check for updates"
  result: one row per update found (`UpdateItem`: POM, a licensed plugin or a
  GitHub install, with from/to versions, changelog, an unverified badge and,
  for POM, why it cannot be installed here), Install per row and Install all.
  POM is always last, since installing it restarts the node; each row keeps
  its own installing/installed/failed state. The checks themselves live in
  `../routes/Plugins.tsx` (`checkAllUpdates`); tests in `Plugins.test.tsx`.
- `PluginClusterDialog.tsx` - one plugin on the cluster, opened from a plugin
  card's Cluster button: a row per machine (`lib/pluginCluster.ts`) with its
  version and its next step (install, update to, activate license), a
  checkbox, Select all, "Apply to N machines" and, behind a confirmation,
  "Uninstall from N machines" (or a row's trash button; the same
  `/api/ui/plugins/:code/deactivate` the card uses, `uninstallFromMachine`); each machine runs on its own
  with its running/done/failed state and Try again. A license key field shows
  for a licensed plugin and is never saved. Workers that did not delegate are
  listed greyed. Tests in `PluginClusterDialog.test.tsx`.
- `PluginLoading.tsx` - the Pieces wallpaper's animation (`PuzzleBackdrop` with
  `loop` and a faster `speed`) drawn in place of a plugin screen that is
  still opening, named with `plugins.loadingNamed`,
  and in place of the advertising card while the node has not answered
  `GET /api/ui/plugins/ui` yet (`App.tsx`), so a plugin's screen never flashes
  behind a fallback.
- `TelemetryLine.tsx` - the open-source telemetry of a Chat answer: one compact
  line with generation speed and tokens, TTFT, end-to-end total, prompt tokens
  and their processing speed, and the pipeline (`source`). `basicTelemetry`
  derives those numbers from the timings or, without them, from the trace.
  Children render at the end of the line; the Chat puts the `chat.telemetry`
  plugin slot there. The detailed, visual telemetry is not part of the POM.
- `PluginSlot.tsx` - mounts the component an active plugin declares for a
  native extension slot (`slots` in `pom-plugin-ui/v1`), through the same
  module loader as `PluginScreen`. `usePluginSlot(slot)` resolves the claimant
  from the plugin registry; while loading, without a claimant, or when the
  module fails to load or render, the slot shows its fallback (nothing by
  default) so a broken plugin never breaks the host screen.
- `ShellOverlay.tsx` - the `shell.overlay` slot (host version 12), mounted
  once in `App.tsx`'s shell (not in a dock window's frame): the claimant drawn
  over every screen in a `fixed`, pointer-transparent layer under the dialogs
  (`z-[60]`, `Modal` is `z-[70]`). The voice assistant draws itself there.
- `ShellSlots.tsx` - the `shell.toolbar` slot (in `Topbar`, before the
  Notification Center's date and time) and the `shell.dock` slot (in
  `pieces/Dock.tsx`, after the dock's row), host version 14: the voice
  assistant's microphone switch and its compact listening badge. Tests in
  `ShellSlots.test.tsx`.
## Chat, history and shared tables

- The Chat has no agent picker: when a plugin of this machine serves an ACP
  agent, `routes/Chat.tsx` sends every turn to it (`lib/acp/agentChat.ts`,
  `docs/subsystems/web-ui.md`, "Talking to an ACP agent").
- `PluginMention.tsx` - the `@` list: the arrow keys move the highlight
  (`active`), Enter or Tab picks it, Esc closes it; `mentionMatches` is the
  order shown. Picking completes the typed `@word` to `@code ` (`withMention`):
  the mention stays in the message, and `MentionText` draws each `@code` of a
  user message in the history as a chip.

- `ChatNoticeQuestion.tsx` - a plugin's question in the Chat (`noticeOf` reads `payload.notice`), answering the bell's notice from the conversation through `NoticeAnswer`; a long body scrolls in a capped box, and a notice the Chat's Auto-approve answered (`lib/autoApprove.ts`) is drawn as one quiet "<plugin> asks · Approved automatically" line with the request folded behind it (`chat-notice-auto`); the Chat does not draw it at all in Calm mode.
- `ChatToolConfirm.tsx` - the Chat's question before a tool that asks first (`lib/toolTrust.ts`), a card above the composer in place of a dialog: the arguments (`readableArgs`, pretty JSON) folded to one line and opened in a `max-h-48` box that scrolls, so the buttons stay on screen; Deny, Run and Always allow (turns Auto-approve on). Tests in `routes/Chat.mcp.test.tsx`.
- `NoticeAnswer.tsx` - the answer controls shared by the bell and the Chat: one button per option (the `recommended` one marked), toggles plus Send with `multiple`, a text field with `allowText` (the node's `pom.ask_user`); posts `{action}` or `{actions, text}`. Tests in `NoticeAnswer.test.tsx`.
- `FileViewer.tsx` - the Chat's file viewer: a workspace file in a frame beside
  the conversation (`fixed` full screen on a phone, 45% or 65% wide from `md`),
  with a top bar to reload (asks the node for a new link and redraws the frame),
  open in a new tab, widen and close. The link comes from `lib/fileViewer.ts`;
  HTML runs in an iframe `sandbox` without `allow-same-origin`, a PDF or media
  without a sandbox (`needsNativeViewer`). A `ViewerTarget.inline` page (an
  answer's ```html code) is drawn as `srcdoc` in the same sandbox, alone
  (`inlineOnly`, the Preview button) or when the file is not in the
  workspace, with no new-tab button. Test: `FileViewer.test.tsx`.
- `Markdown.tsx` - inside the Chat (`lib/fileViewer.ts` `FileOpenContext`),
  inline code or a relative link that `looksLikeFile` becomes a `FileLink`
  button opening the file viewer, carrying the answer's page for an HTML file
  (`inlinePageFor`), and a block of HTML (`isHtmlCode`: marked html, a whole
  document whatever its language, or a fragment opening with a common tag in
  an unmarked or markup block) gets a Preview button beside copy, always
  shown; elsewhere it
  stays code or a link. A code block's text is read from the hast `node`
  (`textOf`), since highlighted children are spans.
- `ChatWidget.tsx` - one OpenUI widget of a Chat answer, loaded lazily by
  `Markdown.tsx` for a ```openui-lang fence inside the Chat
  (`ChatWidgetContext`): OpenUI's `Renderer` with the Chat's library, its
  theme tokens mapped onto the panel's CSS variables and scoped to the
  `.pom-openui` wrapper, `@ToAssistant` sent as a turn, `@OpenUrl` http(s)
  only, the source shown when it cannot be drawn; a program the model wrote
  without its fence is fenced first (`fenceBareWidgets`). Tests in
  `ChatWidget.test.tsx`; see `docs/subsystems/web-ui.md`, "Widgets in answers".
- `Markdown.tsx` - a memoized assistant-answer renderer: `ReactMarkdown` with
  `remark-gfm` + `rehype-highlight` (auto-detect language), inline vs fenced
  code split, every fenced block gets a copy button (answers here are mostly
  commands). Used by `Chat`. `compact` shrinks text, headings and block gaps
  together for side panels (the Networks screen's network panel).
- `WorkflowForm.tsx` - the Chat's form for a published ComfyUI workflow: a
  field per parameter (text, number with its bounds, switch, select, PNG/JPEG
  picker up to 16 MiB) prefilled by `initialValues`; `onRun` gets the values by
  key. `ChatImageGrid.tsx` draws a reply's outputs: image thumbnails (full size
  with Download) and video/audio players.
- `ChatSessionList.tsx` - shared conversation history list. The Chat screen
  uses the wide variant; the `visitor` Sidebar uses the compact variant. The
  list owns the bounded `overflow-y-auto` region, active `aria-pressed` state,
  delete action and localized new-conversation button.
- `ApiKeysTable.tsx` - the full-bleed API keys table. Every key belongs to the
  node that minted it and works there only, so there is no node picker. Each
  active key has a "Plugin tools" checkbox that posts
  `/admin/api-keys/:id/plugin-tools` and refetches the list, so keys minted
  before the permission existed can open `/mcp`, and an "Engine routes"
  checkbox (also offered at creation) that posts
  `/admin/api-keys/:id/engine-scopes` with `["*"]` or `[]`.
- `DeploymentLogDock.tsx` - the Dashboard's cluster console for any admin,
  with no plugin: a collapsed bar that expands upwards to half the area and
  reads the core's live tail (`useClusterConsole`, `/api/ui/cluster-console`).
- `pieces/` - the POM's "operating system", shared by the Pieces screen and the
  shell: `PiecesProvider.tsx` (mounted once in `App.tsx`, inside `WindowsProvider`, so launching an app from the desktop opens it as a window outside full screen mode: the apps, which
  one is launching - on the dock, bouncing, then its screen - and the
  windows any icon opens: `AppSettings` with how the plugin loads, the
  right-click `ContextMenu`, the close confirmation), `Dock.tsx` (publishes the room it takes over the screens' foot as `--pom-dock-space` on the root, 0 while hidden, which the Chat's composer bar adds to its bottom padding in full screen mode; the open
  apps with a screen, absolute over the shell's content column so it centres
  on the screens; always shown, with a chevron at its end that hides it and
  leaves a thin bar at the bottom edge to bring it back (kept in `localStorage`,
  `dock-hidden`); POM's own screens first, then a divider, resident
  apps, a divider and the closable ones; plugins with `surface: "service"`
  (`pluginSurface` from `lib/pluginUi.ts`) never appear on the dock: the
  Notification Center's `BackgroundServicesWidget` lists them (with or without
  a route of their own): a click on the row of one with a screen, or its
  window button, opens that screen (`PiecesState.openScreen`: a window outside
  full screen mode, launching it first when stopped) and closes the center;
  the screen is `screenOf` - the menu's destination, else the plugin's first
  route (`pluginScreenRoute`), so a menu-less engine such as Basalt, which has
  no dock tile, still opens its screen there,
  and its gear opens their settings window; its X closes any of them but
  `ALWAYS_ON_PLUGINS`, resident ones included (they come back when opened or
  when POM starts again; `isOpen` reads `running`); a long name or description is
  truncated inside the row (one shrinkable grid column), never widening the
  widget past its buttons, while `app` plugins remain as before; below `lg` a single row the user scrolls sideways by touch, from `lg` up it wraps and centres), `systemApps.tsx` (POM's screens as
  dock apps: the menu's sections from `navForProfile`, so the dock follows the
  menu's permissions, less Pieces and a plugin's single entry, with My Network
  and Settings gathered into one Settings app whose `panes` list both menus;
  `useMenuSections`/`useSettingsApp` read the menu for this profile; `useOpenScreen(path)` opens one of POM's screens from inside another (its window, moved to `path` if already open, or the page in full screen mode) - an inline window's router is its own, so a plain `navigate` would stay inside it (Cloud's "Use in Chat"); each drawn by
  `SystemAppIcon`; the tile colours avoid `amber`/`rose`/`sky`/`lime`, which
  are one-colour theme tokens with no shades), `../icons/PuzzleIcon.tsx` is Pieces' icon (menu, dock, POM menu): the
  four pieces of `PuzzleBackdrop` as strokes, typed as a lucide icon; the
  file `assets/brand/pieces-icon.svg` is the same drawing. `DesktopModeButton.tsx` (beside the language: full screen, tiled
  windows or custom windows, the `mode` of `WindowsProvider`; below `lg` the provider reports `full` whatever was chosen, since a phone has no room for windows), `PomMenu.tsx` (the top bar's Apple-like menu on a desktop: the
  `brand.menubar` glyph as a mask, opening Pieces (the desktop with the launcher open, `lib/launcher.ts`), Plugins, Settings,
  Documentation and About, filtered by `canAccessRoute`; About carries a badge with the release, plus the commit in development mode; and "Check for updates", the Plugins screen's check of every plugin and POM, shared through `UpdatesCheck.tsx` `useUpdatesCheck`), `WindowLeadInset.tsx` (in a dock window's frame, pads the top tab row or
  header - `.pom-tabs`, `header`, `[data-window-lead]` - past the traffic
  lights, which stay over the screen while the title bar hides), `SettingsWindow.tsx` (also around the shell's `main` in full screen
  mode, for the app `lib/activeApp.ts` says the dock opened; also a plugin with several menu entries as one
  app: a window with `pom-app=plugin:<code>` lists its pages; inside a dock window on a Settings
  page, the macOS System Settings layout: both menus' pages on a translucent side list (the frame document is transparent, `html[data-window-frame]` in `index.css`, and the window blurs the desktop behind it; pages stay opaque), a
  list first below `sm` (the list takes the screen, a chosen page replaces it under a Back row, reset to the list when the app is opened again)), dock icons show their name above them on hover and drag into another
  order within their group (HTML drag and drop, saved in `localStorage`); `lib/dockPrefs.ts` keeps what the operator made of the dock: apps dragged there from the Pieces desktop (or "Keep in Dock") stay on it closed, in the place they were dropped, and a click launches them; a POM screen leaves the dock by right click or by dragging it well above the dock, and Settings > Appearance brings it back; closing an app asks first only when it is an engine serving a model; `Launcher.tsx` (the Pieces dock icon opens it, like the macOS Applications folder: a translucent panel in the middle with the POM screens taken off the dock (Pieces itself never leaves it, `FIXED_ON_DOCK`) and the closed apps, a search field (Enter starts the first match) and one click to launch), `windows.tsx` (opening, closing, minimizing or restoring a window tiles
  the visible ones with `tile()`: one full, two halves, two per row with an odd
  last one across the bottom; minimizing animates the window into its dock
  icon, found by the tile's `data-dock-key`; the windows persist in
  `localStorage` and the dock restores their icons with `setIcon`; a click on the
  dock opens the app in a macOS-like window over the screen: `WindowsProvider`
  in `App.tsx`, `WindowLayer` beside the dock; title bar to drag, any edge or corner to
  resize, POM's own controls (`PieceControls`: three puzzle pieces apart, outlined like the Pieces animation, in traffic-light colours, glyph on hover, on a 28px title bar; on its right `WindowActionButtons`, the screen's own buttons from `lib/windowActions.ts`, which `TopbarWindowControls` also draws in full screen mode and on a phone): red closes, yellow minimizes, green turns full screen mode on with the window's route as the page (`enterFullscreen`); in that mode `TopbarWindowControls.tsx` draws the pieces beside the PoM menu, where green goes back to the windowed mode it left with the screen in its window (`exitFullscreen`), red closes and yellow minimizes to the dock; a double click on the title still zooms the window, front on click, one window per app and
  several at once. POM's main screens (`INLINE_ROUTES`: Cloud, Dashboard, Chat,
  Models, Deploy, Deployments, Logs, Statistics) are drawn inline by
  `App.tsx` `InlineWindowScreen`, under a `MemoryRouter` of their own so a
  link moves only that window; their breakpoints follow the window because
  the build turns width media queries into container queries
  (`postcss-container-screens.js`) and the window's box is a size container,
  and the JavaScript width checks read it through `lib/inlineWindow.tsx`
  (`useWidthBelow`, `useWindowFrame`). Every other screen - plugins,
  Settings, Documentation - and every window in a browser without
  container queries (macOS 12 WebKit) is an iframe of this panel at the route
  with `?pom-window=1` (`lib/windowFrame.ts`), where `App.tsx` draws the
  screen alone past the same gate. A click inside an iframe reaches the page only as a `blur`,
  which is how the window comes to the front; while one drags, the layer's
  `data-dragging` makes every iframe yield the pointer. A minimized window
  stays mounted. Without the provider (tests) the dock navigates instead) and
  `shared.tsx` (`AppIcon`, `displayName`, `formatMemory`).
- `MembershipsPanel.tsx` - the joined networks (plan task 6.5):
  `MembershipsPanel` is the list (My Machine and `/config/networks`), one
  link per membership to its page with role, state and credit, and a total;
  `MembershipSettings` is that page's "What it may use here": disk limit
  (worker, validator and secondary admin memberships), delegation (serving
  worker only) and the credit, saved with `PUT /api/ui/memberships/{id}`
  through a `SaveBar`. `membershipRole` is the role a row names: the one this
  machine holds there, `secondaryAdmin` for an admin of a joined network.
- `VerificationPanel.tsx` - visitor verification (payments.md "Checking
  answers"): `VerificationPanel` is a joined network's Verification section
  for a visitor (`GET /api/ui/memberships/{id}/verification`: status badge,
  the check switch and the daily ask budget saved at once with
  `PUT /api/ui/memberships/{id}`, counts, each check opening on its misses);
  `VerificationWorkCard` is My Machine's card (`/verification-work`), its
  query mounted only while a membership checks; `stampsAnswers` reads a
  card's `attestations` (the Networks screen's shield, the lobby's
  `verify_answers` checkbox); `STATUS_TONE` colours the status on
  `MembershipsPanel` rows; `reportState` says where a failed check's report
  stands (reported, waiting for the principal, refused). Tests in
  `VerificationPanel.test.tsx`.
- `AnswerReportsPanel.tsx` - the principal's "Visitors' reports" on the
  Participants screen (payments.md "Reporting a failed check"): each report
  with the visitor, the model, the visitor's outcome, the machines that ran
  the answer when this node stamped it, and "Run again here"
  (`POST /api/ui/answer-reports/:rid/rerun`, polled every 3 s while one
  runs) with its outcome. No ban or refund here: blocking stays the
  Participants list's action. The query mounts only when `shown`. Tests in
  `AnswerReportsPanel.test.tsx`.
- `NetworkPicker.tsx` - the row of network buttons (own network, then the
  memberships offered, each with `membershipRole`) over the Dashboard and the
  deploy tabs, kept in `?network=`; `useAdministeredNetwork` is the deploy
  screens' choice: only networks this machine administers, the served one by
  default, `?network=` empty for the own one.
- `UnsavedChangesGuard.tsx` - asks before a navigation drops unsaved changes: while a `SaveBar` shows, a move to another pathname through the router's navigator (wrapped, since `useBlocker` needs a data router) opens a `Confirm` (Stay, its `cancelLabel`, keeps the page and scrolls the bar into sight, "Leave without saving" goes), and `beforeunload` asks before the tab closes. Mounted in `App.tsx` in the shell, a window frame and each inline window (`windowKey`); a window's guard also tells `pieces/windows.tsx` `WindowsProvider`, which asks before closing the window or sending it to another screen. Tests in `UnsavedChangesGuard.test.tsx`; the gaps are in `docs/subsystems/web-ui.md`, "Unsaved changes".
- `SettingsScope.tsx` - the line under a settings screen's header saying
  what it governs: `own` names the own network (`useMemberships().own`,
  with a link to `/config/networks` when there are memberships), `machine`
  says it applies in every network, drawn only with memberships. On every
  own-network and machine-wide settings screen; a joined network's page
  draws its own. It draws nothing for an answer of another shape, since
  many screen tests fake every API path with one body.
- `NetworkJournal.tsx` - a network's timeline (`useNetworkJournal`,
  `GET /api/ui/memberships/journal/:id`): one row per entry with its level
  icon, the node's English summary, the error of its detail, the time and
  how many times it repeated; "Warnings and errors only" filters.
  `NetworkJournalDialog` puts it in a `Modal`; opened from My Machine's
  memberships, the Networks screen's side panel, the top bar's networks
  menu and the bell's network notices. Tests in
  `NetworkJournal.test.tsx`.
- `pieces/NetworksMenu.tsx` - the top bar's networks icon (plan task 6.2),
  drawn only with at least one membership: the own network and each joined
  network with role, link state and peers (`useMemberships`), its name a
  button that opens its settings page through `useOpenScreen`
  (`/config/network`, or `/config/networks/<id>`), a Timeline
  button on each row (own network too) opening `NetworkJournalDialog`
  outside the popover, and Leave with a confirmation. The rows sit in one
  shrinkable grid column (`grid-cols-1`): an auto column grew to the longest
  name and pushed Leave outside the popover. Chat and Credit per membership are not in it yet. Tests in
  `pieces/NetworksMenu.test.tsx`. When this machine works for another network
  (a remote `worker` membership, delegated or not) the icon carries a server
  mark and its title names that network (need-to-know workers spec, 12.6).
  Each row names the role held there (`membershipRole`).
- `pieces/WallpaperView.tsx` - the chosen wallpaper drawn to fill its parent (the animations follow the theme: `light` on `PuzzleBackdrop`/`NetworkBackdrop` and a pale gradient in the light theme, the night sky in the dark one)
  (Pieces' desk, with the Unsplash credit) and `ShellWallpaper`, the shell's
  copy behind every other screen in full screen mode, where `App.tsx` tints
  the screen over it (`bg-ink/90`, the screens in `SEE_THROUGH` - Dashboard, Chat, Deploy, Plugins, Networks, Models - `bg-ink/80`, also in a window).
- `NetworkBackdrop.tsx` - the second POM animation for the Pieces desktop
  (`{kind: "default", animation: "network"}`): the Chat's POM mark in the
  middle with pulsing rings, machines as drifting nodes on a grid and requests
  running along the links to it as packets; one still frame under reduced motion.
- `PuzzleBackdrop.tsx` - the Pieces desktop's background (and, with `loop`, `PluginLoading`'s): the site's hero
  animation (four glowing particle pieces drift in, spiral, lock, light runs
  along the seams, then they drift apart) on a canvas that fills its parent,
  behind the content, with only the POM pieces, sized by the canvas's smaller
  side. It plays twice from when it mounts, then rests locked and stops
  drawing (redrawn on resize); one still frame under reduced motion.
- `Terminal.tsx` - the panel's one log terminal: lines as strings or
  `{source, time, level, text}`, level tones, follow-the-bottom (`scrollTop`,
  no `scrollTo`), copy of the last lines, empty state from the caller.
  `toolbar` draws the screen's controls in one slim bar with Follow and Copy
  above the lines (icon only below `sm`); without it the two buttons float
  over the log as before (plugins, the dock).
  Plugins get it as `components.Terminal` (host v9, `lib/pluginHost.ts`).
  `ClusterConsole.tsx` maps `ClusterLogEntry` onto it for the dock, the Logs
  console tab and Deployment Logs. Tests in `Terminal.test.tsx`.
- `OpenNativeChatWindowButton.tsx` - a macOS button used only when the
  WebKit bridge `pomOpenWindow` is available; it sits in the `Topbar`'s toolbar, not in the
  Chat's body. It is an icon-only control: the full name stays in the accessible
  name and in the tooltip.
  `QuitNativeAppButton`, in the same file, quits the macOS menu-bar app through
  the `pomQuit` bridge (the app is an accessory with no visible menu); it sits
  at the end of the `Topbar` and renders only inside the macOS app.
## App chrome

- `LogsTabs.tsx` - the Logs screen's tab row (`lib/logsHub.ts`): the
  plugin's Request logs, the Cluster console (admin), one tab per log source
  (llama.cpp and plugin services with a log; an admin's covers every machine,
  `useLogSources`). The console reads the plugin's history when it is active. No row with one tab or for
  a demonstration visitor. Tests in `LogsTabs.test.tsx`.
- `nav.ts` - `NAV`: the menu as data. Logs is one leaf (`/logs`). `DEV_ONLY_ROUTES` (Payments and Credit, features still in development) leave the menu unless `navForProfile` gets `devMode` (`pom_dev_mode`, from `POM_DEV_MODE`), and `App.tsx`'s `DevOnly` sends their addresses back to the Dashboard outside that mode. Deploy (`nav.deployments`) is a single entry to
  `/deploy` with `Rocket`; History (`/deployments`) has no menu entry and opens
  from the History tab of `DeployTabs.tsx`, the tab row over both screens. Logs has separate
  leaves for requests and deployment; Network Chat is its own
  entry, and Models is one entry with no submenu (the search is the Hugging Face
  plugin's Search Models; `PLUGIN_ICONS` has `search` for it). The submenu does not
  draw a leaf icon, so `Rocket` in the section and in the `/deploy` leaf do not
  collide. The table itself is an ordered array of `NavSection`
  (icon + `to` or `children: NavLeaf[]`), each leaf with `labelKey`, route and
  `end` (whether the sidebar should match child routes too). The sidebar and the
  App router both consume it; the routes themselves are declared in `../App.tsx`.
  `navForProfile(profile)` returns the menu already pruned by the active profile, reading
  the same table (`../lib/access.ts`) that `App.tsx`'s route guard consults -
  a section with children disappears only when **no** child is left. It copies the section
  before filtering; rewriting `NAV` would leave the other profile with the pruned menu.
  `networkChat: false` drops the Network Chat entry (a visitor the network
  keeps out of its Chat, `useNetworkChatOpen`).
  Statistics is a first-level entry after Logs, keeping the operational
  sequence of consulting events before their aggregates. The same table marks the entries that go
  to the `visitor` footer and promotes the network to the main menu; `navForProfile` and
  `navFooterForProfile` are its two projections. Request Logs and Statistics stay visible to admin
  and node even without a license, for product discovery; the `visitor` profile sees them only
  once an active plugin serves them.
  Tests in `nav.test.ts`.
  The main My Network section (`nav.network`, "My Network", so it does not read
  as a twin of "Networks") holds the own network's pages only: Information,
  Participants, Administrators, Connection key, Payments and Credit. This
  machine (`nav.thisMachine`) holds what applies to the machine in every
  network: My Machine, Joined networks (`/config/networks`) and API Keys.
  The three sections are one Settings app on the dock
  (`pieces/systemApps.tsx` `SETTINGS_SECTIONS`). Usage is not in the menu: it is
  `UsageButton`, beside the bell. Settings contains Preferences,
  Storage, Administrative Preferences and About, always in this order; About
  is the last leaf and opens `/config/about`.
  A plugin manifest may replace the Lucide icon with `icon_image`, a PNG
  served by the assets endpoint; `Sidebar` keeps the icon declared in the menu
  as a fallback if the image fails.
- `Sidebar.tsx` - `Sidebar` (desktop aside) and `SidebarContent` (reused by the
  mobile drawer in `Topbar`). `SidebarContent` reads `useProfile()` and renders
  `navForProfile(profile)`, not the raw `NAV`. `Section`/`Leaf` render it with an animated
  active pill; a section holding the current path stays open. A plugin item
  whose manifest is `on_demand` (`NavSection.pluginCode`, `usePluginMenuItem`)
  starts its process on click when it is stopped, and shows a `PluginCloseButton`
  X beside the link while it runs; the button sits next to the link, never
  inside it (a button inside an anchor is invalid). `PluginScreen` shows the
  paused puzzle piece (`MissingPiece variant="paused"`) with "Open <name>"
  instead of loading the module while the process is down. The desktop
  sidebar can be minimized and persists that choice in `localStorage`; the
  minimized state renders icon-only links and child flyouts on hover, focus or
  click. The admin/node nav is a `ScrollableNav` in both states: when the items
  do not fit the window it scrolls, with up/down chevrons shown only on the side
  that still hides items (`ResizeObserver` on the scroller and its content, a
  window `resize` fallback). The flyouts of the minimized state are `fixed` and
  anchored to their icon on enter/focus/click, clamped to the window bottom: an
  `overflow` ancestor clips an `absolute` flyout, but not a `fixed` one. Keep
  the scroller `overscroll-y-contain` so reaching its end cannot move the document. `SidebarBrand` is a 64px header and, on desktop, the lockup itself is
  the accessible expand/collapse button: only an explicit click or touch toggles it.
  In the mobile drawer it remains a passive lockup. The menu below it keeps a
  5px top gap so the first item does not touch that line - the hash sits **on the identity** because in
  a multi-machine cluster "which build is that?" is unanswerable without a
  shell, and a peer on an old binary looks healthy until inference.
  `SidebarUtilityControls` is the footer: beside the controls it shows the
  release the node runs (`NodeInfo.pom_version`, `v0.5.6`), with
  `· <build_commit>` only when `pom_dev_mode`; a newer release from
  `usePomCoreUpdateStatus` turns it amber and adds the "New version" link
  (`sidebar-new-version`) to About, where the update is applied. `SidebarUtilityControls` shows language as **one flag**, the current locale
  (`brand.flags[locale]`, from `brand.json`), rather than "EN"/"PT-BR" or a row
  of both flags: a click opens a submenu (`LanguageFlags.tsx`, `useLanguageMenu`)
  with the options, and picking one switches the language and closes it. The
  login gate and first-run wizard reuse the same menu in pill form
  (`BrandLanguageSwitch.tsx`). A text label only helps someone who already knows
  what the code means and the target here is whoever opened the panel in the
  wrong language - the language name stays in `aria-label`/`title`, because a flag is not a language to a
  screen reader. Plus the dark/light toggle (`../lib/theme`). `TlsIndicator.tsx`
  currently renders no TLS icon in the Sidebar. For `visitor`, the footer also renders documentation
  and API keys, while the main column is replaced by `ChatSessionList` and
  the network link. The history keeps the new-conversation button and the network outside the
  scrollable area, so a long list does not push any action out.
  The `Chat da rede` (network Chat) entry shows the counter of messages received since the
  last local read marker; opening the chat screen updates that marker.
  For an administrator (`authority_level` set) on a network with the lobby on,
  an amber badge beside it (`LobbyBadge`, `network-chat-lobby-unread`) counts
  the lobby messages since the lobby room was last open here
  (`useLobbyUnread`, its own read marker in `lib/networkChatUnread.ts`; the
  room is polled only in that case).
  Since that menu is seen from every route, choosing a conversation or starting a
  new one also **navigates to `/chat`**: without that, a click made from the
  settings or the documentation only swapped the active session and left the screen
  where it was. Whoever is already in the chat is not sent again.
## Slicing, first run and network panels

- `SlicingJobsPanel.tsx` - Embedded slicing activity panel used by
  `SliceModels`. It reads `useJobs` (`GET /api/ui/jobs`) and renders one card
  per job with state, named phase, byte heartbeat, rate/ETA when available and
  output paths. Completed and failed history remains on the slicing screen so
  a failure cannot look like an eternal spinner; partial outputs are shown.
- `FirstRunWizard.tsx` - The wizard of a machine's first run, rendered by
  `App.tsx` in place of the whole shell while the current guide step is one
  of `WIZARD_STEPS` (`useFirstRunWizard`, `admin` profile only): one screen
  with one name (pre-filled with the hostname) given to the machine and to its
  network (with the warning that it is advertised if the network goes
  public), then a "Welcome to POM" animation that reports `bootstrap` by
  itself after `WELCOME_MS`. The field has a "Random" button
  (`lib/randomName.ts`). The name screen saves it through the routes the two
  settings screens use, then reports the one `names` step. It reuses the
  `.pom-login*` / `.pom-setup*` shell. Tests in `FirstRunWizard.test.tsx`.
- `MachineBackup.tsx` - the machine backup: `MachineBackupPanel` (My
  Machine, own network only) asks a passphrase twice (at least
  `MIN_PASSPHRASE`) and the panel password, posts
  `/api/ui/machine/backup` and saves the answer as
  `<slug>-machine-backup.json`; it shows `NodeInfo.backup` (`last_at`, an
  amber dot when `stale`). `RestoreBackup` is the first run wizard's
  "Restore from a backup" (`wizard-restore`): a file and its passphrase to
  `/api/ui/machine/restore`, then a restarting notice and a reload. Refusals
  are named by `backupReason` (`backup.reason.*`). Tests in
  `MachineBackup.test.tsx`.
- `ChangePassword.tsx` - The panel password screen (`/config/password`),
  drawn like the wizard in place of the shell, on every profile: the new
  password twice, plus the current one once the default is gone; live checks
  (`passwordChecks`) mirror the node's rule. Saves with
  `POST /api/ui/access/password` and the tab goes on with the new password.
  Tests in `ChangePassword.test.tsx`.
- `FirstRunGuide.tsx` - The hints of a machine's first run, mounted once in
  the shell (`App.tsx`, `admin` profile only), for the steps after the
  wizard. Shows one balloon for the
  current step of `lib/guide.ts`: beside the menu entry that leads to the
  step (`[data-guide-nav="<path>"]`, else `[data-guide-section="<labelKey>"]`,
  both set by `Sidebar.tsx`), or under a control on the step's own screen
  (`[data-guide=...]`). A step has an ordered list of targets, last click
  first, and the first visible one wins and may bring its own text
  (`hint`), which is how the balloon follows the download and deploy steps.
  The steps without a save end by themselves: `DownloadWatcher` (catalog or
  finished download job of `GUIDE_MODEL_REPO`), `DeployWatcher`
  (`ClusterView.active_model`) and `ChatWatcher` (`lastStreamResult`), each
  mounted only while its step is current. The download step leads to the
  Hugging Face plugin's Search Models (`../lib/modelSearch.ts`), or to Plugins
  without the plugin (`withSearchPath`); on arriving at the search screen it
  puts the repository in `?q=` once. It
  re-measures the target every 200 ms and on scroll/resize, draws through a
  portal above dialogs, and falls back to a corner card when there is no
  target. `PLAN` maps each step to its path, section and targets; adding a
  step means a new entry there, in `MESSAGES`, in `guide.*` messages and in
  `GUIDE_STEPS` on the node. Styles: `.tour-float`, `.tour-ring` in
  `index.css`.
- `LocationEditor.tsx` - Where a network is, used by Network settings and by
  the setup wizard. Inline it shows the chosen city, the precision select
  (approximate, city centre, exact) and a preview of the point the node will
  publish. Its dialog has the map (`LocationMap.tsx`), a "Use my browser's
  location" button, the cities around the placed point and a search by country
  and name. Three rules: `navigator.geolocation` runs only on that button
  (and needs HTTPS or localhost, which the dialog says when it is missing);
  the city is always a row returned by the node (`lib/geo.ts`), there is no
  field to type one; and the pin is what is sent, the node reduces it to the
  chosen precision. Tests in `LocationEditor.test.tsx`, with the map mocked.
- `LocationMap.tsx` - Leaflet map with OpenStreetMap tiles and one draggable
  pin; a click or a drag reports the point. Loaded with `React.lazy`, so
  Leaflet is its own chunk and the tiles (the only third-party request of the
  admin UI's location flow) are fetched only while the dialog is open. A tile
  error is reported so the dialog can say the map is unavailable.
- `RelayOptions.tsx` - also `DirectoryHostChoice` ("Help other machines find
  public networks", `useDirectoryHost`, `/api/ui/network/directory-host`):
  one switch in the card's header (`directory-host-switch`, on by default,
  an older node's `auto` read as on by `sameAsOn`), held in the draft like
  the relay cards, locked while the command line fixed it, and under it
  three checkboxes for what a host serves (records, host list, pkarr relay;
  `services`, posted alone), locked while off and while the machine cannot
  host, whose reason (`directory-host-cannot`: `needs_public_admin`,
  `unreachable`) shows in amber under the switch;
  its state `nothing_served` with every part off,
  drawn under the relay cards and, behind a NAT, alone in the panel.
- A card that hides its checkbox (`sr-only`: the relay cards, the hosting
  parts, My Machine's transport card) is `relative`: placed higher up the
  page, the focus a click gives the input scrolled a dock window's document
  off its content and left the window blank (`RelayOptions.test.tsx`).
- `RelayOptions.tsx` - Whom this machine relays for: three cards
  (`RelayChoices`: any network, with the "Recommended" badge, this network,
  file transfers of this network) read from `GET /api/ui/network/relay`
  (`useRelayStatus`). "Any network" is locked, with the reason and without
  the badge, while the node says `public_role: false` (only an admin of a
  public network may relay for everyone; one already on can still be turned
  off); the quick setup passes `publicRole` from the listing it is about
  to save, and suggests it only for a public network. No click sends
  anything: `useMachineNetwork` holds the relay and directory choices as a
  draft (`dirty`, `save` posting only the part that changed - the directory
  with only the changed `mode` or `services` -, a refused part kept in the
  draft with its toast, `discard`), which the node applies live once saved.
  `MachineNetworkChoices` draws it inside the caller's section (Network
  settings, whose form `SaveBar` saves it after the network's settings);
  `RelayOptions` is the same in a panel with its own `SaveBar`; the quick
  setup uses `RelayChoices` as a draft and saves it at the end. Nothing is drawn while
  the report says `reachable: false` (`canRelay`): the NAT report has not confirmed
  a public address and none is configured, so behind a NAT the machine
  cannot relay for anyone and there is nothing to choose. An option the command line fixed for this run is
  shown locked, with the reason; file transfers are locked while the machine
  does not relay for its network; with the node reporting `direct_only` (iroh
  off on this machine, the saved `--no-iroh`) every option is locked and each
  row says the mode is why, with `relayStateKey` naming it. `relayStateKey` turns the answer into one
  line (relaying for any network, for this network, not relaying, or not
  reachable from the internet). The panel stays out when the node does not
  answer. On a visitor a fourth card, "Relay anonymously for this network"
  (`anonymous`, `anonymousOffered`), lets anyone with an admin's pass relay
  through it without it learning who; every save posts all four options, so
  one card never resets another. An admin sees how many visitors relay that
  way (`anonymous_relays`, `relay-visitors`), even behind a NAT. Tests in
  `RelayOptions.test.tsx`.
- `NatBadge.tsx` - the top bar's amber "Behind NAT" badge, drawn only while
  `ClusterView.relayed_peers` is not empty: a peer reached through a relay that
  carries the traffic because the hole punch it coordinated did not close.
  Behind a NAT whose hole punch worked it draws nothing. It took the place of
  the node's short id. A click opens a `Modal` naming those machines and their
  relay kind, explaining the relay detour (public relays cap it at about
  2 MB/s), why it makes the pipeline slow and how to give the machine a direct
  path: IPv6, router port forwarding (this node's P2P and endpoint UDP ports,
  `p2p_port` and `p2p_port + 10000`) or UPnP, and the firewall. Tests in
  `Topbar.test.tsx`.
- `HttpsCertificatePanel.tsx` - "Node certificate" on Preferences, every
  profile: whether this computer trusts the node's local CA
  (`GET /api/ui/tls/ca`), its fingerprint, a refusal remembered from the
  desktop app's prompt, the `.crt` download (`/api/ui/tls/ca.crt`, fetched
  with the session and saved as a blob), "Install on this computer"
  (`POST /api/ui/tls/ca/install`, only when `can_install`, i.e. the request
  came from the node's own machine) and the manual steps per system and for
  harnesses. Tests in `HttpsCertificatePanel.test.tsx`.
- `AdminAuthorityPanel.tsx` - Readable authority roster for the principal,
  secondary admins and promotion chain. It exposes promotion and demotion
  controls only when the presentation contract says this viewer is
  the principal; refusal states remain explicit. Inference nodes are left out
  of the promotion candidates (the node refuses them as well).
- `DemoMode.tsx` - a visit to a demonstration node (`lib/session.ts`
  `isDemoUser`, the node's `backend/demo_slots.rs`): `useDemoSeat` polls
  `GET /api/ui/demo/session` (5 s queued, 30 s seated; a 401 means the time
  ran out and returns to sign-in, which shows `DemoExpiredNotice`);
  `DemoQueue` replaces the whole shell while queued (position, people
  waiting, estimated minutes); `DemoWelcome` opens once per seat; `DemoClock`
  is the top bar's countdown beside the quota; `DemoNetwork` is the read-only
  current-network listing `App.tsx` routes `/config/network` to for a visitor.
  `App.tsx` also moves the first landing on `/` to `/pieces`: a visit gets
  the operator's desktop read-only (wallpaper, dock, windows; `piecesEnabled`
  is true for a demo visitor, false only for a provider sign-in outside a
  demonstration), and `pieces/DemoChatWindow.tsx` opens the Chat there as a
  window once per visit (a `sessionStorage` mark, so a closed window stays
  closed; full screen mode switches to tiled first). Dock order and
  "Keep in Dock" stay in the browser; the node refuses every write. Plugins, Whole
  models, Slice and Shards hide their actions for a visitor
  (`isDemoUser()`); the node refuses them anyway. A visit also opens
  (`lib/session.ts` `DEMO_USER_ROUTES`) Networks with no add, share, join,
  leave or remove action and a quick setup whose last step cannot save
  (`NetworkQuickSetup` `readOnly`), the network Chat with text only (no file,
  no typing signal), Deploy with Deploy disabled (`demo.cannotDeploy`), History
  read-only (latest deployment only), and Settings > Appearance (wallpaper
  switched for this browser only, no upload or delete).
- `Topbar.tsx` - Sticky header: `NodeChip` (the network this machine is in,
  from `NodeInfo.network_name` and linking to `/config/network`; then
  `ConnectionBadge` on a member; then hostname,
  the `NatBadge`, peer count (the layer coverage is not drawn); a machine alone in a network named
  after it shows only the network badge; the peer count with the coverage is
  the operator's summary and is not drawn for a `visitor`, whose cluster view
  the node narrows on purpose (`Network::hides`), so it would read as a network
  of one machine - what that member has there is `ConnectionBadge`; below `md`,
  a phone or the macOS menu-bar panel, those badges fold into one Info icon,
  `NodeChipButton`,
  that opens them in a popover like the bell's), no profile icon (the machine is always its own network's admin; a role held in a joined network is the networks menu's), the macOS button of
  the larger window, `UsageButton` (a gauge icon drawn only when
  `GET /api/ui/quota` says `configured: true`, i.e. this node has a budget set
  for it, with an amber/rose dot near or over a ceiling; a click opens a
  popover like the bell's with each plan's spend and when it turns over, the
  reset credits and a link to `/config/usage` to reset or ask for more; the
  drawing is `QuotaParts.tsx`, shared with that screen) and the bell (`Notifications`), no longer drawn in the bar (`UsageButton` is unused since): on every screen size the date and time (only the time below `sm`) at the end of the bar open `pieces/NotificationCenter.tsx`, full width on a phone, a column of translucent widgets (`.pom-widget` in `index.css`) over the right edge - the language and the theme (`PreferencesWidget`, which took them off the desktop bar), usage as rings (`QuotaWidget`), the bell's activity (`Notifications variant="center"`, drawn only when it has items, which also reports the unread count to the button) and the apps running in the background - those with no screen, and the `surface: "service"` plugins that stay off the dock (`BackgroundServicesWidget`, which left the Pieces desk); the panel is portalled to `document.body` because the bar's backdrop blur would contain a fixed child. The network badge opens POM Cloud (`/public-networks`), as a window outside full screen mode. The `Este nó` ("This node") button is not
  rendered.
  Mobile drawer renders `SidebarContent` inside an animated
  panel whose fixed backdrop unmounts synchronously when navigation closes it,
  so an invisible exit layer never blocks the next hamburger click. The action of
  leaving the network is not exposed in the menu.
## Chat states and notifications

- `ChatWaitingLine.tsx` - the Chat's line between sending and the first
  token: pulsing dots and a message that rotates (`lib/chatWaiting.ts`), with
  the "starting our engines" set while the deployment wakes from idle. It is
  not drawn while the model is thinking, which has its own line.
- `Notifications.tsx` lists the network notices (`useNetworkNotices`,
  `GET /api/ui/memberships/notices`: a network's admins changed its
  settings, the deployments this machine may see, or whether it may use the
  models), unread until the bell opens and dismissed per browser
  (`lib/networkNotices.ts`), each with Timeline opening
  `NetworkJournalDialog`, rendered outside the popover so it stays open.
- `Notifications.tsx` lists the memberships a network ended
  (`MembershipsView.ended`: banned, or a visitor's approval expired after a
  day unseen), with "Ask again" (to `/networks`) for an expiry and Dismiss
  (`dismissEndedMembership`).
- `ConnectionStatus.tsx` counts visitors apart (`connection-visitors`, from
  the node's `visitors`): they are not machines of the network.
- `ConnectionStatus.tsx` - `ConnectionBadge`, on every member (worker or
  visitor), never on an admin or a node off the network (`standalone`): an
  amber "Connecting…" with a spinner while `useConnection` says `discovering`
  or `authenticating`; once connected, how many machines of the network it
  sees (lime, amber when no admin is among them) or an amber "Network out of
  sight" when it sees none. Shown in the `Topbar` and on this machine's row of
  the Networks screen. Tests in `ConnectionStatus.test.tsx`.
- `MissingPiece.tsx` - the puzzle screen (`compact` shrinks mark, puzzle and
  title for a card inside a screen, as on the Networks discovery-off card), `variant="paused"` for a stopped
  on-demand plugin (fourth piece grey, dashed, with a pause sign), `variant="loading"`
  for a plugin screen still opening (fourth piece hovering over its slot, and the
  whole assembly faster because the host opens the screen within a couple of
  seconds), `variant="failed"` (fourth piece in its slot, rose and still) and
  `variant="done"` (fourth piece dropped into its slot) for `PluginLoader`, and, by default, the Chat's screen while the network serves no model:
  an SVG 2x2 puzzle whose three pieces (`piecePath`, knobs that agree on
  shared edges) fly in and lock, leaving the bottom-right slot empty and
  pulsing, under the POM mark (art per theme), over a title, a
  detail and the caller's actions (the Chat's next steps and links).
- `ChatHero.tsx` - the Chat's opening screen over an empty conversation: the
  site's POM mark for the active theme (`assets/pom-mark-dark.png` /
  `pom-mark-light.png`), which rises from below after a pause and then
  breathes, followed by the line that opens the initials "P O M"
  into each of `POM_PHRASES` and closes back, and the `.pom-login-link`
  nodes; styles `.pom-chat-hero*` in `index.css`. Under reduced motion it
  holds PIECE OF MIND open.
- `Notifications.tsx` - The activity bell: a plugin notice with
  confirmation buttons (`notify.actions` from a plugin's own process) shows
  them until answered (`POST /api/ui/notifications/:id/answer`; a 409 means
  another tab answered or it expired) or expired, then "Answered: <label>" or
  "No longer takes an answer" (`PluginBridge` marks the notice answered when
  the node's `notification.answer` arrives). Its footer has icons for Transfers and, with the
  Hugging Face plugin, its Downloads tab (`?tab=downloads`), and "Clear all",
  which dismisses what needs no answer (finished jobs, plugin notices, ended
  memberships, the default-password notice). It also carries the default-password
  notice (once per start of the node, `lib/defaultPasswordNotice.ts`; it
  replaced the fixed `DefaultPasswordNotice` banner), counts running slicing jobs
  (`useJobs`), transfers worth notifying (`useTransfers` +
  `isWorthNotifying`) and pending offers (`useOffers`), and shows progress bars
  inside the popover. Jobs, transfers and offers are not polled on a
  `visitor`, whose node refuses `/api/ui/jobs` and every `/api/transfer` route. Offers can be accepted/rejected right there
  (`POST /api/transfer/offers/:id/accept|reject`). It also lists admission
  (`lib/admissions.ts`): for the network's admin, each machine asking to join
  with its role, direct or relayed connection, latency and hardware, and
  "Open the conversation", which goes to `/network-chat?lobby=<node_id>`:
  the decision is taken in that thread, not in the bell; for a candidate, the answer to its own requests, with
  "Join now" when approved. All state is read back from
  the node, so a reload in the middle of a transfer shows the same bar.
  It also renders the pending plugin confirmations
  (`usePendingPluginConfirms`, `lib/pluginInbox.ts`) with Aceitar and
  Recusar (Accept and Refuse); answering resolves the plugin's `notification.confirm`. Plugin
  notices (`usePluginNotices`) are message-only rows that count as unread
  until the bell opens, then get marked read and can be removed. Node-to-infer changes are amber notices without
  action buttons.
  Finished jobs (a deploy, a slicing run; not a model download, whose panel
  has its own outcome) stay with their outcome for `RECENTLY_FINISHED_MS`
  (`lib/finishedJobs.ts`): unread until the bell opens, removable with an X,
  both remembered in `localStorage`. Before, a deploy that ended between two
  polls left the badge at (1) and the tray empty.
  `DeployProgressModal.tsx` - the window the Deploy screen opens on the job it
  started (or on the running one the node names in a 409 `deploy_in_progress`):
  its steps and progress, then ready or failed with the reason; Close leaves the
  deploy running, Switch to dashboard goes to `/`.
  It lists **both directions** - an upload icon for `sending`, a download icon for
  `receiving` - and also the **recent outcome**: completed, failed and refused
  stay in the bell for `RECENTLY_FINISHED_MS`. Before, it only showed what was
  underway, and the result vanished the instant it happened: whoever was receiving
  saw the bar move and then nothing, whoever was sending saw no notice of acceptance nor of
  refusal. A finished transfer draws no bar (a bar stopped at
  100% suggests it still moves), and the node's `detail` is shown
  as it arrived. A slice's title is **model + layer range**
  (`transferLabel`), with the short sha256 as a secondary identification beside it:
  the notification showed the hash, which says neither which model it is nor which piece it
  carries. In an offer, what is offered is the title and who offers it is the subtitle - the other way
  around, the layer range was exactly what the ellipsis ate.
## Cluster visualizations

- `PipelineRail.tsx` - the cluster as the path a request takes: `PipelineRail`
  draws peer cards in execution order connected by `Conduit` wires labelled
  with the layer boundary the hidden state crosses; `LayerRibbon` is one tick
  per layer colored by owning peer, exposing coverage holes. `pipelinePeers`
  lived here until 5423852 and now comes from `../lib/networkPeers` (the rail
  imports it); only `trackOf` (the repeating color palette, `TRACKS`) is still
  exported, reused by `PeerDetailCard`, `Dashboard` and `DeployModel`.
  Currently rendered hidden on Dashboard.
- `ModelNetworkCanvas.tsx` - pans and zooms like `DeployNetworkCanvas`, through
  `lib/usePanZoom.ts`: the map is translated, never scrolled, so dragging its background
  (`dashboard-map-scroll` or `data-map-background`, never a card or a button) moves it
  anywhere, past every edge, and the wheel or trackpad pinch zooms around the pointer,
  40% to 160%; a card drops wherever it is let go, with no bounds. The toolbars,
  the legend and the properties button stay on the section, outside the moving map.
  Each machine card also shows the measured TPS of
  decode and of prefill (`machine-tps`, from the `peer_perf` of
  `/api/ui/chat/telemetry`) as badges (`speed-decode`/`speed-prefill`)
  colored by `rateSpeed` (`../lib/peerSpeed`): the ratio to the fastest slice of the same model
  (green >= 75%, amber >= 40%, red below), neutral
  when only one slice was measured; without a measurement it says "velocidade não medida" ("speed not
  measured").
  Each card can be minimized (`machine-compact-toggle`; name, state,
  range, badges and one VRAM line in `COMPACT_CARD_SIZE`), and the bar's
  `cards-compact-all` button minimizes or expands all of them and clears the
  exceptions; the state lives in `readCardModes`/`writeCardModes`. Edges,
  `autoLayout` and the drag limits use each card's real size, and
  "Organizar" ("Organize") records only what was dragged, so the arrangement recomposes when
  the cards change size. The `PipelineGatewayNode` is a small, draggable card (its position in
  `GATEWAY_LAYOUT_ID`, in the same map as the machines;
  without a drag it follows the last stage): it shows the cost per token, the tok/s and the relay
  warning; the `pipeline-gateway-open` button (or the double click) opens the window with the
  summary, every route (`pipeline-route`) leg by leg, the return mode and the legs by relay. On the
  deployment map it stays
  fixed. Each route's total is the backend's `total_ms`
  (`pipelineRouteTotalMs`): the network in the return mode the planner would choose plus the
  compute of one token, with the equivalent tok/s (`pipeline-throughput`) and the
  network/mode/compute split of the best route (`pipeline-route-breakdown`). The
  interface never sums the legs: that would count whole round trips of each
  edge. The edges' RTT labels come from the planned routes, identical on
  any node. An edge with `relayed` (a tunneled path through a relay) turns strong
  orange (token `--relay`, `stroke-relay` dashed), and the
  `RouteRttLabel` swaps the transport for "RELAY" with an information icon and the
  explanation in the `title`; if the best route has `relayed` or
  `relayBypassedByRing`, the gateway shows a compact line
  (`pipeline-relay-warning`, full orange when the outbound goes through a relay,
  outline when the ring avoids the return relay) and the icon opens the
  `pipeline-relay-popup` card (it closes with Esc, an outside click or the X) with the legs by
  relay, whether POM bypasses it through the ring and how to improve it.
- `ModelNetworkCanvas.tsx` - a machine whose peer announces a role gets a
  badge: "Prefill first" (`prefill`) or "Prefill/Decode" (`shared`, the
  other machines of a whole model on several); the prefill machine heads the
  layout, the backend's candidate edge prefill -> the others is drawn, and
  the gateway sits after the other machines.
- `ModelNetworkCanvas.tsx` - the main operational view: an SVG graph with
  pan/zoom of nodes (range cards with grouped RAM/load/VRAM meters,
  followed by the compact temperatures when there is a GPU) and curved edges, guided by
  `graphFromCluster` (`../lib/networkGraph`). Edges have three states via
  `edgeStyle` (principal / paralela / inativa - principal / parallel / inactive) from `cluster.routing_edges` and
  `cluster.candidate_edges` (replicas = ready alternate routes). Positions are
  persisted per model-deployment key through `../lib/networkLayout`
  (`readPositions`/`writePositions`/`clearPositions`/`fallbackPosition`/
  `deploymentLayoutKey`), drag-restrained to the canvas. Double-clicking a card
  opens the machine's details in a window: `NetworkNode` guards the gesture
  with `isControlTarget` (a click that lands on a `button`/`a`/`input`/etc is
  not a click on the card), and `detailNodeId` stores the `node_id`, not a peer
  copy, so the window shows fresh numbers when the cluster list refreshes
  under it. Exports `edgeStyle` and `isControlTarget`. That gesture is gated by
  `canSeePeerDetails` (`../lib/access`): outside `admin` the card takes no
  `onOpen`, so it neither opens the window nor advertises a double-click in its
  `title` - the same rule that removes the Details tab and its view switch from
  the Dashboard. The graph also renders directional RTT badges using the same
  label component as the deploy map. The cluster coverage badge is an admin
  summary; node and infer profiles use their own model and slice data instead.
  A missing peer load stays visibly unknown in the card meter and is never
  rendered as zero. The selected pipeline is drawn only forward; a virtual
  `Gateway` is placed after the last layer stage (until dragged) and receives
  the return-leg arrow. Its window lists every complete deployed route,
  including the return leg, ordered by time per token and then node ID. The
  card uses the least-cost route for the headline; an absent leg remains
  unknown and is never treated as zero. An observed execution cost still
  includes peer compute when that measurement exists.
  When the Dashboard has an active deployment, its properties toggle is a
  compact icon button inside the map's upper-right control area, next to the
  zoom and Fit controls; the dashboard toolbar remains reserved for cluster
  status and actions.
- `ModelNetworkCanvas.tsx` / `PeerDetailCard.tsx` - a machine whose llama.cpp left layers on the
  CPU while it has real GPUs (`warnsLayersOnCpu` in `../lib/layerPlacement.ts`: `engine` null,
  `gpu_kind` nvidia/amd/mixed, `reported_gpu_layers` below the slice) gets an amber `AlertTooltip`
  beside its layer range (`machine-cpu-warning`, `peer-cpu-warning`) saying how many layers spilled
  and what to do. Never on `unified` (a Mac) or `none`, nor under a plugin engine, which reports no placement.
- `RouteRttLabel.tsx` - the shared directional RTT visual badge used by the
  Dashboard map and by the deployment map. On the Dashboard it also identifies the
  effective transport (`HTTP`, `HTTPS` or `QUIC`) observed in the execution; when
  the measurement does not exist yet, it keeps `RTT -` instead of using the tunnel probe.
  `estimated` (a deploy route the admin estimated, `DeployRouteOption.estimated`)
  prints `RTT ~x ms` with the explanation in the `title`.
- `PeerDetailCard.tsx` - The card of one machine, in the same drawing for every
  machine. Each GPU is one tile (`gpu-telemetry-row`: name, VRAM, usage,
  temperature, power). `variant="dialog"` is the Flow window: no frame, larger
  header with the speed badges (`SpeedBadge.tsx`, shared with the canvas),
  named Resources/Deployment sections, `Modal size="xl"` with `titleHidden`. It lives outside `Dashboard` because it shows in two places: the
  details tab stacks one card per machine (`networkPeers` splits the whole
  network into the active deployment first, in layer order, then the rest), and
  the double-click on a Flow canvas card opens the same card in a
  `PeerDetailDialog` window over the `Modal` shell (`size="lg"`). One component
  is what keeps the two surfaces from diverging. `cardRange` returns `null`
  when the machine serves nothing - `hasSlice` reads `model` empty with zero
  `total_layers` as absence, never the range "0-0" - and the card then shows a
  "sem fatia" ("no slice") badge plus `dashboard.noSliceDetail` instead of a range, and does
  not offer "Remover" ("Remove") (`RemoveNode` renders only for `serving && group &&
  range`). `cardRange` falls back to `node.config` when the peer has loaded a
  slice it has not announced yet. `LoadParamsSection` renders the llama.cpp
  context parameters from `health.load_params` (Flash Attention,
  `n_batch`/`n_ubatch`, context, KV sequences, threads, GPU layers, KV cache
  type); it is skipped entirely when the peer's `/health` carries no such
  field, and `flash_attn: null` reads as "I do not know", never as off.
  An unreadable peer has **two** states, and the card separates them: `unreachable` is the peer
  that answered on the announced address and whose read broke (a dead end, a pink
  dot), `rediscovering` is the peer whose addresses all died and whose current address the node has
  already gone to ask for (work in progress, a pulsing amber dot,
  `dashboard.rediscovering`). Temporary IPv6 addresses run on their own, so the
  second state is the common one and it resolves on the next gossip round - showing it
  as a dead end sent the user looking for a defect that did not exist. See
  `docs/subsystems/p2p-network.md`, "The address that stopped answering".
  `PipelineRail` and `ModelNetworkCanvas` make the same distinction.
  A worker that delegated its management to the admins gets a "Delegated"
  badge beside its name (`peer-delegated`).
  `RemoveNode` and `ReleaseSlice` render from here - both in one
  **toolbar at the top of the card**, beside the MTP badge,
  instead of scattered through the footer. `RemoveNode` releases this machine's slice of the model
  and keeps it in the cluster. `LeaveNode` is no longer rendered on the card: leaving
  the whole network is done from the machine's own My Machine screen. The update-and-restart action, development-only, is not
  rendered. The card is dense on
  purpose (`compact` in `Meter`/`KeyValue`, `px-3 py-2.5` sections) so it fits
  on one screen; what is useful without needing to be always visible lives in an `InfoTip`
  (the reason for "no slice", the `gpu_note`, the fit note, the model path, the pid
  and the restarts), and "llama.cpp load parameters" and "Processes on the GPU" are closed
  `<details>`. The metrics' sequence follows the same pattern as the compact card: GPU telemetry
  (usage, temperature and optional watts in one row per GPU), RAM, load and disks. The disks are
  **one meter per mounted partition**
  (`system.disks`), with a fallback to `system.disk` on a node that does not publish
  the list yet. Another member's sample arrives trimmed by its node (this machine's own card is untrimmed and shows
  `SharedSummaryNote`, a lock note under the disks and in the GPU processes, saying only the summary is shared): one volume with an empty
  `mount_point` (labelled `dashboard.modelStorage`) and a `pid` 0 GPU process with no name, the
  total of every non-POM process (labelled `dashboard.otherGpuProcesses`). `PeerPlacement` (internal) is the only part of the card that
  makes an extra call: it mounts only with the machine serving, and the `enabled` of
  `usePeerRuntime` is what prevents one `/health` per card on every Dashboard cycle.
  When the configuration asked for MTP, the same card also shows
  `mtp_ready`/`mtp_allocation`/`mtp_unavailable_reason` from the runtime, including the
  context's measured location and the reason of the attachment failure. The thermal section shows one row per GPU and declares an unknown
  temperature when the driver provides no reading; the power stays
  unknown when the platform does not publish watts.
- `PluginServices.tsx` - what a machine's plugins serve to the network
  (`node.plugin_services`, e.g. Qdrant as the RAG server). `PluginServiceBadge`
  is the badge, toned by status (`compact`: icon only, name and kind slide out on
  hover or focus); `PluginServiceTether` hangs compact badges under
  the machine's card in `ModelNetworkCanvas` with a connecting line
  (`SERVICE_TETHER_HEIGHT` is the room the canvas arrangement leaves for it), and
  `PeerDetailCard` lists them in a Services section. `servicesInUse` picks what
  the Flow draws: with a model loaded, only the inference service that is the
  engine in use, plus a `llama.cpp` pseudo badge when the engine is llama.cpp
  (`PeerView.engine` null). Tests in
  `PluginServices.test.tsx`.
- `MeteringPanel.tsx` - GPU work metering on the Network screen
  (`NetworkSettings.metering`): the principal turns it on or off at run time
  and sets the cycle, grace, samples, challenges, penalty, verifier and plugin
  engine re-execution; it posts the whole network document with only
  `metering` changed and hands the saved document back (`onSaved`) so the
  screen's own draft does not restore the old values. Its Save is a
  `SaveBar`, drawn only while the draft differs. Read-only for anyone
  else; warns when the metering plugin is not active on this machine. Tests in
  `MeteringPanel.test.tsx`.
- `KvCache.tsx` - the KV cache block of `PeerDetailCard`: disk used by the
  machine's snapshot directory (`node.kv_cache`), the host-memory cache from
  `/health` (`cache_ram`) and "Clear cache" with a confirmation, sent to the
  local node with the target `node_id` (`clearKvCache`). Tests in
  `KvCache.test.tsx`.
- `ModelPlacement.tsx` - the "How the model was loaded" section: the layer
  strip (one cell per block, green on the GPU, amber split, grey on the CPU),
  the weight totals per side, where the KV cache stayed and the output head.
  It exports `placementOf`, `isCpuBuffer` and `kvCacheBuffers`. The rule that matters
  lives in `placementOf`: a layer is classified by its **bytes** in each
  buffer, never by the block's `device` - with a buffer-type override (a MoE's experts
  on the CPU) the two diverge, and that is exactly the case the screen exists to
  show. Without `placement` the section says it does not know, instead of
  deriving it from `n_gpu_layers`.
- `AddNodeDialog.tsx` - the "Add a machine to a live model" dialog:
  `POST /api/ui/deploy/node` applies to the target only (no redeploy of the
  cluster). `POST /api/ui/deploy/node/options` is re-read for the selected
  target, so its own slices and whole GGUF are offered instead of a fixed
  cluster plan. When the target holds the whole file (virtual slices) and the
  engine runs stages, the dialog does not ask "whole model or slices": it asks
  which layers the machine serves with a `LayerRangeSlider` that snaps to the
  valid cuts (`layer_cuts` from the options), plus a "Whole model" button; the
  range goes as `kind: "whole"` with `start_layer`/`end_layer`. The machine's whole configuration is edited with the same
  `DeploymentInspector` as the deploy screen, starting from the active version of
  the deployment (`listDeployments`); it is sent as the machine's own `overrides.params`
  and the version keeps its parameters. The K/V cache choices come from the target's
  options (`cache_types`) and are sent as the install values. The machine's engine is
  chosen among the inference services it runs (`services`, from `inferenceServicesOf`):
  llama.cpp, or a plugin's service, which goes as `inference_service` in the same params.
  A service that does not run layer slices offers the whole model only. The inspector
  shows that service's engine settings and its POM settings for this machine, which land in
  `engine_settings` (the values the plugin receives). The node validates the engine with
  `deploy_block` and refuses a slice on a whole-model service (`deploy/node.rs`).
  Overlap is the point - it creates a parallel route - so it is flagged, not
  blocked. The dialog can add a whole-model head to a sliced deployment and
  vice versa. Exports `rangeOverlap` (shared layers between a chosen range and
  existing ones).
  `Dashboard` mounts this dialog and its trigger only for the `admin` profile;
  the server repeats that authorization and returns a clear localized refusal
  for other profiles.
  Re-seeding the two selects happens on the *open* transition only (`wasOpen`
  ref): `Dashboard` rebuilds `peers` on every cluster poll, so an effect keyed
  on those props threw the operator's choice away mid-edit. A second effect
  only replaces a choice that disappeared from the list. The catalog request
  is aborted when the machine changes, and the option select is keyed by kind
  plus `start-end` (`keyOf`), not by array index, so a reordered list cannot
  silently point at another range.
## Joining, guards and destructive actions

- After a join or a leave, `LobbyChat`, `Notifications` and
  `LeaveNetworkButton` reload with `lib/windowFrame.ts` `reloadPanel`, which
  reloads the whole panel even when called from a dock window: reloading the
  window's iframe drew the full shell (the Pieces desktop) inside the window.
- `LeaveNetworkButton.tsx` - The visitor's "Leave network", an icon beside
  the theme switch at the foot of the Sidebar. Same confirmation and act as
  the Networks screen (`POST /api/ui/network/leave`): the node goes back to
  its own network and the page reloads.

- `LobbyChat.tsx` - Chat with a network this machine has **not** joined
  (`docs/subsystems/p2p-network.md`, 6.1). A modal that polls the node every
  3 s (`GET <endpoint>?key=<publisher_key>`) and posts through it; the browser
  never talks to the other network. `endpoint` is
  `/api/ui/network-chat/lobby` on a configured node and `/api/setup/lobby` in
  the wizard, where requests go without a session. Shows each message as
  member or candidate, the principal's refusal codes as sentences, and the
  hardware card the network sees. On a configured node its side panel also
  requests admission (`POST <endpoint>/admission` with the role, limited to
  the network's `accepted_enrollments`; a worker may check "Let the network's
  admins manage this machine", off by default, sent as `admin_delegated`, and asking again keeps what the
  pending request said), shows the request's state and, once
  approved, joins behind a confirmation (`admissionsApi.join`). A `standing`
  approval - the machine was admitted to that network before - is not an
  answer to anything: the panel says it already holds the credentials and its
  button switches at once, and the bell does not list it. A declined request
  shows how many minutes are left before asking again (`retryWaitMinutes`
  over `retry_at`), and the request form comes back when the wait is over.
  Once the request is approved or declined the conversation is hidden and
  only the request side stays: an approval erased the thread on the admins'
  side. Asking again brings it back.
  `layout="page"` fills the hosting screen instead of a window; a back
  button is drawn only when `backLabel` is given (the Networks screen gives
  none: its tabs stay on top and are the way back); `headerActions` adds
  controls at the right of that header. `focusAdmission` puts the focus on the role picker once the
  request form shows. A lobby whose network answers `lobby_disabled`, page or
  window, shows only that notice (`lobby-disabled`): the network refuses the
  admission request as well; the optional
  `onUnavailable` still reports it, though the Networks screen no longer uses
  it. When the network answers `messages_closed` (its Chat is off) the
  conversation column is not rendered: the window, or the full-screen page
  centered, is only the hardware card and the request panel (`lobby-request`).
  A pending request keeps a "Send the request again" button (same role): the
  principal only refreshes a pending record, so the candidate is never stuck
  waiting on an admin who missed it.
  Test: `LobbyChat.test.tsx`.
- `NetworkDeployments.tsx` - a member's list of a network's deployments
  (`GET /api/ui/network-deployments?network=`), as that network's admin
  answers by its privacy settings: those this machine serves a part of, with
  its layers, or every one when the admin opened the list to its role. A
  worker or visitor the list is open to also gets each deployment's `parts`, drawn as a
  strip of node name and layers in layer order (`PartsStrip`, its own part
  highlighted); never an address or the hardware. Drawn on the Dashboard for
  non-admins, whose Flow canvas also draws those parts
  (`useNetworkDeployments`, shared query; `lib/deploymentParts.ts`, which
  marks each `shared_only`): `ModelNetworkCanvas` draws such a card with the
  name, the layers and ready or not (`machine-shared-only`) and a note that
  hardware is shared only with the admins, never a meter reading unknown.
  The query polls every 15 s, and once a minute while no admin answers (503
  `no_admin`). Test: `NetworkDeployments.test.tsx`.
- `NetworkQuickSetup.tsx` - also edits `workers_consume` ("Workers can use
  the network's models"), `privacy` and, with privacy off,
  `deployments_visible_to` (need-to-know workers spec, 12.2-12.3). A
  step-by-step window that publishes this
  machine's own network from the Networks screen, asking the three
  questions of the network settings remodel: who sees it (`listing`:
  private, public; a private network starts on public, the suggestion), name/organization/description/rules/channels,
  who can join (`admission`: closed, ask, automatic; a closed network starts
  on ask) with the accepted roles, how machines connect (`connections`:
  direct, own relays with `worker_relays`, any relay), the location
  (`LocationEditor`, public only) and a review. `quickSetupSteps` drops the
  location off a public network. It saves the whole `NetworkSettings`
  through `POST /api/ui/network/settings`, the same route as Network
  settings, and the node stays the authority. A relay step (this machine's
  `RelayChoices`, suggesting relaying for any network unless the command line
  fixed it) comes before the review only when the internet reaches this
  machine (`canRelay`); the
  relay is posted after the network and only if it changed, and a failure
  there is reported apart (`onSaved(saved, relayFailed)`). Its steps are exported (`SetupSection`,
  `DiscoveryChoices` - with an `extra` slot drawn under the two choices,
  outside their radio group, where Network settings puts the pairing
  window -, `InfoFields`, `AccessFields`,
  `ConnectionsChoices`) and Network settings draws its edit form with them,
  so both ask the same questions the same way. Also exports
  `ENROLLMENT_ICONS` (icon of each enrollment role: `Server` for a network
  node, `MessagesSquare` for an inference node), `LISTING_ICONS`/
  `LISTING_LABELS` (eye-off, globe), which the Networks screen draws
  before each network's name, and `ADMISSION_LABELS`/`CONNECTIONS_LABELS`.
  Tested through `../routes/PublicNetworks.test.tsx`.
- `LanWindowControl.tsx` - "Pairing window", a card of its own under the
  two listing choices of Network settings: "Show on this LAN for N
  minutes" (`LAN_WINDOW_MINUTES`) and "Close now" while open
  (`lanWindowLeft`). Both take effect at once (`onSet`, minutes or 0
  closing it; the screen posts `POST /api/ui/network/lan-window`, principal
  only): they are not part of the form's draft and bring no Save bar. Off a
  private draft listing it is locked with the reason (`lan-window-hint`),
  since a public one is always listed on the LAN and the node refuses it
  there; a listing made private but not saved yet (`savedPrivate` false) is
  locked until the Save (`network.lanWindowSaveFirst`). `noLanAddress` (the machine's endpoint has no
  address on the LAN, `lan_address: false` of `GET /api/ui/lan-discovery`)
  adds an amber line (`lan-window-no-address`): a window would list nothing
  reachable. Tested through `../routes/NetworkSettings.test.tsx`.
- `DiscoveryCard.tsx` - My Machine's Discovery card (admins and workers):
  pkarr, relays and directory hosts from `useDiscovery`
  (`GET /api/ui/discovery`, every 5 s), each outcome as "worked" or "failing
  since" with the host or relay named (`outcomeText`); an admin picks another
  machine (`?node_id=`, forwarded by the node) and the footnote links the
  Logs Discovery source on the same machine. Tests in `DiscoveryCard.test.tsx`.
- `LanNetworks.tsx` - the Networks screen's "On this LAN": the networks
  listed on this local network that this machine is not a member of (name,
  admin count, first LAN address) with "Talk", which opens that network's
  lobby. Tested through `../routes/PublicNetworks.test.tsx`.
- `LobbyHardwareCard.tsx` - The hardware a lobby candidate declares: hostname,
  OS, CPU threads, RAM and GPUs with VRAM. Same facts the Dashboard card opens
  with, without live usage, because nobody measures a non-member. Used by
  `LobbyChat` (own card) and by the lobby tab of `routes/NetworkChat.tsx`.
- `Confirm.tsx` - Two exports. `Modal` is the shell (veil + panel + header +
  footer) rendered via `createPortal` straight into `document.body`. The portal
  is not preference: `position: fixed` stops being relative to the viewport when
  any ancestor carries `transform`, `filter` **or** `backdrop-filter` - that
  ancestor becomes the containing block. The top bar and the Dashboard header
  have `backdrop-blur`, so dialogs opened from there were centered inside a
  ~76 px strip, title off-screen (measured at `y = -66` on a 2029 px viewport).
  `Confirm` is the question wrapper on top of `Modal` (Escape cancels, `cancelLabel` renames its Cancel, `busy`
  disables both buttons, `tone` selects primary/danger); the split exists
  because not everything in a modal is a question - the undeploy report window
  reuses the shell and has no "cancelar" ("cancel"). A window can open another window (the
  "Sair da rede" ("Leave the network") confirmation is born inside the details window), and all of
  them listen for Escape on the `document`, so `Modal` keeps a module-level
  stack of the open ones (`openModals`, keyed by `useId`) and only the top one
  answers Escape; without it one Escape closed both. `size` picks `md` (a
  paragraph), `lg` (a whole panel, for `PeerDetailDialog`), `xl` or `full`
  (nearly the whole window, the Networks screen's full details); the panel is a
  flex column capped at `max-h-[calc(100vh-2rem)]` whose body scrolls
  (`min-h-0 flex-1 overflow-y-auto`) instead of the old `max-h-[70vh]`.
- `LeaveNode.tsx` - Take **one** machine off the network. Not rendered by any
  screen today (the machine card dropped it); kept with its test for a future caller. Same act as the top bar's "Este nó › Sair da rede" ("This node - Leave the network"), but that one
  only ever detached the machine the panel is open on; reaching each machine's
  own interface to switch it off was a detour, so the request goes to the local
  node with the target's `node_id` and it forwards (`POST /api/ui/leave`,
  `webui::forward_leave`). `isSelf` sends `{}` (local, no relay). Explicit
  confirmation because re-entry happens from that machine's own `Rede` tab ("Network"), not
  from here.
- `UndeployPipeline.tsx` - The inverse of "Implantar na rede" ("Deploy on the network"): take the whole
  pipeline out of service at once via `POST /api/ui/undeploy` (`{group}`), the
  counterpoint to the per-machine `ReleaseSlice`. "Descarregar modelo" ("Unload model") only ever
  freed one box, and undoing a four-machine deploy was four visits to four
  panels; a machine left behind keeps RAM/VRAM busy and serves nothing, since
  the pipeline only plans with closed coverage. Two promises to the operator:
  ask before acting (naming each machine and its layer range) and report
  machine by machine - a peer that did not confirm still holds its memory, and
  the report shows `released: false` with the reason instead of a rounded-up
  "pronto!". Nothing is deleted from disk (`undeploy_endpoint` in `deploy/node.rs`).
  `Dashboard` renders it only for the `admin` profile, while the backend is the
  final authority and its refusal text is shown as it arrives.
  Renders both a `Confirm` and a result `Modal` (no cancel). `inProgress`
  (with `label` and no targets) is the deploy still starting: the Dashboard
  draws it from a running `deploy` job's `deploy_id`, and the node stops that
  deploy before releasing anything (`cancelled` in the report). `RemoveNode` stays
  separate and keeps the per-machine button available to every profile.
- `ErrorBoundary.tsx` - Class boundary placed around the routed page in
  `App.tsx` (the chrome survives a broken screen). Clears on `resetKey` change
  (the route path); `fallback` lets the chrome collapse to a line; retry button,
  a reload-the-page button (the only cure for a lazy screen whose module failed
  to load: `lazy` rethrows the cached rejection) and the error message in a
  `<pre>`.
## Brand and machine marks

- `Logo.tsx` - `LogoFull` draws the lockup from `brand.logo[theme]`: two arts,
  one per theme, which is why it needs **no plate behind it** - each theme gets
  art drawn for its own ground. The dark one is derived from the light one by
  `scripts/derive-dark-logo.py` (luminance of the flat teal wordmark mirrored,
  brain illustration untouched) until hand-drawn art exists; replacing
  `assets/brand/pom-logo-dark.png` is the whole change. `variant` is only about
  filling: `"card"` pads (setup screen), `"band"` fills edge to edge (the
  sidebar header, which is the band). `LogoMark` (the real artwork, `<img>` from `/brand/`, served as a static asset because it is a detailed raster shown small) + `Logo` with wordmark. Name, tagline and image URL all come from `lib/brand` (`brand.json` at the repository root), never from literals here; callers size it through `size` only, so sidebar, setup screen and tab icon follow one source. The mark carries its own glow on transparency, so it gets no plate behind it.
- `PlatformIcon.tsx` - Windows, Linux and macOS marks drawn inline in
  `currentColor` (lucide has no brand icons), each with its name as the
  accessible label and title. The Plugins cards use them for the systems a
  plugin publishes builds for.
- `MachineIcon.tsx` - `machineKind(system)` classifies a machine from its
  `SystemLoad` (nvidia GPU box, Apple Silicon Mac, Windows, Linux) into a
  label/icon/accent color; `MachineIcon` renders it. Reused by Dashboard,
  NetworkSettings and PipelineRail to make a heterogeneous cluster readable.
## Slice and node actions

- `ReleaseSlice.tsx` - "Give this machine's memory back": probes
  `GET /api/ui/release/candidate` to say truthfully whether another machine
  picks the slice up (or the layers go down), then `POST /api/ui/release`. Only
  rendered on the machine's own card - the node owns its memory.
- `RemoveNode.tsx` - Take a machine out of a live model without touching the
  others: `removeNode` (`../lib/api`, `POST /api/ui/deploy/node/remove`), with a
  confirmation that distinguishes "loses a parallel route" from "these layers
  go uncovered". Exports `layersLeftUncovered` and `rangeText` (compact range
  rendering), computed the same way the node does.

Key logic carriers:

## Key symbols of the shared primitives

- `ui.tsx:Button` (ui.tsx:100) - the single button primitive: variant/size/
  loading/icon, `active:scale` press feedback, disabled while loading. Every
  other component here builds on it.
- `ui.tsx:ErrorState` (ui.tsx:369) - turns any error into a panel with a
  localized title; the message itself is the node's English text.
- `Markdown` (Markdown.tsx:32) - `memo`ized so unchanged message bubbles do
  not re-parse their transcript during a stream; the active answer is published
  at a 50 ms cadence by `ChatSessionProvider`. Fenced-code detection decides
  inline vs block + copy button.
- `nav.ts:NAV` (nav.ts:40) - the source of truth for the menu, its order and
  its routes; the section that is "its own entry" (`/deploy`, deploy) is a
  deliberate first-class navigation item, not a leaf under the Models section.
- `networkPeers.pipelinePeers` (networkPeers.ts:13) - execution order: peers
  on the active model sorted by start layer (falls back to all peers);
  `Dashboard`, `PipelineRail` and `ModelNetworkCanvas` derive "the pipeline"
  from it. Moved here from `PipelineRail` in 5423852.
- `PipelineRail.trackOf` (PipelineRail.tsx:38) - the per-index color cycle used
  to keep a peer's color consistent across rail, ribbon, and deploy rows.
- `ModelNetworkCanvas.edgeStyle` (ModelNetworkCanvas.tsx:25) - encodes the
  three edge states (principal = aqua arrow, paralela = solid iris, inativa =
  dashed faint) that make replicas legible.
- `ModelNetworkCanvas.isControlTarget` (ModelNetworkCanvas.tsx:69) - the
  double-click guard: a gesture that landed on a control is not a gesture on
  the card, so opening details never becomes a trap for a future button.
- `ModelNetworkCanvas.beginDrag`/`drag` - pointer capture drag shared by
  machine cards and the gateway, keyed by layout id and clamped by card size;
  a pointer that starts on a control is left to the control. Positions are
  persisted on every move (`writePositions`).
## Deploy-time views and inspectors

- `AudioDeployStudio.tsx` - the Deploy screen's "Audio model" mode
  (`?mode=audio`), with the Pipeline/Image/Audio mode bar on the left of a top bar like the image studio's (the title moved into the panel): a whisper file of the network (`GET /api/ui/audio-machines`,
  identity name + size), a name and the machines, each with a device select
  (Automatic, one of its GPUs, or CPU; sent as `devices`, `devicesOf` leaving
  Automatic out), deployed with `POST /api/ui/audio-deploy`; `deviceLabel`
  names a replica's device on the map and in the table. `AudioDeploymentsTable` is the Deployments
  screen's audio rows; both it and the Dashboard undeploy through
  `AudioUndeployButton` (the same outline PowerOff "Undeploy" as the LLM and
  image ones), behind a `Confirm` naming the machines.
- `AudioPipelineMap.tsx` - an audio deployment on the Dashboard (`audio:<deploy_id>`
  chips, `audioModelId`/`deployIdOfAudioModel`): the shared model bar, then one
  `ServingMachineCard` per replica with its state, device and calls in flight.
- `ServingMachineCard.tsx` - a machine serving an image or audio component,
  drawn like the LLM map's card (`ModelNetworkCanvas` exports `Meter` for it):
  VRAM, memory and load meters and one temperature row per GPU, from the
  cluster peer. `ImagePipelineMap` and `AudioPipelineMap` use it, so the three
  model kinds show a machine the same way.
- `ImagePipelineMap.tsx` `ModelChips`/`ModelKindIcon`/`chipKind` - the model
  bar of the image and audio maps; every chip carries its kind's icon (text,
  image, audio), and `ModelNetworkCanvas`'s own bar draws the same icons
  (`extraModels[].kind`). `AudioModelTable` is the Models
  screen's Audio tab: the whisper files joined by name + size
  (`audioCatalogOf`) with their machines, every machine's for an admin
  (`/api/ui/audio-machines`), this machine's otherwise (`/api/ui/audio/files`).
  Tests in `AudioDeployStudio.test.tsx`. Contract: `docs/subsystems/audio.md`.

- `ChatTemplateDialog.tsx` - the deployment's Jinja chat template editor
  (`RuntimeParams.chat_template`), opened from the inspector's "Chat
  template" row (llama.cpp engine only). Empty keeps the GGUF's template;
  "Load the GGUF's template" reads it through `POST /api/ui/model-chat-template`
  from the machine named by the inspector's `chatTemplateSource` (the deploy
  screen passes the chosen model's `WholeModelEntry.origin`, the redeploy the
  primary node's `source_model_path`). Read-only in the version views.

- `DeployNetworkCanvas.tsx` - in a prefill/decode split (a whole model on
  several machines, each row with its `inference_role`), the prefill
  machines are a stage of their own before the decode ones (`stagesOf`,
  `roleOf`), so the principal edge goes Prefill -> Decode and the gateway sits
  after the others. `DeployModel` lets a service that declares
  `inference_role` take a second machine for a whole model, with the default
  role (the node turns it into `shared`); the role of each machine is edited in
  the POM settings card (`DeploymentInspector` `machineRoles`, one row per
  machine), never in the machine card. Back to one machine, `DeployModel`'s
  `rows` drops the row's role, so the deployment's role the inspector shows
  is the one deployed.
- `LayerRangeSlider.tsx` - two thumbs on one track picking a layer range of a
  whole model: the track is in layers so a thumb moves smoothly, the range it
  reports snaps to `rangeBounds` (0, each valid cut + 1, the layer count, drawn
  as ticks) and the thumb settles there on release; the Deploy Studio's
  Machines tab uses one per range. The mouse goes through one layer over the
  whole track (a press takes the nearer thumb and drags it with pointer
  capture); the two range inputs under it serve the keyboard and screen
  readers only.
- `ModelPresence.tsx` - `FilePresence` is the generic card foot for a file a machine lacks (`source`, `missing`
  text; `mayDownload={false}` on a worker that did not delegate its management hides **Download here**
  and says why); `ModelPresence` wraps it for the model, and the studio uses it for each `mmproj`/`mtp` entry of
  `DeployPlan.copies` aimed at that machine, with the source from `fileSourceOn` (`lib/wholeModels.ts`).
  The foot of a machine card (`DeployNetworkCanvas` `cardFooter`) when the
  machine lacks the selected whole model: its running download from `useMachineDownloads`, or
  **Download here** (the `WholeModelEntry.source` repository, file and split parts, sent with
  `nodeId`) and **Rescan** (`rescanModels(nodeId)`, then the cluster catalog refetches).
- `DeployNetworkCanvas.tsx` - the compact, deploy-time topology view. It
  reuses the visual contract of the `ModelNetworkCanvas`: the dotted background, machine
  cards, `autoLayout`, positions persisted per fingerprint, pointer drag,
  zoom, Fit, Organizar (Organize) and Redefinir (Reset). Cards already on the map do not
  repeat the bottom strip; dragging or double-clicking an available peer
  adds it to the preferred set and makes the card appear on the map. The plan is still the source of
  truth: stages are identified by the range, not by the node, and `route_options`
  draws only bridges between consecutive stages, with
  principal/parallel/inactive paths and a directional RTT; the geometry anchors the origin and the
  receiver on the sides that face each other, including when the receiver is on the left;
  the canvas also filters
  old answers that try to skip a stage. The bottom strip keeps
  accepting dragged peers to recompute the suggestion. A card's `X` removes every range of that peer from the selection
  and returns it to the bottom strip. If the backend does not publish an edge, the canvas
  leaves that edge's RTT absent instead of copying the measurement of the destination node; the
  card can still show the local RTT announced by the machine itself. Exact replicas may appear stacked in
  the same column. In whole-model mode, the first machine takes the whole file and the others enter without a range
  (an inference service keeps the map to one machine); in Tensor mode, the map limits the available ranks. The in-flight load
  of the card comes from the machine's own live report; when that report
  does not arrive, the meter shows unavailable and does not invent zero.
  `DeployModel` computes `mapNodeIds` once and passes that same population
  to the cards and to the primary/workers selectors; pre-sliced TP accepts
  a mapped worker without the local rank, while whole-model TP demands the local
  GGUF. The Tensor card exposes the accessible action of marking a primary, removing the
  same node from the workers.
  An absent GPU shows a static track with the text `sem GPU` ("no GPU"), with no
  indeterminate bar. When the plan carries `machine.capacity` (a post-deploy projection
  coming from `/api/ui/deploy/plan`), the card swaps the single GPU bar for one
  `GpuProjectionBar` per device: the fill = the projected use
  (`vram_projected_mb / vram_total_mb`), a tick = the use right now, pink when
  the projection goes past the board, with an `AlertTooltip` listing the numbers when
  `!fits`. Without `capacity` and with an assigned range, the bar says "projection after the
  copy". Only a card the operator dragged keeps a stored position, per
  topology (`layoutKey`: machines and ranges); every other card follows the
  arrangement, recomputed when a machine or a range changes, so a machine that
  gets a range moves into its pipeline column without Reset (the old merge kept
  the spot it had before, and the map stayed tangled). Organize drops the
  dragged positions too. Test: "moves a card to its pipeline column once it
  gets a range, without Reset". `deployLayout` spaces columns and replicas
  wider than the Flow (`DEPLOY_GAP_X`/`DEPLOY_GAP_Y` in `../lib/networkLayout`).
  It lays out and links the machines as the Flow does: `autoLayout` columns by
  depth in the layer chain, so the heads (layer 0) share the first column,
  stacked, and an edge goes from a range to every range starting on the next
  layer (never head to head); the answer leaves from the machines on the last
  layer. `machineBounds` is the machine's own first and last layer (it used to
  clamp the start to 0, which put every machine in the heads' column). The
  card is the slim deploy card (`DEPLOY_CARD_SIZE`): the name, its ranges next
  to the X, GPU and RAM - no load, no RTT line. The toolbar, the legend (by
  starting layer, machines joined by `|`) and the route chips sit on the
  section, outside the area that scrolls (`deploy-map-scroll`), so they stay
  put. Shift+click toggles the card's mark (`markedNodeIds`/`onToggleMarked`)
  instead of inspecting it. Pan and zoom come from `lib/usePanZoom.ts`:
  dragging the dotted background moves the map freely, past every edge and with
  no scrollbar (a gesture that starts on a card, button or field keeps its
  own); the wheel and the trackpad pinch (a wheel with ctrlKey) zoom around the
  pointer and the zoom buttons around the centre, 40% to 160%; Fit, Organize and
  Reset bring the view back to the origin at 100%. A card drops wherever it is let go. The separation exists because this graph
  represents a deployment that has not been applied yet.
- `SidecarPicker.tsx` - the vision projector / MTP draft picker shared by the
  three screens: a select naming each compatible file with its size and
  machines, and below it one line (size and machine count) with "More info",
  which opens a window with the full name and the path on every machine - the
  per-machine list used to fill the inspector. On the deploy screen it also says whether the target already has
  the file, copies it from another machine, or why it cannot. `sidecarOptions`
  builds the options from the cluster catalog with the backend's
  compatibility rule.
- `GuideDialog.tsx` - a Documentation guide (`?guide=`) opened in a `Modal`
  (`size="xl"`) next to the fields it explains. Nothing in it navigates away:
  a reference link (`deep`) opens that document inside the dialog (loaded on
  demand from `src/docs/`), with "Back to the guide". `GuideHelpButton` is the
  round "?" button a section heading uses.
- `SidecarLinkEditor.tsx` - the model's vision / MTP link, edited in a window
  (Models) and saved on the principal through
  `POST /api/ui/model-sidecar-links`; read-only outside the `admin` profile.
- `EngineSettings.tsx` - draws the settings an inference service's engine
  publishes (`PluginService.settings`) in the interface's language: one row
  per setting, an empty field or "Engine default" keeps the engine's default,
  and the values go to `RuntimeParams.engine_settings`. Mounted by
  `DeploymentInspector` when a plugin's inference service is chosen. The POM
  settings that service declares (`PluginService.pom_settings`:
  `prefill_max_inflight_chunks`, `hidden_state_dtype`) are not in that card:
  the inspector draws them in a separate "POM settings" card below it, like
  under llama.cpp, when the slices cross machines (`showHiddenStateDtype`).
  `inference_role` (the prefill/decode split of a whole-model machine:
  prefill and decode, or prefill first, `RuntimeParams.inference_role`) is the opposite:
  that card draws it only when the model is not split across machines. A
  setting the service publishes with `placement: "pom"` (the Strata's
  `session_save`) goes to that same card in both modes, whole model and slices,
  and is not in the engine's card. A service that declares none has no such card.
  A service that declares `cache_types`, `batch` or `sampling` (the Avalon
  engine) gets the "Default settings" card of llama.cpp for those groups -
  context, sessions, `n_batch`/`n_ubatch`, the sampling knobs (`SAMPLING_KNOBS`)
  and seed, the K/V cache types and idle unloading - and its own card
  ("<name> settings") keeps only the engine's settings.
- `DeploymentInspector.tsx` - the inspector of a deployment's properties, and
  **one single** one for the two screens: the deploy screen uses it editable, the History
  uses it with `readOnly` to show with which parameters a version came up. In
  read-only there is no disabled `<input>`: there is the value written out. Three
  categories, and the boundary between them is whose parameter it is - *Default
  settings* (what llama.cpp already has: context and batch; the sampling in llama.cpp's order -
  temperature, top-p, top-k, min-p, repetition penalties,
  presence and frequency, DRY - followed by the seed; base, allowed size and
  the DRY window only appear with the multiplier above 0, which is what turns DRY on;
  the installation's KV cache combos; MoE experts in RAM and the GPU expert
  cache (`--cpu-moe`, `--moe-cache-mib`); the switches; and the
  **Speculation**, one choice only - None, MTP or lookup -, because the gateway
  never runs both in the same round (`lib/speculation.ts`); the MTP's numbers
  and where it sits only appear with the MTP chosen, and the lookup's only with it), *POM settings* (disable embeddings, memory fitting,
  chunks in flight, the automatic prefill chunk, slice merging and the
  hidden-state precision; its *Beta* group is commented out while it has no
  setting) and *POM settings (DEV)* (the inference
  engine and the idle unloading per peer). Default settings and POM
  settings each have a help button by the title that opens
  their guide in a `GuideDialog`. The `[i]` comes **before** the name,
  in a straight column: after names of different widths it came out jagged.
  The engine combo does not offer "Automatic" and assumes `dense` when it mounts - that is
  presentation, the backend keeps accepting the three modes. Floating-point
  numbers go through `showNumber`, otherwise the temperature comes out as
  `0.699999988079071`. The KV cache, slice-merging and hidden-state precision controls
  only appear when whoever mounts them passes them. In the precision edit,
  f8 and i4 stay disabled until every selected peer announces support,
  and the warning uses the reason of the chosen format's capability. The Deploy Studio's compact
  combo offers f32, f16, f8 and i4; f16 stays the default, and `f32` does
  not depend on a capability. `VisionControl` follows
  the same boundary: it shows and toggles the pre-selected mmproj for whole models
  and slices, offers the compatible `mmproj_candidates` for a format choice and
  shows `mmproj_reason` when there are no candidates. With
  `sidecars` (`DeployPlan.sidecars`), the vision section and the MTP section
  render `SidecarPicker` instead, over the network's compatible files. The idle
  test provides `candidates`, `reason` and `onPathChange` of the full contract. The
  `POM settings (DEV)` section is only mounted when
  `NodeInfo.pom_dev_mode` comes true from `/api/ui/node`; when the flag is
  off, the controls disappear, but the values received stay in the state
  and keep traveling in the request when a visible control is edited. An absent mode is
  presented as `dense` (`llama.cpp`).
## Key symbols of the cluster views

- `PeerDetailCard.cardRange` (PeerDetailCard.tsx:102) - the range a card may
  show, or `null` when the machine serves nothing; never invents a "0-0".
- `PeerDetailCard.ContextReservationNotice` (PeerDetailCard.tsx) - when the
  live `/health` reports multiple sessions with KV measured on a device, the
  card shows the effective total and per-session context and warns that the KV
  reservation can raise per-call latency under tight VRAM. A single session or
  an unmeasured/CPU KV cache does not create this warning.
- `ModelPlacement.placementOf` (ModelPlacement.tsx:39) - "gpu" / "cpu" /
  "mixed" / "unknown" by the weight bytes in each buffer; `isCpuBuffer` is what
  recognizes the host (`CPU`, `CPU_Mapped`), and it is by name because that is how
  ggml names each backend's buffer.
- `Sidebar.sectionHoldsPath` (Sidebar.tsx:49) - decides whether a section is
  "where you are" (`end` exact match vs prefix) so the active section opens
  itself and the current page is never hidden.
- `RemoveNode.layersLeftUncovered` (RemoveNode.tsx:95) / `AddNodeDialog.rangeOverlap`
  (AddNodeDialog.tsx:136) - the two shared range-arithmetic helpers; the
  confirmation wording in both dialogs depends on them.
- `Confirm.tsx:Modal` (Confirm.tsx:71) - the `createPortal(document.body)` call
  that keeps `position: fixed` honest for every dialog and confirm in the app,
  not just the ones opened from `backdrop-blur` ancestors. The `openModals`
  stack (Confirm.tsx:27) is the companion rule: only the top window answers
  Escape.
## Remote models and downloads

The search, the model details, the download dialog, the downloads panel and the
Hugging Face token panel left the POM with their screen: they are the Hugging
Face plugin's (`pom-plugin-hugging-face`). What stays here is the deploy
screen's **Download here** (`ModelPresence.tsx`, above).

Links to other folders: everything imports `../lib/*` - `api.ts` (HTTP client
with connection-key auth), `queries.ts` (all React Query hooks: `useNode`,
`useCluster`, `useJobs`, `useTransfers`, `useOffers`, `useAdminNodes`,
`useInvalidate`), `types.ts` (`ClusterView`, `PeerView`, `SystemLoad`),
`format.ts` (`isServing`, `layerRange`, `serverStateLabel`, `since`, `bytes`,
`rate`, `duration`), `theme.tsx` (`useTheme`, used by Sidebar), `toast.tsx`
(`useToast`). i18n via `../i18n/provider.tsx` (`useI18n`, `LanguageSelect`) and
`../i18n/locales.ts` (`formatMessage`, `getActiveLocale`).
Backend endpoints touched directly: `POST /api/ui/unload`, `POST /api/ui/leave`,
`POST /api/ui/undeploy`, `POST /api/ui/deploy/node`,
`POST /api/ui/deploy/node/remove`,
`GET/POST /api/ui/release/candidate` + `/api/ui/release`,
`GET /api/transfer/jobs`, `GET /api/transfer/offers`,
`POST /api/transfer/offers/:id/accept|reject`; the rest go through the hooks.

## Defects noted

None at the moment.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.
