# src/lib

Shared browser-side logic for the pom web UI: the HTTP client, all
react-query reads, localStorage persistence (chat history, last deploy, canvas
layout, theme, connection key), the streaming chat state machine, formatting,
toasts and every type the panel exchanges with the node.

This folder is pure frontend. Nothing here talks to peers directly - the node's
gateway serves the API and the UI on the same port, so every fetch uses a
relative path (`api.ts`) and the browser never learns a peer's address.

## Per-file

- `acp/connection.ts` - the Chat's generic ACP client: `@agentclientprotocol/sdk`
  1.5.0 `ClientSideConnection` over `createWebSocketStream` on the page's own
  origin (`wsUrl`), `connectAcp` (takes any `Stream`, tested against the SDK's
  `AgentSideConnection` in memory) and `openAcp`; `modelChoice` flattens the
  agent's `configOptions` (`model`, or `thought_level`); `promptImages` says
  whether prompts may carry images. `acp/session.ts` - the conversation as a pure
  reducer (`applyUpdate`, `pushUser`, `pushPermission`, `answerPermission`).
  `acp/agentChat.ts` - the Chat answered by the agent: one shared connection per
  agent (`runAgentTurn`, `listAgentSessions`, `loadAgentTranscript`), the reply
  and replayed history in the Chat's messages (`replyOf`, `messagesOf`), the
  prompt blocks (`agentPrompt`) and the permission dialog hook
  (`setPermissionAsker`). `chatMcp.ts` `refresh` re-reads the `@` list and
  reconnects an MCP session that failed at mount.
  `queries.ts` `useChatAgents` reads `GET /api/ui/chat/agents`;
  `useLanDiscovery` reads `GET /api/ui/lan-discovery` every 30 s (Network
  settings' pairing window).

- `chatAudio.ts` - the Chat's attached audio: `isAudioFile` (WAV, MP3, FLAC, Ogg),
  `audioModels` and `transcribe` over `/api/ui/chat/audio-models` and
  `/api/ui/chat/transcribe` with the node's chat key (`chatImage.ts` `withKey`).
- `chatSpeech.ts` - the network's voices: `speechVoices` and `speakText` (a WAV
  blob) over `/api/ui/chat/voices` and `/api/ui/chat/speak` with the chat key;
  host SDK 13 `plugin(code).speech` (`docs/subsystems/speech.md`).
- `chatEngine.ts` - host SDK 16 `plugin(code).engine.call` and `.models`:
  declared plugin-engine routes and `/v1/models` entries tagged with
  `x_pom.engine` or `x_pom.engines`, all through the same chat key and node
  enforcement as the audio/speech helpers; and `llmTurn`
  (`plugin(code).llm.turn`), a micro-turn on `/v1/turn` with the model
  `chatAsk.ts` `pickModel` chooses.
- `chatInbox.ts` - text a plugin hands to the Chat (`plugin(code).chat.send`, host
  version 11): a queue on the panel's top window that `routes/Chat.tsx` drains while
  mounted (`subscribeChatInbox`), sending a turn or filling the composer; with no
  Chat mounted it opens `/chat`. Each message goes to **one** Chat, the last
  mounted whose frame still exists (`frameAlive`: a closed window's iframe may
  not have unsubscribed); every mounted Chat used to take it, and a Chat
  window beside another Chat ran the same turn, its tools and their events
  twice. Host version 14: a submitted text resolves with
  the reply (waiters keyed by reply id, settled by the Chat when its stream
  ends), carries an `instruction` added to the request, and `onChatReply` hears
  the replies to events of a conversation the plugin spoke in.
- `trace.ts` - the Chat's side of the node's event trace (`POST /api/ui/trace`,
  `backend/trace.rs`): `traceChat` batches entries every 400 ms, tagged with
  the Chat window's `chatInstance`, and drops a failed send; off under
  Vitest. `Chat.tsx` records each plugin event received, answered or only
  shown, each inbox turn and each tool call; `chatInbox.ts` each delivery
  and how many Chats were live.
- `chatWidgets.ts` - the Chat's OpenUI widgets, light side: `ChatWidgetContext`
  (`ChatWidgetHost`: streaming, `sendTurn`, `disabled`), `isWidgetFence`,
  `widgetTurn` (the button's message shown, the form values added for the
  model), `safeWidgetUrl` (http(s) only) and `widgetSystemPrompt`, which loads
  `chatWidgetsPrompt.generated.ts` on demand. `chatWidgetsLibrary.ts` is the
  heavy side: OpenUI's chat library less `REMOVED_COMPONENTS`, and the prompt
  built from it with our preamble and examples; `chatWidgetsLibrary.test.ts`
  keeps the generated file equal to it (`UPDATE_WIDGET_PROMPT=1 npm test --
  chatWidgetsLibrary`). `chatWidgetsNoDevtools.ts` keeps OpenUI's dev
  inspector off `npm run dev`. See `docs/subsystems/web-ui.md`, "Widgets in
  answers (OpenUI)".
- `chatAsk.ts` - `askChat`, a plugin's turn answered without the Chat screen
  (`plugin(code).chat.ask`, host version 12): streams `/v1/chat/completions`
  with the chat key and keeps the turns in the plugin's conversation
  (`ChatSession.askedBy`) through `chatStore.ts` `saveChatSession`, which
  writes outside React and tells every `useChatSessions` with a same-tab event.
  An optional `system` instruction (host version 14) goes first and is not kept.
- `voiceLeader.ts` - which tab of the browser may listen to the microphone
  (`plugin(code).voice.leader`, host version 12): the tab focused last leads,
  over a `BroadcastChannel`; tests in `voiceLeader.test.ts`.
- `api.ts` - fetch wrapper over relative paths with same-origin credentials,
  connection-key auth, administrative-password auth only for `/api/ui/**`,
  `/api/transfer/**` and `/admin/**`, conditional JSON GETs with ETag caching, the SSE reader and the deployment
  registry actions (`listDeployments`, `redeployDeployment` - `{ params }` or
  `{ version }` to redeploy a registered version -, `activateDeployment`),
  plus the authenticated status of the remote provider. `addNodeOptions` queries
  the target machine's catalog and configuration for the incremental dialog;
  `addNode` sends the whole/shards type and the per-machine overrides, while
  `removeNode` takes the `deploy_id` to version the correct topology.
  `listDeployments` also preserves the `idle` state when the peers stay alive
  but unloaded the model.
- `postNetworkChat` - obtains the node-owned API key and includes it in every
  network-chat action body. The gateway still authenticates the browser with
  the connection key separately.
- `downloadNetworkChatFile` - fetches a persisted network-chat file only when
  the operator asks to download it, so regular history polling carries metadata
  but not repeated file bytes.
- `networkChatUnread.ts` - keeps the local marker of the last snapshot read,
  counts only messages received after it and exposes the polling hook the
  Sidebar badge uses; opening the Network Chat writes the snapshot as read.
- `id.ts` - generates compact ids in UUID format without depending on
  `crypto.randomUUID`, which does not exist in the LAN's HTTP context; it uses
  `getRandomValues` when available and keeps a fallback for non-secret ids in
  old browsers.
- `chatScroll.ts` - whether the chat viewport is near the bottom (auto-scroll policy).
- `autoApprove.ts` - the Chat's Auto-approve, kept per browser like Calm mode (`useAutoApprove`, `readAutoApprove`): with it on, a tool that would ask runs at once, an ACP permission request is allowed and a plugin notice with an `approve` action is answered as it arrives; `markAutoAnswered`/`autoAnsweredLabel` let `ChatNoticeQuestion` draw that notice as already answered, and `isAutoAnsweredEvent` (also true for an event saved with `PluginEvent.autoApproved`) keeps such an approval out of the event turns sent to the model and out of Calm mode. `pluginInbox.ts` `markPluginNoticeAutoAnswered` closes the bell's copy as answered and read, also when it arrives after the answer.
- `toolTrust.ts` - the prompt injection guard of the Chat's tool rounds:
  `readsOutside` (`pom.fetch`, `pom.web_search`, `mcp-*`) and
  `confirmReason(name, destructive, earlier)`: `destructive`, or `untrusted`
  for a tool that acts after the reply read outside text (read-only `pom.*`
  and `mcp-*` tools stay free). `routes/Chat.tsx` asks the person in
  `components/ChatToolConfirm.tsx` (`chatPlugins.confirmUntrustedShort`). Test: `toolTrust.test.ts`.
- `fileViewer.ts` - the Chat's file viewer: `FileOpenContext` (provided by
  `routes/Chat.tsx`, read by `components/Markdown.tsx`), `looksLikeFile` (a
  path or name with a known extension, never a web address),
  `openWorkspaceFile` (`POST /api/ui/workspace/view`, answers
  `{url, name, path, mime}`), `needsNativeViewer`, and the answer's own
  pages: `ViewerTarget` (a path, an `inline` page to fall back on, or
  `inlineOnly`), `isHtmlCode` (a block is a page by its fence or by its
  text), `htmlTitle` and `inlinePageFor` (the largest HTML block of an
  answer, a whole document first). Contract:
  `docs/subsystems/mcp-servers.md` section 3.
