# routes/

Each screen of the panel, one file per route, wired up in `../App.tsx`. Every
screen is backed by React Query hooks from `../lib/queries.ts` and speaks to the
node's HTTP gateway (`crates/node/src/backend/webui/`, `backend/gateway/`); none of them keep
cluster state in the browser. All copy goes through the i18n provider
(`../i18n/provider.tsx`). Text written by the node (error messages, refusal
reasons, job steps) is English at the source and is shown as it arrives.

`PublicNetworks.tsx` carries the `data-guide` attribute the first run guide's
balloon points at (`components/FirstRunGuide.tsx`). So do the Hugging Face
plugin's Search Models screen (search field, result rows by `data-guide-repo`,
file and confirm buttons; outside this repository), `DeployModel.tsx` ("Whole model", the peer
strip, the Deploy button while enabled) and `Chat.tsx` (the message field);
those three steps report nothing, the guide watches for their outcome.

Per-file list:

## First access
- **`SetupWizard.tsx` and `Setup.tsx` are deprecated and unreachable.**
  `App.tsx` neither imports nor routes them, there is no `/setup` path and the
  node does not serve `/api/setup/*`. The files and their tests are kept until
  the wizard is removed for good; the two entries below describe that dormant
  code. Do not link to it.

- `SetupWizard.tsx` - a navigable prototype of the first access. It uses `setupWizardTypes.ts` for
  the central state and `setupWizardMocks.ts` for simulated hardware, nodes, models,
  capabilities, public networks and health; the six paths end
  in the same summary and make no calls to the backend.

- `Setup.tsx` - the real first-access wizard, in the identity of the access
  gate (a dark panel with the mark and the animated step trail like the site's
  nodes). Three steps for the administrator (Start, Network, Invitation) and two
  for node and inference (Start, Join), defined in `setupWizardFlow.ts`.
  It only asks for the role, the machine name, the network's name and listing (private or
  public; the location, through `LocationEditor`, only on the public one) and, for whoever joins, the root and the key,
  pasted in `TrustFields`, which only mounts when the manual block is opened
  (its LAN handshake was deleted with protocol 4). The admin's
  preferred address is optional and never pre-filled: the network is found by
  the principal's key, and neither the trust root nor joining from Public
  networks brings an IP bootstrap. When the wizard was opened from Public
  networks, `SetupState.joinAccepts` holds that network's
  `accepted_enrollments` and `StartScreen` disables the `worker`/`visitor` roles
  it does not accept (`admin` founds its own network and stays available).
  `PublicDirectoryPanel`, in the join step, lists public networks from
  `GET /api/setup/public-networks`. A machine in setup mode has nobody to ask,
  so the panel has a field (bound to `publicDirectory`) for a relay key
  (`pk:...`) or a node address to ask, on top of the relays the installation
  already knows; Enter or Refresh asks again. `directoryReplicas` keeps the
  keys out of the `public_directory` sent on save: "Join" fills the trust fields like the manual block and clears any
  connection key, and "Chat" opens `LobbyChat` against `/api/setup/lobby`
  without a session. A listed network with `public_stats` shows a line with
  its nodes, VRAM and models (`DirectoryNetworkStats`). Folders, disk, reserves, password (`admin`) and
  workspace (`~/pom_workspace`) are defaults adjusted afterwards. The screens talk
  to `/api/setup/*`; do not confuse it with the prototype `SetupWizard.tsx`. See
  `docs/subsystems/web-ui.md`, "First-access wizard".

