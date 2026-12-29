# Subsystem: HTTP API (gateway) and authentication

The HTTP gateway is the pom node's network surface, mounted by
`start_gateway_with_ready` (`crates/node/src/backend/gateway/http.rs`) as a
single axum router. **Every node serves the same set of routes on the gateway
port** (`--gateway-port`, default 8080), so any peer address works as an entry
point - there is no "gateway node". The router binds with
`axum::serve(...).tcp_nodelay(true)` (Nagle delayed the small SSE writes) and
has a `CompressionLayer` (which already skips `text/event-stream`, so the token
stream is not compressed). The gateway listener stays dual-stack because it
also carries the pipeline's HTTP fallback; administration protection is a route
boundary enforced on the server.

Ports, for orientation: UDP P2P `--port` (42777), the iroh endpoint on UDP and
the relay server on TCP = UDP + 10000 (52777), HTTP gateway `--gateway-port` (8080), and the inference server on
`inference_port` in `pom.json` (8181, `inference/infer_server/`, a separate
router that serves `/v1/prefill`, `/v1/step`, `/v1/step-stream`, `/v1/link`,
`/health` - it does not go through this gateway). The gateway also registers
`/v1/link` for the full-duplex return of `remote-stream`; both listeners use the
same framing, but the persistent callback ends in the gateway's `ReplyInbox`.
The inference server's `/health` answers `model_loaded` (which promotes the
slice record to `serving`, see `slicing.md`) and exposes the executable identity
`model_label`/`deploy_id` and its range `start_layer`/`end_layer`/
`total_layers`. The gateway uses that range during admission when the P2P
announcement is still late. The endpoint also exposes `kv_can_shift`, the
condition for the head to draft in speculative decoding. It **does not wait for
the engine**: with the `InferState` lock held (a prefill chunk may take
seconds), it returns the last snapshot with `busy: true` and `snapshot_age_ms`,
recomputing only the scheduler queue and the routes; the snapshot is stored
again whenever the lock is free. With no snapshot yet, it waits for the lock on
a blocking thread. It used to wait, and the gateway's readiness probe (3 s
through the tunnel) and the route plan's probe (2 s) expired on a busy peer -
the peer dropped out of the plan ("Gap at layer 0") and the tunnel route was
erased. The internal routes of
that listener require the `connection_key` and `x-pom-internal-node: 1` on
private networks; on public networks, HTTPS and QUIC can use the secure
transport and the marker, while the HTTP fallback carries the same shared
`connection_key` with the marker. On both, the caller must be a member as the
transport proves it (an admin of the chain or a node with a valid membership
token). They do not accept client API keys. That
recheck does not sign the inference frames. The admission handshake proves
the key with a signed HMAC and never sends it (`POST /handshake` below).

## 1. The router and the route groups

`start_gateway_with_ready` registers, in this order (webapp is deliberately
last):

- **Base** (`gateway/`): `POST /api/generate` (+ alias `POST /generate`),
  `GET /peers`, `GET /health`, `POST /handshake` (`session::handle_handshake`),
  `POST /v1/relay-result` (`direct::RELAY_RESULT_PATH`, 1 MB body limit),
  `POST /v1/remote-stream-result` (`direct::REMOTE_STREAM_RESULT_PATH`, the
  HTTPS fallback callback of the remote transport) and `POST /v1/link`
  (persistent full-duplex channel of the remote return, with no outer body
  limit).
- **Federated public directory** (`gateway/http.rs`): `GET` and `POST
  /api/public/directory/records` are public metadata ingresses. GET delivers
  signed records and POST only accepts records with a compatible signature,
  proof of work, chain of trust and principal. POST answers 429
  `rate_limited` past the budget of its source IP or of its /24 or /48, and
  507 `directory_full` when the cache is full of records that stand higher
  (`p2p-network.md`, "Federated directory of public networks"). The local cache is bounded and
  expiring; none of these routes carries bootstrap data, addresses or private
  network credentials: the record names the network by the publisher's key and
  the relays by `relay_hints` (relay URLs with host names, never IPs).
  GET takes `?publishers=` and `?fingerprints=` (comma separated) to answer
  only those records. `GET /api/public/directory/digest` (`{version,
  entries: [{publisher, fingerprint, sequence}]}`) and
  `GET /api/public/directory/hosts` (`{hosts: [{pkarr_key, addrs,
  gateway_port, seen_at, records}]}`) are the directory hosts' sync routes
  (`directory_hosts.rs`). On a machine that does not host (`directory_host:
  off`, or `auto`/`on` while it is not a host, `directory_hosts::hosting`)
  the GET answers only this node's own record, and POST, the digest and the
  hosts answer 403 `not_hosting` (`p2p-network.md`, "Federated directory of public networks").
  A host answers the same for a part its operator switched off
  (`directory_services`): the records routes and the digest go with
  `records`, the host list with `hosts`.
  `GET/POST /api/ui/network/directory-host` (`LocalOnly`) read and save that
  choice: `{mode, effective, fixed, services: {records, hosts, pkarr_relay},
  state: hosting|not_hosting|unreachable|needs_public_admin|nothing_served,
  announces, hosts_known, public_role}`, `mode` `on` (the default) or
  `off` (an older node may answer `auto`, read as `on`), `POST {mode?,
  services?}` (either or both; the command line fixes only the mode).
  `on` is saved anywhere and hosts only while this machine is an admin of
  a public network the internet reaches; `state` says why it waits
  (`needs_public_admin`, `unreachable`) and `public_role` whether it is one. A host entry also carries
  `pkarr_relays` (the host's relay URLs, only while its DHT answers and it has
  a public IPv6 address).
- **pkarr relay** (`backend/pkarr_relays.rs`, public, body limit 2 KiB):
  `PUT /api/public/pkarr/<z-base-32 key>` takes a signed packet in pkarr's
  relay payload form and publishes it to the DHT (204; 400
  `invalid_signed_packet` / `packet_too_large`, 409 `not_newer`), `GET`
  answers it (`application/pkarr.org/relays#payload`, 404 when unknown).
  Served only on a directory host (404 `not_hosting` elsewhere), refused while
  the host's DHT does not answer (502 `dht_unreachable`), and budgeted per
  source IP (429). See `p2p-network.md`, "Directory hosts".