- `clipboard.ts` - `copyText(text)`: every copy button goes through it. It uses `navigator.clipboard` only in a secure context (HTTPS or localhost) and falls back to a hidden `<textarea>` + `document.execCommand("copy")`, so copying works when the UI is opened over plain HTTP. Never call `navigator.clipboard` directly.
- `chatModels.ts` - presentation-only options for the chat; hides deployment-qualified ids containing `@d-` while leaving the backend catalog unchanged.
- `chatStore.ts` - conversation sessions persisted in `localStorage`, cross-tab
  synced; keeps the initial model mark, attachment structure and private request
  content for telemetry analysis and the conversation's persistent `thinkingEnabled`
  choice. `ChatSessionProvider` shares the active
  session and selection/new/delete actions between `Chat` and the infer Sidebar,
  and owns the active stream so route unmounts preserve live partial replies.
  Direct Chat consumers get an isolated provider wrapper. The terminal
  `ChatStreamResult` retains trace, generation timings and source so Chat can
  associate the complete telemetry capture with the specific reply while the
  persisted message patch settles. A 402 sets `errorKind: "payment_required"` on the reply, which the
  Chat shows as out of credit with a link to `/config/credit`.
- `mcpClient.ts` - `McpClient`, a thin wrapper over `@modelcontextprotocol/sdk`
  (`Client` + `StreamableHTTPClientTransport`, loaded on `connect` in its own
  chunk) for the node's `/mcp` with the panel session's cookie: `connect(plugins)`
  (`/mcp?plugins=a,b`), `listTools` (with `destructive` from
  `annotations.destructiveHint`), `call`, `plugins` (parses `pom.plugins`),
  `open`/`close`, `onEvent` (`notifications/message` data `{plugin, type,
  payload}`), `onToolsChanged`, `dispose`. `openAiTools`/`toOpenAiName` turn
  `harness.send_message` into the OpenAI-safe `harness__send_message` and back.
  `chatVoice.ts` `splitVoice` takes a reply's `[voice]...[/voice]` parts (the
  voice assistant's spoken text) out of the drawn text, for the Chat's Voice
  chip; while streaming it also hides an open part and a half written tag.
  `chatMcp.ts` `useChatMcp` is the Chat's session: one connection per mount (when `listTools` fails - the node restarted and forgot the session - `currentTools` connects again, reopens the conversation's plugins and `getClient` hands the new client to the tool runner; before, every turn went out with no tools until a reload),
  the server's open plugins synced to `ChatSession.openPlugins`. A
  `chatStore` `onToolCalls` that returns `{messages, tools?}` continues the
  request on the same reply (tool rounds).
- `chatWaiting.ts` - which line the Chat shows before the first token: the
  set (`wake`, `pieces`, `assemble`, `long`) from the `asleep` flag and the
  elapsed time, and the rotation inside it. Texts are `chat.wait.<set>.<n>`;
  `WAITING_SET_SIZE` has to match the catalog (a test checks it).
- `chatStream.ts` - incremental parse of streaming deltas; structured OpenAI `reasoning_content` plus the legacy `<think>`/`</think>` splitter, request-level `GenerationTimings` and request trace types, including observed phase `round_trip_ms`, selected path, executed engine, mixed/mismatch flags, MoE executor and reason, hidden-state bytes/dtype, bounded `transport_summary` (including `http`, `https`, `quic` and opportunistic `remote-stream` callbacks) and optional TP telemetry. It also carries trace spans, outside-node accounting, first-token boundaries, connection counts, decode counts and browser-local stream observations. Capture stages distinguish scheduler ask-to-ready from tensor-get call wall and postprocess; peer/client f32/f16 conversion, f8 conversion, frame serialization and QUIC body-send wait have separate totals. `backend_call_ms` names the llama.cpp evaluation call and `backend_sync_ms` its explicit barrier; neither is a pure kernel-time measure or a proxy for `POM_PROFILE_SYNC`.
  `stream_duration_ms` is measured locally from the first SSE data frame to
  receipt of `[DONE]`; it excludes TTFT and includes the terminal tail. The
  separate `time_last_token_to_response_end_ms` isolates that tail.
  `chatStream.ts` also carries trace spans, outside-node accounting,
  first-token boundaries, connection counts, decode counts, browser-local stream
  observations and distributed `TelemetrySummary`/`TelemetrySpan`. TTFT keeps
  separate pipeline/server/client meanings; backend synchronization timing
  must not be used to infer `POM_PROFILE_SYNC` or the engine.
  The remote-stream contract separates producer, downstream, channel, queue
  and callback timing, and `PhaseTrace` carries synchronous MTP draft time
  when reported. `RequestTrace.pipeline_cycle` preserves the measured directional legs of the
  distributed cycle, including the final peer-to-gateway return when the
  transport publishes one; missing legs remain unknown. The Dashboard uses
  this data for the virtual Gateway cost card instead of a topology probe.
  Decode coverage uses callback expectations when available, otherwise output
  tokens times pipeline hops; with no output or callbacks it is not measured.
  An incomplete transport receipt remains visible independently of response
  completeness.
- `chatTelemetry.ts` - the data contract of the `chat.telemetry` plugin slot:
  slot id, captured environment (cluster snapshot, network RTT, runtimes),
  the question type a plugin hands back through `onAsk`, and the slot props.
  The diagnosis and visual analysis of a trace live in the plugin that claims
  the slot, not in the POM.