## Network, plugins and this machine
- `PublicNetworks.tsx` - Full-bleed directory of public networks (this
  machine's row carries `ConnectionBadge` for a member still connecting): a
  scrolling table with name, organization, place, reach, nodes, latency, VRAM,
  models and the action. The list is a page of the node's table of known
  networks (`GET /api/ui/networks/known`, 25 per page, prev/next under the
  table): it paints from there at once, then `refreshLive` asks
  `/api/public/networks` (which records what it finds) and reads the page
  again. A row the live listing did not return shows "Not seen now - last
  seen ..." (`network-cached-<fingerprint>`). After each live listing the screen reads
  `GET /api/ui/networks/directory-reach`; when it reached no directory host
  or relay (`reached: false`) an amber notice (`directory-unreachable`) says
  the list holds only the networks already known and to check internet
  access and firewalls. There is no page title:
  the tab row (`Tabs` with `actions`) is the header, with Add network, Quick
  setup and Refresh on its right while the list is shown. The table has six
  columns: name, place, reach with latency below, nodes with VRAM below, the
  served models one per line (three at most, then "and N more", all of them
  in the tooltip) and the action. A count the network does not publish (nodes, VRAM,
  models) is a dash. The distance sits under the place; the accepted roles
  (or "closed") have a column of their own with no title, right before the
  right-aligned actions, each role an `IconTip` that explains it on hover,
  focus or touch. Once "Measure latency" ran, the page is ordered by the measured
  latency (unanswered last) unless the order chosen is by name. An unmeasured
  latency draws nothing; a measured one is colored by `latencyBand` (under 60
  ms green, under 150 amber, under 300 orange, above red), with the tooltip
  saying how much inference slows, and "no answer" is red: the network may be
  down or out of reach. The organization and the full model list
  are in the side panel. No footer notes. The search box (debounced 300 ms, or applied at
  once by its Search button/Enter) sits alone in the toolbar; country, city
  (narrowed by country), distance radius, order, browser location, latency and
  the distance-origin line are folded behind a "+" Filters toggle that counts
  the active filters. Below 768 px (`useNarrowScreen`) the table, which forced
  a sideways scroll, becomes a list of cards (`NetworkRow layout="card"`) and
  the header actions are icons. The filters toggle uses a sliders icon (the
  "+" is Add network). "Measure latency" is a toolbar action beside the
  search, not a filter, and "Use my browser's location" is drawn only in a
  secure context (HTTPS or localhost), since POM serves plain HTTP by default.
  The list and the open lobbies use the shared `Tabs` (as Network Chat), with
  a close button per lobby tab (`TabItem.onClose`). The join action reads
  "Talk". "Share" (own network) downloads the network's signed card
  (`GET /api/ui/network/card`, re-signed first when a setting it carries
  changed) and "Add network" opens the file picker. The country, city, distance radius and order go
  to the node as query parameters, and any change returns to page 1; the
  country and city options come from the answer. **No IP is shown**:
  reachability comes from `usePublicLocator` (`lib/publicLocator.ts`), which
  asks the node (`/api/public/networks/locate?key=<publisher_key>`) whether
  the publisher key has a direct route, only a relay or no pkarr record, and
  reports a check that failed as `unknown`. The place column is what the node
  resolved from each network's coordinates. Distances are measured from this
  network's location (`useNetworkInfo`) or, after "Use my browser's
  location", from the browser, and sent to the node only as the sort and
  radius origin; the screen never asks the browser by itself. Latency comes
  from `usePublicLatencies`, only after "Measure latency" or the latency
  order, which reorders the current page.
  Clicking a row selects it (iris band, `aria-selected`) and opens
  `NetworkSidePanel` on the right (the whole Cloud area below `sm`, with a
  Back row in place of the close button), in the inspector's look and small print:
  the name, the enrollment state (`network-enrollment-state`, one line per
  role with its icon from `ENROLLMENT_ICONS`), description,
  channels and rules (always open), only the fields the owner filled,
  nothing the row already shows. Its footer (`network-panel-actions`) holds
  the actions: "Quick setup" (see below), "Ask to join" and "Lobby" for
  another network (closed ones only get the lobby), "Leave network" for a
  member, "More details", the card export (own network only) and,
  for an imported network, remove, and "Timeline" (`network-panel-timeline`,
  any row but a demonstration visitor's) opening
  `../components/NetworkJournal.tsx` for the row's fingerprint, which is the
  network id. "More details" opens
  `PublicNetworkDetails`, a `Modal size="full"` with every field, technical
  ones (fingerprint, publisher key, relays, the network card) included.
  A lobby opens in place of the list and the page header (`LobbyChat
  layout="page"`, no back button). A network whose Chat is off
  (`lobby_chat` false) has nothing to talk in: "Ask to join" opens the
  request alone in a dialog (`LobbyChat` modal), never a tab. When a lobby
  answers `lobby_disabled` the network refuses admission too (the serving
  node gates every lobby request, admission included), so the dialog or tab
  shows only that notice. Open lobbies are
  kept in a tab strip that stays on top of the list and of every open lobby
  ("Networks" plus one closable tab per lobby; going back is picking the
  Networks tab) and stay
  mounted and polling while hidden, so the operator can talk in several at
  once. "Ask to join" opens the lobby with the focus on the admission request.
  When the operator's own network is the only row (no search) and it can
  still take the quick setup, a card under it (`network-discovery-off`) says
  the machine is not connected to other networks, names the two ways to use
  POM (several of your own computers, or hardware shared over the internet)
  and opens the quick setup. It is centered, carries the compact puzzle of
  `MissingPiece` (the fourth piece hovering) and has an X that hides it for
  good in this browser (`pom.networks.discovery-off-card.dismissed` in
  `localStorage`); the quick setup stays in the tab row.
  The principal of a network whose network is private gets "Quick
  setup" (`../components/NetworkQuickSetup.tsx`) in the header, on its row
  and in the panel.
  The action column depends on membership: the network this node is in never
  offers Join. A member gets "Leave network" (`POST /api/ui/network/leave`);
  the principal (`authority_level === "primary"`) gets no action there.
  Pinned rows come from `GET /api/ui/networks/pinned` and stay on top of every
  page, outside the order but filtered here by the same search (accents
  folded), country, city and radius: this machine's network
  ("own") and the networks imported here ("custom", amber band). The node
  leaves both out of the known list. "Add network" reads a card file and posts
  it as `{card}` to `/api/ui/networks/custom`; only the own network's row
  exports its card. A network with an empty `accepted_enrollments` is
  marked closed and can still be talked to. A network with `public_stats`
  that this node is not in gets its nodes, VRAM and models from
  `usePublicStats` (`../lib/publicStats`).

- `NetworkSettings.tsx` - it keeps the network's operational portrait separate from the
  local preferences **and** from this machine's identity, which lives in
  `MyMachine.tsx` (route `/config/my-machine`). Node and infer get a
  read-only read with the name, description, rules, organization, channels,
  the three answers and location; an authorized administrator may edit the whole
  block. Editing writes on the node, propagates the signed envelope to the peers and
  updates the public discovery. The editable block asks the questions of the
  Networks screen's quick setup, in the same order and drawing (its only Save is
  a `SaveBar` at the screen's bottom while the draft differs from the saved
  settings), with the
  components `../components/NetworkQuickSetup.tsx` exports (`SetupSection`,
  `DiscoveryChoices`, `InfoFields`, `AccessFields`, `ConnectionsChoices`,
  then `LocationEditor`): who sees it (private, public; under the two, as an option of its own, `components/LanWindowControl.tsx`
  "Show on this LAN for N minutes", the pairing window: outside the draft,
  posted at once to `/api/ui/network/lan-window` (`setLanWindow`, minutes or
  0 to close, `lanWindowBusy` while it goes), and locked with the reason
  unless the listing is private both saved and drafted; `sameNetwork` leaves
  `lan_window_until` out of the dirty comparison), information, who can join (closed, ask an
  admin, automatic - its warning is the choice's own text), how machines
  connect (direct only with its NAT warning, this network's relays with
  "Workers relay for the members too", any relay), location (public only),
  and last this machine's relay and directory hosting
  (`MachineNetworkChoices` over a `useMachineNetwork` draft the screen
  holds, sent by the same `SaveBar` after the network's settings, each part
  only when it changed; Discard drops it too), the relay only when the
  internet reaches this machine. Who cannot edit the network gets them as
  the `RelayOptions` panel below the read-only block, with its own
  `SaveBar`. It includes "Accepting new
  members", one card per `EnrollmentRole` (`ENROLLMENT_ROLES` in
  `lib/types.ts`) with its icon, hidden on a closed network; unchecking all
  of them advertises the network as closed. "Visitors can use the network
  Chat" (`chat_visitors`, off by default) sits beside it. The published
  stats, the location editor and the geographic label are rendered only on a
  public network, the only kind the directory places on a map. The leave
  action ("Return to my own network", `POST /api/ui/network/leave`) is not
  drawn on the machine's own network (`NodeInfo.own_network`;
  `standby_network` is always `null` since standby was retired): that network
  is inherent to the machine. An admin also
  sees `AdmittedMachines`, the approved admission records, with "Revoke"
  behind a confirmation (`admissionsApi.decide(id, "forget")`). "Published
  stats" (`public_stats`) follows the same rule. The location is edited with
  `../components/LocationEditor` (map, browser location on request, city from
  the node's offline database, and what the network publishes); the discovery
  label is shown read-only below it. `TraversalPanel` shows the
  `traversal` field of `/api/ui/cluster` - the NAT report state, the direct addresses and
  the relay URLs, the relays connected and the hole punches - because two nodes behind
  a NAT that cannot see each other fail at one of three steps, and before this knowing which one
  required debug logs on the right machine; an older node does not send the field and
  the panel does not appear. The screen also aggregates nodes,
  the average latency, VRAM and known models. The participants list was
  moved to the route `/config/network/participants`, for `admin` and
  `node` only. The information panel also offers `Esquecer rede` ("Forget network"), which asks
  for confirmation and calls `POST /api/ui/network/leave` to clear the local configuration
  and restart in the setup - it stays here because it is about the network, not about
  this machine. On Windows, when supported, the same screen shows the state of the
  four firewall rules derived from the effective P2P port and offers `Tentar
  novamente` ("Try again") after a UAC refusal; that action is independent of the deployment.
  Description and rules are edited as plain Markdown text with no live
  preview, and the channels in one line; the read-only view renders them with
  the Markdown renderer the Chat uses.
  Below the information panel, `../components/MeteringPanel` switches GPU
  work metering at run time (principal only, read-only for others, hidden on a
  visitor).
- `MyMachine.tsx` machine backup: on the own network's principal (`own_network`) it mounts `components/MachineBackup.tsx` `MachineBackupPanel` below the memberships.
- `MyMachine.tsx` admin delegation: on a worker of the own network, a panel
  titled with that network's name shows whether the machine delegated its
  management to its admins (`node.admin_delegated`) and gives or withdraws it
  (`POST /api/ui/network/admin-delegation`); a joined network's delegation is
  on that network's page.
- `Plugins.tsx` cluster management: every action of a card stays on this
  machine. On an admin with delegated workers in sight (`lib/pluginCluster.ts`
  `clusterMachines`), a banner says how many it manages, and each card with a
  GitHub source or a required license gets a **Cluster** button and an "On N
  of M machines · K updates" line (`clusterSummary` over `useMachinesPlugins`)
  that open `components/PluginClusterDialog.tsx` for that plugin.
- `Plugins.tsx` - `/plugins` combines the public catalog, read by the node
  (`/api/ui/plugin-catalog`), with local state from
  `GET /api/ui/plugins`, using `code` as the identity. The public client lives
  in `lib/pluginCatalog.ts` and accepts plugins
  with a compatible commercial release. Missing image data uses placeholders;
  the card shows the first screenshot (with a "+N" count); a click opens
  every one in an Escape-dismissible lightbox that restores focus. Descriptions use Brazilian Portuguese when available and otherwise
  fall back to English. License validity, granted plugins, activation
  candidates and usage by `plugin_code` come from the node's authenticated
  state, never the public catalog. The full-bleed screen follows the header and
  inner container used by `/models`. `state` represents license validity;
  `active` is true only after the host completes its handshake and is ready.
  Local state may publish `installation_error`, shown on the card with an
  actionable detail; a failed activation refreshes status before the screen
  exits. Active local plugins remain visible even when absent from the public
  catalog.

  Deactivation requires confirmation. The license-key form appears whenever
  any public entry requiring a license is not active locally, even if another
  plugin already has a license or context. It also appears when local status is
  missing or expired/revoked, and is hidden when all known licensed plugins
  are active. Purchase sends licensed plugins to the site's purchase wizard
  (`/comprar/`) with an encoded `plugin=<code>` parameter via
  `lib/pluginPurchase.ts`, in a new browser tab (a desktop shell hands it to
  the system browser and POM keeps running); the wizard asks for the account
  and billing details before Paddle and shows the license key at the end. Cards are
  compact, two per row from `xl`, and grouped by `plugin_code`: the commercial
  catalog, GitHub repository and local state for the same code share one card.
  The screen has two tabs, on the right side of the title bar
  (`FullBleedHeader` `actions`). "Plugins" searches and pages the store on the
  license server (`GET /v1/plugins?q=&page=&per_page=<PAGE_SIZE>&exclude=base`, Previous / Next above and below the list, featured and POM-team
  plugins first; the full unpaged catalog is still read to decide whether the
  license form shows and to name the plugins a key granted). Plugins known only
  to this node (a registered repository, an active plugin outside the store or,
  in development mode, a mounted source) are a separate "On this machine" list below
  the pagination (`plugins-local`), filtered by the same search text, so they never
  skew a page. The example plugin (`base`) is left out by the store itself
  (`exclude`, so the page and the total count only what is listed; an older store
  that ignores it is still filtered here) and lives in the Develop tab; a visitor,
  with no Develop tab, gets it in the list. Its right column is license activation and the "Add from GitHub"
  card (public repository URL), plus a development notice only when the source
  mount is missing, empty or unreadable. Below `lg` those two leave the column
  for icon buttons beside "Check for updates" (icon only below `sm`), each
  opening its panel in a `Modal`, so the search results come first. The search field sits fixed under the tabs, outside the scrolling area. The header's "Check for updates" (`components/UpdatesCheck.tsx`, also in the top bar's POM menu; release helpers in `lib/pluginReleases.ts`) asks
  every installed plugin (a GitHub install refreshes its repository, a licensed
  one calls `update/check`) and POM (`/api/ui/pom-update/check`) at once and
  opens `components/PluginUpdatesDialog.tsx` with what is newer: Install per
  row and Install all, POM last because it restarts the node. "Develop your plugin"
  highlights `pom-plugin-base` (the example plugin, as its own card or an
  install button) and links to `https://pieceofmind.cloud/plugins/publicar/`,
  saying that a submission is reviewed before it is listed. Cards no longer
  show the plugin code; one Version field shows the installed version or else
  the newest one this node can install, the supported systems are icons beside the title
  (`components/PlatformIcon.tsx`), the repository is a GitHub icon link in the
  card's actions, and the install date is not shown. A catalog card with a `github_url` shows Install: it
  registers the repository and installs its newest release compatible with
  this node, at once for a `pom_team: true` plugin and after a confirmation
  with an unverified-code warning for anything else (the install is at the
  operator's own risk). A repository card shows its manifest description
  and screenshots (`raw.githubusercontent.com`), refresh/remove icon actions
  and Install (the newest compatible release). A version is only chosen for an
  update: once installed from that repository, the card shows a selector with
  the compatible releases newer than the installed one and Update, behind a
  confirmation. This source does not check `requires_license` or contact the
  license server. In development mode a plugin with a mounted source gets
  "Build and install locally" / "Rebuild and reinstall" on its own card, with
  the result or the build stage and exit code below it. The card does not show features or the last update check. Activation, installation, update and deactivation
  invalidate `keys.pluginUi` so the plugin menu updates immediately; 30-second
  polling covers changes made outside this tab. One form activates every
  `plugin_code` granted by the server in a batch (`POST
  /api/ui/plugins/activate`, response `{activated}`); updates and deactivation
  remain per-plugin. Preferences open in a modal from the card's settings
  icon, only when the plugin is active and its installed release has a schema.
  The modal displays typed boolean/directory defaults, sends values only to the
  node's local route and shows the node's reason on failure.

  POM's own update goes only through `/api/ui/pom-update/*` (see
  `crates/node/src/pom_core_update.rs`), here in the updates dialog and in
  `About.tsx`. With
  `NodeInfo.pom_dev_mode=true`, on any profile, the screen queries local sources and allows
  building and installing even inactive plugins. A local build is separate
  from license state, grants no licensed features and does not activate a
  license; an existing licensed/GitHub installation keeps its entitlement.
  The action calls the PrincipalOnly route and shows success or the build
  stage/exit code without compiler output, and does not use the GitHub release
  route. The page has its own Settings > Plugins menu entry. Commercial release
  data is selected for the local node's `system.os`/`system.arch`; if the
  catalog does not publish that target, the screen shows no release rather than
  suggesting one for another platform.