- **Public networks** (`gateway/http.rs`, no authentication): `GET
  /api/public/network` (the local network, when public) and `GET
  /api/public/networks` (local, directory and the live peers' pkarr records) return
  `PublicNetworkView` with `publisher_key` and `relay_hints`, never an IP. The
  view includes `accepted_enrollments`, the list of enrollment roles (`worker`,
  `visitor`) the network advertises as open; an empty list means it is not
  accepting new members. It is edited by the principal through `POST
  /api/ui/network/settings` and is advisory - no route enforces it. Every
  listed network answers its lobby to non-members (the network Chat only adds
  the conversation, and a lobby answer says `messages_closed: true` without
  it). `admission` is `closed` (the lobby is off and refuses every request),
  `ask` (an admin decides) or `automatic` (requests are approved on
  arrival); `public_stats` says the network
  publishes models, node count and VRAM; `lobby_chat` says its Chat is on,
  so its lobby carries a conversation (left out of the signed record when
  false, so records signed before the field existed still verify).
- **Lobby, candidate side** (`webui/lobby.rs`): `GET
  /api/ui/network-chat/lobby?key=pk:...` and `POST /api/ui/network-chat/lobby`
  (`{key, message_id, text}`) make this node talk to **another** network's
  principal before joining it (`p2p-network.md`, 6.1). Both answer
  `{accepted, error, node_id, card, messages}`: a refusal by the principal is
  `accepted: false` with its code, and a transport failure is `502`. They sit
  under the `/api/ui/network-chat` scope. The deprecated setup router (not
  served, see "Setup routes are not served") had the same
  handlers at `GET|POST /api/setup/lobby`, plus `GET
  /api/setup/public-networks?replicas=<csv>`. Setup mode had no cluster and no
  pkarr discovery, so it asks the given addresses (plus the installation's
  configured replicas), each in two ways: as a directory replica (signed
  records, merged with the cache) and as a node (`GET
  <address>/api/public/networks`, the networks that node lists). A listed
  network is accepted only when its card verifies and the card key's id
  (`NetworkId::of_key`) is its fingerprint and `cluster_id`, and its
  publisher key is derived from that key
  (`gateway::validated_listed_network`). Entries of `replicas` that start with
  `pk:` are relay keys instead: together with `POM_DIRECTORY_RELAYS`, the
  built-in list and the `pk:` entries of the config's `relay_peers`, each is asked for its
  directory over the lobby protocol (`p2p-network.md`, 6.1) under the same
  validation. With no relay and no address the list is empty.
  `GET /api/public/networks` on a node that serves as a relay now lists the
  networks it hears through gossip even when its own network is not public.
  On every node that route also merges what its relays answer to `Directory`,
  which is the only source for a node with discovery off.
- **Known networks**: `GET /api/ui/networks/known` (every profile, behind the
  operator session, `webui/known_networks.rs`) pages the node's table of every
  public network it has heard of (`known_public_networks` in `pom.db`). The
  live listings (`GET /api/public/networks`, `GET /api/setup/public-networks`
  and a relay's background directory scan) record what they return there,
  already validated and with the place resolved; a row no live listing
  returned for 2 days leaves (a listed network is described to the relays
  every 30 s; its pkarr record cannot tell, since it only proves the node is
  alive), checked on every write and on every read of this page, and the
  table keeps at most 5000 rows. It is a cache for the
  screen: nothing decides trust or admission from it. Query: `q` (every word
  must appear in name, cluster id, organization, description, city, state or
  country; case and common Latin accents are folded), `country` (code, or the
  name when a network has none), `city`, `sort` (`distance` - needs
  `latitude`/`longitude`, else most recently seen first -, `name` or
  `recent`), `within_km` (with the coordinates), `page` (1-based) and
  `page_size` (default 25, at most 100). It leaves out this node's own network
  and the imported ones, which the screen pins above every page. The answer
  is `{networks: [{network, first_seen_at, last_seen_at}], total, page,
  page_size, countries: [{code, name}], cities}`; times are Unix seconds, a
  page past the end answers the last one, and `countries`/`cities` (the latter
  narrowed by `country`) cover every known network, for the filters.
- **Directory reach**: `GET /api/ui/networks/directory-reach` (`LocalOnly`,
  connection key or operator session) says whether the last live listing
  (`GET /api/public/networks`) reached a directory: `{reach: null}` before
  the first one, else `{reach: {checked_at, reached, hosting, hosts, relays}}`
  with `hosts` (`{asked, answered, at}` of the last directory host round,
  `null` before one ran) and `relays` (the directory relays that listing
  asked and those that answered). `reached` is true when this machine hosts
  the directory itself or any host or relay answered; false means the list
  holds only the networks this node already knew, and the Networks screen
  warns about it (`directory_hosts::note_listing`, `directory_reach`).
- **Pinned networks**: `GET /api/ui/networks/pinned` (every profile, behind
  the operator session) answers `{own, custom}`: the network this node is in
  whatever its listing, and the networks imported on this machine. Each
  entry is `{network, listing}` (`private` or `public`), `network` in the shape of
  `/api/public/networks` with `discovered_via: "custom"` for an imported one.
  `POST /api/ui/networks/custom` takes `{card}` (a network's signed card,
  the file Share downloads), verifies it and stores it in `pom.db`; a
  refusal carries `reason`: `invalid_card` (400), `own_network` or
  `too_many` (409, at most 64). Importing a known network again replaces its
  copy. `DELETE /api/ui/networks/custom/:fingerprint` forgets one (404 when
  unknown). Importing joins nothing and never touches this machine's own network:
  admission is still asked through the lobby. An imported entry only knows
  what the card signs (name, organization, listing, admission,
  relay keys), and is assumed to have its lobby open.
- **Published stats of another network**: `GET
  /api/ui/network-chat/lobby/info?key=pk:...` asks that network's principal for `{models, node_count,
  vram_total_mb}` and answers `{accepted, error, info}`. `info: null` with
  `accepted: true` means the principal is still computing; ask again in a few
  seconds. Only meaningful for networks whose view has `public_stats: true`.
- **Latency to another network**: `GET
  /api/ui/network-chat/lobby/latency?key=pk:...` answers `{rtt_ms}`, the round
  trip from this node to the node publishing under that key, over the lobby's
  keyed connection (direct or relayed). The node sends `Describe` twice and
  keeps the smaller time, because the first exchange also pays for resolving
  the key and connecting; any answer counts, and silence is `502` with
  `{error}`. Cached for 60 s per key. It leaves no presence in the other
  network's lobby.
- **Place of a listed network**: in `GET /api/public/networks` and `GET
  /api/setup/public-networks`, `country_code`, `country_name`, `state` and
  `city` are rewritten from the network's `location` and this node's offline
  city database, and emptied when it publishes no coordinates. The names the
  network itself sent are not shown.
- **Admission** (`webui/lobby.rs`, `p2p-network.md` 6.1). On the candidate:
  `POST /api/ui/network-chat/lobby/admission` (`{key, role, name}`) asks the
  network under `key` to admit this machine; `GET
  /api/ui/network-chat/lobby/requests` lists this node's requests as `{key,
  name, role, status}` and `POST .../requests/forget` drops one locally; every
  lobby answer carries `admission` with the same shape, plus `standing: true`
  when the approval was not asked for now (the machine was admitted before),
  and `retry_at` (Unix seconds on this node's clock) when it was declined and
  must still wait before asking again. None of them ever
  returns the grant. `POST /api/ui/network-chat/lobby/lan-address` (`{key, address}`,
  `LocalOnly`) gives the lobby client the principal's address on this LAN
  (`ip` or `ip:port`, the endpoint port by default) for a network pkarr and
  mDNS did not find; a public address is 400 `not_a_lan_address`, an empty
  one forgets the hint, and the dial still checks the key. Opening a lobby
  or asking admission makes this node listen on that network's mDNS name for
  10 minutes. `POST /api/ui/network/join` (`{key}`) joins a network that
  approved this machine. The own network stays as it is: the grant becomes a
  remote membership in `pom.json` (`memberships.remote`), its network
  authority (the card and the roster) is kept in
  `networks/<id>/authority.json` and its context starts beside the own
  network, with no restart (`{joined, restart: false, network_id}`; `202` with
  `started: false` when it is saved but its context did not start;
  `409 own_network` / `already_member` by the join rules; `409 not_approved` without a grant, `502 grant_invalid` when the granted
  card or roster is not that key's). On any admin, AnyAdmin:
  `GET /api/ui/network/admissions` lists the requests with each candidate's
  declared hardware, measured latency and whether it connects through a relay,
  and `POST /api/ui/network/admissions` (`{node_id, decision}` with `approve`,
  `reject` or `forget`) decides one, on any admin, the principal offline
  included. The list lives in the admins' shared database of the network
  (`crate::network_db`, one SQLite file per network on each admin): a
  decision is a signed row, pushed within a second to the admins in sight
  (`POST /api/internal/network/rows`, admins only) and caught up by a digest
  exchange with one admin every 30 s (`POST /api/internal/network/digest`).
  The principal also writes its roster, card and settings (the
  `NetworkSettingsEnvelope`, connection key included) there, which is how a
  secondary admin, which holds no membership feed, follows them.
  `forget` on an approved machine is a ban: the row stays with the status
  `banned`, so the lobby refuses the machine until an admin approves it
  again (Members and bans, below). When the principal takes in a row that
  ends a membership it rotates the key. An admin is not removed this way (`409 admin_target`). A browser's
  `Bearer` connection key (`ConnectionAuth`) is checked with
  `connection_key_accepted`, so the old key still opens the screens during a
  rotation's grace: the panel picks up the new key only on its next
  `/api/ui/node` poll, and every poll in between used to answer 401.
- **Roles between nodes** (`gateway/state.rs::require_admin_for_surface`).
  The profile table in `webui/routes/mod.rs` gates what a **browser** may
  reach on a node. A node-to-node request (one carrying the control
  signature or the `x-pom-internal-node` marker; a browser call with the
  connection key as a bearer is never probed as one, which logged a refused
  node call on every poll of the interface) passes that table, and is checked
  for two other things instead:
  - **The receiver is an inference node.** It answers `403` with `reason:
    "visitor_profile"` to every route in `VISITOR_REFUSES` - `/api/ui/apply`,
    `/api/ui/launch`, `/api/ui/deploy`, `/api/ui/reconfigure`,
    `/api/ui/slice`, `/api/transfer` - before anything else, so an admin's
    signed request is refused too.
    It also answers `403` with `reason: "visitor_private"` to the routes in
    `VISITOR_PRIVATE` - its model catalog and files (`/api/ui/models`,
    `/api/ui/model-metadata`, `/api/ui/model-identity`,
    `/api/ui/model-provider`, `/api/ui/jobs`, `/api/ui/paths`, and the
    like) - from any node but itself (a call it signed, or plain loopback):
    a network that knew which visitors hold its models could answer those
    honestly and cheat the rest (visitor verification spec, 7). An admin's
    cluster catalog (`/api/ui/cluster/models`) does not ask visitors.
  - **Who the caller is** (`caller_may_ask`). An `PrincipalOnly` route needs the
    control envelope signed by the **principal** (`reason:
    "signature_required"` for the key alone, `"principal_required"`
    otherwise). A `AnyAdmin` route needs it signed by any admin of the
    roster, principal or secondary (`"admin_required"`). A
    `ServingMember` route needs it signed by an admin or by a live peer
    admitted as a worker (`"visitor_caller"`, `"unknown_caller"`,
    `"role_unattested"`): the admission list decides on an admin, and on a
    member what an admin answered about the caller (`Network::known_role`,
    asked once and kept); the announce's profile never decides
    (`peer_role_is_attested`).
    These
    routes include `/api/transfer/*`, which is on the administrative surface:
    a peer reaches it signed, and the local screen with its session, never
    with the connection key alone. A
    `LocalOnly` route belongs to the operator at that machine and is
    refused to every other node, signed or not (`"local_operator_only"`):
    `/admin/api-keys`, `/api/ui/plugins/*`, `/api/ui/requests/*`, the
    machine's name, relay and advertised address, `/api/ui/networks/*`,
    `/api/ui/network/{join,leave}`, `/api/ui/network-chat/lobby/*`, the guide,
    the chat key and history, `/api/ui/rejoin`, the trust sync, the network
    info, firewall and geo reads, `/api/ui/infer/heads`. The connection key
    plus the node-to-node marker is what every member holds, inference nodes
    included, so these routes were reachable on any machine with it. A
    forwarded `POST /api/ui/leave` - one node taking another out of the
    network - needs an admin's signature, and the principal's when the
    machine leaving is itself an admin (`"admin_required"`,
    `"principal_required"`); an unsigned one is refused
    (`"principal_required"`), although the route is open to every profile for
    a node leaving by itself from its own screen.
  - **What a secondary admin may do.** `AnyAdmin` is the only scope it
    has beyond a node's: `/api/ui/deploy/*`, `/api/ui/deployments` (writes),
    `/api/ui/apply`, `/api/ui/launch`, `/api/ui/undeploy`,
    `/api/ui/stop-inference`, `/api/ui/unload`, `/api/ui/reconfigure` and
    the admissions, bans included, and it forwards the removal of a worker
    or a visitor (`/api/ui/leave`).
    Everything else that was `PrincipalOnly` now needs the principal, in the
    browser (`require_admin_for_surface` asks for `EffectiveAuthority::Principal`)
    and between nodes: `/admin/*` (block, remove, promote, demote, resign,
    regenerate the key, slots), network settings and their
    fan-out, QUIC/logs policy, slice release, the KV
    cache, sidecar links, the cluster log. A secondary cannot demote itself:
    demotion is a principal route. Routes of
    the other scopes - `/v1`, `/api/generate`, the node's own description, the
    `/api/internal` and `/api/cluster` sync routes - are unchanged.
  `gateway::peer_is_visitor` is the one definition of "visitor": the
  admission list decides when it names the machine (by the role its row
  carries, asked in with or decided), then what an admin answered about it
  (`Network::known_role`), and with neither, the profile it announces. **The
  role lives on the admission list, never in the roster**: the roster names
  the admins only, so admitting a worker or a visitor changes no signed
  document.
  Every machine that is not an admin also asks an admin (the principal first,
  then the secondaries) for its relay passes over `POST
  /api/internal/membership/relays`, signed with its own key; the admin answers
  only a member its roster admits, with `relays`: the visitors' anonymous
  relays it sees, `{url, pass}` each, with a relay pass (`crate::relay_pass`)
  for that URL; the caller's own relay is left out.
  `webui::spawn_membership_keeper` renews them every 30 s tick, and an admin
  signs its own. The membership token this replaced - a compact JWT the
  member carried, announced and renewed (`TOKEN_TTL_SECS`, the `membership`
  field of the Announce and `PeerInfo`, `membership::verify`/`role_of`) -
  was retired 2026-11-15, phase C3 (spec decision 5: no compatibility
  bridge).
- **Members and bans** (network key identity spec, 4.5;
  `webui/membership.rs`, `Network::is_member_key`). Every admin holds the
  admission list. A member that gets a call from a machine it does not know
  asks an admin, the one whose feed it holds first:
  `POST /api/internal/network/member-status` (`{node_id, pubkey}`, signed by
  a caller the admin counts as a member; `403 not_an_admin` /
  `not_admitted` otherwise) answers `{member, role?, consume}` - a member
  when the row is approved and the key hashes to the node id. The member
  keeps the answer for 5 min (`MEMBER_STATUS_TTL`) and keeps a stale one
  when no admin answers; an unknown caller with no answer is refused. The
  admin remembers who asked about whom, and when that machine stops being
  an approved member (a ban, an expiry, a forget, by a decision on any
  admin or a row from another) it tells each asker on its feed
  (`member_dropped {node_id}`), and the asker forgets it and drops its
  connections (`network_sync::settle_changes`). A ban or an expiry is a
  status of the row (`banned`, `expired`), kept so the lobby refuses the
  machine (`apply_admission_request`: `admission_banned`; an expired visitor
  may ask again) and admins leave it out of their peers table
  (`Network::is_revoked`); approving it again lets it back. The signed
  revocations, their ledger and exchange
  (`/api/internal/membership/revocations`) and the roster vouches
  (`/api/internal/membership/vouches`) were deleted with this
  (2026-12-20).
- **Membership feed** (`webui/membership_feed.rs`). Every node that is a
  member of a network without being one of its admins (the own network
  while not an admin, and each remote membership) keeps one long-lived
  `POST /api/internal/membership/feed` open to an admin of that network,
  the principal first (`spawn_membership_feeds`). It is an ordinary signed
  internal call, so it goes over a direct HTTPS address or the streamed p2p
  tunnel like the others; the admin refuses an unsigned caller, another
  admin (`admins_keep_their_own`) and a caller its roster does not admit
  (`not_admitted`). The body `{have_roster, have_card}` names the `seq` of
  the roster and card the member holds. The answer is NDJSON, one `{"kind": ...}` object per line:
  `hello` (`admin`, `principal`), then only what the member lacks and later
  each change - `admins` (the signed roster) and `card` (the signed card),
  each when its `seq` differs,
  `you` (`status`: the member's own `{member, role, consume}`, again when
  it changes), `member_dropped` (`node_id`, a machine it asked about that is
  no longer a member), `relays` (its relay passes, again at
  half their 10 min life), `settings` (the `NetworkSettingsEnvelope` with
  the key and a pending rotation's `key_effective_at`, from the principal
  only), `access` (`full`, whether it sees every deployment), `models`
  (`models`: `{id, context_length}` of every ready model the member may
  call, built by the admin from the peers it sees; empty for a member that
  may not consume, a worker while `workers_consume` is off; sent when it
  changes, checked every 5 s) and
  `pkarr_relays` (`urls`: the pkarr relays the admin serves as a directory
  host, which the member pins to that admin and falls back on where the DHT
  does not answer it, `backend/pkarr_relays.rs`; empty while it serves none)
  - and a `ping` on a 30 s tick with nothing to send. Each frame the member
  applies that can change what its panel shows (`admins`, `card`, `you`,
  `removed`, `settings`, `access`, `models`; not `relays`, `directory` or
  `ping`) moves `NodeInfo.view_revision` (`membership_feed::view_revision`),
  which the panel watches to reload its models, deployments and cluster at
  once (`useViewRevisionRefresh`). The admin looks at once when
  something changes (`feed_changed`: a decision on the admission list, the
  roster or card adopted or fanned out, settings saved, the key rotated) and
  ends the stream when the member is no longer one, after a last
  `removed` frame (`reason`: `banned`, `expired` or `removed`), when the
  member is promoted to admin (the `admins` frame first, never `removed`:
  an admin holds the network through the shared database, and its own
  memberships ask no admin for a feed), when the admin serving it is
  demoted, or after 20 min, when the member opens another. A member on a
  secondary's feed (the principal was away) looks for the principal every
  30 s and moves to it once it is in sight, since only the principal hands
  over the settings. A refused feed is retried on that admin after 60 s
  (10 min for an earlier build without the route); when the principal
  itself refuses it (403), the member asks it over the lobby where it
  stands (`membership::claim_from_principal`, the `ClaimKey` below): a key
  rotated while the feed sat on a secondary comes back that way, and the
  member stays on the secondary's feed until the refusal's minute is over. The member applies each frame: the
  roster and card through `adopt_trust_chain` (a membership's through its
  own authority), `you` as its standing (`Network::set_own_status`),
  `removed` by ending a remote membership with a notice
  (`end_removed_membership`), settings only from the principal (`apply_settings_from_feed`; a remote
  membership's are kept in `memberships.remote[].network` and its context,
  `apply_remote_settings`, writing `settings.changed` in its timeline), and
  `access` through `network_view::note_access`, and `models` as the
  membership's model list (`membership_feed::offered_models_of`, read by
  `/v1/models` and the network pick; the last one stays, unreachable,
  while the feed is down). A stream silent for 90 s is
  dropped and reopened.
  **The directory** (spec `2026-12-13-directory-without-gossip-design.md`,
  phase 2): the feed also carries `directory {entries, gone}`, the members
  this member may know of as `Network::peer_list_for` decides on the admin
  (need to know: a worker gets the admins and its successor, a visitor the
  admins) - the whole list in the first frame, then, checked every 5 s
  against a per-subscriber digest that leaves out `last_seen` and
  `memory_mb`, only the entries that changed and the ids that left. The
  member applies it as a `PeerList` (`Network::apply_peer_list`: admitted
  first, never overriding a peer's own announce), drops the `gone` ids and,
  on every frame, marks the listed members and the admin seen
  (`Network::refresh_seen`). An open feed marks its member seen on the admin
  the same way, so liveness is the feed. While the feed is open the member
  hands the admin its own signed announce at
  `POST /api/internal/membership/entry` - at once, on every change and every
  10 min - which the admin takes as if it came over UDP
  (`Network::accept_entry`: `verify_udp_announce`, then the announce path)
  and refuses unless it names the signed caller (`not_its_own_entry`) or the
  caller is admitted (`not_admitted`); an earlier admin answers an error and
  the member stops sending. While a frame arrived within 90 s the member's
  unchanged announce goes out every `FED_ANNOUNCE_FLOOR_SECS` (45 s) instead
  of 15 s (`Network::announce_floor`). Secondary admins do not subscribe to
  the principal yet: they still hear members by announce. The exchanges stay as the safety net: while a
  network's feed is live a non-admin runs the relay pass exchange and the
  watch's deployment check once every 10 min
  (`safety_net_due`), and at their old pace while it is not - an admin on an
  earlier build answers the route with an error, is left alone for 10 min,
  and the member keeps polling it. Admins keep trading with each other as
  before.
  Since every node-to-node call proves the caller's key (`p2p-network.md`,
  section 5), the connection key it still holds opens nothing. A visitor is never made an admin: the principal's promotion refuses
  it (`visitor_target`). The deploy survey leaves such peers out, and `launch` and add-node
  refuse them as targets (`reason: "visitor_target"`).
- **Leaving and the own network** (`p2p-network.md` 6.1). `POST
  /api/ui/network/leave` (`{network_id}`, an id or a membership's name)
  leaves one remote membership without a restart (`{left, restart: false,
  network_id}`): its principal is told over the lobby, its context leaves the
  registry and forgets its peers, its entry leaves `pom.json`; the kept trust
  chain and the API keys stay. With no body and exactly one membership, that
  one is meant. `409 own_network` for the own network, `404 not_a_member`,
  `409 ambiguous_network` when two memberships share the name, `400
  network_id_required` with no body and several memberships. `POST /api/ui/rejoin` takes the same optional
  `{network_id}` to make that membership announce again. `GET /api/ui/connection`
  (local operator only) says where this node stands on its way into its network:
  `{phase, since, last_error, peers, visitors, admin_in_sight}` (`peers` the
  live members seen, `visitors` the visitors seen, apart), with `phase` one of `standalone` (an admin, or off
  the network), `discovering` (no admin of the network heard yet),
  `authenticating` (an admin in sight, no standing from it yet) and
  `connected` (an admin's feed told this node it is a member); `since` is when the phase started (unix seconds) and `last_error`
  the last refused membership request; `peers` counts the
  other live peers it sees now and `admin_in_sight` says whether an admin of
  the network is among them. `GET /api/ui/node-names` (local operator only,
  `backend/node_names.rs`) answers `{names: {node_id: name}}`: the last name
  each machine announced in any network this node is in, kept in `pom.db`
  after it leaves, so the screens name a machine out of sight instead of
  showing its id; `/admin/nodes` fills a blocked, disconnected node's
  `hostname` from it. `GET /api/ui/node`
  carries `own_network` (this node is the principal of the network it is in)
  and `standby_network`, always `null` since standby was retired (kept for
  older interfaces). `POST /api/cluster/member-left` (`{node_id}`) is node-to-node:
  the leaving member, signed, to the principal, which forgets its admission
  and replaces the connection key; `403` unless the signer is that member
  (a live peer or a node on the member list). Forgetting an **approved**
  record through `POST /api/ui/network/admissions` revokes that machine and
  rotates the key as well.
- **Lobby, member side**: `GET /api/ui/network-chat?room=lobby` reads the lobby
  room instead of the main one. Every snapshot also carries `room`,
  `lobbyEnabled` and `lobbyGuests` (`[{nodeId, card}]`, the candidates present
  and their declared hardware). A member posts to the lobby with the ordinary
  `POST /api/ui/network-chat` and `room_id: "lobby"`. `GET
  /api/public/networks/locate?key=pk:...` resolves the key through pkarr on the
  node and answers `{reachability: "direct"|"relayed"|"unresolved", relays}`; it
  only accepts keys the node already lists (404 otherwise) - never this
  node's own members' keys - and caches the answer for 30 s. "Lists" includes the publishers of the networks the last
  `GET /api/public/networks` returned, kept for 30 min: a node on its own local
  network hears no announce, so the networks it shows come from the relays and
  are known nowhere else.
- **OpenAI** (`openai.rs`): `GET /v1/models`, `GET /v1/models/:id`,
  `POST /v1/chat/completions` + OPTIONS, `POST /v1/completions` + OPTIONS.
- **Typed decisions** (`decisions.rs`): `POST /v1/systemone`, alias
  `POST /v1/decisions`, the Jev API shape. Body `{model?, state, questions}`,
  where each question is `{type: noul|choice|score, instructions, criteria}`;
  the answer carries one typed answer per question id plus
  `x_pom.questions.<id>` (`label_mass`, tokens, `cached_tokens`, duration).
  An unknown `model` name (such as `jev-latest`) falls back to the active
  model. Same API key authentication as the rest of `/v1`. See
  `inference.md` 3.9.
- **Micro-turn** (`turn.rs`): `POST /v1/turn`, one tick of a full-duplex
  voice call (host SDK 16 `plugin(code).llm.turn`). Body: `messages` (1 to
  512, roles system/user/assistant, text content), optional `model` (else the
  active model), `max_tokens` (1 to 256, default 16), `stop`,
  `listen_threshold` (0 to 1) and `listen_prefix` (default `<`). The caller
  names no engine: a model a plugin engine serves goes to that engine's `turn`
  route through the engine route rules below (limits, audit) except the key
  scope: any inference credential may call `/v1/turn`, as it may
  `/v1/chat/completions` on that model, so the engine's `turn` is its
  implementation, not a route the key must be scoped for
  (`plugin_engine_route::engine_route_for_core`). A `name@d-xxxxxxxx`
  deployment selector resolves to that deployment; a model
  of the llama.cpp pipeline is answered by the node with a prefix probe and,
  when the answer starts with the prefix while `p_listen` is below the
  threshold, a second generation with the prefix banned (`inference.md`
  3.9.1). Answer: `text`, `listen`, `p_listen`, `attempts`, `top`,
  `prompt_tokens`, `cached_tokens`, `completion_tokens`, `timings.total_ms`.
  Refusals carry `error.code`: `invalid_request` / `invalid_json` (400),
  `no_model`, `model_not_found`, `model_not_served` (404), `turn_unsupported`
  (409, the serving plugin engine declares no `turn` route), `output_limit`,
  `quota` (429), `generation_failed` and `probe_unsupported` (502, a peer too
  old to report the probability or apply the ban). Like the decision routes it
  leaves for a remote membership's entry node when its model is that
  network's (`delegation::DECISION_ROUTES`).
- **Engine routes** (`plugin_engine_route.rs`): `POST /v1/engines/:code/*path`,
  the routes a plugin engine declares in its release manifest
  (`engine_routes`, shown at install) and repeats in its running service
  (`routes`). An API key whose `engine_scopes` opens the engine (`*`, `<code>`
  or `<code>/<path>`) gets in. A logged-in panel user's short-lived chat token
  carries exact `<code>/<path>` scopes from installed manifests, not a blanket
  bypass; the requested model must still be served by that engine, and the
  serving node checks the manifest and running service declaration. Other unscoped keys receive
  `403 engine_scope_required`. Body: a JSON object whose `model` picks the machine, or a media
  body (`audio/*`, `image/*`, `video/*` from the route's `accept`) with
  `?model=`; at most 4 MiB, each route's `max_body_kb` checked on the serving
  machine (413), an undeclared media type 415. The answer has a listed status
  (200, 400, 404, 409, 413, 422, 429, 503; any other 502), a media type the
  route declares in `produce` (never one a browser runs), and headers the
  node sets (`nosniff`, `content-security-policy: sandbox; default-src
  'none'`, `no-store`); an engine error keeps only its message. Every call is
  audited with its input and answer (`inference.md` 7.1). Other refusals
  carry `error.code`: `unknown_route` (404, a path that is not a relative route path),
  `model_required` / `invalid_json` (400), `model_not_found` and
  `model_not_served` (404), `engine_mismatch` (409, the model is not served by
  plugin `:code`), `route_not_declared` (404), `engine_unavailable` (503),
  `quota` (429). `/v1/models` marks local plugin-engine models with
  `x_pom.engine` (or `x_pom.engines` for alternatives), which the host SDK 16
  `plugin(code).engine.models(code)` uses for engine-specific model pickers.
  See `inference.md` 7.1.
- **Anthropic** (`messages.rs`): `POST /v1/messages` + OPTIONS,
  `POST /v1/messages/count_tokens` + OPTIONS.
- **Dashboard** (`webui/`): the `/api/ui/*` plane (see below).
- **Deployment** (`deploy/`): `/api/ui/deploy/*` + `POST /api/ui/undeploy`.
- **Transfer** (`transfer.rs`): `/api/transfer/*` (see `file-transfer.md`).
- **Dev update** (`devupdate.rs`): `POST /api/ui/dev/update`,
  `POST /api/ui/dev/restart` (gated by `POM_DEV_UPDATE`).
- **Operator** (`admin.rs`): `/admin/*`.
- **API keys never leave the node that minted them** (`admin.rs`,
  `auth.rs`). There is no registry on the principal and no remote validation:
  `/admin/api-keys` mints, lists and revokes this node's keys only, and
  `ApiKeyAuth` looks a presented key up in the local `pom.db` alone. A key
  keeps working when the node leaves or joins a network, so a harness pointed
  at its own node needs no change whichever network serves the inference. The
  cluster authenticates the inference by the gateway node, not by the client:
  mutual TLS plus the membership an admin signed (`src/membership.rs`). What
  the network learns of a key is its non-secret identity in the audit
  (`id`, `label`, `node_id`), replicated to the admins with the `trace_id`. At
  startup the node deletes key rows another node minted
  (`PomDb::forget_foreign_api_keys`). The Network Chat follows the same rule:
  the browser's key is checked by its own node's gateway and cleared before
  the action leaves; the principal admits the action by the sender's
  transport and membership.
- **UI** (`webapp.rs`): `GET /` redirects to `/admin-ui/`, which serves the
  bundle from disk (`config::ui_dist_dir()`); assets and SPA routes live under
  that mount. `API_PREFIXES` is the list of path prefixes that are never handed
  to the SPA fallback. The API fallback stays a JSON 404, and a miss with an
  extension becomes "asset not found".

The registration of the UI control routes is organized in
`crates/node/src/backend/webui/routes/`: `common.rs` for generic routes,
`visitor.rs` for inference actions and the request to join, `worker.rs` for
machine and model operations, and `admin.rs` for administration and lifecycle. `mod.rs` composes
them; profile authorization stays in the gateway's central middleware, so the
file organization is not a security barrier.

The same `webui/routes/mod.rs` holds the `ROUTE_RULES` data table, which is the
source of the scope the gateway enforces:

- `admin-only`: administration, logs, development and lifecycle (deploy,
  undeploy, apply, launch, release, the plugin development rebuild);
- `node+admin`: models, machine preparation, slicing, provider, transfer and
  the **read** of the network snapshot (`GET /admin/nodes`), which is what the
  Network screen shows;
- `infer+node+admin`: generation, the `/v1` API, chat history, the infer to
  node entry request, the API keys (`/admin/api-keys`, the credential of whoever
  serves `/v1`, and every profile serves), correcting this machine's own
  advertised address (`POST /api/ui/network/advertise-addr`), its own name
  (`POST /api/ui/network/node-name`), its own relay
  options (`GET`/`POST /api/ui/network/relay`: `everyone`, `cluster`,
  `transfers`, `anonymous`; the answer adds the state, `anonymous_relays`,
  how many visitors' anonymous relays this node holds passes for, and
  `public_role`, whether this machine may relay for everyone; saving
  `everyone` off an admin of a public network is 403
  `public_role_needs_public_admin`, except on a machine started with
  `--public-roles`), leaving/rejoining
  the network (`/api/ui/leave`, `/api/ui/rejoin`) and the node's local plugins
  (`/api/ui/plugins*`: activating licenses, GitHub repositories, installing,
  updating and the plugin UIs);
- `common/identity internal`: the node's own catalog, shared views, telemetry
  and the node-to-node protocol.

A rule can name the **method**, and the most specific one wins: first the
longest prefix, and on a tie the one that names the method. That is what keeps
`GET /admin/nodes` open to `worker` while blocking, unblocking, removing and
promoting a machine - POST and DELETE under the same prefix - stay
`admin-only`. Without a declared method, the rule applies to all.

The advertised address is a description of the process itself: the route takes
no `node_id` and does not forward calls to another peer. That is why `visitor` can
correct it without getting administrative authority. The administration
endpoints that take a target node stay reserved by the target rule and use
Axum 0.7's `:id` syntax.

The UI fallback is only applied after the concrete routes were tried and after
the surface authorization. So an unknown POST or DELETE from an already
authorized caller returns 404, and not 405 for matching a wildcard registered
only for GET; profiles without scope are still refused before the fallback.

A decision the table does **not** express, because it depends on the body and
not the path, stays in the handler: `POST /api/ui/leave` without a `node_id`, or
with its own, is giving up one's own post, and any profile does it; with
**another** machine's `node_id` the request is forwarded, and then it requires
effective administrative authority. The forward travels with the internal
credential, which the target does not judge by the requester's profile, so
without that lock the route's wider scope would turn "I can leave" into "I can
kick anyone out". As always, `profile: admin` alone is not enough: the signed
grant decides (`admin_trust::effective_authority`).

The middleware reads the `profile` persisted in `pom.json` and refuses a
browser outside the scope with HTTP 403 and JSON naming the route and the
profile. A node-to-node call that proves `InternalNodeAuth` can cross the
receiver's local profile for the control fan-out; the handler still requires
the administrative signature when the operation changes authority. On the
`common/identity internal` routes, calls between private nodes require the
right `connection_key` and the internal marker validated by the handler, never
the marker alone. On public networks, control uses `x-pom-control-signature`:
an Ed25519 envelope covers method, path, nonce, epoch, body hash and the issue
time (`issued_at`), and the sender must be a current authority in the chain.
The receiver refuses an envelope outside `CONTROL_WINDOW_SECS` (5 min, on
either side of its own clock) and records the nonce and command id of every
signed POST/PUT/DELETE in the local replay ledger, which forgets the entry when
the envelope's window closes. Nodes whose clocks differ by more than 5 min make
signed control fail. Inference frames stay outside
that signature and depend on TLS transport. `/api/setup/hardware`,
`/api/setup/models`, `/api/setup/health`,
`/api/setup/public-networks`,
`/api/setup/lobby`, `/api/setup/lobby/info` and `/api/setup/save` only existed in the
first access router, which is no longer started (see "Setup routes are not
served"). The routes of port 8181 (`/v1/prefill`, `/v1/step`,
`/v1/step-stream`, `/v1/link`, `/v1/session/*`, `/v1/tp/reduce`, `/health`) are
explicitly out of this policy's scope.

The authority screen uses `GET /api/ui/network/admin-authority` for the
presentation contract of the principal and the secondary admins. Its
mutations are `POST /admin/nodes/:id/promote-admin` and
`POST /admin/authority/secondaries/:id/demote`; the principal is the only
origin allowed to promote and demote. There is no route that changes a
node's role in place: a role is set when the network admits the machine, and
changing it means leaving and asking for admission again.

## 2.1 Administrative authority

`connection_key` is a transport credential between private nodes and a local
credential of the administrative surface. On a public network, it is neither an
admission secret nor shared. Admin capability comes from the network's
authority (`network_authority.rs`): the network is its principal's node key,
and the file `config::authority_path()` (`.<slug>-authority.json`, mode 0600;
a membership's in `networks/<id>/authority.json`) holds that key, the admin
roster the key signs and the network's signed card. The own network is
founded on the node key at startup (`ensure_own_network`); there is no
anchoring, no principal transfer and no resignation. Consumed control nonces
are not kept in that file: they live in the local replay ledger beside it
(`<file>.replay.json`, also 0600). `profile: admin` alone creates no
capability: a node the roster does not name has no access to the admin-only
routes.

`GET /api/ui/network/admin-authority` only exposes the presentation view (the
roster and what this node may do: `promote`, `demote`). The principal promotes
with `POST /admin/nodes/:id/promote-admin`: it signs a roster naming the
target (`NetworkAuthority::add_admin`) and hands it to the target over
`POST /api/internal/network/admins` (`{document}`, signed with the control
envelope), then to every other member (`spawn_trust_fanout`). The call goes
through `admin::post_internal_json`, which tries each of the target's gateway
addresses in turn and, last, the p2p tunnel. An inference node is refused
before anything is signed (409, reason `visitor_target`): its role is set at
admission. If the target answers and does not become an admin, the principal
signs a roster without it; if the target does not answer, the answer is 202
with `pending: true` and the roster stands until the target gets it.
`POST /admin/authority/secondaries/:id/demote` is the principal's alone and
signs a roster without the admin. A machine's role (`worker` or `visitor`) is
not changed by a request between nodes: it is set when an admin admits the
machine.

**Every member holds the current roster**, not only the promoted or demoted
node: a member that does not know a secondary admin refuses its commands. The
roster and the card reach a member three ways: the fanout above, the
membership feed's `admins` and `card` frames (below), and, when a signed call
names an admin the receiver does not know and the caller's envelope carries a
newer `roster_seq` (`RosterBehind`), a fetch from that caller
(`admin::fetch_roster_from`: `POST /api/internal/network/admins` with no
document, at most once per caller every 10 s) before the call is checked
again. `POST /api/internal/network/admins` answers any member
`{profile, node_id, document}`; a document in the body is taken only from an
admin. The receiver sets its profile from the roster it adopts: `admin` while
the roster names it, `worker` when it no longer does, and a visitor stays
one. Between admins the roster and card also travel as rows of the shared
database (`webui/network_sync.rs`). A newer roster or card wins by its `seq`;
both are signed by the network key, so a copy from any member is checked the
same way. `GET /api/ui/node` reports `cluster_version: {roster_seq,
card_seq}`, and each node announces `<roster seq>.<card seq>` as its
`trust_version`, a hint for the interface only.

Inference frames get no per-frame administrative signature; the peer is
authenticated by the p2p transport (QUIC under its key) and control stays separate.

### Exposure boundary

The exposure mode in Settings / Preferences only applies to the administrative
surface: `/api/ui/**`, `/admin/**` and the static mount `/admin-ui/**`
(including the root and old assets). In `localhost`, the server refuses that
surface when the connection came from outside loopback and returns a
standalone HTML page, with no bundle and no navigation, with status 403 and the
messages in English and Portuguese. In `network`, the static login screen is
public, but the administrative data requires `X-POM-Access-Token` on the first
call; the server then issues an in-memory session identified by an `HttpOnly`,
`SameSite=Strict` cookie, valid for the single `ADMIN_SESSION_TTL` (8 hours) and
only on administrative paths: one cookie per prefix of
`auth::ADMIN_SESSION_COOKIE_PATHS` (`/api/ui`, `/api/transfer`, `/admin`,
`/admin-ui`). A prefix the interface calls and the list leaves out never gets
the cookie, and its calls answer "missing administrative access password" with
a live session.
The cookie name carries the `Host` port (`<slug>_admin_session_<port>`,
`auth::admin_session_cookie_name`): cookies do not separate by port, and two
nodes on the same host (`<host>:8080` and `<host>:8081`) logged each other out on
every login. The name also says the scheme: `__Secure-<slug>_admin_session_<port>`
over TLS and `<slug>_admin_session_http_<port>` over plain HTTP. The same port
serves both, and a browser refuses a plain HTTP cookie whose name matches a
`Secure` one it holds, so with one shared name an HTTPS sign-in kept the HTTP
session from ever being stored and a plugin screen's module (an `import()`,
which only the cookie authenticates) answered 401. The HTTP name is one no
`Secure` cookie ever used, so a browser still holding the old shared one is not
blocked by it. The session digest is invalidated when the password changes or
when going back to localhost. The password is compared on the server with the
persisted Argon2id hash, which is never returned to the UI, and is never
replaced by the `connection_key`. On a public network, control calls between
nodes only use the signed envelope; on a private network they also use the
internal marker together with the `connection_key`, without opening that path
to the browser.

Every administrative refusal names itself in the `x-pom-admin-error` header:
`missing-token` (401, there was no credential at all), `invalid-token` (403,
there was one and it does not match), `no-peer-address` (403) and `local-only`
(403, the standalone page). The body's sentence is for the person and changes
with the language; this value is stable and is what the UI uses. The session
only lives in the node's memory, so a restart or the end of the 8 hours drops it
with the tab open: on seeing `missing-token`/`invalid-token` on an
administrative route, the UI discards the dead credential and redoes the
surface probe, going back to the access gate.
Before that, each screen printed the server's raw 401 in place of its content,
with no way back other than reloading by hand.

The pipeline routes are not part of that boundary: `/api/generate`,
`/generate`, `/v1/**`, `/health`, `/peers` and `/handshake`, plus the inference
server routes on `inference_port`, stay reachable over IPv4 and IPv6 so the
p2p tunnel's HTTP fallback is not interrupted. `GET /api/access` is the only
public exception of administration, since it only reports the mode, whether a
password is needed, the port, `boot_id` (random per run of the process, which
is how the interface repeats a notice once per start) and `default_password` - the password in effect
is still the first access default (`admin`, `auth::DEFAULT_ADMIN_PASSWORD`). It
is a flag written in `pom.json` (`admin_password_default`) next to the hash, so
this public route never runs Argon2; creating the local network at first run
sets it (in `network` mode with that password) and
`POST /api/ui/access/password` clears it. That route (`LocalOnly`, every
profile, no other node) takes `{current_password?, new_password}`: the current
password is required unless the default is in force, a wrong one is 403
`current_password`, a weak new one is 400 with `code` `too_short`,
`too_simple` or `default_password` (`admin_password_weakness`: 10 characters,
three of four classes); success ends every session. `POST /api/ui/access`
(principal) moves only `{admin_exposure, gateway_port}`, keeps the hash in
both modes and refuses the network mode without one (`password_required`).

### Setup routes are not served

The first access wizard is deprecated. A node without `pom.json` creates a
local network and starts the main router, so the wizard's smaller router
(`start_setup_mode` in `main.rs`, with every `/api/setup/*` route) is never
started and those routes answer 404. No flag, variable or startup failure
leads to it. The handlers are kept in the source until the wizard is removed
for good, and the passages of this document that describe `/api/setup/*`
describe that dormant code.

## 2. Routes by group

### Base

- **`POST /api/generate`** - `{ model?, prompt, max_tokens?, stop? }`; answer
  `GenerateResponse` with `response`, `source` (`"pipeline:<chain>"`,
  `"local"`, `"peer:<node_id>"` or `"none"`/`"error"`), `tokens_generated`,
  `tokens_per_sec`, `duration_ms`, `timings`, `trace`. `timings` aggregates the
  whole pipeline and separates `pipeline_first_token_ms`/`server_ttft_ms`
  (queue + prefill up to the first token), `client_ttft_ms` when the client
  measures it, and `ttft_ms` for compatibility,
  `prefill_ms`/`prefill_tokens_per_sec` (tokens actually processed, after
  prefix reuse), `generation_ms`/`generation_tokens_per_sec` (output since the
  first token) and `total_ms`/`total_tokens_per_sec`. A rate without tokens or
  without a measurable interval is `null`; `tokens_per_sec` stays an alias of
  the total so clients do not break. The body is accepted as raw bytes (it does
  not require `Content-Type: application/json`). `max_tokens` is the total
  output budget, including the first token the prefill returns; without the
  field, the default is 512. The request must be greater than zero. The
  effective capacity comes from the `n_ctx` confirmed by the runtime and the
  smallest value among the live peers; the deployment's `max_new_tokens` only
  limits one leg of the continuation loop. If the prompt fills the whole
  context, the route answers 413 before opening the SSE. The route only accepts
  `Authorization: Bearer <active API key>` or `x-api-key: <active API key>`;
  the `connection_key`, a missing token and an anonymous caller are refused
  before the pipeline. `trace` also exposes, per request,
  `mtp_draft_tokens_proposed`, `mtp_draft_tokens_accepted`,
  `mtp_draft_tokens_rejected` and `mtp_acceptance_rate` (`accepted /
  proposed`, or `null` with no MTP proposal). `proposed` only counts the draft
  that reached the target's verification.
- **Catalog during warm-up** - `GET /api/ui/models` can publish
  `metadata_complete: false` while enumeration and enrichment run in the
  background. If a selection route receives a path that has not appeared in
  that partial inventory yet, it reports that discovery is in progress; it
  does not treat the file as absent from the peer. The client should wait for
  the next answer with `metadata_complete: true` and repeat the selection.
- **`GET /peers`** - `{ peers: [PeerSummary], count }`. `PeerSummary` carries
  `node_id` (first 12 chars), `addr`, `model`, `layers`, `inference_url`,
  `load` (in-flight load).
- **`GET /health`** - `status`, `ollama_available`, `peer_count`,
  `pipeline_peers` (with `inference_port`), `default_model` and
  `runtime_capacity` (`n_ctx`, `max_new_tokens`) when the local runtime has
  already answered `model_loaded`. `ollama_available` uses the last cached
  value and schedules an optional probe of at most 500 ms at most every 15 s,
  so a missing Ollama or the cold catalog enrichment does not block the
  gateway's answer. On the inference port, the answer also publishes
  `model_label`, `deploy_id`, `start_layer`, `end_layer` and `total_layers`,
  plus `n_ubatch_effective`, `mtp_ready` and `mtp_unavailable_reason`; the last
  one explains why the requested MTP context was not attached. `load_params`
  carries the llama.cpp parameters the context started with - `n_ctx`,
  `n_ctx_seq`, `n_batch`, `n_ubatch`, `n_seq_max`, `n_threads`,
  `n_threads_batch`, `flash_attn`, `flash_attn_auto`, `kv_unified`,
  `embeddings`, `n_rs_seq`, `offload_kqv`, `cache_type_k`, `cache_type_v`,
  `n_gpu_layers` and `fit_memory_applied` -, read from the live context and not
  from `EngineConfig`. With `flash_attn: null` the diagnostic bridge did not
  answer, and the UI says it does not know instead of showing "off".
- **`POST /handshake`** - proves the connection key without sending it.
  The request is `{ node_id, pubkey, challenge }` (the prober's identity and
  32 random bytes, hex). The answer, 200, is `{ node_id, proofs, signature }`:
  `proofs` holds one hex HMAC-SHA256 per connection key the node accepts (the
  current one and, during a rotation's grace, the old one) over the label
  `pom-handshake/v2`, the challenge, the node's id and the prober's id;
  `signature` is the node's Ed25519 signature over the same fields and the
  proofs. The prober accepts the node only when the signature matches the
  announced key and one proof matches its own key
  (`session::answer_proves_key`). 403 `reason`: `blocked` (the prober is
  blocked), `no_key`, `identity_mismatch` (the `node_id` is not the `SHA256`
  of `pubkey`), `invalid_challenge`. Nothing is kept between probes. This route also arrives through the p2p
  tunnel, together with `/health`, the
  `/api/cluster/{tls,quic,logs,network-chat,network-settings}` routes and the
  direct reply's return (`/v1/relay-result`, `/v1/remote-stream-result`, each
  authenticated by the frame's single-use ticket): that is the closed list of
  `infer_tunnel::gateway_path_is_allowed`, which a peer behind NAT/CGNAT uses
  when no direct address answers. The list is checked on the receiver and the
  comparison is exact, because what comes out of the tunnel reaches the gateway
  through `127.0.0.1`, and the loopback boundary is what `LocalOnly` routes
  rest on. See `docs/subsystems/p2p-network.md`, "NAT
  traversal".
- **`POST /v1/relay-result`** - where the **tail** of a pipeline delivers the
  direct result (`relay/v2-direct`). It does not use a client API key: it
  requires a live ticket in the body; a dead ticket = `410 Gone`.
- **`POST /v1/remote-stream-result`** - the remote head's HTTPS fallback
  callback for each opportunistic batch. It does not use a client API key: it
  requires a live ticket. The ticket is consumed by an `mpsc` bounded at 64
  batches; when the queue is full, the handler waits and applies backpressure.
  A cancelled ticket or a terminal batch ends the stream; an unknown ticket
  answers `410 Gone`. Besides `accepted`, `done`, timings and `node_timings`,
  the batch can carry `next_draft`, `speculated`, `speculation_active` and
  `speculation_disabled_reason`, trace identity and aggregated frame metrics
  (`stream_id`, index, lifetime, first delivery, latency and bytes). The
  gateway's trace summarizes those metrics as min/p50/p95/p99/max for frame
  latency, min/p50/p95/p99/max for remote compute and total/p50/p95 for wait.
  The draft travels in that same callback, but the remote head installs it
  internally in the next `step`; the gateway makes no reinjection call. Old
  peers without those fields stay valid.
- **`POST /v1/link` on the gateway** - the persistent full-duplex return of
  `remote-stream`. The body is a stream of envelopes in the same format as the
  inference channel, each frame carries `REMOTE_STREAM_RESULT_PATH` and the item
  holds the ticket. The handler rechecks the internal credential before
  dispatching each frame, delivers it to `ReplyInbox` and returns the ACK on the
  channel itself. A failure of that transport is marked as HTTPS fallback in the
  next batch.
- **`GET /api/cluster/quic`** - `{ quic_enabled }`. The authenticated source of
  the HTTP/3 preference queried by peers when the Announce's `quic` field
  triggers the ratchet. It does not accept the announcement as policy and
  requires the same shared `connection_key`.

### OpenAI (`/v1/*`)

A pure protocol layer over `gateway::generate_stream_with_stops`. The client
inference routes require an active API key: `Authorization: Bearer <key>` or
`x-api-key: <key>`. The headers are independent candidates: when both arrive,
one valid credential authenticates even if the other is invalid; two invalid
ones are still HTTP 403. The `connection_key` identifies the node-to-node
channel, but does not authenticate client inference. An active API key keeps
its `Caller` in the audit log. Only a key this node minted is valid here: a
key unknown locally is refused, and no other node is asked about it. This mapping follows the
[Claude API authentication](https://platform.claude.com/docs/en/manage-claude/authentication):
`ANTHROPIC_API_KEY` uses `x-api-key` and a Bearer token uses `Authorization`.
`render_prompt` flattens the conversation into a single text and **labels every
turn, including the first** - that is what makes one turn's prompt an exact
prefix of the next one's, without which the prefix cache would never hit on the
1->2 transition. Raw unlabeled text is what `/v1/completions` and
`POST /api/generate` deliver. `usage.prompt_tokens_details.cached_tokens`
reports how many prompt tokens the pipeline did not reprocess; it measures what
ran, not the cache choice (see `inference.md`, section 3.1).
A chat request that sends no budget (`/v1/chat/completions` without
`max_tokens`/`max_completion_tokens`, `/v1/completions`, `/v1/messages`)
asks for the whole context left, as OpenAI does (`UNBOUNDED_MAX_TOKENS`);
`DEFAULT_MAX_TOKENS` 512 stands in only while the context is unknown and for
`/api/generate`.
There is no artificial ceiling in the adapter: the request's **total** budget
is the smaller of the client's request and the `n_ctx` space left after the
prompt. The deployment's `max_new_tokens` does **not** enter that math: it is
the ceiling of one **leg** of the continuation loop, which the gateway crosses
without closing the SSE (see `inference.md`, section 9.1). If the total is
reduced, the gateway records the reduction and returns it in
`x_pom.output_limits` (`requested_max_tokens`, `effective_max_tokens`,
`deployment_max_tokens`, `context_available_tokens`, `leg_max_tokens`); if the
context leaves no token at all, it answers HTTP 413 before opening the SSE. The
capacity published in `/v1/models` is derived from the effective `n_ctx`, never
from a hidden absolute ceiling. `x_pom.continuation_legs` says how many legs the
answer stitched - `1` is a single generation. So an output that exhausts the
**total** budget gets `finish_reason: "length"`, even if it contains an already
recognized tool call, and the audit records that ending as `incomplete`
(`partial` is reserved for a transport failure with saved text). An exhausted
leg never produces `length`: the client has no way to tell the stitch apart,
and it was exactly that intermediate `length` that made a harness drop a tool
call halfway. The total, on the other hand, is **inviolable**: nothing goes
past it, not even a tool call open at the cut token. When the cut falls inside
a call, it comes back **structured and incomplete** -
`tool_calls[].function.arguments` with the unfinished JSON string in OpenAI, a
final `tool_use` block with incomplete `input` in Anthropic -, and
`x_pom.truncated_tool_call` is `true`, together with `x_pom.partial`. That is
both providers' shape: the client reads the terminal stop reason and repeats
the request with a higher ceiling, without executing anything. The shared
scanner recognizes the markers declared in `CALL_FORMATS`, keeps text before
the call, turns every complete call into `tool_calls` and, in SSE, into
indexed deltas. **Text after a complete call is dropped** (later calls still
count): the tool has not run, so it can only be the model's guess at the
result - Gemma 4 wrote "The script outputted `[0, 1, 1, ...]`" right after an
`execute_code` call. The tools block already asks for no suffix, vLLM's Hermes
parser drops it the same way, and a malformed call degraded to text is not a
call. The generation itself still runs to the model's stop. With tools
declared, `<NAME><param>value</param></NAME>` for a **declared** `NAME`
followed by a parameter element is also a call (`CallKind::NamedElement`,
written by Gemma 4 under Hermes Agent's long system prompt); a tool name in
prose stays text. Gemma 4's native format,
`<|tool_call>call:NAME{key:<|"|>text<|"|>,n:3}<tool_call|>`, is a call as well
(`CallKind::Native`, written by Gemma 4 for a Hermes Agent turn from
Telegram): bare keys, strings between `<|"|>`, and JSON numbers, booleans,
arrays and objects. The canonical prompt/replay format remains
`<tool_call><function=…><parameter=…>`, while recovery also accepts a sole
object parameter named `arguments` and the older
`<function_calls><invoke name="…"><parameter name="…">` dialect (including
multiple invokes in one container). An incomplete marker the **model** left half-done comes back as
literal content so it does not disappear; one the **ceiling** cut comes back
structured, and that is the difference between `TagScanner::finish` and
`finish_truncated`. Plugin engines can also send reasoning as a distinct `GenEvent::Reasoning`.
For OpenAI chat responses it is serialized as `reasoning_content`, never
`content`; this is the llama.cpp-compatible field Pi turns into its thinking
block and “Thinking…” state. Completion-token usage still comes from the
engine's generated-token count and therefore includes reasoning tokens, as the
provider APIs do, but reasoning is not user-visible answer text.
Every valid answer carries the `x_pom` extension (outside
the schema) with the proof of distributed execution and its own `timings`
object; the OpenAI `stop` field (string or list) goes through the gateway's
incremental matcher: a suffix that may still be the prefix of a stop is held
back and the stop itself is never sent to the client. CORS `*` for browser
harnesses.

The request's `model` field is validated, not just read:
`POST /v1/chat/completions` and `POST /v1/completions` refuse with HTTP 404
(`error.type: "invalid_request_error"`, `error.code: 404`) a name no peer
announces in `GET /v1/models`; `POST /v1/messages` refuses the same case with
HTTP 404 (`error.type: "not_found_error"`, in Anthropic's error format). None
of the three routes silently serves the active deployment for an unknown name.
An explicit `<model>@<deploy_id>` selector that has not appeared in anyone's
announcement yet is still accepted - refusing here would swap "this deployment
did not answer" for "I answered from another one", worse for whoever asked for
that specific configuration; the failure in that case comes later, in the
pipeline planner, and names the selector. Omitting `model` still uses this
gateway's active deployment (`GET /health` -> `default_model`), the only
implicit fallback left. `POST /api/generate` never rewrites the requested name:
a name with no matching peer fails in the planner with "Nenhum pipeline válido
para o modelo 'X'" ("no valid pipeline for model 'X'") instead of any
substitution. When more than one model is loaded in the cluster,
`GET /v1/models` is the source of truth for the servable names - including the
`<model>@<deploy_id>` variant to choose between deployments of the same model
- and a well-configured client chooses among them by sending the exact name.

**Deployments are named by their `deployment_name`.** Each node announces its
deployment's name beside the `deploy_id` (`Announce.deployment_name`, optional,
empty from an earlier version), and `GET /v1/models` lists a named, ready
deployment by that name; with more than one head (layer 0) it also lists
`<deployment_name>@<node_id>` per head, which pins that head as `inference_head`
does (`openai::named_deployments`, `resolve_model_and_head`; chat, completions and
messages). A deployment from earlier-version peers keeps its model label and
`<model>@<deploy_id>`. The model label of a named deployment is no longer listed
but is still accepted, so a client pinned to it keeps working.

**Other networks' models in `/v1/models`** (`openai::remote_model_objects`):
each membership's models are listed as `<model>@<network>` with
`x_pom.network`, only for a network this machine may use. A visitor always
may; a worker only when an admin told it it may consume there (the feed's
`you`, `Network::own_status`, set by the network's `workers_consume`), so a
worker that only serves sees none of them, in the Chat model list included.

**Which network serves a model** (spec 2026-11-28, `openai::pick_network`,
`resolve_target`). On a node with remote memberships a name the own network
serves stays there. `<model>@<network>` (a membership's name, or its 4-character
short id when two share a name) or the body's `x_pom.network` names a
membership; a bare id the own network does not serve goes to the one
membership whose live peers offer it. Refusals carry `error.code`:
`ambiguous_model` (400, `error.choices` lists each `<model>@<network>`),
`ambiguous_network` (400), `unknown_network` (400), `model_not_found` (404,
also for a model the named network does not serve). A remote target is
delegated by `delegation::member_layer` (for the chat routes, `/api/generate`
and the decision routes `/v1/systemone` / `/v1/decisions`; a decision for an
own model still runs here, it never joins the own network's delegation) (`delegate_to_membership`): the
model id without its suffix, `x_pom.network` dropped, goes to an admin entry
node of that network (`membership_entry_nodes`: its own chain, its own
peers) as `POST /v1/gateway/delegate`, signed by this node with that
network's key and network header, with this node's home statement; the
answer streams back unchanged. A worker membership delegates the same way:
this node plans nothing for another network. `503 network_unreachable`
when that network's context is not running, `503 no_entry_node` when no
entry node of it is in sight or answers.

**No transitive access** (decision 6). Only this node's own clients reach
another network through it: a local API key (keys never leave their node) or
the local interface. A request an entry node runs for one of its members
(`delegation::Delegated`) passes `member_layer` untouched, and a remote
target at the handler is refused `403 not_transitive`
(`resolve_model_and_head`). So a visitor of network A whose entry node is
also in B cannot use B through it.
A node with no membership resolves exactly as before.

**Calls from a membership's nodes** (plan task 5.0). The gateway serves a
call that carries the network header of a remote membership, or that comes
without one from a caller (as mTLS or the tunnel proved it) only that
membership knows, through a router built over that membership's state
(`gateway::membership_dispatch`, `GatewayState::for_membership`): its
runtime, context, config, network authority and Chat. Every route - deploy,
apply, unload, status, `/api/ui/node` - answers as a single-network member
of that network would, with that network's role checks.
This machine's own operator reaches those routes from its panel too: a call
the network header names, with no node behind it (no transport peer, no
signed envelope or internal marker), that carries this node's own connection
key and a panel session naming the operator (`auth::own_panel_operator`) has
its key taken off and gets `auth::ScopedOperator`, which that router's
`ConnectionAuth` accepts in place of the network's key the browser never
holds. Neither the key alone (every member of the own network holds it) nor
the session alone (a cross-site page cannot send the key) is enough, and the
route's profile gate is that network's role: a secondary admin there deploys,
a worker there reads. `GET /api/ui/memberships` and
`GET /api/ui/memberships/{id}/network` report as `role` the one this
machine holds in each network (`memberships_ui::held_role`: the context's
profile, `admin` once that network's roster names it, a visitor never
rising); the page gives an admin `sees_all_deployments` and
`may_use_models`.

The Dashboard of a joined network reads through the same router and sends no
connection key: the panel holds only the own network's. For
`GET /api/ui/deployments` and `GET /api/ui/image-deployments`,
`ConnectionAuth` takes the operator's panel session instead
(`auth::operator_reads_joined_network`), never for a call from another node or
a plugin. Every other `ConnectionAuth` route still asks for the key.

**One serving network** (spec `2026-11-29-single-network-workers-design.md`).
A machine serves layers for one network: its own, or the one remote worker
membership (`role: worker`, `validator: false`). While that membership
exists, `POST /api/ui/apply` on the own network is refused with
`409 serving_elsewhere` (`network_id` of the worker membership) and the own
slice journal is not restored at start. `POST /api/ui/network/join` takes
`unload_own: bool`; a worker join is refused with `409 already_a_worker` (one
exists), `own_network_has_members` (the own network has a live peer or its
admission list approves a member) or `own_network_serving` (the own runtime serves and
`unload_own` is not set); with it, the own runtime stops before the
membership starts. Visitor and validator joins have no limit; only the
worker membership gets a runtime and an inference port.
`POST /api/ui/memberships/{id}/unload` (LocalOnly) stops serving it; the
membership stays.

**Visitor expiry.** An approved visitor unseen for a day
(`membership::VISITOR_EXPIRY_SECS`, 24 h; workers and validators exempt)
is marked `expired` on the admission list by the principal
(`webui::membership::spawn_visitor_expiry`, every 5 min), as a ban marks a
row `banned`. The admission record keeps `last_seen_at`, refreshed while
the visitor is live and reset by an approval; only a new approval by an
admin lets it back. The visitor's node hears it on its feed (`removed`),
ends that membership and keeps a notice in `pom.json` `memberships.ended`
(`{network_id, name, reason, at}`), listed by `GET /api/ui/memberships` as
`ended` and dismissed with `DELETE /api/ui/memberships/ended/{id}` (404
`no_notice`); joining that network again clears it. The bell shows it,
with "Ask again" for an expiry. A visitor expires because the principal
did not see it, so it usually hears of it later, when it comes back: by
then the admins no longer count it as a peer and no feed reaches it. With
no admin of that network in sight, `spawn_removal_check` asks the
principal once a minute with a `ClaimKey` over the lobby, whose answer
carries `removed` (`banned` or `expired`) when the caller's row has that
status, and the membership ends as above; otherwise it carries the grant
(roster, card, settings and connection key), which the membership adopts
(`adopt_claimed_grant`, `key.renewed` in its timeline when the key
changed). A member banned by a secondary admin while the principal is
away is refused at once by every admin, but it learns why only from the
principal's lobby, once the principal is back.

**Network timeline.** `GET /api/ui/memberships/journal/{id}?before=&limit=`
(LocalOnly, under the memberships prefix; `id` is the network id,
`NetworkId::of_key` of the principal's key, for the own network as well as a membership or a
network only asked to join) answers `{network_id, entries}`, newest first
(default 200, at most 1000; `before` pages back by `id`). Each entry is
`{id, at_ms, last_at_ms, repeats, level: info|warn|error, kind, summary,
detail}`, kept in `pom.db` `network_journal` (`crate::network_journal`, at
most 2000 per network). An entry repeating the newest one of its network
(same `kind` and `summary`) within 6 h is folded into it: `repeats` grows
and `last_at_ms` moves. Written where they happen: `join.admitted`,
`join.failed`, `join.not_started` (`webui::lobby::join_network`),
`membership.left`, `membership.ended`, `revocation` (on an admin, a
member banned or expired), `revocation.self` (this machine removed, from
its feed or the lobby), `admission.decided` (on an admin),
`principal.unreachable`, `key.refused`, `key.renewed`, `key.not_saved` (the
key reclaimer and the lobby removal check) and `membership.request_failed` (relay passes refused). The network
watch (`webui::network_watch`, every 30 s, own network and memberships)
writes what changed between looks: `watch.started`, `peers.seen` /
`peers.lost`, `admin.seen` / `admin.lost`, `standing.granted`,
`standing.changed`, `standing.lost` (the role the feed's `you` gives this
machine), `trust.updated` (the roster), `role.admin` and, for a worker,
`standing.consume` (it gained or lost the right to use the models, the
network's `workers_consume`). Saving or receiving the network settings writes what
changed, in words (`webui::network::settings_changes`): `settings.saved` on
the principal, `settings.changed` on any other node. A member's
`access.deployments` is written when its admins' answer to
`/api/internal/network-deployments` turns from its own parts to every
deployment or back: on each Dashboard read and every 5 min from the watch
(`network_view::refresh_access`); the last view is kept in `local_settings`
(`network_access:<id>`), so the first view of a network writes nothing and
a change made while the machine was off is heard at the next read; the
membership feed's `access` frames write it as well, and while the feed is
live the watch does not ask. A remote membership's settings arrive on its
feed from that network's principal and write `settings.changed` there. The summaries are English, written
by the node; nothing in the journal leaves the machine.

`GET /api/ui/memberships/notices` (LocalOnly) answers `{notices}`: the
entries of the kinds in `network_journal::NOTICE_KINDS`
(`settings.changed`, `access.deployments`, `standing.consume`, and the
discovery alerts `discovery.pkarr`, `discovery.relay`,
`discovery.directory`, `p2p-network.md` "Seeing discovery at work", and a
visitor's `verification_failed` / `verification_missing`, payments.md
"Checking answers", and a principal's `answer_reported`, payments.md
"Reporting a failed check") of every
network in the last 7 days, newest first (at most 100), each with
`network_id` and `network_name`. The bell lists them; which it showed and
which the operator dismissed stay in the browser.

**Visitors apart.** Visitors are not part of the cluster. `/api/ui/cluster`
leaves them out of `peers` (and so out of the map, the coverage and the
routes) and lists them in `visitors: [{node_id, short_id, hostname,
pom_version, last_seen}]`; `/admin/nodes` reports each one's admitted role as
`profile` (`Network::peer_is_visitor`, not what it announces); the network's
published numbers (`webui::lobby::network_info_from_cluster`) leave them out.

**Network protocol** (`p2p-network.md`, "Network protocol"). `/health` and
`/api/ui/node` carry `network_protocol`; `/api/ui/cluster` carries
`incompatible_peers: [{node_id, hostname, pom_version, protocol, last_seen}]`;
directory entries carry `protocol`. Any member answers for its network, so a
listing can hold several descriptions of one network: the merge keeps the
first unless a later one reports a newer protocol (`gateway::add_or_upgrade`),
so a member still on an earlier build cannot make a current network look older.
A lobby admission request from another
protocol is refused with `incompatible_protocol`.

**The memberships routes** (plan task 6.1, `webui/memberships_ui.rs`), all
`LocalOnly` whatever the method (rule prefix `/api/ui/memberships`).
`GET /api/ui/memberships` returns `{own: {network_id, name, role, state,
peers}, remote: [{network_id, name, label, role, state, peers, delegated,
validator, serving, quotas: {disk_bytes}, inference_port, joined_at, metered,
loaded, credit: {balance_micro, spent_micro}, earnings_micro}],
worker_network_id}`. `peers` is `null` for a visitor membership: a visitor
sees a network's models, nothing of its inside. `state` is
`connected`, `connecting` (context up, no peers) or `unreachable` (no
running context); the own network is `connected` or `alone`. A banned
membership ends at once, so it never lists. `credit` comes from
`x402_spend` against that network's principal (last reported balance,
total charged); `earnings_micro` is `null`, earnings as a worker are not
tracked locally. Each row also carries `attestations` (the network stamps
its answers), `verify_answers` and `verification_status` (a visitor's only,
else `null`; payments.md "Checking answers"). `PUT /api/ui/memberships/{id}` takes `{quotas?,
delegated?, verify_answers?, asks_per_day?}`, saves `pom.json` and copies quotas and delegation into the
running membership context at once (`404 not_a_member`; delegation on
anything but the worker membership is `409 not_the_worker_network`;
`verify_answers` on anything but a visitor membership is `409 not_a_visitor`;
`asks_per_day` is capped at `attestation::MAX_ASKS_PER_DAY`).
`GET /api/ui/memberships/{id}/verification` and
`GET /api/ui/memberships/verification-work` (LocalOnly) are the visitor's
checks, in payments.md "Checking answers"; `GET /api/ui/answer-reports`
and `POST /api/ui/answer-reports/:rid/rerun` (LocalOnly) the principal's
reports of failed checks, in payments.md "Reporting a failed check". `DELETE /api/ui/memberships/{id}` leaves it, as
`POST /api/ui/network/leave`; the own network's id gets `409 own_network`.
`GET /api/ui/memberships/{id}/network` (`membership_network`) answers what a
joined network's principal published and what its rules give this machine's
role there, read from the settings the principal pushed over the membership
feed (`memberships.remote[i].network`): `{network_id, name, organization,
description, rules, channels, listing, admission, connections, city,
country_name, role, validator, sees_all_deployments, may_use_models,
chat_open_to_visitors, metering, payments, attestations}` (`404 not_a_member`). It carries
no key; `sees_all_deployments` is `network_view::sees_all` for the role and
`may_use_models` is a visitor, or `workers_consume` for a worker. With the
principal out of sight it is the last copy pushed.
A download a membership's admin starts is tagged with that network
(`networks/<id>/files.json`, `memberships::tag_file_in`) and refused past its
`quotas.disk_bytes` (`409 membership_quota_exceeded`; files no longer on disk
do not count). `POST /api/ui/models/delete` from that network deletes only
its own files (`403 not_owned`); this machine's operator gets a
`membership_file` warning for one. Leaving drops the tags, never the files.

**A membership's Chat** (plan task 4.5). `GET /api/ui/network-chat`,
`POST /api/ui/network-chat` and `GET /api/ui/network-chat/file/:id` take an
optional `?network_id=`: that remote membership's Chat instead of the own
network's (`404 not_a_member` otherwise). It has the main room only
(`lobbyEnabled: false`: this node is no admin there), its participants are
that network's peers, and its messages live in `networks/<id>/chat.db`. The
same API key check applies; the action goes to that network's principal.

`GET /v1/models` lists the own models as before, then each remote
membership's as `<model>@<network>` (`openai::remote_listings`) with
`x_pom: {network, network_id, status}`. `status` is `available` while that
network's live peers offer the model, `unreachable` for the ids it offered
when last seen (kept in memory, not across a restart). The context window
comes from that network's peers; `capabilities.vision` is `null` and there is
no `pricing`, which this node does not know for another network yet.
`GET /v1/models/{id}` answers those ids too.

`GET /v1/models` and `GET /v1/models/{id}` only announce models published by
live peers, including the local model when there is an active assignment. The
CLI's `default_model` and the persisted deployment registry do not enter this
autodetection, so an unload does not leave a ghost model in the catalog. The
list carries Anthropic's pagination envelope (`first_id`, `last_id`,
`has_more`) and fields compatible with both clients: `type: "model"`,
`created_at`, `display_name`, `capabilities`, `max_input_tokens`,
`max_tokens`, plus `context_length` and `top_provider.max_completion_tokens`
for OpenAI. `capabilities.vision` is true only when the serving head reports a
loaded vision projector (also for a selected `@<deploy_id>`); a missing or
unreachable head does not claim image support. Agent harnesses use this value
to declare `input: ["text", "image"]` only for actual vision deployments.
The `created_at` field uses the RFC 3339 epoch when the local release date is
unknown.

The limits come from the effective runtime and the network: `context_length`,
`max_input_tokens`, `max_tokens` and `top_provider.max_completion_tokens` are
the smallest `n_ctx` among the peers of the planned pipeline that serve the
model/deployment, the capacity of the **request**, not the ceiling of a leg.
The planned pipeline starts at the head the request chose (`inference_head`),
and a replica still loading is not planned while a ready one serves the same
range: a ready machine answers while another of the deployment loads.
Announcing the deployment's `max_new_tokens` here would make the client ask
for less than the node delivers. The same peer minimum is used by each
request's validation. A peer only enters that capacity after its `/health`
confirms the model is loaded; during a restart, the previous announcement is
withdrawn. An idle peer chosen by the plan is woken by `reload_model` before
generation and the request waits for its `/health`; the planned idle peers are
woken in parallel, with a 15-minute ceiling for the barrier.
A model served by a plugin's inference service (`inference.md`, section 7.1)
runs through `POST /api/internal/plugins/:code/engine/generate` on the machine
that serves it: a signed call from a live peer, whose NDJSON answer streams
back from the plugin's loopback generation server. A route its service
declares (`POST /v1/engines/:code/*path`) travels as
`POST /api/internal/plugins/:code/engine/route/*path` (a signed JSON envelope
with the media type, the body in base64 and the caller; the serving machine
checks the route against its own plugin and sends back the checked answer with
the route's unit and audit rule), to a machine that announces
`engine/plugin-routes-v1`. Its conversation sessions
travel the same way: `POST /api/internal/plugins/:code/engine/session/file?key=&kind=`
(one raw file, up to 1 GiB, `kind` = `full`, `delta`, `full_ids` or `delta_meta`)
and `POST /api/internal/plugins/:code/engine/session/apply` (`{key}`), with the
same checks. When the model is split
across machines on such a service, the machine of a later slice reaches the
earlier one through `GET /api/internal/plugins/:code/engine/link/:deploy`
(the stage's link secret) and
`POST /api/internal/plugins/:code/engine/link/:deploy/:conn/:seq` (frame
number `seq` of the engines' stage link, up to 64 MiB, passed on after frame
`seq - 1`; the answer frame is the body, `410` when that number was already
passed on or the connection was reset). An empty body to
`.../:deploy/:conn` closes the connection. Both take only a signed call from the live peer that
serves the next slice of that deployment.
`POST /api/internal/reload_model` answers at once with `state: "loading"` or
`"ready"` (503 with `error` when the load cannot happen) and the gateway
repeats it until every peer is ready. A live peer on an
alternative route blocks neither the catalog nor admission. A planned non-idle
peer without that confirmation keeps the model pending, instead of falling back
to the local capacity and hiding an old stage.

#### Provider models (`<model>@<provider>`)

`GET /v1/models` also lists, for the caller's owner, the models of every
provider that owner holds a key for (`crate::providers`): `{"id":
"gpt-5@openai", "owned_by": "openai", "pom": {"kind": "provider",
"provider": "openai"}}`. The owner is the business pack user of the key
(`Caller.user_id`), otherwise the node itself; a request delegated by
another node sees none. `POST /v1/chat/completions` for such an id
(`openai::chat_completions_entry`) is sent from this node straight to the
provider with that key, before anything is planned: the provider's JSON or
SSE comes back unchanged, its errors keep their status with
`{"error": {"type": "provider_error", "code": "provider_<status>"}}` (a
provider's 401/403 becomes a 502, so a client does not read it as its own POM
key refused), and an unreachable or stalled provider is a
`502 provider_unreachable`. The request is
never recorded (`reqlog`, the logs plugin, telemetry, credits).

**Fallback.** When the own network and every membership list no model at
all, a request for a POM model (or for none) goes to the owner's fallback
model, if its provider still has a key, with the header
`x-pom-fallback: <id>`. While POM serves any model nothing changes.

`/v1/messages` does not serve provider models yet (`backend/AGENTS.md`,
open items).

### Anthropic (`/v1/messages`)

Same generation path, its own `render_prompt` (separate
system/messages/tools), `content_blocks` for `tool_use`/`tool_result`,
`stop_reason` (`end_turn`/`max_tokens`/`tool_use`/`stop_sequence`), SSE with
Anthropic's event names. It also labels every turn, for the same reason as
OpenAI, and publishes the honored reuse in `usage.cache_read_input_tokens`.
`stop_sequences` uses the same incremental matcher and `stop_sequence` returns
the string that ended the output. `tool_choice` is still parsed and ignored.
`x_pom.output_limits` reports the requested budget, the effective one and one
leg's; `x_pom.continuation_legs`, how many legs were stitched; `x_pom.timings`
uses the same convention as OpenAI; an output cut by the **total** budget uses
`stop_reason: "max_tokens"`, and an exhausted leg never does.

For Claude Code, `ANTHROPIC_BASE_URL` must point to the gateway's origin, for
example `http://<gateway-host>:8080`; the SDK appends `/v1/messages`. The
`ANTHROPIC_API_KEY` variable is sent as `x-api-key`; `ANTHROPIC_AUTH_TOKEN` is
sent as `Authorization: Bearer`. The value must be an active API key minted
by that same node (its `pom.db`), never a `connection_key` or an external Anthropic key. If the client
sends both headers, the gateway considers both independently, without logging
any secret.

#### Incremental argument streaming

A tool call's arguments go out **in fragments, as the model generates them**.
Measured on a CUDA server before this: 663 characters in a single chunk, with the first
and last frames both at 11.01 s - the tag reader accumulated the whole body and
only flushed when the call closed, so the user stared at a frozen screen and
got the file all at once.

`tool_call::CallArgsStreamer` transcodes the model's markup into JSON as it
arrives. **The concatenation of the fragments is always exactly the arguments
string the non-streaming path would produce** - even when the ceiling cuts the
call, in which case it is the unfinished string of section 9.1 of
`inference.md`. What was already sent is never repeated on close: a normal
partial fragment and a terminal truncation do not get mixed up in the output.

The setting is `eager_input_streaming`, an **optional boolean in the tool
definition**, with no beta header - Anthropic's shape, checked in the live
documentation on 2026-08-29
(`platform.claude.com/docs/en/agents-and-tools/tool-use/fine-grained-tool-streaming`):

| where | behavior |
|---|---|
| `/v1/messages`, `eager_input_streaming: true` on the tool | fragments as the model generates |
| `/v1/messages`, absent or `false` | held back **per parameter value** (their default): the parameter goes out whole when it closes |
| `/v1/chat/completions` | always in fragments - OpenAI has no switch for this, and inventing a field would extend its schema |

**The argument's type is never lost.** POM's markup carries no type -
`<parameter=limit>5</parameter>` only becomes a number because
`decode_parameter_value` tries to parse the full value. That is why eager mode
only streams a value that **provably cannot be JSON**: above
`EAGER_MIN_VALUE_BYTES` (64) and starting with a character that cannot open
valid JSON (`{`, `[`, `"`, `-`, `+` and digits are held back; a letter passes,
because `true`/`false`/`null` are short literals). A file that starts with `{`
is held back - it costs latency in a rare case, and is the price of never
delivering an array turned into text.

The request's tool schemas settle the type where they can (`ParamTypes` in
`tool_call.rs`, carried by `ToolSignatures`). A parameter the schema types as
`"string"` (or `["string", "null"]`) keeps its raw text, trimmed only of the
format's surrounding newlines, even when that text is JSON: a `write_file`
call writing a `.json` file gets `content` as a string, not an object. Such a
parameter streams in eager mode above the threshold whatever its first
character. A bare `null` in a nullable string parameter is `null`. A
parameter with another type, or with no declared type, is decoded as above.
The streaming and blocking paths read the same types, so their arguments
still agree. The Hermes JSON form and Gemma 4's native form carry their own
types and are not changed.

The invariant that holds it all up is **monotonicity**: the streamable prefix
only grows, never shrinks or diverges, because there is no unsending an SSE
fragment. From it come trimming whitespace at the end of the value, holding
back what may still become `</parameter>`, and the key order on close (document
order, not `serde_json::Map`'s alphabetical order). `CallArgsStreamer` also
checks this at runtime and suppresses a diverging fragment instead of
corrupting the client's JSON.

**Declared limit:** the Hermes form (`<tool_call>{"name":...}`) is not
transcoded live - the name lives inside the very JSON that would be streamed -,
so it goes out whole on close, as before.

#### Task budget

`output_config.task_budget` is the mechanism the providers offer **instead of
overflowing** the ceiling: instead of letting generation go past `max_tokens`,
it tells the model the budget so it organizes itself and finishes gracefully
within the limit. The shape is Anthropic's, checked in the live documentation
on 2026-08-29
(`platform.claude.com/docs/en/build-with-claude/task-budgets`):

```json
{
  "output_config": {
    "task_budget": {"type": "tokens", "total": 64000, "remaining": 42000}
  }
}
```

- `type` is always `"tokens"`; any other value is HTTP 400.
- `total` is the budget of the whole agentic loop. The minimum is
  `TASK_BUDGET_MIN_TOTAL = 20000`, the same as the providers', and below it the
  answer is HTTP 400 - a budget too small for the task makes the model refuse or
  stop early.
- `remaining` is optional and equals `total` when absent: it is what is left
  from a previous request.
- `output_config` fields this node does not implement (`effort`, `format`) are
  accepted and ignored; refusing a field the client sends for another model
  protects nobody.

It is **advisory and never cuts**. What cuts is `max_tokens`, an enforced and
inviolable ceiling - a `total` of a million does not extend the ceiling by one
token, and the test bench asserts that. The server injects into the generation
a countdown marker only the model sees (`messages::task_budget_marker`), at the
end of the rendered prompt, right before the model starts writing. The marker
never appears in the answer.

Since the marker is part of the prompt, the Anthropic path includes `type`,
`total` and `remaining` in the prefix cache key. Changing any of these values
invalidates the previous KV. The marker is final and injected on every request,
so it does not match between turns, as in Anthropic's documented semantics.

**The marker's form is this node's.** Anthropic documents that it injects a
server-side marker and that it is visible only to the model; the literal text
is not published, so there is nothing to mirror. What is mirrored is the
contract.

**Declared limit.** There, the marker crosses the whole agentic loop and
updates itself every turn, counting what the model sees (thinking, tool calls,
results, output) and not the resent history. Here it is injected **once per
request**, with the `remaining` the request brought: the node keeps no state
between requests, so the client stitches the loop - exactly the case Anthropic
documents for compaction, where `remaining` is passed along on each request.
`x_pom.task_budget` returns `{total, remaining_at_turn_start}` and
`x_pom.task_budget_spent_this_turn` says what the turn spent, for the client to
decrement. None of this goes into `usage`: Anthropic does not return the
remaining budget there, and copying its schema includes what it does **not**
send.

**Not verified:** whether a local model reacts to the marker. The bench proves
it reaches generation; whether the served model knows how to use it is a
cluster measurement.

### Image model components

`POST /api/ui/components/apply` and `POST /api/ui/components/release`
(`AnyAdmin`, refused on a visitor profile) serve or stop an image model
component on this node (`release` takes an optional `component`).
`POST /api/ui/image-deploy/plan`, `POST /api/ui/image-deploy` (answers
`{deploy_id, job_id}` and runs a `deploy` job),
`POST /api/ui/image-deploy/:deploy_id/{add,remove,redeploy}` (a stage's
optional `devices` and `add`'s optional `device` pick `cpu` or `gpu:<index>`
per machine; each plan verdict carries the machine's `gpus` and the
`device`, each live replica its `device`),
`GET /api/ui/image-deployments` and `POST /api/ui/image-undeploy`
(`AnyAdmin`, except the list's GET, `ServingMember`: a worker's Dashboard
shows the image models without any image plugin on it, since the view asks
every peer) plan, deploy, change, list and undeploy an image model as a
pipeline of stages with replicas; undeploy and the list work from any admin
node. The contracts are
`deployment.md`, section 1.7. A plugin reaches the same list, survey, deploy
and undeploy through its loopback host API (`/api/plugin-host/image-*`,
`plugins-ui.md`) only when its node is a principal or admin: the plugin acts
with that node's own authority, and any other role answers 403.

### Audio models

`/api/ui/audio/{files,apply,release}`, `/api/ui/audio-{machines,deploy,undeploy,deployments}`,
`POST /v1/audio/transcriptions`, `POST /v1/audio/translations`, `GET /v1/audio/models`,
`POST /api/ui/chat/transcribe`, `GET /api/ui/chat/audio-models` and the internal
`POST /api/internal/plugins/whisper/audio/transcribe`: scopes, bodies and refusals in
`audio.md`.
`POST /v1/audio/speech`, `GET /v1/audio/voices`, `POST /api/ui/chat/speak`,
`GET /api/ui/chat/voices` and the internal
`POST /api/internal/plugins/tts/speech/speak`: in `speech.md`.

### GPU arbiter

`POST /api/internal/gpu/yield` and `POST /api/internal/gpu/release-images`
(signed, from a live member) unload this node's LLM for an image when its
deployment allows it, and ask this node's ComfyUI to free the GPU; both answer
`{ok}`. `GET /api/ui/node` carries the optional `gpu_ids: [{index, id}]` they
group the nodes of one card by. See `deployment.md`, section 1.7.

### Chat images

`GET /api/ui/chat/agents` lists the ACP agents of this machine's plugins for
the Chat: `{"agents": [{plugin_code, id, name, version, status, proxy_path,
protocol_version, cwd}]}`, where `cwd` is the machine's shared projects
workspace (sessions start there; ACP needs an absolute path) and `proxy_path` is
`/api/ui/plugins/<code>/proxy<acp.path>` and `status` is the service's, or
`stopped` for a stopped on-demand plugin (the Chat calls
`POST /api/ui/plugins/<code>/open` before connecting). It is on the user
surface only to answer a user session with an empty list
(`plugin_ui::chat_agents`).

`GET /api/ui/chat/capabilities` also answers `image` (`supported` when some
machine offers a ComfyUI workflow) and `image_workflows` (`[{id, name,
node_id, inputs?, description?, params?}]`, built-in ones first; `params` are a
published workflow's typed values, `{key, label, description?, type:
text|number|integer|boolean|choice|image, default?, min?, max?, options?}`, at
most 24, validated in `plugin_services::parse_param`). `POST /api/ui/chat/image`
`{workflow_id, node_id, prompt?, params?, negative?, width?, height?, seed?,
count?, image?, strength?}` (`params`: values by key, which the plugin coerces,
clamps and refuses outside a choice's options; `image`: a PNG/JPEG data URL, the
base of image to image, for a workflow whose `inputs` list `image`; body at most
24 MiB) and
`GET /api/ui/chat/image/:hash` sit under the `HandlerAuth` scope of
`/api/ui/chat/` and take the node's API key (`ApiKeyAuth`, the Chat's
`X-API-Key`). The run answers NDJSON: `{p, of}` progress, then `{"media":
[{hash, ext, kind, width?, height?}], "images": [{hash, ext, width, height}]}`
(`images` repeats the pictures for older screens; an older plugin's line gives
`images` only) or `{"error"}`; every output is stored on this node in
`<workspace>/.imagestudio/images/<sha256>.<ext>` (`.comfyui/images`, where they
were kept before the image plugin became Image Studio, is still read) (kind and extension from the bytes:
png, jpg, webp, gif images, mp4, webm video, wav, mp3, flac, ogg audio; at most
16 files and 32 MiB each, nothing written when one is refused) before the last
line, and `GET .../:hash` serves any of them with its type. A workflow listed by another machine runs there through
`POST /api/internal/plugins/:code/workflow/run` (signed, live member, body at
most 256 KiB), which relays that machine's plugin NDJSON. `:hash` must be 64
lowercase hex digits (400 otherwise, 404 when the file is gone). The
gateway never compresses `application/x-ndjson` (`gateway/http.rs`,
`compression`), like SSE: compressed, the stream's last line was lost and
browsers failed it (`ERR_HTTP2_PROTOCOL_ERROR`, "network error"). Code:
`crates/node/src/chat_image.rs`.

The same functions serve any client through `/v1` (`ApiKeyAuth`, a key this
node minted; `crates/node/src/chat_tools.rs`), so an agent runs the standard
tool-call loop against POM; the gateway never runs a tool inside
`/v1/chat/completions` by itself:

- `GET /v1/pom/tools` answers `{tools}` in the `tools` format of
  `/v1/chat/completions`: `generate_image` while a built-in workflow serves
  (`prompt`, `negative_prompt?`, `aspect?`, `image_url?`) and `wf_<slug>` per
  published workflow with parameters (its description, a JSON schema from the
  parameters; an image parameter is `<key>_url`, a data URL). `?for=chat`
  describes an image as `use_attached_image`, what the Chat builds itself
  (`lib/chatImageTool.ts`).
- `POST /v1/pom/tools/call` `{name, arguments}` (`arguments` an object or its
  JSON string) runs the call to its end and answers `{content, media: [{url,
  kind, hash, ext, width?, height?}]}`; `content` is the text to send back as
  the `tool` message. An unknown name, arguments that are not an object or an
  image that is not a data URL are 400 before any run; a failed run is 502.
- `GET /v1/pom/media/:file` (`<hash>.<ext>`) serves what a run stored.
- `POST /v1/images/generations` (OpenAI images API: `prompt`, `n` 1 to 4,
  `size` `WxH` or `auto`, `model` a built-in workflow's id or name,
  `response_format` `b64_json` or `url`) runs a built-in workflow and answers
  `{created, data}`.

### `/mcp`: installed plugins' tools over MCP

A key's `engine_scopes` (`ApiKey.engine_scopes`, the `api_keys.engine_scopes`
column, a JSON list, empty for keys from before it) are the plugin engine
routes it opens at `/v1/engines/:code/*path`: `*`, `<code>` or
`<code>/<path>`. A logged-in panel user's live chat token carries exact
`<code>/<path>` scopes from installed manifests; it does not bypass scope
checks. The serving machine still requires the requested model's resolved plan
to use that engine and both its installed manifest and running service to
declare the route. Limits, quota and request audit apply to both credential
types; ordinary model API keys still need an explicit scope.
Set scopes at creation (`POST /admin/api-keys {engine_scopes}`)
or on an active key (`POST /admin/api-keys/:id/engine-scopes {scopes}` - an
empty list closes them, 404 for an unknown or revoked key). The API keys
screen offers one switch, "Engine routes", which sets `*`.

`GET`/`POST`/`DELETE /mcp` is an MCP server (streamable HTTP, protocol
versions 2024-11-05 to 2025-11-25) that serves the tools active plugins
declare in their release manifest. `PluginToolsAuth` admits an active same-node
key with `plugin_tools`. Operator-minted keys are off by default; admins can
opt in at creation (`POST /admin/api-keys {plugin_tools: true}`) or update an
active key (`POST /admin/api-keys/:id/plugin-tools {enabled}` - 404 for an
unknown or revoked one, with the updated row returned; the list includes
`plugin_tools`, off for keys from before the flag). POM also provisions a
dedicated key for the first-party Harness and OpenMausBot integrations. The
operator's panel session (a live session cookie naming the operator, or a
loopback request in local mode - the password header alone is refused - and
the request must come from the panel: a live session cookie, or
`Sec-Fetch-Site: same-origin` with a matching `Origin`). The connection key,
an inference-only key and the chat token get `403
{"error":"plugin_tools_not_allowed"}`; a request that reached this node from
another one (a peer's mutual TLS identity, the tunnel, a delegated request, a
control signature or the node-to-node marker) gets `403
{"error":"local_only"}`, even with a plugin-tools key; no credential is 401.
The node's model/chat key remains inference-only. POM separately provisions a
node-local plugin-tools key for each plugin whose installed release asks for
it (`sandbox.mcp`, approved by the operator with the sandbox), stores each
secret in `local_secrets`, and hands it only to the matching plugin host in the
optional `host.configure.mcp` object; it is never returned by plugin RPC. Other
plugins receive no such key, and a release that stops asking loses it. The admin can
turn an integration off by disabling `plugin_tools` on its managed key; revoking
the key rotates it before POM delivers the replacement.
`/mcp` sits outside the UI gate, like `/v1`, and judges its callers itself. An
unknown or expired `Mcp-Session-Id` is 404. Sessions expire after 30 minutes
idle. A new session lists only `pom.plugins` (one line per plugin with tools:
code, summary, tool count), `pom.open_plugin {code}`,
`pom.close_plugin {code}`, `pom.plugin_tools {code}` (the plugin's tools with
description, destructive flag and input schema, nothing opened) and
`pom.call {tool, arguments}` (runs a plugin tool by full name without opening
it, `pom.*` refused; for clients that do not reread the list) and
`pom.read_file {path, start_line?, end_line?}` (a text file of the node's
`workspace_root`, each line numbered, at most 256 KiB per answer with the
line to continue from; a path with `..`, one that resolves outside the
workspace through a symlink, a binary, a file over 16 MiB and anything that
may hold a secret - `.env`, keys, certificates, `.ssh`, cloud credentials, the
node's config - are refused, `src/workspace_files.rs`) and
`pom.edit_file {path, old_string, new_string, replace_all?}` (destructive:
replaces a string that must occur once unless `replace_all`, in a UTF-8 text
file under the same rules, and answers how many replacements and the first
line), `pom.write_file {path, content, overwrite?}` (destructive: creates a
text file and the folders it needs under the same rules, checked on the
deepest folder that exists; an existing file only with `overwrite`, 16 MiB
and no NUL byte; answers created or replaced, bytes and lines), `pom.ask_user {question, details?, options?, recommended?, multiple?, allow_text?, expires_in_s?, wait_s?, notice_id?}` (asks this machine's operator in the bell and in the Chat: up to 6 options, `recommended` 1-based marks one, `multiple` lets several be chosen with a Send button, `allow_text` adds a free answer; the notice comes from origin `pom`, never persisted across restarts, expires after `expires_in_s` (default 3600). The call waits up to `wait_s` (default 50, at most 110) and returns the chosen labels and the person's words; unanswered it returns the `notice_id`, and calling again with it waits on the same question. `POST /api/ui/notifications/:id/answer` takes `{action}` or `{actions?, text?}`, and the `notification.answer` event carries `actions` and `text` when given; `PluginManager::ask_user`/`wait_answer`), `pom.fetch {url, max_chars?}` and `pom.web_search {query}` (a public web page as text, web search results; private addresses refused), `pom.list_mcp_servers`, `pom.add_mcp_server {name, url, headers?, id?, enabled?}` and `pom.remove_mcp_server {id}` (the last two only for the operator's panel session, never an API key; remote servers' tools are the `mcp-<id>` groups - `mcp-servers.md`), and `pom.list_models` (the `/v1/models` rows one per line - id, `provider` for `model@provider`, context, output limit, vision - with the providers of the node's own keys, `backend/openai.rs` `model_rows`); opening a plugin adds its tools, named
`<code>.<name>`, and sends `notifications/tools/list_changed`. `?plugins=a,b`
on the `initialize` request opens those plugins, and calling a closed plugin's
tool opens it. The sessionless revision (2026-07-28, which Goose speaks) is
offered too: such a request, like any that arrives without an `initialize`,
takes the node state from the request itself, opens only the plugins its own
`?plugins=` names, and `pom.open_plugin` there describes the plugin's tools
(as `pom.plugin_tools`) for `pom.call` instead of keeping anything open. A tool's failure, or the node's (no such tool, plugin not
running, timeout), is a result with `isError: true` and the reason as text. A
plugin's events (`POST /api/plugin-host/event`, `plugins-ui.md`) reach the
sessions that have it open as `notifications/message` with
`data: {plugin, type, payload}` (each send bounded to 2 s, so a stalled client
never blocks the plugin). With no panel password, local mode trusts the
processes of the machine, so any local process can pass for the panel; with a
password only the session cookie opens `/mcp`. `POST /api/ui/notifications/:id/answer
{action}` (this machine's operator session only, never the connection key or a peer) answers a plugin's confirmation notice from
the bell; the plugin receives `notification.answer` (`plugins-ui.md`). Code:
`crates/node/src/mcp.rs`.

### Remote MCP servers and the workspace file viewer

`/api/ui/mcp-servers` (`LocalOnly`: list, add, change, remove, refresh the
remote MCP servers the node's `/mcp` offers), `POST /api/ui/workspace/view`
(`LocalOnly`: a link to a workspace file for the Chat's viewer) and
`GET /api/workspace-view/:token/*path` (`HandlerAuth`, the link's token is the
credential; HTML served under a CSP sandbox). Contract:
`docs/subsystems/mcp-servers.md`.

### Event trace: `/api/ui/trace`

`crates/node/src/backend/trace.rs` keeps in `pom.db` (`event_trace`, the last
50,000 rows) what moved between the plugins, the Chat and a voice assistant on
this machine, so a run that went twice can be followed afterwards. The node
records by itself: `plugin.event` (`POST /api/plugin-host/event`, with
`mcp_sessions`, the ids of the MCP sessions - one per Chat with the plugin
open - it reached), `plugin.message` (`POST /api/plugin-host/message`), and
`tool.call` / `tool.result` for every plugin MCP tool call
(`plugin_tools::call_plugins`: arguments, caller, outcome, milliseconds, one
`call` number for both). Recording goes through a bounded queue and one writer
thread; a full queue drops the entry, the caller never waits.

- `GET /api/ui/trace?after=&limit=&source=&kind=` (`LocalOnly`) answers
  `{entries, latest}`, oldest first: `{id, at_ms, source, kind, session,
  summary, payload}`. `after` is the `latest` of the last read; `limit` takes
  the newest (default 200, at most 2000); `kind` is a prefix (`tool.`).
- `POST /api/ui/trace` (`LocalOnly`) takes one `{source, kind, session?,
  summary?, payload?}` or a list of at most 50. `source` and `kind` are short
  labels (letters, digits, `.`, `_`, `-`, `:`). The Chat writes `source: "chat"`
  (`apps/frontend/src/lib/trace.ts`: `chat.inbox.deliver`, `chat.inbox.turn`,
  `chat.event.received|not_open|answered|shown`, `chat.tool`), the Jarvis
  `source: "plugin:jarvis"` (`jarvis.heard`, `jarvis.command`,
  `jarvis.understood`, `jarvis.routine_step`, `jarvis.chat_send`,
  `jarvis.chat_tool`, `jarvis.deliver`, `jarvis.reply`, `jarvis.error`).

The logs plugin's Trace screen reads it.

### Token budgets, checked before the pipeline

`/v1/chat/completions`, `/v1/completions`, `/v1/messages`, `/api/generate` and
each question of `/v1/systemone` / `/v1/decisions` call `quota::admit`
(an engine route, `/v1/engines/:code/*path`, calls it once with no prompt and
zero tokens)
(`backend/quota.rs`) after the output-limit check and before the generation
starts. The POM owns no budget: plans, windows and consumption live in the logs
plugin of an admin, over the request log the admins already replicate. The
request belongs to the API key's node (`Caller.key_node_id`), else to the
receiving node. The receiving node asks its own logs plugin, if it runs one,
then each live admin through the signed peer call
`POST /api/internal/plugins/logs/peer/quota.check` (1.5 s each, with the
request body cut to the system prompt and the newest turns so a project can be
recognized); the first answer from a plugin with budgets configured decides.
A plugin engine route call (`/v1/engines/<code>/<path>`) is admitted with `gpu_ms: 1` in the `quota.check` payload and its verdict cached apart (`<owner>|gpu`): the logs plugin measures it against the plan's GPU milliseconds budget, fed by the `usage.gpu_ms` the POM records for each call (bounded by its wall time), never its tokens. The cost is known only after the call, so the call that crosses the budget runs and the next ones are refused.

A ComfyUI generation on network components is admitted the same way (`POST /api/plugin-host/image-job/begin`, `plugins-ui.md`), with `images` in the `quota.check` payload (`quota::check_params`): the logs plugin measures it against the plan's image budget, never its tokens. A refusal is HTTP 429 in the route's own error shape (`rate_limit_error` for
Anthropic), with `Retry-After` when the window's end is known, and is recorded
in the audit as a rejected request. With no plugin answering the request goes
on (fail-open, one warning a minute), except for a node already refused, which
stays refused until the time that refusal named. A verdict the plugin marks as
independent of the request (`cache_ms`: no budgets at all, no budget for this
node, or a refusal that does not depend on the project) is reused for that long.

`GET /api/ui/quota`, `POST /api/ui/quota/reset` and `POST /api/ui/quota/request`
(`{note}`), `LocalOnly`, are this machine's own budget: its counters
(`peer.quota.status`), spending one session-reset credit
(`peer.quota.self_reset`, 409 `no_reset_credits` / `no_active_session`) and a
request for more budget the admins see in the plugin's Quota screen
(`peer.quota.request`). The plugin identifies the node by the signed caller,
so a node only reads and resets its own budget. `{available: false}` means no
reachable machine runs the logs plugin: a peer without it answers
`POST /api/internal/plugins/:code/peer/:op` with 404, told apart from a 502 of
a plugin that runs and did not answer. When such a source misses and no answer
had budgets, the reply carries `pending: true` (the screen keeps loading and
asks again in 3 s, the menu keeps Usage) and a `check` verdict of "no budget"
is not cached, since the silent source may hold the budgets. The Usage menu
entry is left out while `available` is false.

### GPU work metering

`NetworkSettings.metering` (principal only, fanned out with the network
settings; a missing block is metering off) turns the metering on and sets the
payout cycle, retention, samples, challenges, penalty, draft weight, verifier
and gateway fee (`metering_core::settings::MeteringSettings`).
The principal edits it at run time on the Network screen
(`apps/frontend/src/components/MeteringPanel.tsx`), which posts the whole
document to `POST /api/ui/network/settings` with only `metering` changed;
every node reads it again within 5 s (`backend/metering.rs`,
`spawn_refresher`), so turning it on or off needs no restart.

- `/v1/session/rewind` and `/v1/session/release` accept an optional
  `metering_bundle` (the gateway's nonce). With it, a metered hop adds
  `receipt` (a compact token with the brand's `-work-receipt/v1` header) and,
  on the head, `metering_tokens` to its answer. Without it the answer is
  unchanged.
- The ledger's node operations are plugin peer calls with code `metering` and
  an op starting with `node.`, answered by the node itself whether or not it
  runs the plugin (`plugin_services::plugin_peer_call`,
  `plugin_host_api::peer_call`), and only to an admin: `node.tokens` (a
  bundle's token sequence, from the gateway), `node.proofs` (a receipt's chunk
  proofs with their Merkle paths, from the hop), `node.roles` (each node's role
  from this node's view), `node.reexecute` / `node.reexecute_status` (the
  verifier; with `mode: "readings"` the request names chunk positions and no
  proof, and the answer is this node's reading of each chunk - only a
  validator or an admin answers it), `node.validators` (the live validators)
  and `node.holds` (whether this machine holds a model whole). `node.sign_statement` and `node.settings` answer only this node's
  own plugin (`local`, which a remote call can never set).
- The gateway delivers bundles to `peer.metering.submit` of its own plugin,
  else of each live admin running it.
- `POST /api/internal/plugins/:code/engine/metering/:deploy` `{metering_bundle}`
  (signed node call): a stage of a split plugin engine answers its turn's
  `receipt` (and, on the first stage, `metering_tokens`). The gateway calls it
  on every stage after a plugin engine's stream.

### `/admin/*`

`GET /admin/nodes` (includes blocked but disconnected nodes, so the panel is
not empty), `POST /admin/nodes/:id/block`, `POST /admin/nodes/:id/unblock`,
`POST /admin/nodes/:id/promote-admin`,
`POST /admin/authority/secondaries/:id/demote`, `DELETE /admin/nodes/:id`,
`POST /admin/regenerate-key`, `GET+POST /admin/api-keys`,
`DELETE /admin/api-keys/{key}`, `GET /admin/transfer-offers` (the same
offers as `GET /api/transfer/offers`). `list_nodes` adds entries for blocked nodes outside the network.

Promotion, demotion and how the roster reaches every member are in 2.1.

`DELETE /admin/api-keys/:key` deactivates the key in `pom.db` without deleting
the row and appends a revocation with the authenticated operator's `node_id`
and the time. A second attempt is idempotent and creates no other event; the
key never authenticates again.

#### KV cache snapshots (`slot_save_path`)

`GET /admin/slots` returns `{slot_persist_enabled, slot_count}` read from the
**local** inference port's `/health` (a quick view of this node), plus
`prefix_auto_cache: {enabled, index_entries, index_bytes}` when the persistent
prefix cache (`slot_persist_prefix_cache`) is on in this gateway.

`POST /api/ui/kv-cache/clear` (PrincipalOnly) empties the KV cache of **one**
machine. The body is `{node_id?}`: absent or the node's own id acts locally,
another id is forwarded to that machine, since only the owner of a disk deletes
from it. Locally it removes every `.bin` and `.json` of the snapshot directory
and every file of its `strata-sessions/` subfolder (the plugin engines' conversation sessions),
resets this gateway's automatic prefix index and calls
`POST /v1/session/cache/clear` on the local inference server. Sessions that are
live in the model context are untouched. The answer is `{cleared, node_id,
disk_files, disk_bytes, ram_entries, ram_bytes}`. `GET /api/ui/node` publishes
the disk side as `kv_cache: {enabled, path, snapshots, bytes}`, measured on each
call, and `/health` of the inference port publishes the RAM side as `cache_ram`
(see `inference.md` 3.1.2).

`POST /admin/slots/:name?action=save|restore|erase` orchestrates a snapshot
across the whole deployment. Body: `{model, session_id?, dest_session_id?}`
(`model` is the label or the `deploy_id`). The gateway resolves the pipeline
with the same planner as generation and calls `POST /v1/session/slot` on each
hop; each peer writes/reads its slice in `slot_save_path` with the name
`"{name}__{node_id}"`. All or nothing: a hop without the
`inference/slot-persist-v1` capability, or a failure on any hop, refuses the
whole operation (hops already written are erased). `save` requires the
`session_id` of a live session (it comes from an answer's `x_pom`); `restore`
creates `dest_session_id` (or a new id) and checks that every hop restored the
same token boundary. See `docs/subsystems/inference.md`.

### `/api/ui/*`

The dashboard's control plane, every mutating route behind `ConnectionAuth`:
`node`, `models`, `models/delete`, `cluster`, `cluster/models`,
`peer/:node_id/runtime`, `paths`, `plan`, `apply`, `launch`, `stop-inference`,
`slice` + `slice/plan`, `jobs` + `jobs/:id`, `unload`, `release` +
`release/candidate`, `leave`, `rejoin`, `requests` and `requests/stats` (each
admin's local persistent audit, respectively `reqlog::list_requests` and
`reqlog::stats_requests`), `network/rtt` (authenticated GET, this node's
directional snapshot), `chat/telemetry` (authenticated POST, receives
`{ node_ids, execution_id? }` and returns transport and observed wire RTT on
the edges of the identified run; without `execution_id`, it also returns every
complete route of the active model with aggregated RTT. When the last run
contains the leg, the wire RTT (`net_rtt_median_ms`) beats the tunnel
directional probe; the gateway's and peers' probes stay as a fallback and cover
a single head with no edge in the graph. The run RTT with remote processing
stays in the trace), `chat/history` (authenticated GET/POST/DELETE for the
durable conversation history), `dev/update` + `dev/restart`,
`guide` (the first run guide, open to every profile: GET answers `{active,
steps, done}`; POST takes `{done: "<step>"}` for a step done or skipped, or
`{dismiss: true}`, and answers the new state. The steps are `names`
and `bootstrap` (the first run wizard), then `download_model`,
`deploy_model`, `chat` and `join` (the hints); the progress is `first_run_guide` in `pom.json`,
removed when the last step is done or the guide is dismissed, after which
both calls answer `active: false`. An unknown step is 400),
`appearance` (the Pieces wallpaper, `LocalOnly`, `webui/appearance.rs`: GET
answers `{wallpaper, unsplash_key, images}`; POST takes `{wallpaper?,
unsplash_key?}` - a wallpaper of `kind` `default`, `unsplash` (only an
`https://images.unsplash.com/` url), `unsplash_random` (`query` of 1 to 64 bytes, `every_minutes` 0 to 1440) or `own` (an image this node holds), an
empty key forgets it - and answers the new state; `POST appearance/images?name=`
takes one image as the raw body, up to 25 MB, recognised by its first bytes
as PNG, JPEG, WebP, GIF or AVIF (never SVG; 415 otherwise), named by its
content hash so the same bytes are one image, at most 48 per node;
`GET appearance/images/:id` serves it with `nosniff`, `DELETE` removes it and
a wallpaper that was it goes back to `default`. Kept under
`<project root>/appearance/`),
`branding` (the panel's branding, Business Pack, `LocalOnly`,
`webui/branding.rs`, edited by the logs plugin's Branding screen: GET answers
`{entitled, name, tagline, images, preview, defaults, limits}` also without
the license; POST `{name, tagline}` - trimmed, no control characters, at most
40 and 60 characters, empty goes back to the product's - and
`POST branding/images/:slot` (slot `mark`, `logo_light` or `logo_dark`, the
image as the raw body, up to 4 MB, PNG, JPEG, WebP, GIF or AVIF by its first
bytes, never SVG) answer 403 `branding_requires_business_pack` unless the logs
plugin is active with its `request_logs` feature; `DELETE branding/images/:slot`
and `DELETE branding` (everything back to the product) work without it. Kept
under `<project root>/branding/`. The public side is
`GET /api/public/branding`, read by every page before sign-in: `{custom:
false}` without the license or with nothing saved, else `{custom, name,
tagline, images}` with one versioned link per image, served by
`GET /api/public/branding/images/:slot` with `nosniff` and a 5 minute cache,
404 without the license),
`network/advertise-addr` (POST `{advertise_addr, advertise_only?}`, answers `advertise_only` and `advertise_only_restart`), `network/node-name` (POST `{node_name}`, at most 64
characters and no control characters; empty goes back to the system hostname;
it writes `node_name` to the config and renames the node live, answering
`{node_name, hostname}`), `network/relay` (GET answers the relay options in
effect, which of them the command line fixed, whether the internet reaches the
node and whether it relays now; POST takes
`{everyone, cluster, transfers}`, writes the `relay` section of the config
file and applies it live), `thermal`. `leave` accepts an optional
`LeaveRequest { node_id }` and **forwards** to the peer when the id is someone
else's (the panel only talks to its own node).

`GET /api/ui/plugin-catalog` (with `q`, `page`, `per_page` and `exclude`, up to 20 comma-separated plugin codes the store leaves out of the page and its total) and
`GET /api/ui/plugin-catalog/:code` are the public store, read by the node for
the browser: open to every profile, they send the license server no credential,
pass on only those three parameters (bounded, else 400), and return its JSON
as it is (404 `plugin_not_listed`, 502 `catalog_unavailable`, 4 MiB at most).
The page never leaves its own origin, so the store's CORS policy does not
matter to a panel served over plain HTTP.

`GET /api/ui/plugins` is open to every profile and returns the local states of
the plugins already restored or seen by the runtime, including
`licensed_plugins`, `activation_candidates`, `plugin_usage` per `plugin_code`,
`license_expires_at` and that plugin's activation counters. That data comes
from the authenticated validation, activation and heartbeat answers; license
tokens do not appear in the status JSON. `state` describes license validity and
`active` only means the host is installed and ready. An install failure
publishes `installation_error` and keeps `active=false`, without losing the
license distinction. The browser queries the public commercial catalog directly
at `/v1/plugins`, without credentials. Activation validates the key once and
creates the runtimes for every granted `plugin_code`, activating them
separately. Buying redirects licensed plugins to the public store with an
encoded `plugin=<plugin_code>`. The commercial catalog does not register,
authorize or provide GitHub repositories for installation.

GitHub releases have an independent local registry per node. The
`Add from GitHub` card accepts a public URL and looks for `manifest.json` at the
root of the default branch; if it does not exist, it tries `ui/manifest.json`
(`pom-plugin-ui/v1`) and uses the per-platform manifests attached to the
releases. It walks every published page without calling the license server.
Reading has a metadata budget and fails without silently truncating if it is
exceeded. These actions are open to every profile (plugins are local to each
node) and use `ConnectionAuth`:

- `POST /api/ui/plugins/checkout` creates on the license server the Stripe
  checkout session for a sold plugin and returns `{url}` (see
  `enterprise-licensing.md`, "Checkout through the node");
- `GET /api/ui/plugins/github-repositories` lists the persisted sources and
  publishes `manifest_path` (`manifest.json` or `ui/manifest.json`),
  `description` per language and `screenshot_urls` already resolved to
  `raw.githubusercontent.com`;
- `POST /api/ui/plugins/github-repositories` receives `{repository_url}` and
  validates the manifest and releases directly on the public GitHub API;
- `POST /api/ui/plugins/github-repositories/:id/refresh` updates the data and
  keeps the last valid read on failure;
- `DELETE /api/ui/plugins/github-repositories/:id` removes the local record,
  without uninstalling the already installed plugin;
- `POST /api/ui/plugins/github-repositories/:id/install` receives
  `{release_id}` to download and install exactly that chosen release.
- With `POM_DEV_MODE=1`, `GET /api/ui/plugins/dev-sources` only lists known
  repositories and valid mounted sources;
  `POST /api/ui/plugins/dev-sources/:repository/rebuild-install` builds and
  installs or rebuilds the local plugin without requiring an existing
  activation. These two routes stay PrincipalOnly. The server validates the paths,
  only uses fixed Cargo commands plus the rebuild steps the plugin's manifest
  declares (`development.rebuild`, scripts inside the source; see
  `plugins-ui.md`) and does not return the build's stdout/stderr.
  A development-only install has no licensed features; rebuilding an existing
  licensed or GitHub install preserves that install's entitlement and never
  activates a license.

The root manifest declares ABI, `plugin_code`, features, optional preferences
and the asset name per platform. For `ui/manifest.json`, the releases attach
`pom-plugin-<os>-<arch>.json` with that metadata. The release manifest and the
binary must publish a SHA-256 digest. Installing is confirmed in the UI, checks
size/hash and neither queries `requires_license` nor grants a license, grant or
lease. The installed state lives in `plugin_public_install:<code>`.
`POST /api/ui/plugins/:code/preferences` receives `{preferences}` and only
persists to `pom.db`, under the plugin's code; it does not call the license
server. `PluginStatus.github_repository`, `public_install`,
`preferences_schema` and `preferences` expose the local state, with no tokens
and no synthetic entitlement.

`POST /api/ui/plugins/:code/rpc/:op` is a plugin's own API for its screens
(`plugin_ui::plugin_rpc`, contract in `plugins-ui.md`). The JSON body (at most
256 KiB) reaches the plugin's generic `query` as operation `rpc.<op>` with
`{params, profile, node_id}`, and the plugin's JSON reply is returned unchanged. `op` is
lowercase letters, digits, `.`, `_` and `-` (up to 64). Same-origin only, like
the proxy; 400 for a bad name or body, 413 above the ceiling, 502 when the
plugin is inactive or the operation fails. Open to every profile; the plugin
authorizes by the forwarded `profile`.

`ANY /api/ui/plugins/:code/proxy` and `/api/ui/plugins/:code/proxy/*path` are
the proxy of the web UIs served by the plugins themselves
(`crates/node/src/plugin_proxy.rs`, contract in `plugins-ui.md`). Open to every
profile on every method. They do not use `ConnectionAuth`: the browser's
scripts, WebSockets and `EventSource` do not carry the UI's `Authorization`, so
the credential is the administrative surface's (loopback in `localhost`,
session cookie in `network`), and the route refuses with 403 every request
whose `Origin` is not the node's own or whose `Sec-Fetch-Site` is not
`same-origin`/`none`, plus any call between nodes. The body has no ceiling
(uploads go through the route). The gateway's HTTP server accepts connection
upgrades because of it.

`GET /api/ui/pom-update/status` is a common read with the result of the POM
release detection: `{core_update, current_version, checked_at, check_error}`,
where `core_update` (or `null`) carries `release_id` (the tag), `version`,
`changelog`, `published_at`, `source` (`github` or `site`), `asset`, `size`,
`installable` and `blocked` (`container`, `invitation_required`). No license is
involved. The PrincipalOnly action `POST /api/ui/pom-update/check` asks the
GitHub releases, then the site, and returns that status, even when no source
answered (then `check_error` says why), without downloading anything.
`POST /api/ui/pom-update/apply` receives `{ "release_id": "<tag>" }`, checks
again, refuses with `409 {error}` a tag that is no longer the update or cannot
be installed here, and otherwise downloads and verifies the asset, starts
`pom-plugin-host --apply-update` and answers `{restarting: true}` before the
node exits. See `enterprise-licensing.md`, "POM updates".

`GET /api/ui/node` includes `pom_dev_mode`, the decision captured at startup: it
is only true when `POM_DEV_MODE` is exactly `1`. A missing variable, `0` and any
other text leave the flag false. The flag only controls the visibility of the
controls in the browser: the plan, deploy, apply, reconfigure and redeploy
handlers keep the fields of the `Configurações POM (DESENV)` ("POM settings
(DEV)") section received in the request, even for clients that do not see those
controls. There is no engine field: llama.cpp runs every model, and an old
record's `inference_mode` is ignored.

`GET /api/ui/infer/heads?model=<id>` is the dedicated read of the inference
heads, allowed for the `visitor` and `admin` profiles: it returns only the live
machines announcing a range starting at L0 for the requested model and already
serving it (a machine still loading its model is left out), plus the
chosen head, in-flight load and the RTT/age of each candidate. The planner
requires full coverage; coverage comes first and, among equivalent ranges, a
score weighs fresh RTT and in-flight load before the `node_id` tie-break. The
measurement is valid for five minutes. `candidates[].load` comes from the
candidate's own `/api/ui/node`; if that read does not arrive, it is `null`, not
zero. Without a candidate the answer is `status: "no_candidate"`; with a head
but no full coverage it is `status: "incomplete_pipeline"`. An expired RTT shows
up for diagnosis but does not enter the choice. `POST /v1/chat/completions`
also accepts the optional POM field `inference_head`, with the `node_id` of one
of those candidates. When present, the planner checks that the node is still
alive and starts the pipeline with it; it does not recompute another head by
RTT/load. The answer's `x_pom.source` and trace show the chain that actually
started at that head. A missing, invalid or vanished choice fails closed,
without silently switching nodes.

The same endpoint accepts `thinking_enabled: boolean` for that inference's
choice. Without it the gateway reads the client's
`chat_template_kwargs.enable_thinking`, then `reasoning_effort: "none"` as off
(`openai::client_thinking`), and only then keeps the default on; `false` reaches the prefill
metadata up to the deployment's head, which combines it with the global
`no_thinking` before applying the template. The hub, ring and direct reply
relays keep the field together with the existing metadata.
`GET /api/ui/chat/capabilities?model=<label>` answers for the model the Chat
chose (a `@<deploy_id>` suffix is ignored) and, without `model`, for the model
the network serves (`displayed_model`), never only for the one this node
loads: a coordinating node loads none, and its Chat read
`coverage: unavailable` for a model served elsewhere. It publishes `thinking: "supported"`,
`"unsupported"` or `"unavailable"` for the UI, based on the global
configuration of the active model's head. Its `asleep` flag is true while a
machine of the active pipeline has its model unloaded for idleness or is
loading it again, so the Chat can say the next answer waits for the reload.

`GET /api/ui/deployments` deduplicates the persisted copies by `deploy_id` and
marks `serving` only when a live peer announces the deployment. The record can
stay visible with `serving: false` for diagnosis and recovery, but does not
publish a model to inference clients. `?local=true` answers only the local
record and does no fan-out; `/v1/models` uses the gateway's live list, not that
persisted catalog. Both read only the records of the network the call is
for: one `pom.db` holds every network's records, each row tagged with its
network (`deployments.network_id`, empty for the own network; rows from
before the column are the own network's), and a membership's router reads
and writes through `PomDb::for_network`. So History under the deploy
screens' network picker lists that network's deployments only, and a peer
asked with `?local=true` answers for the network that asked. A record saved
again for another network (its admin sending it) moves to that network.

`POST /api/ui/deploy/node/options` queries the catalog and configuration of the
machine given in `target_node_id`. It returns the slice and whole-model options
available on that machine, plus GPU/KV defaults and the accepted cache types,
and `layer_cuts` (the valid layer boundaries of the whole file, `null` when the
machine has none). `POST /api/ui/deploy/node` accepts `kind: "whole"` with a
partial `start_layer`/`end_layer`: the machine serves that range of the whole
GGUF through a virtual slice instead of the whole model.
The screen calls the route again when the operator changes the dropdown,
avoiding reusing another peer's plan.

`POST /api/ui/deploy/node` (adding a machine to a deployment),
`POST /api/ui/deploy/node/remove` (releasing one machine) and
`POST /api/ui/undeploy` (taking the whole deployment offline) sit under the
PrincipalOnly `/api/ui/deploy*` and `/api/ui/undeploy` rules: besides
`ConnectionAuth`, the persisted `profile` of this node must be `admin` with
effective authority. The UI hides these controls for the `worker` and `visitor`
profiles, but the server keeps the authority. A single machine can still free
its own memory with `POST /api/ui/unload` or leave the network with
`POST /api/ui/leave`. Adding or removing with a `deploy_id` appends a new
version with the resulting set of machines. A partial removal keeps
`serving: true`; the last one writes an empty version, which stays in the
history but is not a live deployment. The record's `kind` becomes `mixed` when
a whole-model head and a sliced head coexist in the same deployment.

The remote routes `/api/ui/model-provider/search`, `/details`, `/storage` and
`/downloads` expose the `ModelProvider` catalog and jobs without forwarding the
provider's commands or tokens. `/storage` reports the model folders resolved
from the configuration. A download picks the first eligible folder, records the
path in `Job.local_path` and shows up in `GET /api/ui/jobs`, which is the UI's
source of progress, cancellation and retry.

**Downloads on another machine.** `POST /api/ui/model-provider/downloads`
takes an optional `node_id`; `GET .../downloads` (this machine's model
downloads, newest first, `{ node_id, downloads }`) and the `cancel`, `retry`
and `dismiss` actions take `?node_id=`. When the id names another member, the
node forwards the call to it signed by itself
(`model_provider_backend::forward_to_node`, over the tunnel when no address
answers) and returns its answer unchanged; an unknown id is 404
`node_not_found`, an unreachable one 502 `node_unreachable` (`{ error: { code,
message } }`, as the other download errors). The worker
authorizes the signature by its own route policy (`ServingMember`: an admin,
or an attested worker; never a visitor) and downloads with its own Hugging
Face token into its own models folder: only the call crosses, never a file.
From another node the writes take an admin's signature (`node_to_node_scope`,
see `security-model.md`), and a worker that did not delegate its management
refuses them to every node (`local_operator_only`). The start body also takes `extra_files`, other files
of the same repository (split parts, a projector, an MTP draft) started as
their own rows; the answer adds `extra_download_ids`, `skipped` (already
installed or downloading) and `failed` (`{ filename, code }`).
**Destination folder.** The model detail and `GET .../storage` answer
`storage.destinations`, every configured models folder with the free space of
its own disk (`{ path, available_bytes }`; `available_bytes` is the first
folder's). The start body takes an optional `destination`, which must be one of
those paths exactly: any other is 409 `destination_unavailable`, and absent
means the first folder. The free-space check uses the chosen folder's disk;
`retry` keeps the folder of the failed attempt.
**`POST /api/ui/models/rescan`** (`ServingMember`, body optional
`{ node_id }`) walks the models folders again at once, for a file placed by
hand, and answers `{ node_id, rescanning: true }` before the walk ends; with
another machine's id it is forwarded the same way.
**Providers settings** (`provider_settings.rs`, `LocalOnly`). `GET
/api/ui/providers` gives `{providers: [{code, name, keys_url, configured,
last4, needs_reentry, updated_at}], fallback_model, models}` for the
operator (the node's keys) or a signed-in business pack user (their own).
`PUT /api/ui/providers/:code {api_key}` checks the key with the provider's
`GET /models` (a refusal is `400` with the provider's status, nothing
stored), seals and saves it and answers the listing; `DELETE` removes it.
`PUT /api/ui/providers-fallback {model: "<id>" | null}` takes one of the
owner's provider models or clears it. No answer ever carries a key.

**`GET /api/ui/model-provider/status`** requires `ConnectionAuth` and returns
`{ cli: { installed, version, authenticated, username } }`: a missing CLI is a
structured state, while login required and an authenticated session stay
distinguishable for the UI. The model detail queries the license on the
provider before the screen offers the download.

`GET /api/ui/requests` requires `ConnectionAuth` and is `LocalOnly` (every
profile, from its own screen only), since it returns prompts and request
bodies. **Who reads what** (`reqlog::readable_node`): an admin of the chain,
principal or secondary, reads the whole network's audit with any `node_id`
filter; any other node, an inference node included, is pinned to its own
`node_id` whatever it asks. The audit and the process logs of the other nodes
reach only the admins the chain proves (`Network::admin_peers`): announcing
`profile: admin` is not enough, and an inference node never receives them.
The filters are `node_id`, `user` (the API
key's human label), `api_key` (id, label or associated node), `model`, `prompt`
(FTS5 search), `from`, `to`, `kind` (`normal` or `jev`, classified by the
logs plugin), `limit` and `offset`; sorting is by most recent `received_at`.
With the logs plugin running, both routes answer only from it: when its query
does not come back within the plugin host's IPC timeout, the route answers 503
`logs_plugin_unavailable` instead of falling back to the legacy `pom.db`
store, which only holds requests from before the plugin took over. The UI uses `limit` and `offset` for infinite scroll, without
loading the whole history on the first request. The database lives in
`pom.db`, in `POM_DB_DIR` when set or in `config::project_root()` by default, is
created idempotently at startup and keeps indexes on the prompt and on the
identity, node, state and time filters. WAL and a 5-second timeout stay as a
safety net. Inside the process, `PomDb` reuses a connection configured at
startup and serializes mutations with an explicit mutex; that makes short reads
wait for the write in progress, without reopening the file or running DDL per
request. The record is born as `in_progress` before inference and the same row
gets result, telemetry, timings, tokens, peers and error when it ends. A restart
or more than 15 minutes without completion marks the row as `incomplete` with
the visible reason. Writing uses a bounded queue and a separate writer; a disk
or enqueue failure is logged on the server with the operation and the lost
request id, and is not propagated to the inference request.

`GET /api/ui/requests/stats` requires the same `ConnectionAuth` and accepts the
filters `node_id`, `user`, `api_key`, `model`, `prompt`, `from`, `to` and `kind`, but
does not paginate. The server makes a single aggregation over the filtered rows
and returns totals per token, node, day and model, consumption per peer
(`bytes_sent`, `bytes_received`, `network_ms`), average inference, average
TTFT, input/output tokens, terminal states and prefix cache (`input_tokens`,
`cached_tokens`, eligible requests and hits). That split avoids a heavy scan on
the client and keeps the row list small on the initial load. Both routes run on
any admin with effective authority and query the local SQLite. The generation
flow replicates audit events to the other admins over the p2p endpoint; the secondary
query does not fall back to the principal.

The record only keeps the API key's non-secret identity: `id`, `label` and
`node_id`. The secret enters neither SQLite nor the answer. The stored body is
the JSON representation of the accepted fields, without headers. The retention
policy for full prompts still needs a product decision: `needs-decision:
define retention and possible purge by age or volume`.

The `POST /api/ui/deploy/plan` planner returns `is_moe`,
`inference_mode_supported` and `inference_mode_reason` for the three execution
modes: whole model, sliced pipeline and Tensor Parallelism. `is_moe` comes from
the GGUF's real expert metadata, never from the file name. Tensor Parallelism of
a MoE model is not supported: the reason stays visible and the deploy is
refused.

**Ranges of a whole model.** `DeployRequest.whole_ranges` (optional, on
`/api/ui/deploy/plan` and `/api/ui/deploy`) is a list of
`{ node_id, start_layer, end_layer }`, each machine holding the whole file
itself; it becomes the selection when `selection` is absent, and each machine
is applied with its own file and its range (`deployment.md`). A range refused
for the model (a cut the GGUF does not allow) comes back as a `blocked` plan
with `auto: false` and `layer_options`, the real cuts, so the screen can
redo the split. Each step may carry a `note` (for example that the machine
will write its range to disk because it does not announce
`model/range-load-v1`) and `capacity.gpu_layers_fit`, `capacity.cpu_layers`
and `capacity.cpu_ram_bytes` when the range overflows the VRAM, and `capacity.weights_bytes`,
`capacity.kv_bytes` and `capacity.kv_in_vram` (the GPU layers' cost apart; compute buffers are not
estimated); a CPU part
beyond the machine's free RAM blocks the plan by name.
**`POST /api/ui/model-layer-options`** (`ServingMember`, body
`{ path, kv?: { n_ctx, max_sessions } }`) reads the valid cuts of a GGUF on
that machine: `{ total_layers, cuts: [{ end_layer, layers, size_bytes,
remainder_bytes, kv_bytes?, remainder_kv_bytes? }], granularity, rule }`;
`kv` adds each cut's KV cache at that context with this node's cache types.

`DeployPlan.copies` lists every file the deploy would copy between machines
(`kind` `slice`/`mmproj`/`mtp`, `name`, `size_bytes`, `layers`, source and
target node and host). The preview of a plan with copies is `blocked` with a
reason naming each machine and what it lacks, and `POST /api/ui/deploy` answers
409 `{error, code: "machine_lacks_files", copies}` before touching any peer;
`allow_transfers` is accepted and ignored. Every `/api/transfer/*` answer
carries `Deprecation: true`: the routes stay one release for older admins and
are then removed. The deploy job carries `deploy_id`, and
`POST /api/ui/undeploy` stops a deploy of that id still in flight (task
aborted, copies cancelled on the targets), answering `cancelled: true`.

In deployments with vision, `DeployPlan.mmproj_candidates` lists the compatible
local paths on the peer serving layer 0. The UI preselects one of them and can
send `DeployRequest.mmproj_path` to choose another format;
`POST /api/ui/deploy/plan` ignores that field. `DeployRequest.vision` still
enables the projector only on the step that reads the prompt (the head under
llama.cpp, the last stage under a plugin's inference service), and `mmproj_path` is only considered
with `vision: true` - without vision, a path that was sent does not refuse the
deployment. The path is resolved against the head
(`planning::resolve_head_projector`): the same path, or the head's only
candidate with the same file name, because each machine keeps its own copy in
different folders. The plan refuses, naming the file, only when the head does
not have it. The
backend redoes the survey, checks the chosen path against the GGUF headers in
the peer's apply and does not compute the SHA-256 of the `mmproj` payload to
discover or select candidates.

`GET /api/ui/model-sidecar-links` (`ServingMember`) returns `{ links, stale }`:
the principal's list of model -> projector / MTP draft links, read from the
principal by a secondary (which keeps the last copy and sets `stale: true`
when the principal does not answer). `POST /api/ui/model-sidecar-links`
(`PrincipalOnly`) saves one `SidecarLink`; a secondary forwards it to the
principal, which stamps `updated_at`/`updated_by`. A file link needs a name and
a size; vision cannot be `embedded`. `DeployRequest` accepts `vision_choice`
and `mtp_choice` (`{ mode, file: { file_name, size_bytes } }`) and
`DeployPlan.sidecars` answers with the compatible files of the network (each
with every holder and its path), the resolved `vision` (head) and `mtp` (tail)
slots and whether each is already there or will be copied. `DeployRequest.keep_existing`
(default `false`) keeps in service the machines outside the plan that already
serve the same model (`deployment.md`, section 1).
`/api/ui/models` and `/api/ui/cluster/models` carry `sidecars` per machine, and `hf_sources`: `{ path, repo_id, revision, filename }` for each file the machine downloaded through POM (read from `<models folder>/.pom-hf/`), empty from an older node. `POST /api/ui/models/delete` deletes a GGUF, or a file with an image model extension (`.safetensors`, `.sft`, `.ckpt`, `.pt`, `.pth`, `.bin`) that is inside one of the whole-model folders, unreadable ones included; anything else is 400 (`webui::setup::ensure_deletable_model`). `GET /api/ui/models` also carries `image_files`: the image model files (safetensors and the other formats ComfyUI loads) of the whole-model folders, each with `name`, `path`, `size_bytes`, `source`, `format`, `category` (`diffusion`, `text_encoder`, `vae`, `checkpoint`, `lora`, `controlnet`, `clip_vision`, `upscale` or `other`), `family`, `dtype` and `metadata_error` (`models/image_catalog.rs`).

**`GET` and `POST /api/ui/model-provider/config`** require `ConnectionAuth` and
control the optional Hugging Face token. GET only returns
`{ configured, masked, source }`, never the secret. POST receives `{ token }` -
`null` or empty text removes the value - writes `huggingface_token` to `pom.db`
with `0600` permission on Unix and updates the provider in memory, without a
restart. The effective precedence is `HF_TOKEN`, `HUGGING_FACE_HUB_TOKEN`, the
`pom.db` token and, last, the cache (`HF_TOKEN_PATH`, `HF_HOME/token` or
`~/.cache/huggingface/token`). So existing variables keep winning, and the UI's
explicit configuration beats the cache.

TLS between nodes has no switch: it is always on (`p2p-network.md`, section
5). `GET /api/ui/node` returns `addr_candidates`, `endpoint_id` and
`inference_frame_capabilities` so a deployment plan can rebuild the tunnel on
the rank that will run the call.

**The three questions of Network settings** (spec
`2026-12-20-network-settings-remodel-design.md`, protocol 4) are fields of
the `NetworkSettings` document `POST /api/ui/network/settings` saves and `GET
/api/ui/network/info` reads: `listing` (`private` - on the LAN only while a
pairing window is open -, `public`; the earlier `hidden`, listed on the LAN
all the time, is read as `private` from a saved file or an older node), `admission` (`closed`, `ask`, `automatic`) and
`connections` (`direct`, `own_relays`, `any_relay`, with `worker_relays`:
whether workers relay for the members too; `p2p-network.md`, "How the
network's machines connect"). The old `relay-policy`, `lan-discovery` and
`auto-discovery` routes and the `visibility`, `access_policy`,
`relay_policy` and `lan_discovery` fields were deleted with no
compatibility: `pom.json` drops the retired `local_auto_discovery` key on
load (`RETIRED_KEYS`), and an old field in a saved or posted settings
document is ignored, so a network saved by an earlier build reads as the
defaults (`private`, `ask`, `own_relays`) until its principal answers the
three questions again.

**`POST /api/ui/network/lan-window`** - body `{ minutes: 0..=60 }`,
`PrincipalOnly`: the pairing window of a `private` network, which lists it on
the LAN until it closes by itself (`p2p-network.md`, "mDNS"); `0` closes it.
403 `admin_authority_required` off the principal, 409
`lan_window_not_private` on a public network (already listed), 400
`lan_window_invalid` outside the range. It saves `lan_window_until` in the
principal's `NetworkSettings`, sends the document to the members and
reconciles this node's services at once; the answer is `{ lan_window_until,
synced_peers }`. `POST /api/ui/network/settings` keeps the saved window.
**`GET /api/ui/lan-discovery`** (`LocalOnly`) answers `{ networks: [{
network_id, name, own, listing, lan_window_until, listed, admin, advertising,
listed_here, listening }], services, lan_address }`: what this machine does on
the LAN for each network, and whether its endpoint has an address on the LAN
to advertise (`null` before the endpoint published; `false` for an endpoint
held off the LAN, whose records no machine can list). **`GET /api/ui/lan-networks`** (`LocalOnly`) answers `{
networks: [{ key, name, admins: { <pk>: [addrs] }, member }], browsing }`:
the networks listed on this LAN; each read keeps this machine listening for
60 s, so it is polled only while a screen shows the list.

**`POST /api/ui/network/quic`** - body `{ quic_enabled: bool }`, turns the
HTTP/3-over-QUIC preference for new inference hops on or off. Only the
principal can change it; there is no restart and peers adopt the decision
through the authenticated ratchet. `GET /api/ui/node` returns `quic_enabled`
and `quic_authority` so the screen can tell state from authority. The UDP
endpoints use the dedicated ports announced in `inference_quic_port` and
`gateway_quic_port`, without reusing the TCP port or the `inference_url`. A
negotiation failure keeps the TCP path and shows up as a fallback in
telemetry; discovery caps the cost of dead endpoints at an aggregated budget of
300 ms and avoids a new handshake on the same endpoint for 5 s.

**`GET /api/cluster/logs`** - requires `InternalNodeAuth`, that is,
`Authorization: Bearer <connection_key>` plus `x-pom-internal-node: 1`, and
returns `{ logs_enabled }`. It is the authenticated source the nodes query when
the announcement's `cluster_logs_enabled` field triggers the ratchet; it does
not accept the announcement as policy.

**`GET /api/cluster/network-chat`** - uses the same `InternalNodeAuth` and
returns `{ network_chat_enabled }`. The gateway classifies it as
common/internal, so a peer call does not go through the human token ratchet.

`pom.json` accepts `cluster_logs_min_level` (`trace`, `debug`, `info`, `warn`
or `error`) to choose the minimum level recorded; the default is `info` and it
does not change the console. The principal prunes `cluster_logs` periodically,
keeping the last seven days and at most 500,000 lines, whichever comes first.
The batched pruning and the WAL recovery do not reach `audit_requests`,
`audit_request_hops` or `audit_prompt_fts*`.

**`POST /api/ui/network/logs`** - body `{ logs_enabled: bool }`, turns the
capture and sending of the cluster's real-time process log on or off.
`AnyAdmin`: on the principal it writes the policy; on a secondary admin it is
passed on to the principal as a signed admin request (`502
principal_unreachable` while the principal is away) and applied locally once
the principal accepts. The effect needs no restart and is announced as a
trigger for the other nodes' authenticated fetch.

**`POST /api/ui/plugins/:code/lifecycle`** - `LocalOnly`, same origin:
`{lifecycle: "on_demand" | "resident" | null}`, how the plugin loads on this
machine, over its manifest (`null` follows the manifest again). Answers
`{code, on_demand, running, lifecycle_override}`; turning it always on starts
the process. See `plugins-ui.md`.

**`GET /api/ui/discovery?node_id=<id>`** - how a machine is found and finds
others: `{node_id, detached, direct_only, pkarr, relay, directory}`, the
status of `network/discovery_log.rs` plus what the gateway knows (pkarr key,
NAT, peer routes, relay server, hosting, hosts known, last listing reach).
Same scope and forwarding as `logs/read` below. Fields:
`p2p-network.md`, "Seeing discovery at work".

**`GET /api/ui/logs/read?source=<code>&node_id=<id>`** - one log source of one
machine, for the Logs screen: `{ source, name?, running, previous_run, lines }`.
`source=discovery` is this machine's pkarr, relay and directory events,
always `running`, its `lines` records `{source: pkarr|relay|directory, time,
level, text}`.
`source=llama.cpp` is the in-process engine (`engine_log`: the current load
attempt, or the previous process's file after a crash, `previous_run: true`);
any other source is a plugin service with `logs` (read through `rpc.logs`) or
of kind `inference` (read from `rpc.status`'s `log`), 404 `no_log_source`
otherwise. `engine` carries an inference engine's facts while it serves -
`{state, model, n_ctx, in_flight, runtime}`, from the plugin's `engine.status`
or, for llama.cpp, from the node's runtime - and `stopped` marks an on-demand
engine at rest. `ServingMember` on the machine itself; `node_id` naming another
machine is forwarded there signed (`forward_to_node`), only from an admin
node (403 otherwise), and that node takes the route as `AnyAdmin`
(`node_to_node_scope`).

**`GET /api/ui/cluster-console`** - `AnyAdmin`, `ConnectionAuth`: the
cluster console's read, with no plugin. Every admin keeps the last 2000 lines
it received in memory (`ClusterLogs::recent`) and answers the same
`{ entries, dropped }` shape as `cluster-logs`, newest `limit` (default 500)
in arrival order, optionally one `deploy_id`. A restart empties it; the
history is the plugin's.

**`GET /api/ui/cluster-logs`** - `AnyAdmin`: the logs plugin's history (403
`logs_plugin_required` without the plugin active); requires `ConnectionAuth` on
any admin with effective authority, principal or secondary, and returns the lines persisted in the local replica, in
arrival order, with `deploy_id`, origin timestamp, node name and a drop
counter. It accepts `deploy_id` and `limit`; it does not reorder by
`origin_at`. With no local data, the empty answer is legitimate and does not
mean the role is secondary.

**`GET/POST /api/ui/thermal`** - requires `ConnectionAuth`. GET returns the
local policy `{ limit_c, hysteresis_c, cooldown_secs }`; POST validates that the
limit is at least 70 °C, that the cooldown is not over 60 seconds, and that the
margin is finite, positive and forms a valid hysteresis, writes the policy to
`pom.db` and returns the effective value. The runtime applies the change
without a restart. `GET /api/ui/node` includes the same policy in `thermal`,
together with `system.gpus[].temperature_c`, which is `null` when the driver
does not provide the reading.

### Conditional panel reads

`GET /api/ui/jobs` and `GET /api/transfer/offers` answer with `ETag` and
`x-state-version`. When the client sends `If-None-Match` with the current
version, the gateway answers `304 Not Modified` without a body. The offer list
only carries `{ offers }`; free disk space is an internal transfer decision,
not part of the UI's read contract.

`GET /api/ui/cluster` uses the same conditional contract. Each gateway keeps
the already built snapshot for up to `CLUSTER_CACHE_TTL` (2 seconds), protected
by a fingerprint of the known state of peers, runtime, configuration and
deployment. A known change swaps the fingerprint and forces a new collection
before the TTL ends. The
`ETag` only ignores `system.sampled_at`, which is sampling noise; metrics and
topology still invalidate the version. `x-state-version` is monotonic for
changed snapshots.

The `/api/ui/cluster` payload carries `traversal`, the NAT traversal
diagnostic of **this** node: the NAT report state (`unknown`/`public`/`private`),
the published endpoint addresses (`addrs`: direct `ip:port` and relay URLs),
the relays the endpoint is connected to (`reservations`, by URL), and the hole
punch count. It enters the cache fingerprint, otherwise the snapshot would
freeze - neither the NAT report nor a change of relay touches `peers`. See
`docs/subsystems/p2p-network.md`, "NAT traversal".

It also carries `relayed_peers`, `[{node_id, hostname, relay_kind}]`: the peers
this node reaches only through a relay right now (`Network::peer_route` kind
`relayed`), the relay having coordinated a hole punch that did not close and
fallen back to carrying the traffic. `relay_kind` is `public` (n0's default
relays), `dedicated` or `member`. It enters the fingerprint too. The top bar's
"Behind NAT" badge shows only when it is not empty.

In the `/api/ui/cluster` payload, `PeerView.load` is the in-flight request
reading published by the peer itself. For the local peer this combines the
`LoadTracker` (requests coordinated by this gateway) with the active plugin
engine's serving-stream counter (requests forwarded by other gateways). The
node publishes this combined count as `/api/ui/node.load`; remote peers are
read from their own `/api/ui/node`. If the remote read does not arrive or has no valid number, the
field is `null`, not zero. The deployment planner keeps the same distinction in
`DeployMachine.load` and in the load distribution.

Reading each peer's `/api/ui/node` walks `PeerInfo::gateway_candidates()` - one
URL per known address, `addr` first - and feeds the `RouteTable` failure
memory: a transport error or timeout discredits that address, a good answer
clears it. An invalid answer and an HTTP error do **not** discredit, because
whoever answers 401 or 500 is alive there. Each peer carries `unreachable` (it
answered, the read broke) and `rediscovering` (every known address died, the
node already asked the network for the current one) - distinct states, never
both at once. `rediscovering` expires after 90 s: after that the peer goes back
to `unreachable` saying none of the known addresses answered.
`model_inventory[].unreadable_nodes` names the peers the coverage depends on
that could not be read; coverage comes from gossip, not from the read, so
without that list a model would look "complete" with half of it unreadable.
Temporary IPv6 addresses rotate on their own and the cluster has to cope with
that without `--advertise-addr`: see `docs/subsystems/p2p-network.md`,
"Address that stopped answering".

**`POST /api/ui/chat/telemetry`** - an on-demand collection made after a Chat
run. With `execution_id`, the gateway reads that request's persisted trace and
derives each edge from `pipeline_cycle.decode`, which records the observed
logical crossing and the effective transport (`http`, `https` or `quic`).
Without the id, the Dashboard shows the network, not this node's last run: it
enumerates every complete route of the active model and estimates them with the
same sources and the same math as the planner (`fastest::describe_chain`), so
the card shows the same value on any node. Each route answers in
`pipeline_routes` with `{ node_ids, legs_ms, rtt_ms }` and, when measured,
`network_ms` (network paid per token in the chosen return mode), `return_mode`
(`direct` or `ring`), `compute_ms` (one summed decode step, with the queue),
`total_ms` (network in the chosen mode plus compute, one token through the
route) and `tokens_per_sec`. `total_ms` is not the sum of the legs: with direct
reply each leg costs half an RTT, and with the ring the tail's return is not
paid - adding the full round trip of each edge doubled the network cost.
`peer_perf` carries, per peer of the active model, `prefill_tokens_per_sec`,
`decode_tokens_per_sec` and `active_generations`, read from the admission probe
(which runs right there for a peer not probed yet). The leg order is
`Gateway -> head -> ... -> tail -> Gateway`, and routes are sorted by
increasing `total_ms` (or, without it, by aggregated RTT), with `node_ids` as a
stable tie-break. The RTTs are those of the pinned routes (`route_plan`): the
viewer measures its own edges to the head, and each peer publishes its own in
`/health` (`route_rtt_ms`, `gateway_rtt_ms`, with the transport in
`route_kinds`/`gateway_route_kinds` and the peers only reached through a relay
in `relayed_peers`). A leg pinned to the tunnel toward a peer in
`relayed_peers` comes out with `relayed: true` in the measurement and marks the
whole route with `relayed: true`, with the legs in `relayed_legs` (`[from,
to]`; the first can leave from the gateway itself and then only matters for
requests that enter through it). The tail's direct return only counts when the
chosen mode uses it: if it would go through a relay and the planner chose the
ring, the route comes out with `relay_bypassed_by_ring: true` instead of
`relayed`. The Dashboard shows a compact orange line and the detail in a card
when the icon is clicked. Each peer's speed and routes come from the admission
probe; since it only runs when the node serves a request, the Dashboard probes
again the peer whose last probe is older than 15 s (`PANEL_PERF_MAX_AGE`) -
without that, a node nobody uses as a gateway showed the route the peer had
right after starting. The same measurements go into `measurements` for the
edge labels (`tunnel` comes out as `p2p-tunnel`, the tail's return with
target `gateway`); the last run's trace only fills an edge the planned route
has not measured yet. Before, the panel depended on the trace, and a node that
was never the gateway of a run showed no RTT at all. If the tail is already the
gateway, it appears only once and does not create an artificial leg to itself.
A leg without measurement stays `null`, so that route's cost stays unknown. The
answer can also contain `pipeline_cost: { legs_ms, compute_ms }` for the
observed run. Run items prefer `net_rtt_median_ms` and fall back to the run RTT
in old traces; the probe is not renamed as inference telemetry.

**`GET/POST/DELETE /api/ui/chat/history`** - requires `ConnectionAuth` and
keeps Chat sessions in `pom.db`, not on the file system or in a separate
SQLite. POST receives a full session in camelCase (`id`, `title`, `model`,
`modelAtStart`, `messages`, `updatedAt`) and replaces it atomically; messages
keep visible content, sent content, events, errors, telemetry and trace. GET
returns the sessions by most recent update. DELETE without an id clears every
session and `DELETE /api/ui/chat/history/:id` removes one session. The content
is only returned to an authenticated operator and is never included in error
logs.

### Shared network information

`GET /api/ui/network/info` uses `ConnectionAuth` and is available to
administrator, node and infer. It returns the `network` block persisted in
SQLite, with a fallback to `pom.json`, and `can_edit`, which is only true for
an effective administrative authority. Node and infer use that snapshot as
read-only information.

`POST /api/ui/network/settings` is an administrative mutation. The server
normalizes and validates name, listing and location (`geo::apply_location`:
the `city_id` must exist in the offline city database, the country, state and
city names are rewritten from it, and `location` is reduced to
`location_precision` - `exact`, `approximate` or `city` - before anything is
stored), writes the block
to `pom.json` and SQLite, republishes the geo label in the pkarr record and
sends the same configuration to each peer. The call between nodes uses the
signed control envelope; a private network adds the `connection_key` only as a
transport guard. The receiver checks the sender's authority before persisting.

The location editor reads the offline city database embedded in the node
through three `GET` routes, open to every profile (`AnyMember`) and
mirrored under `/api/setup/geo/` in the dormant wizard router:

| Route | Answer |
|---|---|
| `/api/ui/network/geo/countries` | `{countries: [{code, name}], release}`, ordered by name |
| `/api/ui/network/geo/cities?country=BR&q=cur&limit=12` | `{cities}` of that country whose name matches, names that start with the text first, accents folded |
| `/api/ui/network/geo/nearest?latitude=&longitude=&limit=6` | `{cities}` closest to the coordinate, each with `distance_km` to the city's reference point |

A city is `{id, name, state, country_code, country_name, latitude,
longitude}`; `limit` is clamped to 1..50. They answer from memory, store
nothing and contact nobody. See `web-ui.md`, "Network location".

The node's local CA (`network/web_ca.rs`, `webui/https.rs`), `LocalOnly`:

| Route | Answer |
|---|---|
| `GET /api/ui/tls/ca` | `{fingerprint, trust, declined, can_install, filename}`: SHA-256 of the CA, `trusted`/`not_trusted`/`unknown` on the node's machine, whether the person refused the system dialog for this CA, and whether this request comes from loopback on a system the node can install on |
| `GET /api/ui/tls/ca.crt` | the CA certificate (PEM, `application/x-x509-ca-cert`, `attachment`), never a key |
| `POST /api/ui/tls/ca/install` | asks the node machine's system to trust the CA and answers `{outcome, detail}` (`installed`, `already_trusted`, `declined`, `unavailable`); 403 `not_loopback` from anywhere else, since the dialog opens on the node's screen |

**Machine backup** (`webui/backup.rs`, `LocalOnly`):
`POST /api/ui/machine/backup {passphrase, password}` answers
`<slug>-machine-backup.json` (passphrase at least 12 characters,
`400 passphrase_too_short`; the panel password again, `403 password_wrong`,
`409 password_not_set`). `POST /api/ui/machine/restore {backup, passphrase}`
(JSON, not multipart: the file is JSON) is refused from anything but
loopback (`403 not_loopback`) and once the machine was named on the first
run wizard (`409 restore_closed`; `pom.json` always exists by then, so that
is the guard instead of its absence); a wrong passphrase or damaged file is
`400 backup_unreadable`. It answers `{restored, restart, network_id}` and
the node restarts as the restored machine. `NodeInfo.backup` is
`{last_at, stale}`.

`GET /api/ui/network/card` (`webui/card.rs`) answers the own network's
signed card as `{filename, card, connection_key, listing}`, with the
`connection_key` only to the principal of a network that is not public. The
principal re-signs the card on each settings save that changes what it carries
(name, organization, listing, admission, connections, relay hints) and again
before the export (`refresh_card`). A node that imports the card lists the
network under that name.

### What a member sees of the network's deployments

Need to know (`docs/superpowers/specs/2026-12-01-need-to-know-workers-design.md`,
12.2; `crate::network_view`). A member that is not an admin holds no map of
the network: `/api/ui/cluster` on it lists only its own node, and so do the
other cluster reads. Its deployments come from an admin:

- `POST /api/internal/network-deployments` (signed member call, answered only
  by an admin): `{full, deployments: [{model, deployment_name, deploy_id,
  total_layers, ready, own_parts, parts}]}`. `full` and the list follow
  `NetworkSettings.privacy` and `deployments_visible_to`: with privacy on, or
  for a role the admin did not open, only the deployments the caller serves a
  part of (none for a visitor); else every one. A member the list is open to,
  worker or visitor, also gets `parts`, the reduced topology its dashboard
  draws (`network_view::shows_topology`): each part's `node_name`,
  `start_layer`, `end_layer`, `ready` and `own`, in layer order. No node id,
  address, hardware or route crosses. The admin decides at each
  answer, so a settings change applies to the next read.
- `GET /api/ui/network-deployments?network=<id>` (`LocalOnly`): this machine's
  operator asks for the own network (no `network`) or a remote membership; an
  admin answers its own network locally, any other node asks that network's
  admin entry nodes. `503 no_admin` when none answers, `404 network_unknown`
  for a network this machine is not in.

### Charging visitors

The member gateway (`POST /v1/gateway/delegate` - since phase B of the
admin-hub routing a signed call from a visitor **or an attested worker**, an
admin caller refused `409 plan_locally`), the visitor's balance and
credit requests, the Payments screen routes and the internal payment routes
are listed in `docs/subsystems/payments.md`, "Routes". `x_pom.payment` is
added to the answers of a charged visitor request, and `x_pom.stamp` to a
visitor's answers on a network that lets visitors check them
(`POST /v1/gateway/attestation`, payments.md "Answer stamps"); a visitor
reports a failed check to the principal with `POST /v1/gateway/answer-report`
(payments.md "Reporting a failed check").

## 3. Authentication (`auth.rs`)

There is an operator credential, an inference credential and a private
extractor for synchronization between nodes:

- **`ConnectionAuth`** - reads `authorization` (optional `Bearer` prefix) or a
  valid `x-pom-control-signature` envelope and compares with `connection_key`
  when the network is private. It is the operator credential: it covers
  `/admin/*`, `/api/ui/*` (mutating), `/api/transfer/*` and `/api/ui/deploy/*`.
  No header = 401 `missing Authorization header`; wrong key = 403.
- **`ApiKeyAuth(pub Caller)`** - accepts `authorization` **or** `x-api-key`
  (the client picks according to the env var it has: `OPENAI_API_KEY` sends
  `Bearer`, `ANTHROPIC_API_KEY` sends `x-api-key`). Only an active API key
  minted at `/admin/api-keys` authenticates inference, with `id`, `label` and
  `node_id`. The `Caller` built here is the only place that sees the credential
  and feeds the audit with that identity; the secret is never stored or
  returned by the audit route.
- **`InternalNodeAuth`** - requires the signed envelope and the marker on
  public control calls; on private networks it also accepts the shared key,
  and then the transport must prove the caller is a member today
  (`auth::caller_is_member`): the TLS or QUIC client certificate, or the
  PeerId of the libp2p tunnel, names a key that is an admin of the roster or
  a member (`Network::is_member_key`: the admission list on an admin, an
  admin's answer on a member). Plain
  HTTP from loopback is the
  one exception. The signed sender must be known and control mutations must
  be covered by a current authority. It is never accepted on the client
  inference routes.

`POST /admin/regenerate-key` replaces the `connection_key` (SHA256 of a UUID);
minting keys **accumulates** instead of replacing - one token per node/harness,
and the log attributes each generation to whoever paid for it.

**Routes without `ConnectionAuth`**: `/peers`, `/health`, `/handshake` (it proves
the key with an HMAC, never sends it), and the read GETs of `/api/ui` (`node`, `models`, `cluster`,
`cluster/models`, `peer/:node_id/runtime`, `paths` GET, `jobs`, `jobs/:id`).
Those `/api/ui` reads are still behind the administrative surface boundary
(loopback in `localhost` mode, session in `network` mode) and the profile
table. `GET /api/ui/requests`, `/api/ui/requests/stats` and
`/api/ui/cluster-logs` are exceptions because they can contain sensitive
content and require `ConnectionAuth`. The OpenAI/Anthropic `/v1` routes
**require** `ApiKeyAuth`. A key unknown locally queries the principal over the
authenticated internal channel; each attempt has a 2 s timeout and there are at
most three attempts with backoff. There is no negative cache: timeout, error or
an invalid answer refuse the request. A valid remote key is stored in `pom.db`
and stays available for the next requests until revoked.

`POST /api/ui/chat/telemetry` stays outside the read exception: it requires
`ConnectionAuth` because it forwards internal RTT reports between peers.

The internal inference port (`inference_port`, normally 8181) has another
router. `/v1/prefill`, `/v1/step`, `/v1/step-stream`, `/v1/link`,
`/v1/session/release`, `/v1/session/rollback`, `/v1/session/slot` and
`/v1/tp/reduce` require the private credential on private networks, with the
same member check of the transport as `InternalNodeAuth` (also on each frame
of `/v1/link`), or TLS plus the marker and that member check on public
networks; client API keys are refused. `/health` stays
public for readiness probes.

The `x-pom-inference-session` identifier is still only opaque session context.
It is not a credential, holds no API key and does not replace the internal
channel's `connection_key`.

`/v1/link` is the persistent connection between pipeline stages: **one** POST
whose outgoing body is a stream of `frame/v1-batch` frames and whose returning
body is another stream, correlated by `batch_id`. The credential is checked at
opening by the same middleware as the other `/v1` routes **and rechecked on
every frame**, so a revocation made by another process takes effect at once
and not only when the channel drops. The body limit is turned off on this route
because the body is the whole generation, not a frame - each frame inside the
stream is still bounded by the channel's framing. See `inference.md` §2.1.

On the gateway, the same path is a second termination of the protocol, used
only for the `remote-stream` return. It runs no inference: it only dispatches
`REMOTE_STREAM_RESULT_PATH` to `ReplyInbox`. That keeps the return open and
avoids one HTTPS POST per token on the normal path.

Between peers, an inference batch goes down this transport ladder, and only
goes down a step after the previous one failed on **transport**: persistent
channel (`/v1/link`, when the hop announces it), p2p tunnel (QUIC under the peer key), pinned
direct client. An HTTP refusal from the peer is final at any step and is not
retried another way.

### `relay-result` and `remote-stream-result` use a Ticket

These routes do not use `ConnectionAuth`, because the hop that answers is an
**inference peer**. The sender carries the **ticket** in the body: a UUID v4
drawn per frame, known only to the chain itself, removed from `ReplyInbox` on
`Drop` on any exit path. There is no HTTP API key on these routes. A late
answer gets `410` and can never fall into the next token. The remote callback
keeps the same rule, but delivers several batches to the bounded
`StreamTicket` instead of resolving a oneshot channel.

## 4. `x_pom.source` - the proof of distributed execution

The same string the request log stores as `source`:
`"pipeline:<id1>→<id2>"` (with `" (partial)"` when a peer failed midway but
some text was left), `"local"` or `"peer:<node_id>"`. It shows up as the
`source` field in `/api/generate`, as the `x_pom` extension in non-streaming
`/v1` and in the last SSE chunk, and as `source` in `reqlog`. `"none"` marks an
error/abandonment. It is the only way for a harness to know inference was
joint: a `source` starting with `pipeline:` and with **two** hops is the proof.

`x_pom.timings` is its own extension, both in the last SSE chunk and in
non-streaming answers. The OpenAI-compatible format stays intact: clients that
ignore `x_pom` keep reading `usage`, `choices` and the other standard fields.
`x_pom.trace` carries the same `RequestTrace`, including the local spans,
`trace_id`, cold/warm state and the optional fields `outside_node_total_ms`,
`outside_node_accounted_ms` and `outside_node_unaccounted_ms` when there is an
explicitly measured residual, connection counters, first token milestones,
streaming metrics, the four per-request MTP acceptance fields and the
distributed integrity `telemetry` summary, with expected and observed peers and
spans, duplicates, late receipts, absences and `remote-stream` aggregates.
Each hop's `prefill` and `decode` in `x_pom.trace` also split that phase's wall
time for the machine (`RequestTrace::derive_stage_balance`, run by
`refresh_telemetry` on the llama.cpp and plugin paths alike): `compute_ms` (its
own work, `processing_ms`), `transfer_ms` (`network_ms`), `wait_input_ms`
(waiting on the earlier machines, at most their own work and wire before it),
`wait_output_ms` (the rest of the waiting: on the later machines), `wall_ms` and
`utilization` (compute over wall). `x_pom.trace.stage_balance` names each phase's
bottleneck, the machine with the highest utilization (`node_id`, layers,
`utilization`, `compute_ms`). The split of the waiting is an estimate: the engines
report their own work and the wire, not the moments they sat idle. All the fields
are optional and absent where the phase did not run.

`x_pom.timings` separates legacy TTFT, `server_ttft_ms`, `engine_ttft_ms` and
`client_ttft_ms`. A missing field means the boundary was not measured, not
zero. The audit at `GET /api/ui/requests` keeps that same object in
`telemetry`, next to the generation `timings`.

## 5. Route tests - there is a single scaffold (`gateway::testkit`)

`gateway::testkit` (`#[cfg(test)] mod testkit` in `gateway/tests.rs`) builds a whole
`GatewayState` with the peer table seeded by hand: `peer(node_id, hostname,
gateway_port)` builds a loopback `PeerInfo`, `state_with(node_id, peers)`
builds the state (with a real `Network` on an ephemeral UDP port, but
**nothing speaks UDP** - a test never announces on the LAN nor falls into the
real cluster), and `state_with_secondary_admin(node_id, peers)` builds a real
secondary administrator: another node is the principal and the local node gets
a signed `Secondary` grant. `body_of(response)` extracts the answer's JSON. It
is the only way to test a control route without broadcasting; `transfer`,
`deploy` and `webui` use it. To run a real node without announcing, the
production equivalent is `--no-discovery`.

## 6. Defects noted

None open in this file. (The `/admin/transfer-offers` stub now returns the real
offers, and the `/api/ui` read GETs are behind the administrative surface
boundary.)

## Admin delegation

A worker that delegated its management (`Config.admin_delegated`,
`security-model.md`) lets the admins download models and manage its plugins
from their own dashboard.

- **`POST /api/ui/network/admin-delegation`** - `LocalOnly`. Body
  `{ admin_delegated: bool }`; answers `{ admin_delegated }`. Saved to the
  config, applied to the gate at once and announced as `admin/delegated-v1`
  with the next gossip. Only a worker delegates: `true` on another profile is
  409 `not_a_worker`. `GET /api/ui/node` carries `admin_delegated`.
- **Joining.** `POST /api/ui/network-chat/lobby/admission` takes
  `admin_delegated` (ignored for a visitor); the lobby request
  (`LobbyRequest::Admission`) and the principal's `AdmissionRecord` carry it,
  so the admission lists show it before an admin decides. Joining writes this
  machine's own choice to its config, never what the grant says. Older nodes
  send none: not delegated.
- **Consuming as a worker.** A worker membership only serves; the network
  decides for all its workers whether they also use the models
  (`NetworkSettings.workers_consume`,
  `docs/superpowers/specs/2026-12-01-need-to-know-workers-design.md`, 12.3).
  The grant carries the network settings, so the candidate's `admission` view
  says `may_consume` (a visitor, or a worker of a network that lets workers).
  A worker's request while the setting is off is refused by the entry node with
  `403 inference_needs_visitor` (`payments.md`, "The member gateway").
- **Plugin calls to another machine.** Any `/api/ui/plugins*` or
  `/api/ui/plugin-catalog*` call with `?node_id=<another member>` is forwarded
  by this node to that machine, signed by itself, after this node's own gate
  let its operator through (`remote_management::forward_layer`), and the answer
  comes back unchanged (404 `node_not_found`, 502 `node_unreachable`,
  `{ error: { code, message } }`). A plugin's own interface (`/proxy`,
  `/assets/`, `/api/ui/plugins/events`, `/api/ui/plugins/ui`) is never
  forwarded, and a call another node signed is never forwarded again. The
  worker decides: delegated, an admin's signature passes (`AnyAdmin`);
  otherwise `local_operator_only`.