- `deleteModel.ts` - two-step delete of a GGUF with a warnings/force round trip.
- `deployMemory.ts` - last deploy per model remembered in `localStorage` for the Deploy screen, including the operational name and strategy when available. Keys are namespaced by kind (`whole:<name>` for a whole model), because a shard set and a model routinely share a name.
- `inferenceServices.ts` - `inferenceServicesOf` groups the `inference` services that plugins publish in `node.plugin_services` (Strata, for example) by plugin code, with the GGUF architectures the engine runs, the settings it publishes and the machines that can take a model; `serviceRunsModel` is the filter the Deploy screen applies to whole models: the architecture for a GGUF, `hf_architectures` for a safetensors folder, `folder_formats` for a model package folder.
- `wholeModels.ts` - `wholeModelsOf` names each un-sliced model of the cluster catalog once, collecting its holders and `source`, the Hugging Face repository and file any holder downloaded it from (matched by path in the peer's `hf_sources`), with the other parts of a split file. `tensorParallelModelsOf` groups `ShardSet.tp_parts` by source group and TP width, preserving rank holders for the Deploy screen. The menu the Deploy screen needs before it has a plan; a model whose GGUF header gave no layer count stays in the list on purpose, so the node can say what is wrong with the file.
- `wholeModels.ts` `networkCatalogOf` - the cluster catalog as one `CatalogResponse` (one row per file name, failed peers skipped), the Models screen's source for a demonstration visitor.
- `format.ts` - number/time formatting in the active locale plus node-state
  labels, including the `idle` state distinct from `serving` and `noAir`.
- `thermal.ts` - pure temperature-band and highest-known-reading helpers used by
  the GPU badge; missing or non-finite readings stay explicitly unknown.
- `gpu.ts` - `sumVram`/`vramUsedPct`: the VRAM summed over the cards that
  report it, `null` when none reports (unified memory, a card with no reading).
  It is what the Flow's miniature card shows - before it read only `gpus[0]` and
  half the hardware of a box with two cards vanished from the screen. Tests in
  `gpu.test.ts`.
- `deploymentParts.ts` - `withDeploymentParts`: on a member that is not an admin, which knows only itself, adds each part of the admin's deployments answer (`parts`, node name and layers, given to a worker or visitor the list is open to) that is not this machine's own as a canvas entry with no address, route, load or hardware, marked `shared_only`, so the Flow draws the machines by name and its card shows only what was shared. Test: `deploymentParts.test.ts`.
- `networkGraph.ts` - flattens `ClusterView` into per-model layer-range lists for the canvas; `canvasModelIds`/`selectedCanvasModel` are the Flow bar's model list and choice, shared with the Dashboard so its actions hit the model on screen.
- `networkLayout.ts` - canvas node positions persisted by deployment
  fingerprint (the dragged gateway enters as `GATEWAY_LAYOUT_ID`);
  `CARD_SIZE`/`COMPACT_CARD_SIZE`/`GATEWAY_SIZE` feed edges, arrangement and
  dragging, and `readCardModes`/`writeCardModes` keep which Flow cards are
  minimized. `deployLayout` is the Deploy Studio's arrangement: multi-stage
  plans in columns, a single stage and machines without a range side by side.
- `peerSpeed.ts` - `rateSpeed`: the decode/prefill tone of a slice from its
  ratio to the fastest of the same model; with a single measurement, `solo`.
- `networkPeers.ts` - how the panel reads the peer list: who serves the active model (pipeline order) vs who is on the network without a slice.
- `clusterVersion.ts` - `ClusterVersionStatus` (`{roster_seq, card_seq}`,
  `NodeInfo.cluster_version`) and `formatClusterVersion`, which shows a peer's
  announced `<roster seq>.<card seq>` as it is.
- `admissions.ts` - admission requests on both sides: `useAdmissions` (what
  this network received, admin only), `useAdmissionRequests` (what this node
  asked of other networks) and `admissionsApi` (`decide`, `join`, `forget`).
  The grant never reaches the browser, so there is no type for it.
  `decide` takes an optional credit granted to a visitor's account on
  approval (`grant_micro`); `AdmissionRecord.account` is the account its home
  statement named.
- `publicLatency.ts` - `usePublicLatencies(keys, enabled, refreshKey)`: round
  trip from this node to each listed network, from
  `/api/ui/network-chat/lobby/latency`. Nothing is asked until `enabled`,
  three networks are measured at a time, answers are cached 60 s, and a
  network that does not answer is `"failed"`.
- `publicStats.ts` - `usePublicStats(endpoint, key, enabled, refreshKey)`:
  models, node count and VRAM of a network this machine is not in, asked from
  that network's principal through the node. 30 s cache, one retry after 3 s
  when the principal answers that it is still computing, `null` otherwise.
- `networkStats.ts` - aggregates only data present in the `ClusterView`:
  nodes, average RTT, known VRAM and served models. Each metric stays null
  when the source does not provide it, so the UI shows unavailable without
  inventing zero.
- `polling.ts` - the fast 2s and idle 10s cadences used by jobs and offers.
- `connection.ts` - `isConnecting` (the node is `discovering` or
  `authenticating`), `connectionStuck` (that step has lasted
  `CONNECTION_STUCK_AFTER_SECS`, 60 s), `awaitingModels` (the token arrived
  less than `MODELS_GRACE_SECS`, 90 s, ago, so the models may still be on
  their way) and `clusterOutOfSight` (connected, but no other peer in sight).
- `networkScope.tsx` - `NetworkScopeProvider`/`useNetworkScope`: which
  network a screen reads (`null` the own one). `useCluster`,
  `useClusterCatalog`, `useDeployments`, `useImageDeployments`,
  `useSidecarLinks`, `usePeerRuntime`, `useMachineDownloads` and
  `useNetworkRtt` send its id as `x-<slug>-network` (`api.ts` `network`
  option, the conditional cache keyed per network), which the gateway routes
  to that membership (`backend/gateway/http.rs` `membership_dispatch`), and so
  do the deploy helpers of `api.ts` given a `network` (`addNode`,
  `removeNode`, `undeployPipeline`, `redeployDeployment`, ...). A scoped call
  still sends this node's connection key: the node checks it with the
  operator's session and lets the operator into that network
  (`auth::ScopedOperator`). The Dashboard and `DeployTabs` provide it.
- `queries.ts` - every read the panel does, as react-query hooks with polling
  intervals. `useConnection` reads `GET /api/ui/connection`, every 2 s while
  connecting and every 15 s otherwise. `useServableModels(fast)` reads
  `/v1/models` every 3 s instead of 30 s while `fast` (the Chat passes it
  while connecting or awaiting the first models). `useJoinedNetwork(id)`
  reads `GET /api/ui/memberships/{id}/network` every 30 s (a joined
  network's published settings and what its rules give this role, key
  `["memberships", "network", id]`, so invalidating the memberships refreshes
  it too). `useCluster`, `useJobs` and `useOffers` use conditional GETs;
  jobs and offers slow to 10s when idle and return to 2s while active.
  `useModelDownloads` derives the `model_download` jobs from `/api/ui/jobs` and
  is shared by the remote-model and transfers screens.
  `useServingMachines` lists the other live peers that are not visitors (where a download
  can start) and `useMachineDownloads(nodeId)` polls that machine's downloads through
  `listRemoteModelDownloads`; `api.ts` passes an optional `nodeId` to every download call and
  `rescanModels(nodeId)` asks a machine to walk its models folders again.
  `useCacheTypes` reads the installation-wide K/V cache representation from
  `/api/ui/cache-types`; the deployment inspector applies combo changes through
  the same endpoint. The add-machine dialog reads and updates the selected
  peer's representation through the target-aware deploy flow, so cache choices
  are applied on that machine before launch.
  `useChatTelemetryNetwork` asks the authenticated gateway for the directional
  transport and RTT observed by the exact chat execution, and
  `usePeerRuntimes` reads `/health` for the peers in that trace without polling
  the whole cluster. `useNetworkRtt` asks the same route for all complete
  deployed model routes and refreshes them every 15 s. The
  backend gathers fresh directional probes from the gateway and every serving
  peer, so a whole-model deployment with one head is included even when the
  graph has no edge. The response sorts routes by aggregate RTT and then node
  ID; an incomplete leg remains unknown rather than becoming zero.
  `useInferenceHeads` polls the model head view every 15 s for every profile;
  this is a capability slice, not a general peer list.
  `useNetworkChat` polls the authenticated network-chat snapshot so the Sidebar
  can show unread messages while the chat route is unmounted.
  It takes the room (`"network"` by default, `"lobby"` for the room that
  non-members read); only the main room uses the bare `keys.networkChat`
  entry the Sidebar counter and the plugin bridge share.
  `useClusterLogs` reads the process log of the admin's local replica,
  optionally filtered by `deploy_id`, and refreshes the console every second.
  The city lookups of the location editor are not hooks: see `geo.ts`.
  `useAdminSurface` is the one-shot shell probe: it distinguishes
  available, token-required and local-only states without exposing the token.
- `stableRecord.ts` - preserves the identity of a shallow record while its
  values remain unchanged. It prevents effects that capture `useQueries` data
  from writing state on every render; the Chat regression test covers this
  navigation freeze.
- `profile.tsx` - the persisted profile the node delivers at `/api/ui/node`
  (`admin`/`worker`/`visitor`), the provider and `useProfile()`. There is no setter
  nor `localStorage`: the browser only presents the value and derives the
  menu/route guard from it. **It is not authorization** - the backend remains
  the boundary.
  `secondary` is true for an `admin` that is not the principal
  (`authority_level === "secondary"`): it deploys models and otherwise sees
  what a node sees, so principal-only controls check `!secondary`.
- `access.ts` - which route each profile opens. `RESTRICTED` maps a route
  prefix to the list of profiles; for `visitor`, `/chat`, `/network-chat` (its
  menu entry only when `useNetworkChatOpen` says the network opens the Chat to
  visitors), `/documentation`, `/config/keys/api` and `/config/network` are visible. The
  network participant list and the administrative preferences stay closed to
  infer. In Chat, that profile also hides the summaries and the telemetry panel.
  `canAccessRoute(path, profile)` is
  read by the guard in `../App.tsx` **and** by `navForProfile` in
  `../components/nav.ts`, on purpose: two lists would give a menu that offers
  what the route refuses. Plugin routes stay open to every profile; the native
  restrictions of `visitor` still apply to `/logs`, `/statistics` and the other
  POM surfaces. Tests in `access.test.ts`.
- `theme.tsx` - dark/light theme provider backed by `data-theme` + `localStorage`.
- `toast.tsx` - toast context (success/error/warning/info) with auto-dismiss.
- `unsavedChanges.ts` - the registry of forms with unsaved changes: `useUnsavedChanges(dirty)` (called by `SaveBar`) counts the caller in the nearest `UnsavedChangesGuard` (`components/`); apart from the guard so `ui.tsx` does not import the dialog. `windowUnsaved(key)` is a dock window's guard as the page sees it (inline windows register under their key, an iframe window sets `pomUnsavedChanges` on its own `window`), read by `WindowsProvider` before closing or moving a window.
- `transferStatus.ts` - predicates over `TransferJob` for the transfers UI and for the bell.
- `transferLabel.ts` - how a slice names itself on screen (model + layers, hash on the side).
- `modelProvider.ts` - serializes the remote search, filters download jobs,
  computes the derived cadence and only computes a percentage when the backend
  knows the total bytes. `api.ts` keeps the typed client of every
  `/api/ui/model-provider/*` route (the token config answers only `configured`,
  `masked` and `source`, never the raw token), but the search, downloads and
  token screens are the Hugging Face plugin's (`pom-plugin-hugging-face`): the
  POM only uses the download calls for the deploy screen's **Download here**
  (`useMachineDownloads`, `startRemoteModelDownload`).
- `modelSearch.ts` - `MODEL_SEARCH_ROUTE` (`/huggingface/models`) and
  `modelSearchRoute()`, that route while the Hugging Face plugin serves it or
  `null`; the Chat's download step and the first run guide use it, falling back
  to `/plugins`.
- `peerName.ts` - how a **machine** names itself on screen: `nodeLabel(nodeId, hostname, short)` (the announced name, else the last name the node's book holds, `knownNodeName`, else the short id), `peerDisplayName` over it, and `uniquePeerName` (tie-break by id when two nodes share a hostname). The book comes from `GET /api/ui/node-names` through `queries.ts` `useNodeNames` (mounted once in `App.tsx`, `setKnownNodeNames`), so a machine that left keeps its name on every screen; a screen that names a machine by id uses `nodeLabel`, never `hostname || short_id`.
- `types.ts` - all API shapes served by the node, one authoritative source,
  including `ClusterLogEntry` and the authority state of the logs switch.
  `PathsResponse` also includes `workspace_root` and `default_workspace_root`,
  the persistent root shared by projects and dynamic plugin data.
  `ShardSet.shards` is the pipeline `parts` array and `ShardSet.tp_parts` is
  the tensor-parallel array. TP `DiscoveredModel` entries carry `tp_rank` and
  `tp_size`, which the UI turns into one-based labels such as `1of4`.
  Whole-model mode does not expose GGUF cuts in the inspector: the map chooses
  a single machine and the frontend sends no prefix selection.
  `SliceLayerOptions` carries the starts and architectural options for the
  single-range slicing controls, while `SizePlan` and `TpSlicePlan` carry the
  destination disk-space estimate shown before writing.
  `tpPartsOf` normalizes a missing optional wire field to an empty list before
  catalog consumers iterate it. DiscoveredModel.multipart_parts carries the
  ordered physical files and multipart_error carries the concrete reason a
  declared set cannot be sliced; the UI uses metadata_complete to avoid
  displaying a first-part byte count while enrichment is pending.
  `RuntimeParams.hidden_state_dtype` is the deployment-wide
  f32/f16/f8/i4g64/i4g128 choice; f16 remains the default and f32 is lossless
  at four bytes per value.
  `RuntimeParams.max_new_tokens` is only the size of one backend leg. The
  cycle detector settings in `RuntimeParams` control the gateway's bounded
  repetition safety stop and can be disabled explicitly. The total output
  capacity comes from live runtime context and `/v1/models`, not from a second deployment field. `PhaseTrace` carries the effective dtype and
  hidden-state bytes per hop. `RequestTrace` carries the server trace id, local
  spans, outside-node accounting, first-token boundaries, connection reuse
  counts and stream measurements when the backend publishes them.
  `ChatTelemetryNetwork.pipeline_cost` carries the observed execution cycle
  legs and measured per-hop compute, while `pipeline_routes` carries every
  complete deployed route for the Dashboard's Gateway card, costed by the
  backend like the planner (`network_ms`, `return_mode`, `total_ms`). The observed cost is optional because an asynchronous return
  callback may not expose a sender-side RTT.
  `GpuStat.power_watts` is optional telemetry: the detail card shows the value
  when NVIDIA or AMD exposes the card's power and keeps it unknown when there is
  no such reading.
  `PluginStatus` is the local contract of ONE independent plugin (see
  `crates/node/src/plugins.rs`), consumed by `usePlugins`/`useEnterpriseStatus`
  (the second is a selector over the first, for the `plugin_code` `"logs"`
  specifically). When inactive, `useEnterpriseStatus` drops audit caches so old
  data is not shown again. Updating the `pom` binary itself is a separate
  contract, `PomCoreUpdateStatus`/`usePomCoreUpdateStatus` - never mix the two:
  the Plugins screen only applies plugin updates, and `About.tsx` only applies
  the `pom` update, each after an explicit confirmation by the operator.
- `speculation.ts` - the single speculation choice (`none`/`mtp`/`lookup`) over
  `mtp_enabled` + `speculative_decoding_enabled`, and `MTP_MIN_PROBABILITY`
  (0.75, the node's default), written when MTP is chosen.
- `adminDelegation.ts` - admin delegation as the screens read it, from each
  peer's `node.admin_delegated`: `adminMayManage` (this node, an admin, or a
  delegated worker), `withholdsManagement` (a worker known not to delegate:
  DeployModel hides "Download here" there), `delegatedWorkers` (the Plugins
  screen's targets) and `delegationLabel` (the "Delegated" / "Not delegated"
  tag on admission records). The worker enforces it; these only avoid
  offering what it would refuse.
- `pluginTarget.ts` - `withPluginTarget(path, nodeId)` adds `?node_id=` to a
  plugin management call (never a plugin's screens, assets, events, RPC or
  lifecycle) so this node forwards it to that machine (`remote_management`).
- `pluginCluster.ts` - one plugin across the managed machines:
  `clusterMachines` (this machine, delegated workers, then the workers that
  did not delegate, greyed; never an admin), `machinePlugin` (installed version
  and the one next step: install the newest release compatible with that
  machine, registering the repository there first; update a GitHub install;
  activate the license; apply a licensed update), `useMachinesPlugins` (each
  machine's plugins and repositories, query key `cluster-plugins`),
  and `runMachineAction`; releases come from `pluginReleases.ts`.
- `pluginEngineRoutes.ts` - the `engine_routes` a plugin's release declares, for the install dialog:
  `engineRoutePath`, `engineRouteDetail` (media, size, unit, whether the input is kept) and
  `engineRoutesWiden` (an update that adds or widens a route).
- `pluginCatalog.ts` - reads the public plugin catalog through this node
  (`/api/ui/plugin-catalog`, `api.ts`), so the page never leaves its own origin
  and the store's CORS policy does not matter; `fetchPublicPluginCatalog` takes an
  optional `{q, page, perPage}` (search and paging done by the server, `total`
  is null from a server without paging), `fetchPublicPlugin(code)` reads one
  entry (null on 404), and `supportedPlatforms` lists the systems with builds. It validates required fields
  for each commercial release and discards plugins without a valid release, unless the store marks them `coming_soon`: those stay listed (the license server counts them in `total`) with a "Coming soon" badge and no Buy button.
  GitHub sources stay local: the catalog's `github_url` (a free plugin the
  license server lists as installed from GitHub) is only a suggestion, accepted
  solely as `https://github.com/<owner>/<repo>`, and the Plugins card registers
  that repository only when the operator clicks "Install" (which then
  installs its newest release for this node), much as pasting it in the
  repository box. Nothing is registered or installed from
  the catalog on its own; other repository fields stay ignored. `featured` and
  `pom_team` are display badges. `sales_mode` (`"contact"`: no price is
  announced, the team sells by offer; anything else reads as `"checkout"`, so
  an older license server keeps working) and `promotion` (percent, terms,
  reach, end; dropped when malformed or already over) say how the site sells
  the plugin. `pluginPricing.ts` turns them into what a card shows:
  `formatPluginPrice`, `salesByContact`, `promotionFor` (also false once the
  promotion ends on a page left open) and `termPrice` (the full and the
  discounted price, rounded like Paddle's percentage). Missing optional fields remain unknown; images are accepted only
  from the expected public host and URLs may not embed credentials. Published
  `description_pt_br` values are validated too. License state, activation
  candidates and usage by `plugin_code` come from the node's authenticated API
  (`PluginStatus`), never from the public catalog.
  `pluginPurchase.ts` builds the site's purchase-wizard URL
  (`pieceofmind.cloud/comprar/?plugin=<code>[&interval=][&lang=pt|en]`:
  account, billing details, Paddle, then the license key), opens it in a new
  tab (`navigateToPluginPurchase`) and sends no credentials; for a plugin sold
  by contact, `navigateToPluginContact` opens the site's contact form about it
  (`/contato/?plugin=<code>`), and `publicPluginStoreUrl` points at its card in
  the site's store. `usePublicPluginCatalog` in `queries.ts` manages
  loading, errors and periodic refreshes. `useGithubRepositories` reads
  `/api/ui/plugins/github-repositories`, an authenticated local list that does
  not depend on the commercial catalog. Each source reports `manifest_path`
  and may return the original UI manifest when its source is `ui/manifest.json`.
  `useDevelopmentPluginSources` queries mounted sources only for the admin
  profile when `pom_dev_mode` is enabled. Its DTOs describe local builds and
  installs without compiler output. It can install inactive plugins as
  development builds without a license or licensed features, and does not
  replace the GitHub release selection. `PluginStatus.development_install`
  distinguishes a local artifact from license validity. Status also includes
  `installed_at`, `update_checked_at`, `installation_error` and
  `public_install` from the node's actual state; do not derive the last-install
  time from the heartbeat. `active` means the host is ready, while `state`
  continues to describe license validity. A public installation keeps
  `licensed_plugins` empty and uses separate local state without a lease.
  `license_expires_at` is the actual license expiration from
  `GET /v1/licenses/status` and is the field for "License valid until" on the
  Plugins screen. Never use `lease_expires_at`, a short technical renewal
  deadline extended by the heartbeat. Status also exposes the GitHub URL for a
  locally installed public repository. Available releases and read errors
  belong to the repository registry, not the license catalog, and do not change
  `licensed_plugins`. `preferences_schema` comes from the installed manifest;
  `preferences` are local values sent only to the plugin's local configuration
  route and never to the license API.
- `*.test.ts(x)` - unit tests exist for chatScroll, chatStream, deleteModel, deployMemory, wholeModels, networkGraph, networkLayout, networkPeers, transferStatus (run with `npm test`).

## Key functions

### api.ts
- `request<T>(path, opts)` - the single ordinary fetch path: JSON body,
  same-origin credentials for the server session, connection-key auth for
  administration, and the dedicated `pom-[node_id]` API key for `/v1/*` and
  `/api/generate`; a 401/403 replaces that key once and retries.
  Everything in the app goes through it; the human token remains in memory only.
- `requestConditional<T>(path, opts)` / `api.getConditional` - GET with an
  in-memory ETag cache. It sends `If-None-Match`, returns the cached object
  without parsing a 304 body, and falls back to an unconditional GET if a new
  tab receives a bare 304.
- `clearConditionalCache()` - clears conditional snapshots; changing the
  connection key does this automatically so a new node cannot reuse an old
  node's state.
- `class ApiError` - carries `status` and the decoded JSON `body` so 409-style refusals (e.g. delete warnings list) survive to the caller.
- `onAdminSessionLost(handler)` - subscribe to "the administrative session is
  gone". Every refusal path checks the node's `x-pom-admin-error` header
  (`backend/auth.rs`): `missing-token`/`invalid-token` on an administrative
  path drops the in-memory token and notifies. The header, not the sentence -
  the body text is for the person and changes with the locale. A profile 403
  (`profile not authorized for this route`) is deliberately not this: sending
  an authenticated operator back to the gate would only make them re-enter to
  see the same refusal.
- `brand.ts` - the product identity on the screen side: `brand` (name, tagline, slug, logo/mark/favicon URLs) from the generated `src/brand/brand.json`, same source the binary embeds. `storageKey(name)` prefixes every `localStorage` key with the slug (`pom.theme`, `pom.locale`, `pom.connectionKey`, `pom.chat.sessions`, `pom.deploy.last`, `pom.network-layout`), which is what makes renaming the product one edit - and why a rename drops local preferences, deliberately: they belong to another product's keys. `brand` is a mutable copy: `applyBranding` puts an operator's branding (Business Pack, `GET /api/public/branding`) over the product's name, tagline, logos, mark, favicon and tab title, never the slug; `main.tsx` applies the browser's cached copy (`cachedBranding`) before the first render, or waits for the node (`refreshBranding`, 1.5 s at most), and remounts the app when it changed (`onBrandingChange`, `reloadBranding` for the plugins). `brandArt(theme)` and `brandMarkImage()` give the branded art for the sign-in screens, the Chat's opening screen, the puzzle and the POM menu, `null` meaning the product's own; under a branding `i18n/locales.ts` reads POM and PoM in every message as `{brand}` (`brandedTemplate`). Tests: `brand.test.ts`.
- `licenses.generated.ts` - static catalog generated by
  `apps/frontend/scripts/build-licenses.mjs`, with name, version, license,
  repository and ecosystem of the direct dependencies listed in About. Do not
  edit by hand: after changing manifests, run `npm run licenses` in
  `apps/frontend` and version the result too.
- `setConnectionKey` / `getConnectionKey` - module-level credential persisted in `localStorage` key `pom.connectionKey`; seeded by `useNode()` from `GET /api/ui/node`. A changed key also clears conditional GET snapshots.
- `ensureChatApiKey` / `forgetChatApiKey` - keep the UI-only `pom-[node_id]`
  key in memory and recreate it after revocation without exposing its value.
- `streamSse(path, body, signal)` - async generator yielding each `data:`
  payload of an SSE stream (blank-line framing); used by Chat for
  `/v1/chat/completions`, with one replacement-key retry.
- `api.get/post/del` - typed conveniences over `request`.
- `devUpdate(nodeId)` - update+restart a machine, repassing to a peer when `node_id` is not this node (`src/devupdate.rs`).
- `addNodeOptions` / `addNode` / `removeNode` - query the selected machine's
  local catalog and cache settings, then add/remove one machine to a deployed
  model (`/api/ui/deploy/node{,/remove}`). Add and remove responses carry the
  deployment version when a persisted deployment is being edited.
- `undeployPipeline(group)` - take the whole pipeline out of service: `POST /api/ui/undeploy` asks every machine serving the model to release RAM/VRAM at once and returns an `UndeployReport` (machine by machine; `released` only when that node confirmed). Nothing is deleted from disk.
- `leaveNetwork(nodeId?)` - `POST /api/ui/leave`. Without `nodeId` this node leaves; with a peer's `node_id` this node forwards the request to that peer (`webui::forward_leave`) - the panel only uses relative paths, so acting on another machine is always a relay through the local node.

### types.ts
- `NetworkChatRequest`, `NetworkChatSnapshot` and related types mirror the
  network-chat action and snapshot contract. `NetworkChatEvent` preserves
  `node_id` as the identity key instead of using hostname as a key; the route
  resolves that identity to the dashboard's display-name map at render time.
- Authoritative shapes with pointers to their Rust origin (comments cite `src/backend/webui/`, `src/backend/transfer.rs`, `src/backend/admin.rs`, `src/backend/reqlog.rs`, `src/backend/deploy/`, `src/models/plan.rs`, `src/models/deployment.rs`, `src/inference/runtime.rs`, `src/utils/sysmon.rs`).
- `ServerState` - `"disabled" | "starting" | "ready" | "idle" | "failed" | "thermal"`; `idle` means a live peer unloaded its model, while thermal is distinct from an unreachable or failed peer.
- `ClusterView` / `PeerView` / `ModelCapability` - the network/dashboard model.
  `ClusterView.traversal` (`TraversalView`) is the NAT traversal diagnosis of
  the node that answered, not of the cluster; it is optional because an older
  node does not send it.
  `PeerView.rediscovering` distinguishes "the address died, the network was
  already asked" from `unreachable` ("it answered and the reading broke");
  `ModelCoverage.unreadable_nodes` names the machines the coverage depends on
  without being able to read them, and it is what keeps the panel from painting
  "complete" in green in that state. See
  `docs/subsystems/p2p-network.md`, "Address that stopped answering". The
  in-flight load of `PeerView` is `null` when the peer's live report did not
  arrive; zero only represents a peer that actually reported being idle.
- `ShardSet` identifies a slicing round with the technical `group`, readable
  `model_label`, `pom_id`, optional local `mmproj_path`,
  `mmproj_candidates` and `mmproj_reason`; `DeployPlan` carries the same
  candidate list so the deployment inspector can submit an explicit projector
  path without any source SHA-256 lookup;
  `DeploySelection`, `DeployStep`, `DeployTpTarget`, `DeployPlan`,
  `RuntimeParams`, `DeployCandidate`, `DeployMachine` are the deploy screen
  shapes. `DeployPlan` also carries the operational name, strategy, RTT route
  alternatives, projected load and the selected head projector reason, while
  `DeployMachine` carries GPU/RAM capacity plus optional live GPU/RAM usage
  percentages. Its live load and
  route load distribution are nullable when the survey could not read the
  peer, so the deploy screen can say that the value is unavailable.
  `DeployStep.parts`
  carries merged-slice steps, `primary` marks whoever holds layer 0, and the
  optional `exec_start`/`exec_end` pair identifies the sub-range actually
  executed by that step. `start_layer`/`end_layer` remain the physical range
  loaded on disk, so old responses without the pair fall back to that range.
  `DeployPlan.tp_targets` describes pre-sliced TP ranks separately from
  pipeline steps, including the source hash/path used by a transfer.
  `RuntimeParams.fit_memory` enables llama.cpp memory fitting and is normalized
  off for tensor parallel deployment. `RuntimeParams.fit_memory_margin_mb` is
  the per-device safety reserve, defaulting to 256 MiB. There is no engine
  choice: llama.cpp runs every model the POM serves (a plugin inference service
  is `inference_service`). `DeployPlan.is_moe` comes from the
  node's GGUF expert metadata; the deploy screen must not infer MoE from a
  filename. `inference_mode_supported` and `inference_mode_reason` keep an
  unsupported execution mode (Tensor Parallelism of a MoE model) visible.
  The capacity preview is an analytic planning estimate, not the effective
  placement reported by the real load; the deploy screen keeps that distinction
  visible in its capacity warning.
  `DeployPlan.capabilities` is the backend tri-state contract for conditional
  global controls, including source and reason. The UI does not infer model or
  topology support from names; unknown remains visible but disabled.
  `PeerRuntimeHealth` carries the selected path (`dense/llama.cpp`) alongside
  `mtp_ready` and an optional `mtp_allocation` and `mtp_unavailable_reason`;
  the dashboard detail card reads these fields from `usePeerRuntime` so the
  actual VRAM/RAM placement and a failed MTP attach are visible.
- `isWholeModel(m)` - a whole `.gguf` vs a slice (`shard_range == null`).
- `SizedRange` / `SizePlan` / `TpSlicePlan` / `PlannedShard` / `SplitPlan` -
  size-, tensor- and budget-driven slicing plans. Budget-driven shards expose
  `weight_bytes`, `kv_bytes` and `total_bytes`; those are the byte arithmetic
  returned by the node planner, not display-only estimates.
- `UndeployOutcome` / `UndeployReport` - per-machine result of an undeploy: `released` is `true` only when that machine confirmed, `error` carries the reason otherwise.
- `TransferOffer.md5` is documented as always empty: verifying the file is the receiver's job after accepting (`/api/transfer/manifest`), because computing the digest to offer held the notification up for the whole file read (3 min 23 s of MD5 on a 4.2 GB slice).
- `AdminAuthorityView` describes the principal, the secondary admins and the
  promotion chain (no transfer, no resignation). `adminAuthority.ts` keeps mutations behind a contract and does not
  encode key, signature or grant-storage decisions.
- `trustFingerprint.ts` - used only by the deprecated `Setup.tsx`: `fingerprintFromTrustDocument` computes the public
  fingerprint (SHA-256 of `anchor.principal.pubkey`), the same as the Rust
  module, and returns `null` for anything that is not a trust document. It uses
  `crypto.subtle` when it exists and, outside a secure context (the wizard
  opened over HTTP on the machine's IP), the pure TypeScript `sha256` of the
  same file - without it the fingerprint never appeared and the wizard's
  "Continue" stayed disabled with no warning.

### queries.ts
- `usePanZoom.ts` - free pan and zoom of the Dashboard and Deploy maps: the view is a
  translate plus a scale (`contentStyle`), the dotted background follows it
  (`surfaceStyle`), the wheel zooms around the pointer through a native non-passive
  listener, `toMap` turns a pointer into map coordinates for card drags, and
  `resetView` returns to the origin at zoom 1. With a key (`map-view.dashboard`,
  `map-view.deploy`) the last view is saved in `localStorage` 250 ms after it stops
  changing and restored on reload; unreadable or blocked storage opens at the origin.
- `useAdminSurface()` - one-shot shell probe (`retry:false`, no focus refetch):
  a valid server session means available, a localhost policy
  refusal means the local-only state, and other refusals keep the token gate.
  It subscribes to `onAdminSessionLost` and re-probes: the administrative
  session lives in the node's memory, so a restart or the 8h expiry kills it
  with the tab open, and a once-per-load probe would leave every screen
  printing the server's raw 401 with no way back to the gate. It re-probes
  only when the last answer was `available` and no probe is in flight: the
  probe's own 401 also signals "session lost", and invalidating an in-flight
  probe cancels and restarts it - thousands of probes a minute, the tab stuck
  on the dashboard.
- `useAdminAccess()` - public one-shot metadata for the administrative password
  gate; it never receives the password.
- `useAdminAccessInfo()` - authenticated administrative settings, exposing only
  whether a password is configured to the Preferences screen.
- `useNode()` - polls `/api/ui/node` every 4s after the admin gate, stores
  `connection_key`. That field is not decoration: it is what authenticates
  every later call that needs `ConnectionAuth` (`/admin/*`, `/api/ui/leave`).
  It also carries `authority_level`, the **effective** administrative
  authority, which is what decides whether a screen offers an administrative
  act - `profile: admin` alone grants nothing.
### pluginCatalog.ts
- `releaseForTarget(releases, os, arch)` selects only a release whose system and
  architecture match the local node. With no known target or no match, it returns
  `null` so the UI does not present another platform's release.
- `usePeerRuntime(nodeId, enabled)` 15s (stale 10s) - that machine's `/health`,
  as `optional` (a node without the route answers 404 and the section disappears).
  The `enabled` flag is only turned on with the card of a serving machine mounted:
  asking always would be a per-peer fan-out on every panel cycle, for a section
  that is almost always closed.
- `useCluster()` 5s with conditional GET, `useChatCapabilities()` 5s from
  `/api/ui/chat/capabilities` (vision, thinking availability and coverage
  aggregated for the active model), `useLocalCatalog()` 30s (stale 15s), `useClusterCatalog(enabled)`
  60s, `usePaths()` (stale 30s), `useCacheTypes()` (stale 30s), `useJobs(enabled)` 2s
  while running or 10s idle, `useTransfers(enabled)` 2s, `useOffers(enabled)` 2s while
  waiting or 10s idle, `useAdminNodes()` 8s, `usePluginUi()` 30s (the active
  plugins' `pom-plugin-ui/v1` manifests),
  `useServableModels()` 30s. `useViewRevisionRefresh(enabled)`, mounted
  once by `App.tsx` past the gate, invalidates `/v1/models`, the
  network deployments, the cluster and the Chat capabilities when
  `NodeInfo.view_revision` moves (an admin's feed changed what this member
  may see or call), so a saved setting shows within the 4 s node poll.
  The latter preserves `context_length`,
  `max_input_tokens` and `x_pom.engine`/`x_pom.engines` from `/v1/models` (the
  Chat attachment guard and host SDK engine model picker). A refusal
  or transport failure in the capability read becomes the explicit
  `unavailable` state, never an empty capability.
- `useCluster()` 5s with conditional GET, `useLocalCatalog()` 30s (stale 15s), `useClusterCatalog(enabled)` 60s, `usePaths()` (stale 30s), `useCacheTypes()` (stale 30s), `useJobs()` 2s while running or 10s idle, `useTransfers()` 2s, `useOffers()` 2s while waiting or 10s idle, `useAdminNodes()` 8s, `useRequestLog({node_id, user, api_key, model, prompt, from, to, limit, offset})` 3s, `useRequestStats({node_id, user, api_key, model, prompt, from, to}, enabled)` 30s while the statistics tab is open, `useServableModels()` 30s. The two catalogs switch to 2s polling while `metadata_complete` is false, so the quick inventory is replaced by the headers without waiting for the normal interval.
- `optional(promise, fallback)` - swallows only 404 (an older node lacking a route is not an error to surface); used by jobs/transfers/offers/request log.
- `useOffers()` uses 2s while an offer is waiting and 10s when empty. An offer
  is a question waiting on a human, not a progress bar. With the sender no
  longer hashing the file before offering, the active cadence keeps that
  question responsive without charging an idle tab the same rate.
- `useAdminAuthority()` reads the authority presentation contract every 8s;
  `useOffers()` normalizes legacy slice offers for the activity bell.
- `invalidateAfterAction(qc)` / `useInvalidate()` - after a mutation, refetch node, cluster, jobs, admin-nodes and models at once.

### chatStore.ts
- `useChatSessions()` - `localStorage` list (`pom.chat.sessions`) capped at `MAX_SESSIONS` 50, kept in sync across tabs via the `storage` event; returns `{sessions, upsert, remove, clear}`.
- `ChatSessionProvider` / `useChatSessionController()` - one active session
  and the store actions shared by the Chat screen and `Sidebar`. The controller
  invokes the registered pre-change hook before a menu selection, new session or
  deletion so the Chat clears transient state; changing routes does not abort a
  live stream. `startStream` aborts the previous request when a new message is
  sent, while `stopStream` is the explicit user cancellation. Deltas are
  accumulated immediately but publish React and localStorage snapshots on a
  50 ms cadence while the stream is active; terminal and interrupted states
  flush immediately. Deleting a session prevents a finishing stream from
  recreating it.
  `startStream` also carries the optional Chat `inference_head` selection in
  the OpenAI-compatible request body and sends the conversation's
  `thinkingEnabled` value as `thinking_enabled`. The terminal result retains
  the same trace, timings and source metadata for the message-level Chat
  telemetry snapshot.
- `turnsOnly(messages)` - drops `role: "event"` entries (model-change marks) before the transcript travels in a request.
- `turnsOnly(messages)` - drops event marks and substitutes `requestContent` when a visible chat message carries private telemetry-analysis content.
- `historyContent(message)` - an earlier message as the request carries it: an image the model made as `[generated an image: ...]`, and an answer's tool runs as a leading `[before this answer the tools ... were called; call them again for a new request]` note (a text part first for multipart content). Without it the transcript kept only the text, and an answer like "one moment, I am checking" taught a small model to answer the same request again with that sentence alone, calling nothing.
- `titleFrom(text)` / `emptySession(model)` / `newId()` - defaults and ids; `titleFrom` stops the first message from overwriting a `titled` session's chosen name.

### Attachments

`pdfDocument.ts` (`readPdfAsText`) turns a PDF into text with one `--- Page N ---`
header per page, running OCR only on pages with fewer than 16 letters and digits,
and refuses whole what passes its limits (`PdfReadError.code`). Its two libraries load
on the first PDF, from `scripts/build-document-reader.mjs`'s folder; the `engine`
option is the test seam, and the legacy pdf.js build is what the macOS 12 WebKit can parse.

`nativeDictation.ts` (`NativeDictation`) has the shape of Web Speech and talks to
the macOS app's `pomDictation` bridge; the app answers through
`window.__pomDictationEvent`, and after `stop()` nothing more is delivered, so a
late word cannot refill a draft already sent.

`imageResize.ts` reduces images to at most 2048 px on the longest side and
preserves the proportion before assembling the multimodal request. When a
context is known, the budget is 90% of `context_length * 4` bytes, minus the
attachments already present; the JPEG quality and the longest side step down
iteratively to 512 px. The result carries the size and the `resized` flag, so
the screen can warn the operator. `chatStore`
preserves the request's structured parts so image attachments and attachments of
other types survive the history; text and files are still refused when they
exceed the budget, but an image only fails when not even the minimum thumbnail
fits.

### chatStream.ts
- `consumeChatDelta(previous, delta)` - legacy pure state machine that separates `<think>` reasoning from visible content without leaking a split delimiter across chunk boundaries (partial suffix held in `pending`); `consumeReasoningDelta` appends the structured OpenAI `reasoning_content` path directly.
- `streamErrorMessage(payload)` / `consumeChatError(previous, error)` - read the real message of an OpenAI-compatible error frame inside the SSE stream and keep it alongside the content already rendered.
- `finishChatStream(previous, metrics)` - flushes an incomplete trailing delimiter as literal text and records the legacy total rate, separated TTFT/prefill/generation/total timings and trace.
- `isPhasedHop(hop)` - discriminates `PhasedHopTrace` (split prefill/decode) from `LegacyHopTrace` so the telemetry table can render both shapes.
- Types `RequestTrace`, `PhaseTrace`, `HopTrace` - the per-hop telemetry
  contract from `inference/prefill/support.rs` and `backend/gateway/`. `PhaseTrace.selected_path` is
  the GGUF selection, while `executed_engine` and `executed_engines` are the
  backend facts (`llama.cpp`, `moe` or unknown when absent). The mismatch and
  mixed flags are evidence from the request, not a UI guess.
  `RequestTrace.cached_tokens` is optional on purpose: a node that does not
  report prefix reuse means "unknown", and the chat shows nothing rather than
  claiming savings it cannot prove. The trace also carries prefix candidate and
  transmitted-token counts, gateway miss reason and effective adaptive chunk
  size, reuse status, bounded prefill-overlap counters, and
  per-transport traversal distributions with execution RTT, measured network
  RTT, fallback and switch counts. The
  transport contract is aggregate by default, never one serialized entry per
  decode call. `RequestTrace` also exposes explicit HTTPS fallback counts and
  reasons, normal-mode token-cycle quantiles, and remote-stream delivery
  interval quantiles; the remote-stream contract also separates producer wait
  from queue wait, and profiling spans remain opt-in.

### deployMemory.ts
- `rememberDeploy(group, memory)` / `recallDeploy(group)` - last deploy (selection, params, merge) per model group in `localStorage` `pom.deploy.last`, capped at 20 models, oldest dropped by `at`.
- `usableSelection(remembered, ranges, machineIds)` - prunes remembered rows against what the cluster still offers (deleted slices, left machines); returns `null` when nothing survives so the caller keeps the node's own suggestion.

### profile.tsx / access.ts
- `PROFILES` / `Profile` - `["admin", "node", "infer"]` and the literal union.
- `DEFAULT_PROFILE` - `admin` only while `/api/ui/node` has not answered yet.
  The node's answer replaces the fallback as soon as it arrives. The context's
  `known` is false until then, and the shell fails closed on it: `App.tsx`
  opens no route and the Sidebar draws no menu, so an inference node never sees
  the administrator's screens (administrative preferences included) while its
  profile is pending or `/api/ui/node` is failing.
- `ProfileProvider({ children, initialProfile })` - reads the profile from `useNode()`;
  `initialProfile` exists only for presentation tests. It writes
  `<html data-profile>` and persists no state in the browser.
- `homeRoute(profile)` - the profile's starting screen: `/` for one that opens
  the panel, `/chat` for one that does not and for a visitor (which opens the
  Dashboard, exactly `/`, from the menu), and `/pieces` for a demonstration
  visitor (`isDemoUser`), who lands on the desktop with the Chat opened in a
  window once per visit (`components/pieces/DemoChatWindow.tsx`); `/pieces`
  is in `session.ts` `DEMO_USER_ROUTES`. `App.tsx` redirects with it instead
  of showing the refusal, otherwise `visitor` would open the interface in a dead
  end - and the refusal used to tell the person to switch profile, a control
  that no longer exists.
- `routeProfiles(path)` - the profiles that get in, or `null` when the route is
  free. It matches by segment (`/logs` covers future children, and **not**
  `/logs-antigos`) and the most specific key wins.
- `canAccessRoute(path, profile)` - for `visitor`, it allows only the conversation
  view, documentation, API keys and the local network. It is presentation, not
  credential scope; the real boundary stayed with `rdma-perfis-escopo-backend`.
  `components/nav.ts` uses the same result to keep the network in the infer
  profile's main menu and move documentation and API keys to the footer.

### theme.tsx
- `ThemeProvider` / `useTheme` - reads the theme from `document.documentElement.dataset.theme` (index.html stamped it pre-paint), writes `data-theme` + `localStorage` `pom.theme`. Dark is the default; the system preference does not override.

### toast.tsx
- `ToastProvider` / `useToast` - `push(kind, title, detail)`; error/warning linger 9s, others 4.2s; keeps the last 4 toasts; `fromError` surfaces `ApiError.message` verbatim; clears auto-dismiss timers when the provider unmounts.

### format.ts
- `bytes/megabytes/pct/num/duration/ms/rate` - `Intl.NumberFormat` in the active locale; null/non-finite render as a placeholder dash.
- `since(iso)` / `clock(iso)` - relative recency ("há 4 min" / "4 min ago") and clock time.
- `deployModelDisplayName(name)` - removes only a final `.gguf` and a final
  eight-character hexadecimal round hash from deployment labels; request
  values and model identities remain unchanged.
- `isServing(state)` / `serverStateLabel(state)` / `serverStateTone(state)` - the one place `ServerState` is compared/labeled, so screens never hand-roll the comparison.

### deleteModel.ts
- `deleteModel(path, name, confirm)` - confirm, `POST /api/ui/models/delete`, and on 409 with a `warnings` list re-confirms the list then retries with `force: true`. `confirm` is injected so screens choose how to ask (and tests need no `window`).

### networkGraph.ts
- `graphFromCluster(cluster)` - groups each peer's `capabilities` by `model_id` into `GraphRange[]` sorted by `start_layer`, for the model network canvas.

### network information

`types.ts` defines the shared `NetworkSettings` portrait and the
`NetworkInfoView` read envelope. `useNetworkInfo` in `queries.ts` queries
`/api/ui/network/info` for every profile and `invalidateAfterAction` invalidates
that portrait after configuration mutations. `geo.ts` is the client of the node's
offline city database: `geoCountries`, `geoCities` and `geoNearest` against a
`GeoSource` (`NETWORK_GEO` for the operator routes, `SETUP_GEO` for the
wizard), `NetworkPlace` (the location fields of `NetworkSettings`),
`publishedPoint` (a preview of what the node will publish for the chosen
precision; the node applies the rule again) and `placeLabel`. The UI never keeps
the connection key in the cache: the card export fetches it from
`/api/ui/network/card` only when the principal exports.

### publicLocator.ts

`usePublicLocator(key)` asks the node (`GET /api/public/networks/locate`) how
the network of a publisher `pk:` key can be reached: `direct` (pkarr record
with a public address), `relayed` (relays only), `unresolved` (no record),
`unknown` (the request failed or the node refused the key, which says nothing
about the network) or `checking`. The browser never probes or receives an IP: the node, which speaks
pkarr and the endpoint, does the resolving. 30 s cache per key; the refresh button on the
Public networks screen forces a new query.

### networkPeers.ts
The panel asks two questions, and the screen needs both: "who serves the
active model, in execution order" and "who is on the network" - the second
includes a machine connected without a slice, which is exactly the one that
shows nowhere when only the pipeline is looked at, and is where the next slice
would go.

- `pipelinePeers(cluster)` - peers on the active model sorted by start layer,
  falling back to all peers when none matches. Moved here from
  `components/PipelineRail` in 5423852; `Dashboard`, `PipelineRail` and
  `ModelNetworkCanvas` all consume it.
- `hasSlice(peer)` - whether the machine announces a slice: `model` empty with
  `total_layers` zero is what the node sends for a connected machine with
  nothing deployed (`webui::cluster`), and it is *not* the range "0-0" - it is
  the absence of a range. Used by `PeerDetailCard` (`cardRange`).
- `networkPeers(cluster)` - the whole network in two lists: `pipeline` keeps
  execution order, `others` (machines not in the pipeline) sorted by hostname.
  The guard against double-listing is the `pipelinePeers` fallback - when no
  peer matches the active model, `pipeline` already holds everyone and
  `others` must stay empty.

### networkLayout.ts
- `deploymentLayoutKey(model, peers)` - per-deployment fingerprint key (node id + range + `changed_at`), so hand-arranged layouts do not leak into a new deploy.
- `fallbackPosition(index)` / `readPositions` / `writePositions` / `clearPositions` - canvas persistence in `localStorage`.
- `autoLayout` / `deployLayout` - one column per stage; a `LayoutNode` with `role: "prefill"` heads its range and the other machines of that range (decode) take the next column, so a prefill/decode split reads Prefill -> Decode instead of two stacked heads. The canvases put the role in the layout key, so a saved arrangement does not keep the old one.
- `mergePositions(current, persisted, arrangement, nodeIds)` - keeps positions already visible when a new peer is added and uses the automatic arrangement only for nodes without a position.

### transferStatus.ts
- `isFinishedTransfer` / `isActiveTransfer` / `canCancel` - state predicates; only `running`/`verifying` can be cancelled.
- `isRecentlyFinished(job, now?)` / `isWorthNotifying(job, now?)` / `RECENTLY_FINISHED_MS` (5 min) - what the **bell** shows: what is running plus what just finished. Without this the outcome vanished from the screen at the instant it happened, and only survived on the Transfers screen. A missing `finished_at` (a node of an earlier version) never counts as recent: assuming "now" would fill the bell with old transfers on every load.

### transferLabel.ts
- `transferTitle(item)` / `transferHash(name)` - how a transfer or an offer presents itself: "qwen3:8b · L0–15" in the title, a short sha256 on the side. A slice's name on disk is the hash, and a hash identifies nothing readable; the label comes from the `.pom`, which the node sends along with the job. A whole model has no range and keeps being called by its file name, and a node of an earlier version (which sends none of that) falls back to the name too, without breaking the screen.

### guide.ts
- `useGuide()` reads the first run guide's state from `/api/ui/guide`;
  `currentGuideStep(state)` is the first step not done, or null.
  `useGuideActions()` gives `complete(step)` and `dismiss()`: a screen calls
  `complete` after its own save succeeded. Both are no-ops once the guide
  ended and never throw, so they cannot disturb the save that triggered them.
  `GUIDE_MODEL_REPO` is the model the guide has a new machine download.
  `WIZARD_STEPS` and `isWizardStep` name the steps taken by the first run
  wizard (`components/FirstRunWizard.tsx`) instead of a hint.

### randomName.ts
- `randomSlug()` - a random name of two words and a two digit number
  (`quiet-harbor-42`), offered by the first run wizard for the machine and
  the network.

### chatScroll.ts
- `isNearBottom(metrics, threshold = 32)` - decides whether streaming keeps the chat pinned to the bottom.

## Links to the rest of the app

- Routes/components importing `lib/*` (counted by import): `queries` (19), `format` (17), `toast` (16), `api` (16), `types` (12).
- `routes/Chat.tsx` renders the composer/transcript and consumes `chatStore` and
  `chatScroll`; `chatStore` owns the `chatStream` parsing and `streamSse` call
  against `/v1/chat/completions` so the stream survives route unmounts.
- `routes/DeployModel.tsx` is the only consumer of `deployMemory`.
- `components/ModelNetworkCanvas.tsx` is the only consumer of `networkGraph` + `networkLayout`.
- `networkPeers` is used by `components/ModelNetworkCanvas.tsx`,
  `components/PipelineRail.tsx` and `routes/Dashboard.tsx` (`pipelinePeers`),
  and by `components/PeerDetailCard.tsx` (`hasSlice`).
- `routes/WholeModels.tsx` uses `deleteModel`.
- `components/Notifications.tsx` and `routes/Transfers.tsx` use `transferStatus` and `transferLabel`.
- `components/Sidebar.tsx` uses `theme`.
- `i18n/locales.ts` is imported by `api.ts` and `chatStore.ts` (`getActiveLocale`) for non-React localized strings.
- Backend endpoints hit from this folder: `/api/ui/node`, `/api/ui/cluster`, `/api/ui/models`, `/api/ui/cluster/models`, `/api/ui/peer/:node_id/runtime`, `/api/ui/paths`, `/api/ui/jobs`, `/api/ui/requests`, `/api/ui/requests/stats`, `/api/ui/network/info`, `/api/ui/network/geo/*`, `/api/ui/models/delete`, `/api/ui/deployments`, `/api/ui/deploy/node`, `/api/ui/deploy/node/remove`, `/api/ui/undeploy`, `/api/ui/leave`, `/api/ui/dev/update`, `/api/transfer/jobs`, `/api/transfer/offers`, `/admin/nodes`, `/admin/api-keys`, `/v1/models`, `/v1/engines/:code/*path` and `/v1/turn` (host SDK 16). The queries accept `user` and `model` besides the period and identity filters.
- The Chat of any profile with a model selected reads
  `/api/ui/infer/heads?model=...`, which `AnyMember` authorizes and which
  returns only the layer-zero candidates, the chosen node, load and RTT with
  age. The load is `null` when the candidate's live report does not arrive, and
  the UI shows "in-flight count unavailable" in that case. An RTT outside its
  validity stays identifiable in the response, but it does not enter the map
  used to choose.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.

## Plugin interface

The mechanism lives in `docs/subsystems/plugins-ui.md`; these are the files that carry it.

- `pluginUi.ts` - the manifest types and the validated registry the menu, the profile guard and the
  router read (`setPluginUi`, `resolvePluginRoute`, `pluginRouteProfiles`, `pluginMenuItems`,
  `pluginLabel`, `pluginAssetUrl`, `pluginSlot`). It knows no specific plugin.
- `pluginHost.ts` - the SDK on `globalThis.__POM_HOST__` (React, React Query, the design kit, i18n,
  theme, `api.get`, `api.post` from version 8, `components.Terminal` from version 9, `plugin(code).window.setActions` from version 10...) that plugin
  screens use instead of packaging their own copies. Its version history is in `plugins-ui.md`.
- `windowActions.ts` - the icon buttons a screen puts on the right of its window title bar
  (host version 10): a store keyed by app (`plugin:<code>`), offered by the top window to the
  dock windows' frames (`__pomSetWindowActions`); `WindowActionButtons` in
  `components/pieces/windows.tsx` draws them, also in the top bar (`TopbarWindowControls`).
- `logsHub.ts` - the Logs screen's tabs and routes: `logSources` (llama.cpp and Discovery,
  `DISCOVERY_SOURCE`, on every machine that may hold a model, plus each plugin service with `logs`
  or of kind `inference`), `logNodes` (this
  machine, or every peer for an admin), `logsTabs`, `logsHome` (where `/logs` lands without the
  plugin) and `isLogsHubPath` (the hub's routes are not the advertising fallback).
- `pluginReady.ts` - the "finished rendering" signal of a plugin screen: `usePluginReady` arms the
  gate on the host mount and opens it on `__POM_HOST__.ready()` or after `PLUGIN_READY_GRACE_MS`,
  whichever comes first, or when the plugin opens its screen through its loader. The signal is never
  required to use a plugin.
- `pluginLoader.ts` - POM's loader and installer state per `plugin_code`: `normalizeLoaderCommand`
  validates the `loader.*` commands (text limits `MAX_TITLE`/`MAX_BODY`, shared with the
  notifications), `mountPluginLoader` arms it for the mounted screen, `applyLoaderCommand` keeps the
  bar from moving backwards and times the success, `usePluginLoader` feeds `PluginScreen`.
- `pluginEvents.ts` - the `pom-plugin-events/v1` protocol: envelope, bus, delivery to
  `iframe[data-pom-plugin]`, the `notification.notify`/`confirm` commands, the `loader.*` commands
  (executed by `pluginLoader.ts` without the bridge) and `publishLoaderRetry`, `forwardNodeEvent`
  for the node's own envelopes, and `scopedPluginApi(code).rpc`/`.loader`/`.engine`. The one that executes is the
  `PluginBridge` (`components/`).
- `pluginInbox.ts` - the plugins' inbox in the bell: `notification.confirm` questions with
  Accept/Decline (this tab only) and `notification.notify` warnings without buttons, unread until
  the bell opens (`markPluginNoticesRead`; read ids in `localStorage`).
- `defaultPasswordNotice.ts` - the bell's default-password notice: read and dismissed state in
  `localStorage` per `boot_id`, so it returns unread on every start of the node and not on a page
  reload.
- `pluginI18n.ts` - loads/validates/installs the plugin's text catalogs (`syncPluginCatalogs`), in
  the selected locales.
- `wallpaper.ts` - the Pieces wallpaper on the node (`/api/ui/appearance`): `appearanceApi`
  (state, save, add/remove images), `useAppearance`/`useWallpaper`/`useImageUrl` (images read as
  blobs with the panel's credentials), the Unsplash search with the operator's key and the
  attribution. Pages of the panel learn of a change through a `storage` event on
  `<slug>.wallpaper.rev`.
  A demonstration visitor's `appearanceApi.save({wallpaper})` never posts:
  it keeps the choice in this browser (`wallpaper.demo-choice`) and
  `useAppearance` lays it over the node's state while the node still has it
  (`withDemoChoice`; `node` keeps the node's choice).
- `activeApp.ts` - the dock app last opened as a whole page (full screen mode), so Settings and a
  plugin with several pages keep their side list (`components/pieces/SettingsWindow.tsx`).