- `MyMachine.tsx` other networks (plan task 6.5): with memberships it mounts
  `components/MembershipsPanel.tsx`, the joined networks list, each row
  opening that network's page; earnings show "not recorded here". Tests in
  `components/MembershipsPanel.test.tsx`.
- `JoinedNetwork.tsx` - `JoinedNetworks` (`/config/networks`, Settings >
  This machine, every profile) lists the joined networks, or says there is
  none with a link to the Networks screen; `JoinedNetwork`
  (`/config/networks/:networkId`) is one of them: this machine's link there
  (role, state, peers, served model, join date), what its rules give this
  role (`Grant` rows: models, deployments, the Chat for a visitor, metering,
  payments) and what its principal published, from `useJoinedNetwork`
  (`GET /api/ui/memberships/{id}/network`), then `MembershipSettings` (disk
  limit and delegation with a `SaveBar`, credit), Timeline and "Open its
  Dashboard" (`/?network=`). A visitor also gets the `grant-attestations` row
  and, above the settings, `components/VerificationPanel.tsx` (its checks of
  that network's answers). A secondary admin there reads "Secondary admin",
  gets the `grant-administers` row and "Deploy on it"
  (`/deploy?network=`). Read-only but for that editor. Tests in
  `JoinedNetwork.test.tsx` (with `components/SettingsScope.tsx`). While the machine
  works for another network, `components/DeployTabs.tsx` shows a notice in
  place of the Deploy Studio (`DeployTabs.test.tsx`), and `LobbyChat` asks a
  second confirmation before a worker join unloads the own slice.
- `MyMachine.tsx` mounts `components/DiscoveryCard.tsx` last (admins and
  workers).
- `MyMachine.tsx` LAN panel (`lan-discovery`): reads
  `GET /api/ui/lan-discovery` every 30 s and says, per network, whether this
  machine advertises to the members, is also listed on the LAN (and until
  when, for a pairing window) or listens; with `lan_address: false` while it
  advertises, an amber line (`lan-no-address`) says the machine has no
  address on the LAN and how to give it one. `NetworkSettings.tsx` reads the
  same route (`useLanDiscovery`) and passes `noLanAddress` to the pairing
  window. `components/LobbyChat.tsx` offers
  the principal's LAN address (`lobby-lan-address`) when the lobby cannot
  reach the network. The Networks screen's "On this LAN" section is
  `components/LanNetworks.tsx` (`useLanNetworks`, `lib/lanNetworks.ts`).
- `MyMachine.tsx` - "My Machine" (route `/config/my-machine`, its own
  entry in the Network menu, also accessible to `visitor`). It contains exactly what
  left `NetworkSettings.tsx`: the "This machine" panel (hostname, `node_id`,
  ports, profile, effective authority, and `Sair da rede`/`Voltar para a rede` ("Leave the network"/"Return to the network") via
  `POST /api/ui/leave`/`/api/ui/rejoin` - abdication, not privilege, available
  to every profile) and "Announced address" (`POST /api/ui/network/advertise-addr`,
  it shows the effective address the peers use, and the "Announce only this
  address" checkbox, `advertise_only`, enabled only with an address typed and
  saved with it; a footnote shows while the endpoint's bind waits for a restart). Between the two sits "Machine
  name" (`POST /api/ui/network/node-name`): the field holds the configured
  `node_name` and, while empty, shows the hostname in use as its placeholder.
  The relay options moved to `NetworkSettings.tsx`. "Connections" (`GET/POST
/api/ui/network/transport`) is the machine's transport mode: one saved card
(like the relay choices, no Save button) for iroh off, the "Now" line saying
what the run is doing (iroh on, iroh off, or the saved mode waiting for its
restart), and a footnote when the saved value and the run diverge - the flag
turns the mode on but the screen cannot take it off. Turning iroh off applies
live; a re-enable is saved and lands on the next start. The panel stays out
while the node does not answer.
`Sair da rede` ("Leave the network") here is different
  from `Esquecer rede` ("Forget network") in `NetworkSettings.tsx`: one disconnects the machine from the cluster,
  the other erases the local configuration and restarts in the setup.

- `MyBudget.tsx` - "Usage" ("Uso", route `/config/usage`; `/config/budget`
  redirects there; reached from the Usage popover beside the bell, every
  profile, drawn only while this node has a budget configured; the meters and
  the quota shape live in `components/QuotaParts.tsx`): this machine's token budgets from `GET /api/ui/quota` - one panel per
  plan with input/output bars and the window's turnover, the session-reset
  credits (`POST /api/ui/quota/reset`) and the request for more budget
  (`POST /api/ui/quota/request`). Without an admin's logs plugin answering it
  says so instead of showing zero; while a machine that runs the plugin has
  not answered (`pending`) it keeps loading instead of "no budget". The query
  is `useMyQuota` (`lib/queries.ts`), shared with `components/UsageButton.tsx`. The admins' side is the logs plugin's Quota
  screen.

- `Payments.tsx` - "Payments" (`/config/payments`, admin): charging on or
  off, prices per model, the visitor networks' accounts with their visitors,
  grants, credit requests (approve/decline) and the ledger, from
  `/api/ui/payments*`. `MyCredit.tsx` - "Credit" (`/config/credit`, visitor):
  its home network's balance where it visits, the prices, what this machine
  spent and a credit request. See `docs/subsystems/payments.md`.

## Chat
- `Chat.tsx` - The chat: `POST /v1/chat/completions` with `stream: true`,
  with no title bar on an empty conversation, `../components/MissingPiece`
  and no composer or RAG while the network serves no model. While this node
  is still on its way into its network (`useConnection`, `lib/connection.ts`)
  that screen is "Connecting to <network>" instead (`MissingPiece`
  `variant="loading"`, `ConnectingSteps` - find the network, get access, see
  the models - and, past 60 s on one step, why it may be stuck with the last
  refusal and a link to the Networks screen), so a visitor that just joined
  is not told the network serves no model. Once the token arrives the screen
  stays on "see the models" for 90 s (`awaitingModels`) while `/v1/models` is
  polled every 3 s, and only then falls back to the missing piece. Otherwise it shows the missing piece (with
  `NoModelSteps` - download, deploy, talk, current step from
  `useLocalCatalog` - for a profile that may deploy, and "See earlier
  conversations" only when one exists), capabilities
  asked for the chosen model (`useChatCapabilities(model)`), otherwise
  opening an empty conversation on `../components/ChatHero` with the composer
  centred (one `layoutId` element that moves to the bottom bar on the first
  message; the conversation list and its New chat are not drawn while no
  conversation has messages, `hasConversations`, in the infer menu as well) and showing a model's thinking closed (`ThinkingBlock`: label and
  thinking-token count, text on click),
  exactly what a harness gets. Imports `../lib/chatStore` (sessions, localStorage
  and the shared active-session controller) and `../components/ChatSessionList`,
  `../lib/chatStream` (leitura de deltas SSE, erros e métricas), `../lib/chatScroll`
  (`isNearBottom`), `../lib/api` (`streamSse`, `ApiError`), `../lib/queries`
  (`useCluster`, `useNode`, `usePeerRuntimes`, `useChatCapabilities`,
  `useChatTelemetryNetwork`, `useServableModels`, `useInferenceHeads`),
  `../components/Markdown`,
  `../components/ui`, `../lib/toast`. The `/v1` call is signed with the
  connection key by `api`. When the stream finishes, it captures the cluster
  snapshot, directional RTT for each adjacent execution pair and each peer's
  inference health. It also measures browser dispatch-to-first-token TTFT
  separately from the server-reported pipeline TTFT and stores it only in the
  client-side timing view. `ExecutionEnvironment` keeps requested configuration
  separate from effective layer placement and shows `POM_PROFILE_SYNC` only
  from the explicit per-peer health field; health shows the selected path,
  while the request trace shows the executed engine and mixed/mismatch flags.
  The runtime record keeps stable identity between unchanged polls so the
  telemetry snapshot cannot trigger a render loop that freezes navigation.
  At the end of a stream, `telemetryCapture` carries the trace, timings and
  source to `Bubble` while the immutable transcript patch is settling;
  `telemetrySnapshots` keeps that complete capture keyed by message id, and
  `message.trace`/`message.timings` remain the preferred values once available.
  The quick timing summary stays outside the closed details card, so every
  assistant message keeps its summary and full telemetry without a reload.
  Each hop's backend telemetry separates the llama.cpp evaluation call from
  explicit backend synchronization.
  The `visitor` profile hides the source, the timing and throughput summaries and the
  detailed telemetry panel on this screen; that is presentation, not
  authorization.
  In the same composer, `InferenceHeadChoice` shows through which layer-0 head
  the next inference will enter for any profile with a model selected,
  but it only appears when there is more than one candidate. It makes it explicit when there is
  no candidate or when the selection fell to the fallback without a fresh RTT.
  The combo's choice is controlled by the `ChatScreen` and travels in the next call
  as `inference_head`; the backend validates the `node_id` and keeps the head in
  the plan and in the telemetry's `x_pom.source`.
  The `Think` button only appears when `/api/ui/chat/capabilities` returns
  `thinking: "supported"`. Its value is saved in `ChatSession` and sent as
  `thinking_enabled` on every message, persisting until a new user action.
  Missing snapshots stay visible as missing data.
  Phase rows also render hidden-state bytes sent/received and the effective
  f32/f16/f8/i4 dtype. The conversion row separates peer and client f32/f16
  encode/decode work from the general frame timings. Its picker uses
  `../lib/chatModels` to hide deployment-qualified
  ids from chat presentation only; deployment screens and backend model
  resolution retain those ids. An OpenAI-compatible error frame inside
  the stream sits beside any partial answer and shows the server's exact
  message; the generic empty-answer text is only used when no
  error was sent. Long errors wrap lines, stay selectable and have
  a local copy control.
  The route `/admin-ui/chat` reuses the same screen without the administrative shell to
  fit in the native popover of 390 x 844 points. `OpenNativeChatWindowButton` is
  deliberately invisible in a common browser and it only publishes `open` on the
  WebKit bridge `pomOpenWindow`, which opens the larger window without creating a parallel flow of
  authentication.
- Visitors apart (`lib/visitors.ts`, `isVisitorPeer`, `splitVisitors`):
  visitors are not part of the cluster, so `Dashboard.tsx` works on the
  members only (map, details, coverage, machine count) and counts visitors in
  the Machines tile's detail; `NetworkSettings.tsx` lists them in a
  Participants panel of their own (`participants-visitors`) and adds them
  apart to the metrics; `components/Topbar.tsx` counts them in a badge of
  their own; `lib/networkStats.ts` leaves their machines and VRAM out
  (`visitorCount` apart). Tests in `lib/visitors.test.ts` and
  `NetworkSettings.test.tsx`.
- PoM Cloud overview (`PublicNetworks.tsx`, over the list, hidden or shown
  per browser with the highlighted map button in the tab row; with no choice
  saved a phone-width screen opens on the list, a wider one on the map): `components/CloudTotals.tsx` (networks,
  machines, VRAM and models as published, open to join as a filter, nearest by
  latency) and `components/CloudMap.tsx` (one dot per network with
  coordinates, sized by machines from `lib/publicStats.ts`
  `usePublicStatsMany`, coloured by measured latency, ringed when joinable,
  dashed when on another protocol, a halo for a city-level location; the
  "You" pin from the browser's or the own network's location, with a line to
  each membership, matched by name; wheel and +/- zoom, drag pans, close
  networks merge into a numbered cluster that zooms in on click). On a wide
  screen with the map shown, `components/CloudList.tsx` stands beside it in
  place of the table: `YourNetworks` (own network, memberships, the serving
  one marked, Chat links) and `CloudList` (compact rows sortable by latency,
  distance, machines, VRAM or name on the loaded page); a row and its dot mark
  each other (`hoveredId`). Hiding the map brings the table back; a phone keeps
  the cards under the map. A Models tab (`?tab=models`,
  `components/CloudModels.tsx`, `groupByModel`) groups the known networks by
  the models they publish, with networks, machines and best latency; a joined
  network's models also come from `/v1/models` (`useServableModels`, asked
  only on that tab with memberships; `modelsByMembership` and
  `withMembershipModels`, which adds a row for a membership the list lacks),
  since a private or imported network publishes none; "Use in
  Chat" opens `/chat?model=` (`model@label` for a membership; the Chat picks
  it once servable and clears it) through the own network or a membership,
  else the best network's lobby. The outline is `lib/worldOutline.ts`
  (Natural Earth 1:110m land, public domain, bundled). Tests in
  `components/CloudMap.test.tsx` and `PublicNetworks.test.tsx`.
