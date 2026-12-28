# network/ - the P2P protocol

The node's discovery transports and addressing. Two worlds in the same
directory: the native UDP (`network.rs`, `addrs.rs`, `identity.rs`, `route.rs`)
and the iroh/pkarr for the internet (`p2p.rs`, `discovery.rs`, `pkarr_node.rs`).
`main.rs` assembles `Network` and `Discovery`; `backend/gateway/` and
`routing/pipeline.rs` consume `PeerInfo` and `RouteTable`. The house rule: the
address decision belongs to whoever is going to dial, not to whoever announced.
Identity is a key, never an IP: the operator's `advertise_addr` is only a hint
that goes in front of the candidates (`addr_candidates` + `RouteTable` keep the
fallback), and signed documents (trust, public directory) carry `pk:` keys and
relay URLs with host names, never IPs. The rules for when to use UDP, pkarr, the
iroh endpoint and a direct route, and the ladder direct -> relay (n0's,
dedicated or member, with iroh's hole punching), are in
`docs/subsystems/p2p-network.md`, section 0.

## Files

- `addrs.rs` - enumeration of the local addresses per platform (`ifconfig` on
  macOS, `ip -o addr` on Linux) and the filtering that decides what to announce.
  It also captures the interface owning the address, to exclude bridges and
  virtual pairs of Docker, Podman, CNI and equivalents without losing private IPs
  of real LAN interfaces. `preferred_local_advertise_ip` reuses that filtering so
  the wizard can say whether a public IPv6 exists (`public_ipv6_available`),
  preferring a stable global IPv6 and then IPv4, without confusing a privacy
  address with a persistent one. The wizard no longer pins that IP.
  `outbound_local_ip` is the outgoing IP (a UDP socket "connected" to
  `8.8.8.8:80`), a last resort for the node to dial itself. The only
  file with per-platform code; the filtering stays outside the `cfg` and has a
  test that runs on any system.
- `p2p.rs` - the iroh transport pieces: the endpoint id is the node key
  (`secret_key`, `parse_endpoint_id` takes hex, z-base-32 or `pk:`); the textual
  address form (`ip:port` or a relay URL: `endpoint_addr`, `addr_texts`,
  `relay_url`, `relay_hint` for signed documents, host names only); the `Codec`
  trait every request/response protocol implements (one ALPN each, one QUIC
  bidirectional stream per call, `call_on`/`serve_connection`/`Serve`); `P2p`,
  the outbound side (one connection per peer and ALPN, the `MemoryLookup`
  address book, `DialBackoff`: 250 ms doubling to 10 s after a failed dial);
  `LinkPath`/`selected_path`/`link_path`, the path a connection uses now, for
  the screens and the file rule; `PROJECT_RELAYS` / `project_relays` (the
  project's own relays, none in tests) and `is_default_relay` (n0's and the
  project's: the default public relays); and
  `TUNNEL_CAPABILITY` and `P2P_PORT_OFFSET` (10000).
- `infer_tunnel.rs` - the request/response protocol that carries a call through the p2p
  endpoint as the preferred transport, with the pinned direct client as fallback when it fails on
  transport. `TunnelRequest` carries method, path, body and headers, including the
  `connection_key` and the inference port's internal marker; the receiver adds the
  PeerId Noise authenticated (`TUNNEL_PEER_HEADER`), which `serve::request_origin`
  believes only beside the process mark; the frame is binary
  (`[u32][JSON head][u32][raw body]` for a request, `[u16 status][u32][raw body]` for a
  response). `TunnelTarget` (`Inference` | `Gateway`) names which local server answers and the
  receiver resolves the port. `INFER_TUNNEL_STREAM_PROTOCOL` (`/pom/infer-tunnel-stream/1.0.0`)
  is the streamed twin for a gateway call: the same request framing, an answer of
  `[u16 status]` then the body's bytes as the loopback server writes them, until the stream
  finishes (a reset when the body broke off). The block protocol reads the whole answer first,
  so a plugin engine's NDJSON generation reached a caller behind the tunnel only at its end.
  `forward_loopback` is the loopback call both share; `set_stream_transport` registers the
  endpoint the streamed calls dial (`P2p::open_bi`), outside the transport task's queue. `is_transfer_data_path`, `closed_range` and
  `transfer_chunk_is_bounded` hold the file rule on the receiving side (a piece is a bounded
  range, refused with `TRANSFER_ROUTE_REFUSED_STATUS` 421 on a connection that crosses a public
  relay - the receiver checks the connection's selected path); `gateway_path_is_allowed` is the closed exact-comparison list, plus the plugin calls in
  their fixed shape (`plugin_path_is_allowed`: services, `<code>/peer/<op>`, `<code>/engine/generate`, the stage link `<code>/engine/link/<deploy>[/<conn>[/<seq>]]`), and the model download calls an admin forwards to a worker (`model_download_path_is_allowed`: `downloads` and `downloads/<id>/{cancel,retry,dismiss}`) plus `/api/ui/models/rescan`; `serve_loopback` hands
  the call to the gateway over `127.0.0.1` and marks it with `TUNNEL_ORIGIN_HEADER` and
  `tunnel_mark` so `serve::request_origin` never reads it as local. `peer_client::send_to_gateway_over`
  is the control plane's sender: each announced address and, last, the tunnel. `measure_rtt`
  measures the round trip through the same tunnel. `live_probe_sender` (tests) binds a
  probe endpoint for the `#[ignore]` live probes, driven by `POM_TUNNEL_PROBE=<endpoint-id>@<addrs>`. The protocol, the security invariants
  and the frame format are `docs/subsystems/p2p-network.md`, "A request that comes out of the
  tunnel is never local" and "The tunnel frame is binary".
- `cluster_logs.rs` - bounded `tracing` capture and a separate request/response
  transport (`/pom/cluster-logs/1.0.0`); the queue discards under pressure, and
  each batch goes by fanout to every admin `Network::admin_peers` returns: a
  live peer announced as admin that the roster also names
  (principal or a secondary in force, never a recorded inference node). `CaptureLayer` uses
  `INFO` as the minimum level by default, configurable by
  `Config.cluster_logs_min_level`, without changing the console's filter. Storing
  the lines is the logs plugin's (`pom-plugin-logs`): an effective admin hands
  each accepted batch to it (`cluster_logs` ingest event, one task, bounded
  queue) and the console reads through `cluster_logs.list`; storage, order of
  arrival and retention (seven days, 500,000 lines) live in the plugin. An
  admin without the plugin skips that hand-off silently. Apart from the
  plugin, `try_ingest` keeps the last `CONSOLE_LINES` (2000) in memory for the
  core's cluster console (`ClusterLogs::recent`, `GET /api/ui/cluster-console`).
  `ClusterLogs::list` returns `None` without the plugin.
- `reqlog.rs` - the request audit's request/response protocol
  (`/pom/request-audit/1.0.0`); the POM replicates `begin` and `complete` to every
  known admin both when the plugin records locally and in the fallback. The
  receiver keeps the events' order, hands them to the active plugin's host or
  persists them in the `pom.db` if it does not accept, without retransmitting
  received copies.
- `cluster_logs_policy.rs` - the authenticated ratchet of the logs switch; the
  announced field only triggers reading the policy on the principal, which
  every admin can change (a secondary forwards `POST /api/ui/network/logs`).
- `network_chat.rs` - also transports `ChatAction::PluginNotice`, the notice a
  plugin sends to every node (`notification.notify` with
  `scope: "network"`): the same authenticated path and the same rate limit as the
  messages, but kept only in memory (50 notices, 24 h, `notice_snapshot`), never
  in `network_chat_messages`.
- `network_lobby.rs` - in development mode only, `POM_LOBBY_DIAL`
  (`<pk:key>=<ip:port>,...`, `dev_dial_override`) maps publisher keys to
  addresses and skips the pkarr lookup, for the lobby and for the membership
  dial loop, so sealed live tests can join each other.
- `network_lobby.rs` - the lobby: the `/pom/network-lobby/1.0.0` protocol a machine that is
  **not** a member uses to talk to a public network's principal before joining. Frame types and
  bounds (`LobbyLimits`), the self-declared hardware card (`LobbyCard`, clamped by `sanitized`),
  `transport_key` and `LobbyIdentity` (a key derived from the node key, proving the node
  with a signature over that transport endpoint id - never the node's own endpoint id, since
  two endpoints under one key knock each other off the relays),
  `LobbyGuests` (presence plus the per-candidate rate) and `LobbyClient`, the candidate's
  dial-only endpoint (ephemeral port, no relay of its own: `dial_address` inserts the relay URLs
  the principal's pkarr record names before dialing) that also runs in setup mode. The principal's handler is
  `discovery.rs::answer_lobby_request`; inside the network the lobby is the `lobby` room of
  `network_chat.rs` (`ChatAction::LobbyPresence`, `NetworkChat::{lobby_guests, lobby_enabled,
  auto_approves}`). `Info` and `PublicStats` publish models, node count and VRAM under their own
  switch (`NetworkChat::{public_stats, public_stats_enabled}`), filled by
  `webui::spawn_public_stats_publisher`, never by the lobby handler. `Describe` and `Directory` are
  answered by any node from `DirectoryBoard` (own public network; known public networks when the
  node is a relay or in a public network), filled by `gateway::spawn_directory_board_publisher`;
  `Publish` lets a network's principal hand its description to a relay over a direct dial
  (`DirectoryBoard::accept_publication`) - the listing path that needs no relay.
  `default_directory_relays` is the relay list a fresh installation asks (`DEFAULT_DIRECTORY_RELAYS`,
  the project's own relay and directory machines' keys, and `POM_DIRECTORY_RELAYS`; empty in tests). Admission lives here too: `LobbyRequest::Admission`,
  `AdmissionRecord` / `AdmissionView` / `AdmissionGrant` (the network's signed card and admin
  roster, its settings and connection key; the joiner checks the card's key is the one it asked),
  `apply_admission_request` (pending is refreshed, approved is kept, rejected waits an hour,
  banned is refused, expired asks again) and `NetworkChat::{request_admission,
  admission_of, admissions, decide_admission}`. `LobbyRequest::ClaimKey` hands the current key to
  a node on the member list (`NetworkChat::{record_member, member_departed}` keep it), and
  answers any caller why it is no longer a member (`discovery::removal_of`,
  `LobbyResponse.removed`: `banned` or `expired`) so a member removed while away learns it. The lobby
  has no switch: it answers whenever discovery is not off. The joining rules and the lobby
  protocol are `docs/subsystems/p2p-network.md`, 6.1.
- `network_chat.rs` - a conversation channel over the p2p endpoint, with its own
  request/response, text/file limits, a bounded queue, rate limit and a
  persistence writer outside the transport. The originating action carries the
  API key; internal retransmissions carry only the already validated frame.
- `network_chat_policy.rs` - the authenticated ratchet of the Network Chat switch;
  the announced boolean is a trigger and the authenticated read on the principal is
  the effective source.
- `discovery.rs` - how the network's machines connect (`apply_connections`,
  called by every policy round, and the first relay map in `Discovery::new`)
  keeps the default public relays (n0's and `p2p::PROJECT_RELAYS`) and the dedicated ones in the endpoint's map only
  while `RelayGate::policy` (a `config::Connections`) allows them; member
  relays and the anonymous relay tunnels follow the same setting. See
  `p2p-network.md`, "How the network's machines connect".
- `discovery.rs` - the iroh endpoint and everything on it: the endpoint under the
  node key on UDP `p2p_port + 10000` (n0's relays unless `--no-default-relays`, the
  dedicated `relay_peers` URLs, member relays added live), mDNS (a `lan_discovery::LanLookup`
  added as an address lookup and switched by `lan_discovery::reconcile` on
  every policy tick: each network's own service, advertised by its admins and
  listened to by its members, and the shared LAN listing), the direct announce (`AnnounceCodec`, `pom/announce-direct/1`:
  each announce to its own network context's targets, `announce_targets` -
  that network's chain admins by key, plus its live peers on an admin or its
  admins alone on any other member; sealed with the node key's signature;
  `refuse_announce` drops one not delivered by its author, stale, for a
  network this node is not in, or from a non-admin to a non-admin; each network's announce goes out when it changes and at
  least every 15 s, `network::announce_due`). There is no gossip topic since
  network protocol 3 (directory spec 2026-12-13, phase 4). The embedded relay server
  on TCP on the same port (`GateAccess` asks `RelayGate`), the `Router` serving the
  tunnel, lobby, chat, logs, audit and direct announce ALPNs, and `link_tracker`, which follows every
  connection's selected path into `Network::note_link`. It puts peers into the
  `Network` only after the admission ratchet, which never probes inline
  (`admission_without_probe`, and without a verdict `admit_in_background`). The
  announce signature binds the announce to its endpoint, but does not replace the
  membership proof. Every 5 s `apply_policy` refreshes the relay gate's members and
  URL, the member relays in use, the admitted peers' dial addresses, the published endpoint
  addresses and the reachability from the NAT report. On a direct-only node
  (`--no-iroh` or the saved `no_iroh`, `Network::is_direct_only`) the endpoint holds
  no relay on its map, no relay server and no ephemeral anon endpoint. pkarr
  resolutions enter `PolicyState::hints`: addresses for keys that are targets
  already, never targets by themselves (network privacy spec 3.1).
- `network.rs` network protocol: `NETWORK_PROTOCOL` (3), `protocol_of`,
  `IncompatiblePeer`, `Network::incompatible_peers` and the check in
  `admission_without_probe`; `discovery.rs::protocol_refusal` for the lobby.
  See `docs/subsystems/p2p-network.md`, "Network protocol".
- `registry.rs` (module `crate::registry`) - the live network contexts of the
  process: the own network plus one per remote membership. `CallNetwork` in a
  request's extensions names the network a call belongs to; absent means the
  own network, which is what an older single-network peer means.
  `auth::caller_is_member` and `auth::visitor_must_delegate` ask
  `for_extensions` instead of a single process-wide network, so a member of B
  is no member for a call in A, and a call naming a network the node is not in
  has no members. `auth::set_member_oracle` installs it with the own network.
  The call names its network with the `x-<slug>-network` header
  (`network_header`, `headers_for` on the sending side); `serve.rs` and
  `quic.rs` take it off the request into `CallNetwork` before any route runs.
  A malformed value names no network of ours. On such a call
  `auth::internal_token_for_call` wants that membership's connection key,
  never the own one.
  Remote contexts share the machine: `Network::attach` builds one on the own
  network's key, ports and UDP socket with its own peers table, admission,
  profile and assignment; `start_attached` runs every loop but the receive loop.
  A context's profile is the admitted role unless the roster it holds names
  this machine an admin (`membership_profile`; a visitor is never raised), so
  a secondary admin of a remote network keeps the role across restarts.
  `attach_with_trust` also sets the context's validator and admin delegation
  flags from the membership (`memberships_ui::apply_to_contexts` again on a
  change), so a delegated worker announces `admin/delegated-v1` in that
  network; `Network::attach` starts both off.
  `context_for_message` dispatches the network and its assignment together. A
  `PeerRequest` answered in a membership must announce that membership's runtime
  assignment (empty for non-serving roles), never the own network's assignment.
  `start_membership` also runs `main::spawn_pkarr_bootstrap` for the
  context, over its own roster, through the endpoint's dial channel
  (`install_dialer`): the membership's `bootstrap_nodes` stays empty and the
  grant carries no address, so without it the context never found its
  network. `network_of_caller` answers a header-less call from a caller no
  table knows yet by the roster naming it as principal or secondary
  admin (`names_admin`): an older admin's `/handshake` probe comes before its
  announce is accepted. `for_call` maps a header naming this node's own
  network to the own context (`own_id`); it used to look only among the
  memberships, so every call from a member that named its network
  (delegation, among others) was refused.
  `registry::start_membership` builds one from a saved membership
  (`membership_config`: the own config with that network's key, settings,
  relays and role; the chain from `networks/<id>/trust.json`, refused when it
  is another network's), starts and registers it: `main.rs` does it for each
  saved membership at boot, `webui/lobby.rs::join_network` on a join.
  `Network::admission_parts` hands out a context's config and chain:
  a membership the admins removed ends on the feed's `removed` frame, or,
  with no admin in sight, on the principal's lobby answer
  (`webui::spawn_removal_check`, `end_removed_membership`). Each membership also gets a Chat of its own
  (`network_chat.rs`, "Remote memberships": `start_membership_chat` /
  `stop_membership_chat`, store `networks/<id>/chat.db`); `discovery.rs`
  sends its actions to that network's principal and files that principal's
  relays there (`accept_membership_relay`). Each membership also has a
  `NodeRuntime` in the registry (`insert_runtime`/`runtime`): its context is
  attached with that membership's inference port and announces that
  runtime's assignment; `network_of_caller` names the membership a
  header-less call comes from. `cluster_logs.rs` keeps the memberships
  private: the capture skips `MEMBERSHIP_TARGET` and the `MEMBERSHIP_SPAN`
  the per-membership router runs in. The own
  network's receive loop and `discovery::handle_announce` (gossip and direct
  announces) hand each message to `registry::context_for_message`: an
  announce goes by the `net_id` (network id) it claims, a peer request or heartbeat to
  the context that knows the sender, a peer list to the one that knows its
  address, everything else to the own network. UDP dispatch returns that context
  with its assignment, so a membership cannot announce the own network's empty
  assignment as a remote worker's `0-0`. `main.rs`'s gossip ticker also publishes
  each remote context's announce. The tunnel carries the network
  header to loopback, so a tunneled call is checked in the network it names.
  The lobby, logs and audit protocols stay the own network's by design: a
  node hosts a lobby and receives logs only where it is an admin, and it is
  only ever a visitor or worker in a remote membership. Chat for remote
  memberships is plan task 4.5.
  Relays: the endpoint's map holds the most permissive policy of all the
  networks it serves (`Connections::most_permissive`, in `apply_policy`), and
  `tunnel_destination_for` holds a call that names a remote network to that
  network's own setting (`Network::path_allowed_by_connections`): 403 on a
  relayed path it does not allow.
- `identity.rs` - the node's **only** Ed25519 key and the `node_id` (SHA256 of
  the pubkey). It lives in `<project_root>/.pom-node.key` (or `$POM_NODE_KEY`).
  The endpoint id (`secret_key`, the hex of the pubkey), the roster's
  `peer_id` (`trust_peer_id`: the libp2p `PeerId` text form signed chains carry,
  derived from the key; never the endpoint id), the
  pkarr key and the authority key also come from it; `Announce`/`PeerInfo` have a
  single `pubkey`.
- `network.rs` - the heart of the UDP P2P: `P2PMessage`, `PeerInfo`, dual-stack
  socket, gossip, peer lifecycle, discovery sweep and admission. The
  `connection_key` does not go in the `Announce`: on a private network the handler
  runs a probe on `/handshake` before registering the peer. Every announce is
  signed by the node key (`sign_announce`, key from `set_announce_key`), and the
  UDP receive loop drops one that is unsigned, signed by another key or stale
  (`verify_udp_announce`); a `PeerList` (`apply_peer_list`, also what an
  admin's membership feed directory goes through) never moves the addresses
  nor the assignment (model, layers, capabilities) of a peer whose
  own announce arrived in the last 60 s (`firsthand`, `insert_announced_peer`).
  `accept_entry` takes a member's own announce sent over HTTP to its admin
  through the same UDP checks; `refresh_seen` keeps the members a live feed
  lists seen; `note_feed_frame` / `announce_floor` slow the announce to 45 s
  while that feed is live.
  `is_member_key` answers whether a node key is an admin of the roster, this
  node's own key, or (network key identity spec, 4.5) on an admin a machine
  its admission list approves (`set_member_source`, `member_status_here`:
  the key must hash to the node id), on a member what an admin answered
  (`set_member_asker`, kept `MEMBER_STATUS_TTL` in `member_cache`, a stale
  answer kept when no admin answers, `forget_member` on `member_dropped`);
  `own_status` is this node's standing from the feed's `you`, and
  `known_role` the role the list or an answer gives a peer (the peers table never
  holds this node, and a worker that is the gateway of its own request dials its
  own address over TLS): what every node-to-node call authorized by the
  connection key is checked against (`auth::caller_is_member`). On a visitor, `admit_peer`
  refuses another visitor and `alive_peers` leaves one out (`hides`, role from
  `known_role`, else the announced profile): visitors never know each
  other. `announce` sends over UDP to the operator's bootstrap nodes only,
  whatever the role (no peer, no LAN broadcast: network privacy spec, phase
  3), and `discovery.rs` sends the sealed announce over `AnnounceCodec`
  (`pom/announce-direct/1`). A remote membership's announce
  goes only to that membership's targets (`membership_of_announce`,
  `announce_targets` on its context). The `net_id` carries the network
  id (`NetworkId`, the network key's) and only selects the context (one
  naming another network is refused before any probe) and the peer must be a
  member: an admin of the network's authority (`network_authority.rs`: the
  principal's key or a roster entry), or a member by `is_member_key`; the open mode where the anchor alone admitted
  was deleted with protocol 4. The `profile` field
  never grants access. The `PeerList` is revalidated, and `connection_verified` is
  only written by the local gate. The profile announced by `with_identity` can be
  updated by `set_profile`, and the announced name the same way: it is
  read with `hostname()` and changed live with `set_hostname` (the My machine
  screen), never through the field; `trust_version` is the authority version
  each node announces (`set_trust_version`, `<roster seq>.<card seq>`), a
  hint of who has a newer roster or card and never proof; `pom_version`/`pom_build` are the release
  (`pom_core_update::RELEASE_VERSION`) and the build commit the node runs,
  copied into `PeerInfo` and `/admin/nodes` for the participants screen and
  never used for a decision; the `membership` announce field and this node's
  token store were retired 2026-11-15 (admin-hub routing C3): membership is
  what the admission list says (on an admin) or an admin answered (on a
  member), never something a node carries; a ban or expiry is the list's
  `banned`/`expired` status (`is_revoked`); `is_principal` / `peer_is_principal` tell the
  principal from any admin (a secondary has the profile, not the principal's
  duties: chat relay, lobby, member list), by the network key; the admin
  capability does not come from the announcement but from the network's
  authority (`network_authority.rs`). The `idle` field is also announced per peer
  to tell an unloaded model from a deployment that is down; it does not change the
  liveness rule. `lent` (`set_lent`/`is_lent`) rides beside it while a plugin's
  GPU lease (Jupyter) holds the deployment; it is skipped from the announce
  while false so older nodes verify the same signature.
- `peer_client.rs` - `prefer_tunnel`/`remember_tunnel_win`/`remember_direct_win` are the
  **per peer** mark that the direct path is not answering: when on, the frame skips QUIC and
  HTTP on the first attempt. Learned, not configured - a direct success erases it - and
  `relay.rs` consults it on both sending ladders. `TunnelPeer`/`tunnel_gateway_call` carry a
  control plane call through the tunnel when no direct address answers.
  `PeerInfo::infer_tunnel_capability` (`network.rs`) fills in the tunnel capability that
  releases up to 1.0.5 leave out of a joined network's announce.
  `get_internal_from_candidates` walks every announced gateway for an authenticated control
  route, trying the direct addresses and only then the tunnel, and returns an
  `InternalResponse` (status + body already read) because the tunnel does not produce a
  `reqwest::Response`; even 401/403 make the probe try the next address, because a ghost address
  can answer as another node. `PeerClients`, one `reqwest::Client` per peer, because the TLS
  verifier is per destination (without TLS it goes back to being a single one), and keeps the
  global URL scheme (`tls_enabled`/`peer_scheme`), `peer_base_url` - the one that brackets IPv6 -
  and the temporary quarantine of routes that failed; `route_order` only reorders the
  candidates, so even a fully quarantined peer still gets a real attempt. `for_peer` does not
  create a new client on every frame; `for_peer_with_state` tells the trace whether the TLS
  client was created or reused, with local transport, tunnel and a client without TLS explicitly
  unknown. `effective_quic_enabled` combines the pool's flag with the global preference confirmed
  by the principal, so lazy clients created before the propagation do not divert inference to the
  tunnel. Control requests carry `x-pom-internal-node`; the `plain()` client for Ollama and
  loopback does not. Every peer HTTP client enables `TCP_NODELAY`, including the probes and TLS
  clients, so small decode requests do not combine Nagle with the operating system's delayed ACK.
  `FAILURE_MEMORY` (5 s) is the single window the failure memories share - route, QUIC quarantine,
  opening the persistent channel, admission - and `with_liveness` sets the TCP keep-alive (~4 s).
- `quic.rs` - the HTTP/3 client and server over Quinn. The establishment budget of each call
  comes from `route_plan::book().establish_budget(peer)` (ceiling `QUIC_FALLBACK_BUDGET`), and
  `ClientPool::for_probes` pins the probe's budget - which is what measures the RTT.
  `ensure_local_route` does a UDP `connect` before the handshake and fails at once when the
  machine has no route to the destination's family (a container without IPv6 dialing an announced
  IPv6): quinn only recorded the refused `sendmsg` and waited for the whole budget. The pool keeps
  one QUIC connection per peer and announced address, uses the same Ed25519 pinning as the TCP
  connection, and leaves the UDP endpoint ready on the dedicated announced port
  (`inference_quic_port`/`gateway_quic_port`) even when the preference is off. The dial requires
  `host:port` and never derives the destination from an HTTP URL. The listener asks for the
  caller's node certificate and hands its identity to the request (`serve::TransportPeer`), like
  the TCP listener. Each answer exposes
  the Quinn connection's smoothed RTT in microseconds, separate from the remote handler's
  processing; `request_body_send_us` measures the wait for the body's `send_data` and `finish`,
  which is neither the response time nor a delivery confirmation. Every complete attempt, handshake
  to response body, runs on the frame's single deadline (`relay::frame_deadline`, fixed in
  `send_frame_or_tunnel` and read with `relay::frame_time_left`) - there is no nested smaller
  ceiling. A dropped peer is detected by the connection's life (`QUIC_MAX_IDLE` 1.2 s). Discovering
  a dead endpoint shares an aggregate budget of 300 ms across addresses and quarantines that address
  for 5 s so a handshake is not repeated on every token; if a request fails on a cached session (the
  `ApplicationClose` of a restarting peer) the pool closes and removes that instance - comparing the
  cached one, so it does not erase a connection created concurrently - and handshakes once more
  inside the same budget. A peer in `tunnel_first` has its direct path probed in the background every
  `DIRECT_REPROBE_INTERVAL` (`relay::spawn_direct_reprobe`); a success erases the mark.
- `discovery_log.rs` - what pkarr, the relays and the directory hosts did, in
  memory: an event ring (`event`, `lines`, 500 kept, repeats folded within 10
  min), a status (`snapshot`: publish outcome and route, DHT reachability,
  lookups, pkarr relays with their source, relay connections and since when
  none, per-host sync/push outcomes, a host's served counters) and the alerts
  (`lasting_failures`, `spawn_discovery_alerts` writing `discovery.*` into the
  own network's timeline once per episode). Fed by `pkarr_node.rs`,
  `discovery.rs::apply_policy` (`set_relays`), `backend/pkarr_relays.rs`,
  `backend/directory_hosts.rs` and the record POST. Read by
  `GET /api/ui/discovery` and the Logs `discovery` source. Contract:
  `p2p-network.md`, "Seeing discovery at work".
- `pkarr_node.rs` - key -> address resolver on the pkarr DHT: a signed `_pom`
  TXT with the endpoint's public direct addresses and its relay URLs;
  `publish`/`resolve`/`resolve_dial_addr` (one `EndpointAddr` with both), and
  `retire_record` - the empty tombstone a direct-only node publishes once so
  its old record stops resolving: at startup when the mode came up, and from
  `POST /api/ui/network/transport` when the switch turns iroh off mid-run. The
  live publisher is `gateway::PkarrPublishHandle`, whose `publish_if_changed`
  skips a direct-only node the same way it skips a detached one. Its
  `record_addrs` drops detected private addresses but publishes the operator's
  pin as typed (`Network::pinned_endpoint_addr`), so a node pinned to a
  Tailscale or LAN address stays dialable by key, and orders the direct ones
  so the record's four slots keep the stable IPv6 (`record_rank`: pin, stable
  IPv6, IPv4, other IPv6, deprecated); it publishes only while the
  own network is not `local`, and the geo label only while it is `public`.
  The client is the DHT alone (the crate's `dht` feature, `no_relays`):
  pkarr's third-party HTTP relays are never contacted. Where the DHT does not
  answer (`spawn_dht_probe` at startup and every 10 min, a lookup on the one long-lived
  Mainline client `shared_dht`, shared with the directory rendezvous, or
  `DHT_FAILURES_BEFORE_RELAYS` failed publishes) publishes and lookups go to
  the relays `set_relays` gave (`backend/pkarr_relays.rs`), over the clients
  `set_relay_http` installed, until the DHT answers again (network privacy
  spec, 4.1). `relay_publish`/`relay_resolve` are the DHT side of the pkarr
  relay a directory host serves (`backend/pkarr_relays.rs`), refused while this
  node itself is on relays.
- `public_directory.rs` - the federated protocol of the public catalog. Complete
  records are signed by the network's principal, have a proof of work (16 bits
  to be taken, 24 when this build signs, `find_nonce`), a
  monotonic sequence, a TTL of seven days and a deterministic merge. The local
  cache holds at most 1024 records; at the cap a record replaces the lowest
  `Standing` (trust, then freshness, then `work_bits`) only when it ranks
  strictly above it (`make_room`), else the merge is `Full`; replicas are only configurable HTTP(S)
  tickets and not authority. The signed record includes the description, rules and
  channels in Markdown together with the invitation, and `relay_hints` (relay
  URLs with a host name, never an IP - `p2p::relay_hint`). The record carries no address: the network is found by the
  publisher's key. It also carries `accepted_enrollments`, the enrollment roles
  the publisher advertises as open (empty = not accepting new members); the
  field is signed with the rest of the record. A private node queries those tickets by egress, but does not use its
  private network as public discovery.
- `tls.rs` - the self-signed certificate derived from the `.pom-node.key`, the
  `ServerCertVerifier` that checks `SHA256(pubkey) == node_id`, and mutual TLS:
  `server_configs` builds the peer configuration (node certificate, asks for the
  caller's, `AnyNodeClient`) and the browser one (ECDSA, asks for nothing), picked
  per connection by `wants_peer` on the ALPN; `client_config` presents this node's
  certificate (`set_client_identity`). The peer certificate never goes to disk.
  TLS between nodes is always on. See `docs/subsystems/p2p-network.md`, section 5.
- `web_ca.rs` - the browser side of that TLS: the persisted web key
  (`.pom-web.key`) and the machine's local CA (`.pom-ca.key`, public half in
  `.pom-ca.crt`), name-constrained to `localhost`, the host name and
  `<SLUG>_TLS_NAMES`; `browser_certificate` issues the ECDSA certificate the
  browser gets, signed by that CA, with only the DNS names the CA permits. It is
  kept in `.pom-web.crt` and served again at start while it was issued by the
  current CA for the web key, names every current address and has more than 60
  days left: a browser that does not trust the CA holds its exception for one
  exact certificate, so reissuing on every start asked again on every restart. `is_local_web_certificate` (by public key, not by
  certificate) and `local_host_of` are what the native windows check before
  accepting the interface's certificate when the system does not trust the CA.
  Files are created with a link so two processes agree on one key. The OS
  trust store side is `src/trust_store.rs`.
- `quic_policy.rs` - the authenticated ratchet of the QUIC preference: the
  Announce's `quic` field only triggers `GET /api/cluster/quic`; the trigger is only
  accepted when the `pubkey` identifies the network's principal, never by
  `profile: admin`; only the principal's answer is adopted and a failure preserves
  the local value.
- `cluster_logs_policy.rs` applies the same discipline to the
  `cluster_logs_enabled` field: the announcement is a trigger, the authenticated
  read on the principal is the source, and a failure preserves the local value. The
  list of admins for replication is independent of that ratchet and does not make a
  secondary able to change the policy.
  The TLS, logs and Chat reads receive the list of candidate gateways from the
  principal; that is the only path that keeps the address fallback and the probe's
  TLS policy aligned.
- `network_chat_enabled` follows the same contract. The trigger is only accepted as
  a decision of the principal whose `pubkey` was confirmed by the
  `NetworkAuthority`; the announced profile does not identify authority. A switch opened
  on a secondary admin routes the mutation to the principal and only its write
  changes the authoritative policy. The Network Chat relay is a star: the
  principal admits an action by the sender's transport and membership and checks
  `blocked_nodes` before sending to other `node_id`s; the browser's API key is
  checked by the sender's own gateway and never travels.
- `NetworkSettings` has the same authority boundary, but with an explicit
  read: after the principal's first authenticated `Announce`,
  `Network::handle_message` wakes the `GET /api/cluster/network-settings`
  ratchet. The gateway signs the query, tries the principal's addresses and,
  last, the tunnel (`GatewayState::control_get_via_tunnel`), persists the full
  document on the read-only node and never sends the `connection_key` when the
  network is public. Until it syncs, the ratchet is woken on every Announce,
  and only the 1st, 2nd, 4th, 8th... consecutive failure becomes a `warn`. The
  public directory subset is still only invitation and discovery, not the
  source of truth for the metadata.
- `route.rs` - `RouteTable`: which address to use for each peer, with a `/health`
  probe, hysteresis against a route swap by noise, and immediate invalidation when
  the peer changes its announced addresses. It also keeps the **failure memory per
  `(node_id, URL)`**, which serves both the pipeline and the control plane - see
  `docs/subsystems/p2p-network.md`, "Address that stopped answering". `RttTable`
  keeps this node's directional measurement for each destination, without inferring
  the reverse direction, and exposes snapshots with age: only RTTs younger than five
  minutes enter selection.
  `last_success` returns the last HTTP address that answered (less than 5 min ago
  and without a failure after), the HTTP half of `Network::peer_route`.
- `route_plan.rs` - the **per-edge route plan**: which transport (QUIC, HTTP/HTTPS or the p2p
  tunnel) this node speaks with each peer, measured in the background and pinned. `RouteBook`
  (global to the process, `route_plan::book()`) keeps per `(node_id, Plane)` the measured routes
  in RTT order (a 2 ms tie decides QUIC, then HTTP, then the tunnel); the two planes are
  `Inference` (prefill/decode) and `Gateway` (the return of the direct reply and of the
  remote-stream). `relayed_nodes` lists the peers reached only through a relay (every live
  connection's selected path on a relay), rebuilt on each turn of the planner from
  `Network::p2p_links`. `spawn_planner` runs once per network context (`Network::start` and
  `start_attached`) over the one book: each pass reports its network's live and relayed peers
  (`observe`, by owner), the book prunes only edges no planner sees and keeps the union of the
  relayed sets, and a stopped context's planner drops its share (`forget_owner`) and ends. It measures every edge when beaten (3 min) or when the peer changed addresses,
  ports, `deploy_id` or layer range - which is why a deployment that becomes `serving` triggers the
  analysis before the first request. `measure_edge` probes in parallel with the real transport
  (`GET /health` over HTTP with the pinned client, an HTTP/3 POST over the QUIC endpoint - any
  status proves the path - and `/health` through the tunnel), two samples, the smaller counts; the
  tunnel probe does not count the tunnel's own "nothing is listening" 502
  (`infer_tunnel::NOTHING_LISTENING_STATUS`) as a route. `record_failure` repeats the route once,
  then moves to the next measured one and, with the list exhausted, erases the edge and wakes the
  planner. `begin_use` returns the `RouteUse` guard every frame and every return delivery holds:
  with a frame in flight or until `PIN_GRACE` (60 s) after the last one, the planner neither probes
  the edge nor swaps its route, and `active` ignores `PLAN_TTL`; only the frame's own failure swaps
  it. An empty analysis keeps the existing route but leaves the edge due, repeating after
  `EMPTY_RETRY` (5 s). `establish_budget` gives the connection budget: 3x the measured RTT between
  100 ms and the ceiling, 150 ms without a measurement. `snapshot`/`signature` feed the
  `route_plan` field of `/api/ui/cluster`.
- `Network::gateway_bases` - a peer's gateway addresses in the order worth trying:
  the host that already answered (`RouteTable::last_success`, compared by host
  because it may have been the inference port), then the ones that did not fail,
  then the discredited ones. Whoever can only use one address (a download, an
  offer's `from_gateway`) uses the first.
  `inference_bases` does the same with the inference addresses (the probe of
  admission to the plan), and `order_gateway_bases` orders a list assembled by the
  caller (the policy ratchets, with the announced scheme).
- `Network::peer_route` / `p2p_links` - the route in use with each peer for the
  participants screen: direct HTTP that answered, a direct endpoint path
  (marked when it was born of a hole punch) or only a path through a relay, with
  `relay_kind` `dedicated`, `public` (n0's) or `member`. The links come from
  `note_link`/`drop_link`, called by `discovery::link_tracker`; see
  `p2p-network.md`, "Diagnosis".

## Key functions

`network.rs`:
- `Network::new` - a dual-stack bind (`[::]`) hand-assembled with `socket2` and
  `IPV6_V6ONLY` turned off **before** the bind (after it has no effect; on Windows
  the default is 1 and a node there would see no IPv4 peer at all). Without IPv6 in
  the OS, it falls back to `0.0.0.0`.
- `Network::testkit` - an isolated UDP socket on `127.0.0.1:0`, with the local
  announce's destination pinned to loopback; `testkit_with_broadcast_addr` allows
  injecting a loopback endpoint to observe the datagram and refuses the global
  broadcast.
- `Network::start` - spawns the receive loop, the gossip loop (5 s: the
  announce to the bootstrap nodes when due + `discovery_sweep` + `cleanup_dead_peers`) and the route and RTT
  measurement task (30 s, a slow probe does not hold up the gossip). The initial TLS
  policy is applied before `start`; the task probes `/health` on each candidate's
  inference port and measures the RTT over the p2p tunnel when the peer announces it.
  Each `self_announce` enumerates the interfaces once per announcement, so a
  temporary IPv6 change enters the next gossip without a network probe. With an
  explicit pin, that enumeration is not published: the pin replaces the local list.
  The handling of each datagram is protected by `catch_unwind`, with context in the
  warning and a rate limit so the log is not flooded if the panic repeats.
- `Network::handle_message` - Announce (rewrites `0.0.0.0` with the source address
  and calls `merge_observed` only when there are no explicit candidates), PeerRequest
  (answers an immediate Announce using the selected context's assignment + a
  chunked `PeerList` from `peer_list_for`, which names visitors only to a known
  admin or worker) and PeerList (`LocalAutoDiscovery` was deleted with
  protocol 4; `Heartbeat` and
  `LocalDiscover` were removed in phase 3 of the network privacy spec: unsent
  and unsigned). The `PeerList` also
  updates an already known peer when the snapshot is newer, preserving the local
  verification state and the address candidates **this node has not yet proven
  dead**; older snapshots are
  ignored so the coverage is not reverted. A detached node (`is_detached`) neither
  learns nor answers. A received pin does not gain the source address as an extra
  candidate.
- `Network::request_peer_addresses` - when **every** known address of a peer is
  discredited, it prunes the dead candidates from the local entry, so the
  peer's next announce (direct, or the feed's directory) can re-prove them; it
  asks nothing over UDP. Once per `REDISCOVERY_INTERVAL` (30 s) per peer;
  `is_rediscovering` is what the Dashboard reads to say "finding it again" instead
  of "unreadable", and it expires in `REDISCOVERY_GIVE_UP` (90 s) - a promise
  without a deadline would be the same dishonest warning with another word.
  `note_peer_read` ends the search when the pair becomes readable again. Temporary
  IPv6 addresses rotate on their own, and the cluster has to live with that without
  `--advertise-addr`.
- `Network::cleanup_dead_peers` - besides removing the expired peer, it calls
  `RouteTable::forget` on it, so a node that comes back with the same address does
  not be born discredited.
- `PeerInfo::dialable_addrs` - every valid UDP address, deduplicated, so discovery
  and rediscovery try the candidates before giving up.
  `PeerInfo::endpoint_dialable_addrs` is what the endpoint gets as dial hints:
  the announced `endpoint_addrs` (relay URLs and public direct addresses) and then
  the UDP candidates on the endpoint port (`UDP + 10000`); iroh tries them all
  and keeps what answers.
- `PeerInfo::gateway_candidates` / `gateway_url` - one gateway URL per known
  address, with `addr` first (a known fact: it is where the peer's packets arrived)
  and the announced candidates after; `gateway_url` is just the first. While it was
  only `peer.addr`, the whole control plane (Dashboard, `deploy`, transfer,
  `devupdate`) had one address and no plan B.
  Same discipline as `pipeline::resolve_step_url`: a guess does not go in front of a
  known fact.
- `Network::discovery_sweep` - a `PeerRequest` to each bootstrap node every 6
  ticks (30 s), so a bootstrap node that came up later is found; no live peer
  is asked over UDP.
- `Network::normalize` - maps an IPv4 destination to `::ffff:a.b.c.d` on the
  dual-stack socket. Without it macOS returns EINVAL on every send and the discovery
  dies in one direction only (Linux accepts it, which is why it looked one-sided).
- `peer_list_chunks` - chunks the `PeerList` to fit `MAX_DATAGRAM_PAYLOAD`
  (1200 B, the floor IPv6 guarantees; the operator's 5G has MTU 1450 and IPv6 does
  not fragment).
- `advertised_addr` - normalizes a hand-typed address (a bare IPv6 needs brackets to
  get a port) into `host:port`.
- `detach`/`rejoin` - taking the node off / bringing it back to the network without
  bringing the UI/API down (`--no-discovery`); rejoin redoes bootstrap + announce.
- `self_announce` - assembles the Announce; it announces zero layers when there is no
  assignment, so a node configured through the UI is still visible. It re-reads the
  interfaces once per announcement, every 5 s in the gossip and also in immediate
  announcements; it is a local read of `ifconfig`/`ip`, without a network probe. The
  same snapshot feeds `addr` and `addr_candidates`. The `advertise_addr` hint, when
  present, goes first and **does not replace** the rest; then come, in UDP and
  gossip: the interfaces' current public address with stable before temporary,
  the address the relays observed (the NAT report), the other local interfaces and the
  `0.0.0.0` sentinel. Bridges and container virtual pairs do not enter the automatic
  candidates. When the
  inference server is loaded, the announcement also includes
  `inference/remote-token-stream-v1`, which lets a remote gateway ask for the decode
  loop with callbacks in bounded batches. The same announcement carries
  `transport/link-v1`, the persistent link between floors (`/v1/link`), which is
  served by the same router as the other `/v1` routes. The
  `inference/frame-v1-batch` capability only enters when the inference server has
  loaded a model and the multi-item scheduler is active; setup, TP, loading and a
  drop do not announce inference capability. Separate capabilities announce f8, i4g64
  and i4g128; f16 stays implicit and default. `runtime_capacity` only enters
  after `/health` confirms the model is loaded and carries `n_ctx` and
  `max_new_tokens` (a leg); apply, error, stop and thermal unload clear the field
  before announcing. There is no announcement or fallback
  for the frame formats from before the launch, which never shipped; a capability
  released nodes announce or read is kept (root `AGENTS.md`, compatibility policy).
  `cluster_logs_enabled` is also announced, but only as a trigger of the ratchet:
  the effective policy comes from an authenticated read on the principal.
- `TpIdentity` (`{role, group_id, size, rank}`) - the tensor
  parallelism identity (path C) announced in `Announce.tp`/`PeerInfo.tp`
  (`None` = a node without TP). Each `TpMember` carries the endpoint id, the UDP
  address candidates and the capability of the preferred p2p tunnel across
  networks. `set_tp`/`tp_identity` set/read without a restart;
  `PeerInfo::is_tp_worker` is the predicate the planner uses to exclude workers from
  the chain.

`lan_discovery.rs` (specs `2026-12-20-lan-discovery-design.md` and
`2026-12-20-network-settings-remodel-design.md`):
- `LanLookup::lan_address` - whether what the endpoint last published has an
  address on the LAN (`None` before it published); `reconcile` warns when it
  builds an advertising service without one. A held endpoint gets its LAN
  address from `discovery::lan_bind_addrs` (`addrs::lan_ipv4`), bound beside
  the pin.
- `context_of` - a network's `LanContext` from its settings: `listing`, the
  public name, the principal's node id and `pk:` key, the pairing window
  `lan_window_until` and whether this node is an admin or joining;
  `LanContext::listed` is Hidden, Public, or Private with an open window
  (`window_open`, with `LAN_SKEW` 120 s and at most `MAX_WINDOW_SECS`).
- `service_name` - a network's own mDNS name: the slug's letters and a hash of
  the principal's node id (15 characters), so a joiner computes it from the
  `pk:` key it holds and a stranger cannot tell two networks apart by name.
  `listing_service_name` is the shared `<brand>-lan` name of the LAN listing.
- `wanted` - per service: on a network's own name advertise only on an
  admin (never for a pending join) and listen otherwise, a join (`note_join`,
  for `JOIN_LISTEN_SECS`) included; on the listing name advertise with a tag
  of every network this admin lists (`listing_tag`: `pom4 <z32 key>=<name>`,
  names cut to `TAG_NAME_LEN` and the tag to the 245 bytes of user data),
  listen while browsing (`note_browse`/`browsing`, `BROWSE_SECS` after the
  last read of `/api/ui/lan-networks`).
- `LanLookup` - the endpoint's one mDNS address lookup: `reconcile` builds,
  drops and rebuilds the services (iroh fixes `advertise` and the service name
  at build), a listener uses a throwaway id; `publish` sends only LAN
  addresses (`lan_only`: no relay URL, no public IP) and the service's tag.
  The listing service's listener (`spawn_listener`) parses each heard tag
  (`parse_listing_tag`, `hear`) into `heard`, kept `HEARD_TTL` (10 min);
  `lan_networks` lists it by network, `heard_addrs` gives a key's LAN
  addresses, which the lobby client dials before pkarr. `resolve_key` tries
  them first, then mDNS on the network's own name.

`discovery.rs`:
- `Discovery::new` - binds the endpoint under the node key on UDP `p2p_port + 10000`
  (both stacks, IPv4 alone as fallback; `presets::Minimal`, the relay map with n0's
  relays unless `--no-default-relays` plus the dedicated `relay_peers` URLs), adds the
  operator's pinned IP as an external address, installs the LAN lookup (`lan_discovery.rs`) and starts the embedded relay
  server, and spawns the `Router`. iroh's own pkarr
  publisher is not used: our `_pom` record lives under the same key.
- `handle_announce` - a direct announce: drops it when the node is detached, when it
  has no `endpoint_id` or when the seal does not verify against that id
  (`open_announce`); builds the `PeerInfo` using `addr_candidates.first()` (the literal
  `0.0.0.0` only survives if nothing was announced), runs the admission ratchet, learns
  the dial hints and warms the tunnel connection of a tunnel-capable peer in the
  background.
- `seal_announce`/`open_announce` - the node key's signature over
  `ANNOUNCE_SIGNATURE_DOMAIN + announce`, prepended to the frame. Whoever delivers a
  frame is not its author, so this is what binds an announce to its author. That bond does not replace the Ed25519 chain of
  administrative authority.
- `answer_tunnel_request` - one tunnel request: resolves the target port, refuses a
  file piece with 421 when the connection's selected path may not carry it
  (`Network::path_carries_transfers`) and with 416 without a bounded range, refuses a
  route outside the closed list with 403, and forwards the rest to loopback
  (`infer_tunnel::serve_loopback`) on the stream's own task. The checks live in
  `tunnel_destination` and the caller's id in `stamp_tunnel_peer`, which `StreamTunnel`
  (`answer_tunnel_stream`, the streamed protocol) uses as they are.
- `answer_chat_request`/`accept_original_chat`/`relay_chat` - the Chat star: the
  principal validates an original message and relays it to every member (each send on
  its own task, so a slow member holds up nobody); a member accepts only what the
  principal relays. Visitors are out of it unless the network opens it
  (`NetworkSettings::chat_visitors`, `NetworkChat::visitors_allowed`): the
  principal refuses their messages and relays to none, and a visitor node
  neither sends nor accepts one (`visitor_has_no_chat`). `answer_lobby_request` answers a non-member (see `network_lobby.rs`):
  each candidate posts and reads in its own thread (`lobby/<node_id>`), and
  lobby rooms reach the chain's admins only. On the policy tick the principal
  relays `LobbyClosed` for the threads a decision erased, and every node purges
  threads idle for a day.
  The logs and audit handlers ingest on the receiving admin and never retransmit.
- `apply_policy` - every 5 s (`POLICY_INTERVAL`): the relay gate's member list and the
  URL it offers (`http://<public host>:<p2p_port+10000>`), the member relays added to or
  removed from the relay map (up to `MEMBER_RELAYS`, 2, beside n0's and the dedicated
  ones), the relays in use for the traversal panel, the admitted peers' dial
  addresses, the published endpoint addresses
  (`publishable_addrs`: relay URLs and public direct ones) and, from the NAT report,
  the observed address (`global_v4`) and the reachability (`untranslated`: `public`
  when the `global_v4`, or a global `global_v6`, is one of the machine's own
  addresses; the IPv4 half alone is `RelayGate::reachable_v4`, which gates the
  IPv4-only directory rendezvous).
- `link_tracker` - the hook every connection, in or out, goes through: it follows the
  connection's path list until it closes and writes the selected path into
  `Network::note_link`; a move from a relay path to a direct one is a hole punch
  (`remember_hole_punch`).
- `GateAccess`/`start_relay_server` - the embedded `iroh-relay` server on TCP, plain
  HTTP, asking `RelayGate::allows` per connecting endpoint. A taken port leaves the
  node without it (`RelayGate::set_available(false)`).
- `TraversalStatus`/`traversal_status` (in `network.rs`) - the NAT report state,
  published endpoint addresses, relays in use (`set_relays_in_use`) and the hole punch
  count; `/api/ui/cluster` publishes it in the `traversal` field, which also enters
  the cache's fingerprint.
- `anon_tunnel.rs` - tunnels through a visitor's anonymous relay. `AnonTunnels`
  keeps the ephemeral endpoint (random key, a relay map of the visitors'
  anonymous relays with their passes as auth tokens, one ALPN
  `/pom/anon-tunnel/1`) in step with `Network::anonymous_relays` (`sync`, every
  policy round in `discovery.rs`), rotates it every `ROTATE_AFTER` on unused
  passes, publishes its address (`AnonTunnelAddr`, in the announce's
  `anon_tunnel`) and makes the calls (`call`). On a direct-only node
  `AnonTunnels::disabled` answers: `sync` does nothing and no endpoint exists. A connection starts with a
  `Binding`: the node key signs the connection's exported keying material
  (`sign_binding`/`check_binding`); the answering side (`AnonServe`) checks it
  and membership, then serves `InferTunnelCodec` as the bound node
  (`discovery::answer_anon_request`, no file chunks). `Network::prefers_anon_tunnel`
  decides when a call tries it first; a `PeerList` neither hands out nor
  adopts an `anon_tunnel`.
- `network::RelayGate` - whom this node relays for, consulted by the relay server on
  every connecting endpoint (`allows`): everyone with `relay.everyone`/`--serve-relay`,
  honoured only on an admin of a public network (`set_public_admin`, from
  `registry::is_public_admin`, set by `discovery::apply_policy`) or with
  `--public-roles` (`RelayOverrides::public_roles`, `public_roles()`, which
  `directory_hosts::public_admin` also reads);
  the admitted members of its cluster when the internet reaches it,
  `relay.cluster` is on (the default) and it is an admin (`set_admin`) or the
  network lets workers relay (`set_worker_relays`, `NetworkSettings.worker_relays`;
  `member_relay_allowed`); nobody otherwise, and nobody when the server
  did not come up (`set_available`). `set_direct_only` (the flag or the saved
  `no_iroh`) holds the mode against all of it: `serving`, `everyone`, `anonymous_serving`, `offer`
  and `allows` all answer no, and `status().direct_only` shows it on the
  screens. An iroh relay cannot tell an endpoint that homes
  on it from one that only sends through it, so a member relay admits members only.
  `offer()` is what goes into the `Announce` (`RelayOffer`, with whether transfers may
  cross it and the `url`). The options are atomics: `set` changes them live from the
  screen, `RelayOverrides` keeps what the command line fixed for the run, and
  `status()` is what `/api/ui/network/relay` answers. With `anonymous`
  (`with_anonymous`, `set_anonymous`) it also admits an endpoint whose relay
  pass holds for its URL (`pass_admits`, bound to that endpoint by the
  `PassLedger`, which also caps the connections pass holders keep open;
  `GateAccess::on_disconnect` gives a place back through `released`), and its
  offer carries `anonymous: true`.
  `Network::anonymous_relays` holds the `AnonymousRelay` list (`url`, `pass`)
  an admin last handed this node.
- `Network::relay_carries_transfers`/`path_carries_transfers`/`transfer_links` - the
  rule of files and relays: a direct path carries a file; a relay path only through a
  member relay (its URL is an admitted member's announced offer) that allows it; never
  n0's relays, a relay in `relay_peers` or any other.

`addrs.rs`:
- `filter_candidates` - discards loopback/link-local/deprecated, stable before
  temporary, a ceiling of 2 per family (macOS creates several IPv6 on its own and the
  `PeerList` is already at the MTU limit); an address pinned by the operator comes
  first and does not count toward the ceiling. `Network` separates those candidates
  into public and private: the current public one comes before the one the relays
  observed, and the observed one stays a fallback for NAT. The comparison with
  what already entered is done without brackets on both sides - `pinned` arrives
  bracketed from `effective_host` and the local one arrives bare, and comparing the
  two forms duplicated the IPv6 in the announcement.
- `Network::effective_host` (via `choose_effective_host`) - the host by which the
  node describes itself: the pinned one, then the interface's current public one,
  then the observed one. It always returns an IPv6 **between brackets**, because
  whoever uses it concatenates `:port` (the node's own entry in `all_peers`, which
  the participants screen shows) or passes it through `ip_host`
  (`self_reply_hosts`). The interface's address arrives bare from
  `filter_candidates` and is bracketed there.
- `is_private_or_local` - decides whether an address observed by a peer is news
  about this node's public IP. Besides RFC 1918 and `fc00::/7`, it refuses
  **`100.64/10` (RFC 6598)**: it is the CGNAT range and the one Tailscale uses.
  Measured on 2026-08-16 on a laptop (then under libp2p): the first `identify` answer came through a
  peer reached over the tailnet and reported a `100.x.y.z`, which the node adopted as
  its *public* address and announced to the whole cluster.
- `local_addrs` - `/sbin/ifconfig` (macOS) / `ip -o addr` (Linux); macOS uses the
  absolute path because processes started by the GUI may not have `/sbin` in the
  `PATH`. Windows returns empty (it falls to the address observed by a peer). If the
  program cannot be run, `run` warns once in the log and returns empty: the node
  then announces no address of its own. That is why the Docker image installs
  `iproute2`.

`identity.rs`:
- `Identity::load_or_create` - loads the key or generates one; regenerating on every
  boot duplicated the peer in the list until the timeout and voided `blocked_nodes`
  (keyed by node_id). Corrupted, it generates a new one instead of stopping.
- `NodeId::from_pubkey` - SHA256 of the pubkey; `Display` prints the first 12.
- `key_path` - `.pom-node.key`, resolved against `config::project_root()`,
  overridable with `$POM_NODE_KEY`. It does not come from the cwd: launching the
  binary from another directory would create a second identity. There is no
  separate pkarr key.
- `Identity::secret_key` / `peer_id` - the same seed as the iroh endpoint's secret
  key; `peer_id` is `trust_peer_id`, the form the roster's tuples carry.

`route.rs`:
- `choose_route` - the best live candidate; it only swaps the current route if the
  gain passes 25% relative **and** 2 ms absolute (measured 9.6 vs 7.2 ms laptop to
  CUDA server - it cannot swap on every cycle).
- `RouteTable::measure_peer` - probes `GET /health` on the announced inference URL
  itself, not on the gateway. That way a healthy gateway does not promote an
  inference port that swallows SYN. The probe accepts the self-signed certificate and
  the peer's hostname; that does not change the pinned client used by the inference.
  A 3 s timeout and a 5 min interval.
- `RouteTable::mark_failure` / `mark_success` / `is_failed` / `usable` - the
  failure memory, keyed by `(node_id, URL)` and valid for 5 min. It writes when a
  **real request** failed on that address (a slow probe does not write: its timeout
  is too tight and discrediting everything would leave `resolve_step_url` without a
  route). Because the key is the whole URL, the inference port and the gateway port
  of the same host coexist - and it is the same memory the Dashboard's reading uses,
  instead of a parallel mechanism. `usable` returns the candidates still alive; empty
  means "every address of this pair failed", and the caller should ask for the current
  one instead of insisting.
- `RouteTable::invalidate` **preserves** the failure memory; only `forget` erases it.
  Erasing it in `invalidate` meant that the IPv6 rotation - the event that kills the
  address - was also what erased the proof that it died.
- `RouteTable::endpoint_is_discredited` - compares host and port when filtering
  inherited candidates. An HTTP failure on the gateway or on the inference does not
  discredit the same host's P2P/UDP port; that avoids removing the address of a live
  tunnel.
- `RouteTable::resolve` - the address chosen for the node_id; `None` =
  "not measured yet or expired", and the caller falls to the plan's `inference_url`.
- `RttTable` - keeps `target_node_id`, `rtt_ms` and `transport` locally;
  `p2p` is the normal measurement (through the tunnel) and `direct-health` identifies the probe
  fallback. `fresh_snapshot` is the only RTT source for selection; `snapshot_with_age`
  keeps the age for diagnostics. The renewal happens every 120 s, independently of the
  5 min re-measurement of addressing. If the peer announces the tunnel but its endpoint
  is not ready yet, the inference route's HTTP probe stays a `direct-health` fallback,
  instead of erasing the measurement. The authenticated endpoint
  `/api/ui/network/rtt` publishes only fresh measurements with `source_node_id`.

`pkarr_node.rs`:
- `PkarrNode::from_signing_key` - client over the node key; there is no
  separate key file.
- `PkarrNode::publish(&PkarrRecord)` - signs the `_pom` TXT (`a` direct
  endpoint addresses `ip:port`, `x` relay URLs, `h`, `i`, `r`, `g`), trimmed from
  the end until it fits in 900 B. The `g` field carries the
  geo label as metadata, without changing the key.
- `PkarrNode::retire_record` - signs the same name with an unparseable value:
  every resolver - older builds included - reads `None`. A node turning
  direct-only empties its record with it (spec 2026-11-15).
- `resolve`/`resolve_public_peer` - a `pk:` or hex key into
  `ResolvedPeer { endpoint_id, record }`; failure becomes `None`, never an error.
  This does not enumerate the DHT: `/api/public/networks` only resolves
  the publishers of the directory records, the live peers and the local cache.
  The Mainline DHT used by pkarr keeps an actor on its own thread and uses UDP
  IPv4; on Windows its 50 ms read timeout becomes WSAETIMEDOUT (10060), an
  expected idle result the binary's log filter downgrades without hiding real
  errors.
- `dial_addr`/`resolve_dial_addr` - the direct addresses and the relays together
  in one `EndpointAddr`; iroh tries them all.
- `endpoint_id_from_uri` - a `pk:` key -> endpoint id (the same Ed25519 key).
  The record is ours, not iroh's pkarr format: one key holds one record, so
  iroh's publisher stays off.
- `PkarrRelay`, `set_relays`, `set_relay_http`, `via_relays`,
  `note_dht_reachable` - the relay fallback; `relay_base` checks a relay base
  URL; the relay protocol (`PUT`/`GET <base>/<z-base-32 key>`) is spoken here,
  not by pkarr's relay client.

## Links

- **Called by**: `main.rs` (builds `Network` + `Discovery`, hands each network's
  announce to `Discovery` when it changes and at least every 15 s, via
  `Network::gossip_announce_bytes` -> `self_announce`, with or without assignment;
  `spawn_pkarr_bootstrap` resolves `--pkarr-peers` and the networks' principals
  by key and hands them to `Discovery`),
  `routing/pipeline.rs` (`resolve_step_url` uses `RouteTable`), `gateway/`
  (consumes `PeerInfo`/`alive_peers`).
- **Calls**: `network.rs` ← `identity.rs` (via main), `addrs.rs`
  (`self_addr_candidates`), `route.rs` (`Network.routes`); `discovery.rs` →
  `network.rs::insert_admitted_peer`, `p2p.rs`.

## The visitor view (the admin-hub shape)

`Network::set_visitor_view` is set once at startup by
`payments::runtime::install` to "admin entry nodes only" - the one shape the
product has, since decision 5 of 2026-11-15 deleted the access-mode knobs
(phase A of
`docs/superpowers/specs/2026-11-14-admin-hub-routing-design.md`). It narrows
what visitors learn, on both sides: `peer_list_for` a visitor lists only the
admins announcing `gateway/delegate-v1`; `hides` keeps a visitor from ever
admitting a worker or another visitor (`insert_admitted_peer` refuses, the
announce loop, `PeerRequest` targets and `alive_peers` never name one), so a
visitor's table holds only admins; and a node kept from visitors
(`self_withheld_from_visitors`) neither announces to them nor answers their
`PeerRequest`. See `docs/subsystems/payments.md`. Need to know for workers
(`docs/superpowers/specs/2026-12-01-need-to-know-workers-design.md`, 12.1):
`peer_list_for` a worker lists only the admins, its successors in its
deployment and its own machine's nodes (`needs_to_know`); a node that is not
an admin (`self_is_admin`) lists nobody, answers only its admins'
`PeerRequest`, announces only to admins (`discovery::announce_targets`);
no node broadcasts on the LAN.

## Defects noted

- **A node started with `--no-pkarr` drops every dial hint.**
  `registry::install_dialer` runs only when a pkarr node exists
  (`main.rs`, "Cold dial by key"), so `registry::dial_hint` has no channel
  and the admins' LAN addresses a member saved
  (`webui::lan_discovery::offer_remembered`) are never offered: such a
  member cannot reach its admins over a LAN without internet. Seen in the
  run of `docs/reports/2026-12-28-held-endpoint-lan-bind.md`.

## Maintaining this file

Keep this file for knowledge useful to almost every future agent session in this project.
Do not repeat what the codebase already shows; point to the authoritative file or command instead.
Prefer rewriting or pruning existing entries over appending new ones.
When updating this file, preserve this bar for all agents and keep entries concise.