- Network protocol: `PublicNetworks.tsx` `protocolGap` greys a network on
  another protocol and hides its join ("Needs a newer POM" / "Runs an older
  POM"), with `protocolTip` on hover naming both numbers (list, table, map
  card, Models tab). A listing with no protocol is `unknown`, not older: a
  relay or member on an earlier build drops the field from a current network,
  so the join stays and a faint "Version unknown" explains it; a network that
  really is older refuses the request in its lobby; `NetworkSettings.tsx` `IncompatiblePeersPanel` lists, on
  Participants, the machines `/api/ui/cluster` reports as
  `incompatible_peers`. Tests in `PublicNetworks.protocol.test.ts`.
- `Chat.tsx` and `NetworkChat.tsx`, multi-network (plan task 6.3): the
  Chat's model picker lists the models other networks serve after the own
  ones (`lib/chatModels.ts` `remoteModels`, from `x_pom.network` in
  `/v1/models`), labelled `<network> - <model>`, an unreachable one disabled;
  the id sent is `model@network`, and for such a model the Chat skips this
  network's head picker and coverage badges (they describe only this
  network). With memberships, the network Chat draws a
  network choice (`components/NetworkPicker.tsx`, the button row the
  Dashboard and Deploy draw; `?network_id=`, `useMemberships`); a membership's Chat has
  the main room only and does not touch the menu's unread counter.
- `NetworkChat.tsx` - drawn as the "Network Chat" tab of `PublicNetworks.tsx`
  (`?tab=chat`, a red unread count on the tab; `/network-chat` redirects
  there, keeping `?lobby=`), with the same visual pattern
  as the AI Chat. It reads the
  authenticated snapshot and sends text, file and typing actions through the
  node's endpoint-backed gateway. It resolves `node_id` to the node hostname/name
  map used by the dashboard, downloads persisted file blobs on demand, and
  polls typing state without touching the AI session store. Message and typing
  ids come from `lib/id.ts`, so sending over plain HTTP does not call the
  secure-context-only `crypto.randomUUID` API. The message viewport follows new
  messages while it is near the bottom, and the page uses the full-bleed
  `PageHeader` pattern instead of a rounded outer panel. On the
  phone, the participants stay hidden until the `Ver online` ("See online") button is pressed;
  the Sidebar's Networks entry and the dock's Networks icon receive the counter
  of unread messages (`useChatUnread`, members' room plus lobby; the read
  markers follow other pages of the panel through `storage` events) and opening
  the route marks the current snapshot as read. When the snapshot says
  `lobbyEnabled`, a tab pair switches between the `network` and `lobby` rooms
  (`useNetworkChat(room)`); only an admin gets the lobby (the snapshot's
  `lobbyEnabled`). The lobby tab lists the candidates (`LobbyThreadList`,
  `LobbyHardwareCard` for one present, an "Asks to join" mark for a pending
  request) and shows one candidate's thread at a time, sending with
  `room_id: "lobby/<candidate>"`; it offers neither files nor typing, because
  the candidate reads that thread. The selected candidate is outlined and
  `aria-current`, and `LobbyThreadHeader` above the messages names it and
  carries Approve / Decline for its pending request (`useAdmissions`,
  `admissionsApi.decide`). `?lobby=<node_id>` (the bell's link) opens the lobby
  on that thread and is then dropped from the address.
### Files beside the Chat

`ChatScreen` keeps `viewedFile` and provides `FileOpenContext`, so a file name
in an answer opens `components/FileViewer.tsx` as a panel on the right of the
conversation (`docs/subsystems/mcp-servers.md` section 3).

### Plugin tools (MCP)

`Chat.tsx` is an MCP client of its own node (`/mcp`, `crates/node/src/mcp.rs`)
through `lib/chatMcp.ts` `useChatMcp` over `lib/mcpClient.ts`, authenticated by
the panel session (same-origin cookie, no Authorization header). `@` in the
composer opens `components/PluginMention.tsx` with the plugins `pom.plugins`
lists; a pick goes to `ChatSession.openPlugins` (chips above the box) and the
hook keeps the server's open set equal to it. On send, when the node has a
plugin with tools, the request carries the listed tools (the `pom.*` built-ins
plus the open plugins' ones; `pom.plugin_tools` and `pom.call`, the way in for clients that do not refresh tools, are left out by `openAiTools`, since a model offered both listed a plugin's tools and stopped) next to the image tools, renamed for OpenAI
(`harness.send_message` -> `harness__send_message`, mapped back by
`openAiTools`). A plugin call runs through MCP (a `destructiveHint` tool asks
first in `components/ChatToolConfirm.tsx`, a card above the composer, not a dialog: the arguments folded to one line, opened in a box that scrolls, and Deny / Run / Always allow), the results go back as `tool` messages and the model
writes again on the same reply (`chatStore` tool rounds, at most 8); the reply
keeps them in `toolRuns`. A Calm mode button in the title bar (`useCalmMode`, per browser) hides the chips, the event groups, the telemetry and the model marks between the turns (`ModelIntroMark`, the "model changed" `EventMark`), leaving the conversation and the agents' questions. An Auto-approve button beside it (`lib/autoApprove.ts`, per browser; Always allow turns it on) runs what would ask first at once, allows an ACP agent's permission request, and answers a plugin event's notice that offers an `approve` action as it arrives (Hermes Agent's command approvals), which `ChatNoticeQuestion` then shows as one folded "approved automatically" line (not drawn in Calm mode); such an answered approval never becomes an event turn for the model (`isAutoAnsweredEvent`, the event saved with `autoApproved`), it only joins the last answer's events, and the bell takes it as answered and read with no toast; a notice without `approve` (an `ask_user` question) still waits. A **Widgets** button beside Think (`ChatSession.widgetsEnabled`, on when absent, not drawn for an ACP agent) sends OpenUI's prompt as the turn's `system` message; `Bubble` provides `ChatWidgetContext` so a ```openui-lang block of the answer is drawn as a widget, and its buttons send turns through `sendWidgetTurn` (stable, through `sendRef`) - `docs/subsystems/web-ui.md`, "Widgets in answers (OpenUI)". An event whose payload carries `notice: {id, actions, body}` (the node adds it to a confirmation's event, e.g. an agent's `ask_user`) is drawn under the answer by `components/ChatNoticeQuestion.tsx` (the node's own `pom.ask_user`, raised while this turn streams, is drawn under the conversation by `components/ChatPendingQuestions.tsx` from the bell's inbox, answering the same notice; long options stack as wrapping rows in `NoticeAnswer`, and a long notice in the bell folds behind More details), whose buttons answer that same notice (`POST /api/ui/notifications/:id/answer`; 409/404 reads as answered elsewhere or expired). Above each answer `AnswerActivity` draws up to four closed chips - thinking, tool calls (a count, red when one failed), Voice and events - each only when it has something, and one opens its panel below the row. A plugin's turn sent with `said` (a voice routine's step, host 15) shows what the person said as their message, with the request the model got in a closed chip under it (`DelegatedRequest`, `ChatMessage.delegated`); an empty `said` draws the chip alone. Voice holds the reply's `[voice]...[/voice]` parts, the text the voice assistant says aloud, which `lib/chatVoice.ts` `splitVoice` takes out of the drawn text (an open part and a tag half streamed included). After outside text in a reply (a web page, a search, a remote MCP server's answer) a tool that acts asks first even when not destructive (`lib/toolTrust.ts`, the confirmation card says why). A call to a tool the model was not given answers `unknownToolText`: the offered names, those that hold what it asked for first (a server's name, `DeepWiki`, finds `mcp-deepwiki__*`), and how to open a closed group. In a mixed round each
call goes to its own runner (image or MCP); two tools that map to the same
OpenAI name keep the first and warn in the console. Earlier turns' tool calls
and results are not replayed: only the reply text is sent in later turns. A
plugin's result is untrusted text fed straight to the model; what bounds it is
the 8-round cap and the confirmation before a destructive tool. When the model
opens or closes a plugin itself (`pom.open_plugin`/`pom.close_plugin`), the
round's `sessionPatch` updates `openPlugins` (chips, event cards and a reload
agree with the server) and `useChatMcp`'s `markOpened`/`markClosed` keep the
synced set in step. Events (`notifications/message`) of an open plugin wait for a running
stream to end. When one names something a tool of this conversation started
(`lib/chatEvents.ts` `eventBelongsTo`: a top-level id of the payload appears in
a run's arguments or result of that plugin, e.g. the agent `pi-2` that
`harness.start_agent` returned; when the payload names its own occurrence - an
`id` or `*_id` field such as OpenMausBot's `run_id` - only that id counts, so a
second conversation that asked the same bot does not answer this run), the batch goes back to the model as a hidden
user turn (`eventTurn`, text from `eventTurnText`, not drawn) sent with no tools - the person may have caused the event (closed an agent), so the model only reports it and acting waits for the person - and the reply
carries them in `pluginEvents`; at most `MAX_EVENT_TURNS` (4) such turns in a
row before the Chat waits for the person. Events of nothing this conversation
started only join the last answer's Events chip (an `event` row with
`pluginEvent` when there is no answer yet; consecutive rows, saved ones from
earlier releases included, fold into one closed `EventsGroup` chip), drawn by
`components/PluginEventCard.tsx`. Tests: `Chat.mcp.test.tsx`; the
other Chat test files mock `McpClient.connect` to fail at once.

## Information screens
- `Documentation.tsx` - Two audiences, one screen, switched by a tab pair at
  the top of the navigation column (`?tab=guides|reference`).
  **Guides** are written for people: markdown under `docs/guides/` and
  `docs/human/` (see `../guides/AGENTS.md`), listed in groups (`GUIDE_GROUPS`:
  how it works, screens, deployment settings, inside the code) and rendered by
  `GuideView`. A reference page whose `path` is a guide's `reference` shows a
  "Read the explanation for people" button to it (`humanFor`). **Reference** is the
  repository's living markdown, written for agents, self-contained and
  build-time embedded: `scripts/build-docs.mjs` copies the folder `AGENTS.md`
  files, the `docs/subsystems/*.md` READMEs and the root README into `../docs/`
  (gitignored) plus `manifest.json`, and this screen reads them via
  `import.meta.glob` + the manifest - no node route, so it renders on any
  machine serving `dist/`, even one that never had the repo.
  Three decisions that are not cosmetic:
  - **In a dock window its side list is translucent** (`isWindowFrame`), like
    the Settings window's, and the reader stays opaque.
  - **The screen is full-bleed** (`App.tsx` lists `/documentation` alongside `/`
    in `isFullBleed`) and owns its scrolling: the nav column and the reader
    scroll independently, each a flex child with `min-h-0`. Without that
    `min-h-0` the child grows to its content and the overflow never engages -
    that is exactly how the search results used to run off the screen with no
    scrollbar.
  - **No file names in the navigation.** The manifest carries `label` (short
    human name) and `kind` (`overview` for a folder's `AGENTS.md`, `doc`
    otherwise). A folder's `AGENTS.md` is that section's own page, so the
    section *header* opens it - clicking "docs/" shows `docs/AGENTS.md` - and it
    is never listed as a leaf. `nameOf` never falls back to a file name;
    `withoutLeadingH1` drops the document's own `# ` title because the reader
    header already states the subject.
  - **Collapsing is honest.** The chevron toggles, the label opens the
    overview, and holding the open document no longer forces a section back
    open (`collapsed` state, explicit `true` wins).
  - **Mobile is two screens sharing one address.** Below `sm:` the nav column
    takes the full width and the reader is hidden (`mobileReaderOpen` state);
    picking a guide/doc entry opens the reader full-screen with a `Voltar`
    ("Back") button pinned at its top (`sm:hidden`, only mounted while open). `Voltar`
    only flips that local state - it never touches `?doc=`/`?guide=`, so the
    selection survives the round trip. A deep link present at mount
    (`?doc=`/`?guide=` already in the URL) counts as that same selection and
    opens straight into the reader. From `sm:` up both columns render side by
    side regardless of the flag, exactly like before.
  The search box serves both tabs. In Reference it filters label, path *and*
  body, and replaces the tree with a flat result list whose hint is the section
  name, not the file; in Guides it filters every guide by everything it shows
  (`guideText`) and keeps the groups. Test file
  `Documentation.test.tsx` covers the contract: guides first (a person must not
  land on agent markdown), the guide->reference deep link, no `.md` or
  `AGENTS.md` in the list, section header opens the overview, collapse works
  while holding the selection, the two scroll containers, `?doc=`/`?guide=` deep
  links, search + clear, empty state, and the mobile nav/reader/`Voltar`
  contract. Loading the embedded set requires
  `src/docs/` to exist, which `npm test`'s `pretest` hook guarantees.
- `Pieces.tsx` - Pieces (`/pieces`, main menu right below Plugins; the old
  `/config/services` addresses redirect): the POM's "operating system",
  apart from the Dashboard. A dark sky with the POM pieces locking together
  (`components/PuzzleBackdrop.tsx`). The closed apps' icons are hidden
  today (`Pieces` `showClosedApps`, off; the tests turn it on): the Pieces
  icon on the dock and the POM menu's Pieces both go to the desktop and open
  the launcher, the search of the apps (`lib/launcher.ts` asks the dock for
  it). With the flag on, the closed apps are free icons the
  operator drags anywhere (positions in `localStorage`,
  `storageKey("services.desktop")`; pointer capture starts only once a drag
  moves, so a plain click reaches the button), selected like any desktop's (a
  click selects, Ctrl/Cmd toggles, Shift adds, a box drawn on the empty desk
  selects what it touches, Esc or a press on the desk clears, dragging a
  selected icon moves the whole selection), and the running apps with no
  screen (inference engines) are in the top bar's Notification Center
  (`components/pieces/NotificationCenter.tsx`). A
  double click (or Enter) on a closed app launches it; a hover gear opens its settings; a right
  click the system menu. The open apps are on the global dock. State and
  windows come from `components/pieces/PiecesProvider.tsx`. It is also a
  demonstration visitor's home (`homeRoute`), read-only, with the Chat opened
  as a window once per visit (`components/pieces/DemoChatWindow.tsx`). Test:
  `Pieces.test.tsx`.
- `Appearance.tsx` - Settings > Appearance (`/config/appearance`, every
  profile): the Pieces wallpaper - the puzzle animation, an Unsplash photo by
  category (the operator's own Access Key, searched from the browser, credited
  and its use reported as Unsplash asks) or the operator's own images - all
  kept on the node through `/api/ui/appearance` (`lib/wallpaper.ts`), so every
  browser sees the same desktop; and which POM screens the dock shows
  (`lib/dockPrefs.ts`, this browser). Test: `Appearance.test.tsx`.
  A demonstration visitor (`DEMO_USER_ROUTES`) switches among the wallpapers
  the node already has (the animations, the node's Unsplash photo, its
  uploaded images) for this browser only (`lib/wallpaper.ts`); Add images is
  disabled with `demo.readOnly`, delete and the Unsplash key section are not
  drawn.
- `About.tsx` - an information screen at `/config/about`, the last leaf of
  Settings. It shows the repository's MIT `LICENSE` and the Open Source
  Initiative page, the risk/LGPD notice and links to the site (`pieceofmind.cloud`), contact
  (`contact.html`) and the official repositories. It shows the running POM release
  (`current_version`) and checks POM's releases on demand through
  `/api/ui/pom-update/check` (`usePomCoreUpdateStatus`; GitHub first, the site
  as fallback, no license). It says when POM is up to date or no source
  answered, and when a release is newer it shows it with its source and applies
  it right there (`/api/ui/pom-update/apply`), or says why this node cannot (a
  container, or a site download that still needs an invitation). The Plugins
  screen's updates dialog uses the same routes; activating/deactivating plugins
  is done in `/plugins`, never here. It also lists the frontend's and the Rust workspace's direct
  dependencies grouped by the declared license, with version, ecosystem,
  a text filter and the repository link. The catalog is
  `../lib/licenses.generated.ts`, generated by `scripts/build-licenses.mjs`; the
  test in `About.test.tsx` covers the license, the notice and links, the two
  ecosystems, the filter and the on-demand check/application of the update.
- `Dashboard.tsx` - A machine that joined other networks gets a network
  picker, one button per network, under the stats bar (and above the
  loading and error states, so a network that does not answer can be left).
  It is not at the screen's top edge because a dock window's title bar
  slides over the top 28px on hover (`pieces/windows.tsx`). The choice is
  kept in `?network=` (`useMemberships`): another
  network's Dashboard reads its cluster and, from its admins, its deployments
  list through the network header (`lib/networkScope.tsx`), the buttons
  drawn by `components/NetworkPicker.tsx` with this machine's role there.
  Where this machine is a secondary admin (`role: "admin"`) it is that
  network's admin Dashboard (`administers`: Details, Add, Undeploy, Remove,
  the deployments and image deployments reads, the RTT survey), every call
  scoped. Elsewhere it is read-only (`readOnly`: no deploy controls, no
  Details, none of the reads its admins hold) and describes this machine by
  that network's view of it. Audio deployments stay the own network's. A member that is not an admin sees no topology (its
  node lists only itself): `NetworkDeployments` above the map shows that
  network's deployments as its admin answers them (need-to-know workers spec,
  12.2). Cluster overview: the admin sees cluster
  coverage/machines/model/in-flight stats (`ClusterStat`: two short lines, the
  label over the value with its detail beside it and a hairline bar, so the
  toolbar leaves the height to the map; one row that scrolls sideways, the
  whole width on a phone with the actions below); node and infer see local model,
  slice and in-flight requests instead. Admins see the Add button only when
  `ClusterView.active_model` is nonempty. With no active model, Details is the
  initial view; with an active model, Flow remains the initial view. Manual
  view selection overrides that default. For administrators, the deployment
  properties inspector selects the `is_default` row for the active model,
  preferring a serving default and falling back to the live or latest local
  record so old deployment history cannot hide the map toggle. A graph view
  ("minima",
  `ModelNetworkCanvas`) or a details grid ("estendida") is used where the
  profile permits it.
  The model graph receives directional transport measurements and
  `pipeline_routes` for every complete deployed route. It renders the
  distributed cycle as Gateway -> peers -> Gateway, orders route cards by
  the backend's per-token `total_ms` (network in the chosen return mode plus
  compute; never the raw sum of legs) with node ID as a stable tie-breaker, and uses the least-cost
  route for the headline while keeping alternatives visible. An observed
  `pipeline_cost` from a completed chat execution remains available when every
  execution leg and compute measurement is known.
  The local detail distinguishes `idle` from `serving`: the first keeps the node
  active, but it says the model was unloaded and will be reloaded on the
  next request.
  The details grid lists the **whole network**, not just the pipeline:
  `networkPeers` (`../lib/networkPeers`) splits `c.peers` into the active
  deployment first (in layer order, `dashboard.groupDeployed*`) and the rest of
  the network after (sorted by hostname, `dashboard.groupOutside*`) - a machine
  connected without a slice is exactly the one that disappears when only the
  pipeline is looked at. The cards come from `PeerDetailCard`
  (`../components/PeerDetailCard`), the same component the Flow canvas opens on
  double-click; `GroupHeading` renders the two group labels and `otherRangesFor`
  feeds `RemoveNode` the ranges of the *other* pipeline peers. Empty state is
  `c.peers.length === 0` (was `peers.length`) with `dashboard.noMachines`
  ("Nenhuma máquina na rede"). Derives the active `deploy_id` from
  `useDeployments` and passes it to the add/remove dialogs. The add dialog
  fetches the selected target's catalog and cache options from
  `POST /api/ui/deploy/node/options`; it no longer uses a fixed cluster plan.
  The add trigger, dialog and `UndeployPipeline` are
  rendered only for `profile: "admin"` (from `useProfile()`, the one source -
  the context is fed by `/api/ui/node`). The details view itself is gated the
  same way, by `canSeePeerDetails` (`../lib/access`): outside `admin` the view
  is forced to the Flow **and the `ViewSwitch` is not rendered at all**, because
  a single available view is not a choice. Uses
  `../components/{LayerRibbon,PipelineRail,PeerDetailCard,UndeployPipeline,AddNodeDialog,ModelNetworkCanvas,ui}`,
  `../lib/api`, `../lib/networkPeers`, `../lib/queries`, `../lib/types`
  (`PeerView`, `DeployPlan`). The per-machine actions that used to live here
  moved to `PeerDetailCard`: `RemoveNode` (out of the model, only when serving
  a slice); leaving the network is not offered there. The
  development-only update-and-restart action is not rendered in the card. Next to
  "Adicionar nó" ("Add node") there is a `UndeployPipeline` button for an administrator
  when a model is live - `undeployTargets` is the list the confirmation shows
  (peers on `group` with `total_layers > 0`, sorted by start layer). `group` is
  the model selected in the Flow's bar (`pickedModel`, resolved by
  `selectedCanvasModel`), not always the active one: Add, Undeploy, their
  `deploy_id` and the properties panel follow the model on screen; the node
  re-scans the cluster before acting, so the list is just the preview. The flow
  canvas receives the
  directional RTT measurements for its adjacent routing edges and complete
  pipeline routes from `useNetworkRtt`, with the same badge presentation used
  by deployment. A whole-model deployment with one head still queries this
  endpoint even though its graph has no routing edge.
  The deployment's active version can also be opened in a read inspector
  on the right, using the same layout and the same values configured in the Deploy
  Studio. On the `admin` profile, `DeploymentLogDock` stays collapsed in the footer and
  expands upwards with the logs in real time and auto-scroll.
- `Dashboard.tsx` - audio deployments (`useAudioDeployments`) sit in the same model bar after the image ones as `audio:<deploy_id>`; picking one (or having neither an LLM nor an image model served) draws `components/AudioPipelineMap.tsx` and puts `AudioUndeployButton` in the toolbar's Undeploy place (admin, recorded deployments). Not listed on another network's Dashboard. Image and audio maps draw each machine with `ServingMachineCard`, the LLM card's meters.
- `Dashboard.tsx` - image deployments (`useImageDeployments`) are listed after the LLMs in the map's model chip as `image:<deploy_id>` (`ModelNetworkCanvas` `extraModels`); picking one, or having no LLM served, draws `components/ImagePipelineMap.tsx` (three stage columns, replicas with status, RTT from this node and in-flight calls) and swaps Add/Undeploy for `ImageAddReplicaButton` and `ImageUndeploy`.
- In `Dashboard`, node and infer profiles do not reuse the administrator's
  cluster verdict: they show the local model, its real layer slice and local
  in-flight request count. A missing `/api/ui/node` response is rendered as
  unavailable, never as an empty model, incomplete pipeline or zero.
## Deploy
- `DeployModel.tsx` and `Deployments.tsx` sit under one tab row
  (`components/DeployTabs.tsx`, wrapped in `App.tsx`): Deploy (`/deploy`) and
  History (`/deployments`); the History button left the Deploy Studio's bar.
  A machine that administers a network it joined gets a `NetworkPicker`
  under the tabs (`useAdministeredNetwork`, `?network=`, kept across the two
  tabs; the served one by default) and both screens run under its
  `NetworkScopeProvider`: the plan, deploy, redeploy, activate and undeploy
  calls carry its header. The Image and Audio modes are not offered there
  (their studios are the own network's).
- `DeployModel.tsx` - "Deploy on the network". Full-bleed Deploy Studio: a
  top bar with the mode (**Pipeline** or **Image model** - slice sets, Whole
  model and Tensor are not modes any more, `kind` is always `whole`), the
  engine, the technical model, the operational deployment name and Deploy; a
  central peer map (`../components/DeployNetworkCanvas`); a property inspector
  with **Global** (`../components/DeploymentInspector`, the same component the
  History uses read-only) and **Machines** (`MachinesTab`, below); and a
  draggable bottom peer strip. The Simple/Complete strategies and "Back to the
  node's plan" are gone.
  **The plan is surveyed once per model**: `POST /api/ui/deploy/plan` with
  `whole_ranges: []` (no range named) answers the machines, the valid cuts
  (`layer_options`), the default `params`, `capabilities` and `is_moe`; its query
  key is the model, the vision/sidecar picks and the service only, so a map edit
  never queries the node. The map draws the rows on screen (`canvasPlan` builds
  its steps from `rows`), with the directional RTT of each hop between
  consecutive stages from `useNetworkRtt` (the survey the Dashboard reads). A
  model opens on its last deployment when one is remembered (each range checked
  only against the machines and the layer count), else on the machines that
  hold it with the layers split evenly (`evenSplit`; one machine under a
  service that neither cuts ranges nor has the prefill/decode role); either way the machines also go to
  `preferredNodeIds`, so a split never drops one off the map. A machine dropped
  on an empty map takes the whole model; the next ones join without a range.
  The default deployment name is `deployModelDisplayName(chosen)` (no `.gguf`,
  no split-file part number, no hash). **Deploy validates once**
  (`checkAndDeploy`): it posts the plan with the rows (`rowsPayload`:
  `whole_ranges` when every row's machine holds the whole model, else
  `selection`), and a `blocked` plan, a step `problem`, a machine without the
  model (a `slice` copy, files are never copied) or an unsupported engine open
  the "cannot run" `Modal` with every reason (`deploy-refusal`), nothing
  deployed; an incomplete plan asks the partial-coverage `Confirm`
  (`checked.missing`); then `inServiceAsked` names the machines already serving
  (replace, or keep in parallel with `keep_existing: true`); then `deploy()`.
  The button is grey only with an empty map (`whyNot`). There is no capacity
  projection: the analytic preview did not count that the model a machine
  serves is released by the deploy. A plan with no `kind` is read as
  `"shards"` (`kindOf`). Deploy memory is namespaced `whole:<name>`. Tests:
  `DeployModel.whole.test.tsx` ("pipeline map" covers the survey, the Machines
  tab, the refusal window and the partial coverage question).
  `MachinesTab` lists every machine on the map in pipeline order
  (`orderedMapMachines`, or the order the operator gave with the up/down
  arrows, `machineOrder`/`moveMachine`: the machines with one range each take
  the ranges in the new order, so the list stays the pipeline order and Split
  follows it), without GPU/RAM/disk/RTT: each range on a
  `../components/LayerRangeSlider` (two thumbs that stop only at
  `rangeBounds(total, validEnds(...))`, i.e. 0, each valid cut + 1 and the layer
  count), **Whole model** (there is no button to add a second range: one range
  per machine), a remove per range when a remembered deploy brought two, a mark box per
  machine (`unmarked`, a new machine comes marked; Shift+click on a map card
  toggles it too), **Split the layers over N machines** over the marked ones that
  hold the model (`../lib/wholeRanges` `splitOverMarked`: the unmarked machines
  keep their rows, the marked share the one stretch they leave uncovered, or the
  whole model when they cover it all, keeping their GPU/KV overrides; with
  `splitBalance` the share of each is proportional to its capacity -
  `balancedSplitSpan` on the cuts' resident weights plus KV, the KV scaled to
  Global's context and sessions, against each machine's total VRAM less the fit
  margin per GPU, 75% of RAM on unified memory, 80% without a GPU - and each
  card shows that projection, amber over capacity), a **Head** badge on a
  machine serving layer 0, and the per-machine GPU
  layers / KV-on-GPU (llama.cpp only). Its remove button is "Take X off the
  map", distinct from the card's X. The card's title bar also holds
  `MachineInstanceAction`: "+ Instance" on a host, behind a `Confirm` that
  explains a second POM node on the same machine (two models on one card, or
  one per card, if the hardware holds them) and posts `/api/ui/instances`;
  "Remove instance" on an instance, at once. Test:
  `DeployModel.instance.test.tsx`. A machine without the model says so.
  There is no inference engine selector: llama.cpp runs every model; a real MoE
  model (`DeployPlan.is_moe`) only blocks Tensor Parallelism. While the survey
  names no head, the projector list comes from the catalog.
- `DeployModel.tsx` - "Inference service": when a machine publishes a plugin
  service of kind `inference` (`lib/inferenceServices.ts`), a select next to
  the mode bar offers it beside llama.cpp. Choosing it fixes the whole-model
  mode, lists only the whole models of the architectures the service declares,
  keeps only the machines running it in the peer strip, sends
  `params.inference_service` with the plan and the deploy, and reduces the
  Globais inspector to the settings the engine reads
  (`DeploymentInspector.inferenceService`) plus, in a separate card, the POM
  settings the service declares (`pomSettings`). The Machine tab leaves out
  GPU layers and KV cache on the GPU, which only llama.cpp reads. Deploy memory is keyed per
  service. A service that does not cut the model's architecture into ranges (`stage_ranges`,
  `serviceCutsRanges`) gives each machine the whole model (a prefill/decode split), on opening
  and when a remembered split is restored, and the Machines tab says why it shows no range
  controls (`service-no-ranges`). Test: `DeployModel.service.test.tsx`.
- The global options conditioned by the model use `DeployPlan.capabilities`:
  `unsupported` stays hidden; `unknown` stays visible, disabled and
  explains the source and the reason. The f8/i4 hidden-state formats are
  disabled only when `unsupported`: the surveyed plan names no range, so it
  always answers them `unknown`, and Deploy refuses an unconfirmed format.
  `no_embeddings` is the product exception:
  it stays visible, and the backend validates the topology atomically per peer before
  applying the control.
- The inspector's closing edge is a visual bar 3px tall at full height, with a
  larger and invisible click and focus area. It sits outside the content's scroll,
  so it stays anchored to the screen height during scrolling and resizing; when closed,
  the reopening control stays in the existing compact column.
- `DeployModel.tsx` - "Image model" in the mode bar sets `?mode=image` (`/deploy/image` redirects there) and the screen renders `components/ImageDeployStudio.tsx` in place of the LLM studio: three stage columns in flow order (text encoder, diffusion, VAE), machines dragged from the strip onto a stage (several are replicas, one machine may serve several stages), file pickers over the network's `image_files` (the diffusion file pre-fills the other two from its folder), the diffusion card's LoRA picker (`DiffusionLoras`: the network's `lora` files, a strength per LoRA, sent as the diffusion stage's `loras`), the verdict from `POST /api/ui/image-deploy/plan` and Deploy through `POST /api/ui/image-deploy`, followed in `DeployProgressModal`. Helpers in `../lib/imagePipeline.ts`.
- `Deployments.tsx` - it lists the deployments registered in the cluster through
  `useDeployments`, tells "no ar" ("live") apart from "padrão" ("default"), orders the history by the
  last activation (`deployment.activated_at`) and shows the "Última
  ativação" ("Last activation") column. A full screen, like Logs':
  a fixed header, the table scrolling inside and, when a version is chosen, an
  inspector on the right (`lg:grid-cols-[minmax(0,1fr)_minmax(19rem,24rem)]`).
  An active deployment with every live peer idle appears as
  `idle`, separated from `noAir`.
  Clicking a version's row opens the `DeploymentInspector` in `readOnly` with
  `version.params` - the same inspector of the deploy screen, without duplicating the
  property list. The KV cache does **not** enter there: it belongs to the installation and to
  the moment, not to the version, and showing today's value beside what came up yesterday
  would be inventing a record nobody kept. Each row expands
  (`VersionList`) and shows `deployment.versions` from the newest to the
  oldest, with the "Ativa" ("Active") badge on `active_version` and a button "Reimplantar esta
  versão" ("Redeploy this version") (`redeployDeployment(id, { version })`). "Reimplantar com novos
  parâmetros" ("Redeploy with new parameters", on the row) and "Editar e reimplantar" ("Edit and redeploy", in a version's
  inspector) open on the right, in place of the read inspector, the `RedeployPanel`: the same
  editable `DeploymentInspector` of the deploy screen, seeded with the
  active version or with the version opened (not with `nodes[0].config`), plus the per-machine
  adjustments (`n_gpu_layers`, KV on the GPU) and "Recarregar com estes valores" ("Reload with these values"), which
  sends only `params` + `per_node` - the backend decides whether to reuse or append a version. The
  right side shows one thing at a time. It also
  activates a deployment and undeploys it by `deploy_id`. The redeploy job's
  panel shows `job.outputs` (`"<host>: <motivo>"`) below the message.
  Test: `Deployments.test.tsx` (expansion, the active badge, `{version}` in the API).
## Logs, keys and the audit
  A demonstration visitor opens it read-only: the node answers only the
  deployment on screen with its active version (`user_session::keep_latest_deployment`),
  and redeploy, make default and undeploy are not drawn; the `DeployTabs` row
  shows for the visit too.
- `LogsConsole.tsx` - the Logs screen's Cluster console tab (`/logs/console`,
  admin), filterable by `deploy_id`: the logs plugin's history
  (`useClusterLogs`) when it is active, the core's live tail
  (`useClusterConsole`) otherwise, on `ClusterConsole`; collection off,
  dropped lines and errors show above the terminal. Both log tabs are all
  terminal: no page title or panel (the tab names the screen), the state
  badge, the source and the filter ride the terminal's `toolbar` bar. It replaced
  `DeploymentLogs` (`/deployments/logs` redirects here). Test:
  `LogsConsole.test.tsx`. `LogSource.tsx` - one log source tab (`/logs/source/:code`):
  llama.cpp or a plugin service, read through `useLogSource`
  (`/api/ui/logs/read`); an admin picks the machine (`?node=`), this machine
  first. Its bar carries the running state, the machine and the engine's
  facts (model, context, in flight, runtime). Test: `LogSource.test.tsx`.
- `Keys.tsx` - Two screens in one file. `TokenKeys` delegates the full-bleed table
  `ApiKeysTable`: per-node API tokens for
  harnesses - `GET/POST /admin/api-keys`, `DELETE /admin/api-keys/:id`. The
  list carries only `key_hint` and the tracking id; the secret appears once,
  in the `IssuedSecret` window right after creation.
  On the `visitor` profile, it shows only this node's active key
  and, when generating a new key, revokes the previous one. The API key routes are
  `infer+node+admin`: they are the credential of whoever serves `/v1`, and every profile
  serves. `ConnectionKeys`: the cluster operator key, read from
  `NodeInfo.connection_key`. Seeing the key belongs to whoever operates this machine - it already
  is in that machine's `pom.json` and the screen only exists behind the administrative boundary.
  **Changing it** (`POST /admin/regenerate-key`) is another thing: the key is the same
  across the whole cluster and rotating it cuts every other node, so the button only
  appears when `authority_level` is present. A token belongs to the node that
  minted it: it works there only, never leaves it, and survives a change of
  network, so the screen has no node picker.
- Request Logs and Statistics **do not exist here**: they are screens of
  `pom-plugin-logs`, delivered through the plugin UI mechanism
  (`docs/subsystems/plugins-ui.md`). Without the plugin `/logs` goes to the
  POM's Logs tabs and `/statistics` shows
  `../components/EnterpriseFeatureShowcase.tsx`.
## Settings leaves
- `ModelPaths.tsx` - edits `model_dirs` and the workspace via
  `POST /api/ui/paths`; its only Save is a `SaveBar` after the panels,
  there while the form differs from what the node saved. The Storage screen (`Armazenamento`) has no slice
  folder any more (virtual slices serve ranges from the whole model); it still
  posts back the `shard_dir`/`shard_max_gb` it read, so an older value in
  `pom.json` is kept. It keeps `/config/folders` as an alias. **Rescan folders** calls `rescanModels()` for a file
  placed by hand.
- `NetworkSettings.tsx` - This node's membership and network information
  screen. Its `NetworkParticipants` export reuses the known-node area at
  `/config/network/participants`; the route is allowed only to `admin` and
  `worker`, and block/unblock mutations remain admin-only. The principal also gets
  `components/AnswerReportsPanel.tsx` there (visitors' reports of failed
  checks, re-run by hand before blocking a machine). Each peer row shows
  the route actually in use (`AdminNode.route`: `RouteBadge` + `routeAddress`),
  never the advertised `addr`, which only goes into the row's `title`, and the
  POM release it announces (`PomVersionBadge`: amber when it is not this
  node's, the build commit beside it only in development mode). A
  relayed route names the relay kind (`relay_kind`: dedicated relay or member
  relay, the last rung of the ladder).
  (`POST /api/ui/leave` / `/api/ui/rejoin`, reachable by every profile: leaving
  is abdication, not a privilege) and the known-node list from
  `GET /admin/nodes` (`node+admin`: reading the roster is what this screen
  shows). Block/unblock (`POST /admin/nodes/:id/block|unblock`) stays
  `admin-only` and the buttons are rendered only when `authority_level` is
  present - `profile: admin` alone grants nothing. The "Papel" ("Role") row was replaced
  by the effective authority: the old `NodeInfo.role` left `/api/ui/node` with
  the trust model and was rendering an empty cell.
  The `visitor` profile also opens `/config/network`, but the backend returns only its
  own machine. The screen no longer offers turning a `visitor` into a
  `worker`: the role is what the network admitted the machine as, and changing
  it means leaving and asking for admission again. The card says so and has
  no action. A `worker` has no step down to `visitor` either. Both node routes
  are gone: roles are set at admission and changing one means rejoining. O
  administrador principal pode promover um nó via
  `POST /admin/nodes/:id/promote-admin`.
- `AdminAuthority.tsx` - Admin authority screen backed by
  `GET /api/ui/network/admin-authority`. It shows the principal, secondary
  administrators and promotion chain; there is no principal transfer or
  resignation. Its mutations are isolated in `lib/adminAuthority.ts`.
- `Providers.tsx` - Settings -> Providers (`/config/providers`): one card per
  commercial model provider (key input, Save, "Get a key" link to its
  `keys_url`; once saved only `•••• last4`, Change, Remove; `needs_reentry`
  asks to paste again) and the fallback model select over the owner's
  `<model>@<provider>` ids. Reads and writes `/api/ui/providers*`, which scope
  everything to the node or to the signed-in user. Test: `Providers.test.tsx`.
- `McpServers.tsx` - Settings -> MCP servers (`/config/mcp-servers`, every
  profile's own machine): one row per remote MCP server (name, `mcp-<id>`
  group, URL, tool count or the last error, Test, Change, Remove) and the add
  form (name, URL, header rows with hidden values, enabled). A change sends
  `headers` only after "Replace headers", so the saved ones are kept.
  Each server row folds its tools (`tool_list`, name and description). Above
  the list, `PomMcpPanel` shows this node's own `/mcp` (its address from the
  page's origin, every tool grouped by built-ins, plugin and server, from the
  listing's `pom`) and "Connect a pi agent", a `Modal` (`PiGuide`): the
  Harness's pi agents are already connected; otherwise a plugin-tools key,
  the address, an MCP adapter extension for pi with a sample `mcpServers`
  block, and the first calls.
  Reads and writes `/api/ui/mcp-servers*`. Test: `McpServers.test.tsx`.
- `Preferences.tsx` - Local settings screen under Settings (`Configurações`): owns the
  administrative exposure mode and gateway port (`POST /api/ui/access`, the
  principal's; the panel hides where the node refuses it), and refuses the
  network mode until a password exists, linking to the password screen. The
  The exposure and the thermal policy each have one Save, a `SaveBar` shown
  while changed (the switch panels apply at once and need none). The
  "Panel password" card, on every profile, opens `/config/password`
  (`components/ChangePassword.tsx`). It also mounts `HttpsCertificatePanel` (the node's
  local CA, for every profile) and `ThermalPanel` (the Hugging Face token is the
  plugin's Settings tab); there is no TLS panel, since TLS between nodes is
  always on. It also mounts the cluster logs switch,
  available to every admin (`cluster_logs_authority`) and applied in real time, and `QuicPanel`, which
  toggles the HTTP/3 preference in `POST /api/ui/network/quic` with the same
  authority control. The access password is a human credential and is not the
  cluster `connection_key`. The route `/config/preferences/admin` renders
  only QUIC, process logs between nodes and the network chat (the relay
  policy and the LAN switches became Network settings' connections and
  listing questions); the normal route keeps exposure and thermal
  protection; Storage only has a menu entry.
- `NotFound.tsx` - 404 fallback with a link back to `/`.
- `Forbidden.tsx` - the screen the active profile does not open. It is not `NotFound`: the
  address exists, what is missing is the profile, so the text names the active profile and
  tells you to use the authorized node instead of telling you to look for a route fault. Who
  picks it is the guard in `../App.tsx`, through the table in `../lib/access.ts`.
## Models, slicing and transfers
- `SliceModels.tsx` - "Tensor parallel shards" (`/models/slice`, off the
  menu): the Shards screen and pipeline slicing were removed, since a pipeline
  deploy serves ranges from the whole model. Only with
  `useNode().data.pom_dev_mode`; otherwise it shows `slice.tpDevOnly` and
  plans nothing. Whole model + 2..64 ranks, debounced
  `POST /api/ui/slice/plan` (`mode: "tensor_parallel"`, `tp_size`), start via
  `POST /api/ui/slice`; `asPlan` guards the TP plan shape; `SlicingJobsPanel`
  keeps jobs visible. An incomplete multipart source shows its reason and
  disables the start.
- `Transfers.tsx` - Transfers (route `/transfers`, off the menu; the bell
  links to it): an older admin's pending offers (accept/reject via
  `POST /api/transfer/offers/:id/accept|reject`), active transfers (bytes +
  speed + ETA + cancel via `POST /api/transfer/jobs/:id/cancel`), and finished
  ones. The model downloads moved to the Hugging Face plugin's Downloads tab.
  With more than one model folder, a whole-file offer gets a folder select and
  the accept posts `{ dest_dir }`; a slice part (`pom`) does not.
  State classification from `../lib/transferStatus`. `cancelled` is
  shown as **refused**, in amber, and not as a red failure: it was someone's decision,
  not an error. Slices appear by model and layer range
  (`../lib/transferLabel`), with the short hash beside them. Full-bleed shell; offers,
  active and finished ones are each a full-width table with a fixed header and
  actions in the last column.
- `WholeModels.tsx` - Full-model catalog from `useLocalCatalog`, one full-width
  table row (`ModelRow`) per model with delete as its only file action
  (`../lib/deleteModel`); deletion starts in the shared in-app confirmation
  dialog, and any server warning opens a second confirmation with the reasons.
  Slicing is not launched from this screen. A dedicated "Vision (mmproj)"
  column shows the
  projector's basename (`../lib/format::optionalBasename`) when
  `DiscoveredModel.mmproj_path` is set, or "no projector" otherwise - the
  catalog already resolves this file from GGUF identity and projection dimensions,
  the screen only renders it; the cell's "Vision and MTP" button opens the
  `SidecarLinkEditor` in a window. `ScannedRoots`
  lists the scanned folders and per-folder file counts. Full-bleed shell.
  The `Tabs` under the header switch among "LLM (GGUF)", "Image", "Vision
  (mmproj)", "MTP drafts" and "Audio" (`components/AudioDeployStudio.tsx`
  `AudioModelTable`, the whisper files); `?kind=` preserves the choice across reloads.
  Multipart LLMs keep one logical model row; a "N files" toggle beside the
  name (folded by default) opens a nested card listing each
  physical `multipart_parts` file, its one-based `0001-of-0004` index, path and
  byte size; each part is deleted independently through the same dialog and
  warning flow as whole models. The sidecar tabs filter
  `CatalogResponse.sidecars` by kind and show the filename, full path, metadata,
  size and per-file delete action. Deleting a currently serving multipart part,
  active mmproj or active MTP file warns that it interrupts that resource.
  The Image tab lists `CatalogResponse.image_files` (`ImageModelRow`: name,
  path, source, translated category, family, dtype, size, delete only - image
  files are not sliced).
  Every row of the four tabs whose file is a GGUF or `.safetensors` (not a
  multipart model) carries "Send to…" (`../components/SendToSelect`):
  the other machines that do not list a file of that name, and picking one
  posts the offer to `/api/transfer/send`. While a transfer runs or an offer
  waits (`useTransfers`, `useOffers`), a fifth "Transfers" tab appears and
  renders `Transfers embedded` (no header); it disappears when nothing moves.
  A demonstration visitor gets the network's files instead of the demo
  node's own disk: `useClusterCatalog` joined by `lib/wholeModels.ts`
  `networkCatalogOf`, one row per name.
- Searching Hugging Face, the downloads and the token are not here: they are
  the Search Models screen of the Hugging Face plugin (`pom-plugin-hugging-face`,
  route `/huggingface/models`), which calls the node's
  `/api/ui/model-provider/*` routes through the host SDK. `/models/remote`
  redirects to it, or to `/models` without the plugin (`../App.tsx`).

Key logic carriers:

## Cross-cutting behaviour
- `ChatSessionProvider.startStream` (`lib/chatStore.ts`) - snapshots turns
  before the placeholder reply, streams deltas into `consumeChatDelta` (keeps
  reasoning/content split), merges `x_pom` metrics via `finishChatStream`,
  measures browser-local first chunk/token and delivery timing, and persists
  the partial session on a 50 ms scheduler while the stream is active. The
  final or interrupted state is flushed immediately. Route unmounts do not
  abort it; `stopStream` and a new message do.
- `components/TelemetryLine.tsx` plus the `chat.telemetry` slot - each answer
  shows the basic one-line telemetry; when an active plugin claims the slot,
  `Bubble` mounts its component at the end of that line with the props of
  `lib/chatTelemetry.ts` (trace, timings, source, captured environment,
  `onAsk`). Only then does `ChatScreen` fetch the per-node network RTT and
  runtimes for the environment. `onAsk` sends the plugin's question as a turn
  whose visible text differs from the request content.
- `DeployModel` and `Deployments` both edit the runtime knobs through
  `DeploymentInspector` (the Deploy Studio inspector, and the History redeploy
  panel), so a new property cannot reach one screen and miss the other.
  Both screens read `NodeInfo.pom_dev_mode` from `useNode`; the Deploy Studio, the history's
  inspector and the redeploy panel fail closed. The flag only
  hides the local development controls; the state of planning,
  launching and redeploying keeps the values received from the deployment,
  even when this node cannot edit them.
- `DeployModel.rowsOf` (DeployModel.tsx) - the selection model: merged steps
  expand back into per-slice rows; the screen keeps its rows in layer order.
- `DeployModel.checkAndDeploy` (DeployModel.tsx) - the only validation: the plan
  for the rows on screen, the refusal window or the confirms, then `deploy`,
  which posts the current rows/settings and remembers them via `rememberDeploy`.
- `SliceModels.asPlan` (SliceModels.tsx) - shape guard on the TP plan
  response; the one screen rendering straight off a POST body.
- `Setup.save` (Setup.tsx) - posts the complete first-access payload, including
  trust document, typed fingerprint, resource policy, storage and network
  visibility, then reloads after the node respawns.
- `ModelPaths.save` (ModelPaths.tsx:90) - trims/filters the folder list, posts,
  and re-syncs state from the server's answer (which is authoritative).

Backend endpoints used (see `backend/webui/` / `backend/gateway/` / `backend/openai.rs`
in the repo root): `/v1/chat/completions`, `/v1/models`, `/api/ui/cluster`,
`/api/ui/cluster/models`, `/api/ui/node`, `/api/ui/models`, `/api/ui/paths`,
`/api/ui/jobs`, `/api/ui/requests`, `/api/ui/requests/stats`, `/api/ui/deploy/plan`, `/api/ui/deploy`,
`/api/ui/deploy/node`, `/api/ui/deploy/node/remove`, `/api/ui/leave`,
`/api/ui/rejoin`, `/api/ui/release`, `/api/ui/release/candidate`,
`/api/ui/unload`, `/api/ui/undeploy`, `/api/ui/dev/update`, `/api/ui/slice/plan`, `/api/ui/slice`,
`/api/transfer/send`, `/api/transfer/jobs`, `/api/transfer/jobs/:id/cancel`,
`/api/transfer/offers`, `/api/transfer/offers/:id/accept|reject`,
`/admin/nodes`, `/admin/nodes/:id/block|unblock`, `/admin/api-keys`,
`/admin/regenerate-key`, `/api/setup/hardware`, `/api/setup/models`,
`/api/setup/admin-anchor/preview`, `/api/setup/health`, `/api/setup/save`,
`/api/public/networks` and `/api/public/network`.

## Multimodal deploy and chat

The deploy side (the head's `mmproj_candidates`, `vision_choice` / `mtp_choice`, what the plan and
the deploy carry) is `docs/subsystems/http-api.md`. The Chat side (the file field, the resize to fit
the effective budget, the "Resized automatically" label, the `Think` button and dictation) is
`docs/subsystems/web-ui.md`, "Chat".
## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.
