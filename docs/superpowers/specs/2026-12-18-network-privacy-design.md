# Spec: network privacy - members report to their admins, admins publish, the DHT is the only third party

Status: shipped, 2026-12-18 (all four phases; see section 11 for where the
code differs from this text). Builds on the need-to-know workers spec
(`2026-12-01-need-to-know-workers-design.md`) and the directory without
gossip (`2026-12-13-directory-without-gossip-design.md`).

## 0. Summary

A review of the network model on `feat/need-to-know-workers` checked it
against three rules the operator set:

1. **A machine reports to its own admins only.** What a member says about
   itself (addresses, hardware, models, deployments) goes to the admins of
   the network it is a member of, and to no one else.
2. **Only admins publish, and only admins are entry points.** Public
   material about a network (its listing, its principal's whereabouts) comes
   from the principal, later from secondary admins too; public services
   (directory host, public relay) run only on them.
3. **No third-party dependency except the Mainline DHT.** No relay, resolver
   or directory run by someone else is needed for machines to find or reach
   each other.

Inside a network the model mostly holds: a member announces to its admins
only, a non-admin lists nobody, the admins push need-to-know over the
membership feed, and inference enters only through admin entry nodes. The
review found five ways it breaks the rules, one of them made worse by phase 4
of the directory work. This spec fixes all five in four phases.

**Every machine is the principal of its own network** (`webui::bootstrap_local_network`).
So "is an admin" is true everywhere and cannot be the test. Each rule below is
decided **per network context** (the own network, or a remote membership),
and a public role is decided by **the own network's visibility**: `Local`
(the default: discovery off, detached), `Private` or `Public`.

## 1. Findings (verified in the code, 2026-12-18)

### 1.1 Announces reach machines outside the network (rule 1)

The discovery loop (`network/discovery.rs`, `Discovery::run`) keeps one
`PolicyState::dialed` map for the whole endpoint, shared by every network
context. `admin_announce_targets` and `direct_announce_targets` both start
from `dialed.clone()` and only then add the context's own peers. `dialed` is
fed by:

- **pkarr dials** (`spawn_pkarr_bootstrap`): the principal and latest
  secondary of the own network, of **every remote membership**, and
  `--pkarr-peers`;
- **mDNS discoveries**: since phase 4 of the directory work, every endpoint
  mDNS finds on the LAN, with no filter.

Consequences:

- A member, a worker included, sends its full signed announce to every iroh
  endpoint on the LAN: another POM network's machines, or any program using
  iroh's mDNS. QUIC's encryption does not help: the stranger is the
  recipient.
- A machine whose own network is not `Local` and that is a member of network
  B sends **its own network's** announce to B's admins.

An announce carries the hostname, memory and disk, the model, deployment name
and layer range, the cluster id, every address (private ones included), the
version and the capabilities (`P2PMessage::Announce`, `network.rs`).

The receiving side makes it worse: `handle_announce` ignores the connection
it arrived on (`_connection` in `Discovery::router`), trusts only the
signature, and has no freshness check on this path (the UDP path has
`ANNOUNCE_FRESHNESS_SECS`). Anyone who received an announce can deliver it
again to any endpoint, and a non-admin context processes announces from
anyone.

### 1.2 Plain text on UDP (rule 1)

The UDP socket carries `Announce`, `PeerRequest`, `PeerList`, `Heartbeat`,
`LocalDiscover` and the first-run `LocalAutoDiscovery` as JSON
(`Network::send_to`, `send_to_candidates`, `broadcast_local`). Announces are
signed, so they cannot be forged; none of it is encrypted, and `PeerList` and
`Heartbeat` are not signed either.

- `Network::announce` sends to every address a peer announced
  (`dialable_addrs`); `is_valid_destination` does not limit that to the LAN.
  Between members on different sites, the announce crosses the internet as
  readable JSON, beside the encrypted copy on iroh.
- `PeerList` answers carry the need-to-know peers' details the same way.
- An admin broadcasts its full announce in plain text to the whole LAN
  segment.

The direct announce (`pom/announce-direct/1`) and the membership feed carry
everything these messages carry, encrypted. UDP is a second, readable copy.

### 1.3 Every visible machine publishes a pkarr record (rule 2)

`PkarrPublishHandle::spawn_republisher` (`backend/gateway/state.rs`, started
in `main.rs`) runs for every role. It skips a machine whose own network is
detached (`Local`, or discovery off) or that is direct-only. The record holds
the public direct addresses, relay URLs, gateway port, the public relay flag
and the operator's geo label (city level). The DHT is world-readable, and
keys are not secret: they travel in announces, Chat, vouches and listings.

No code path resolves a worker's or visitor's key to dial it. The resolvers
are: the cold dial of principals and `--pkarr-peers` (`pkarr_bootstrap_keys`),
the lobby client (principals and directory relays), directory hosts (other
hosts' keys), and the locate route (public network publishers; it also
accepts live peers' keys). Members dial their admins, never the other way
round.

### 1.4 Public roles open to every machine (rule 2)

- `directory_host = on` hosts the public directory whatever the machine's
  role (`directory_hosts::hosting`); only `auto` limits it to the principal
  of a reachable public network.
- `serve_relay = everyone` (public relay) is open to every machine and sets
  `is_relay` in its pkarr record.
- A machine the internet reaches relays for its own cluster by default,
  whatever its role (`RelayGate`). A worker that relays sees which members
  talk to which, when and how much, and both ends' IP addresses.
- iroh's mDNS is built at startup and **advertises even while the own
  network is detached**: a `Local` machine puts its endpoint id, which is its
  node key, on the LAN.

### 1.5 Third parties by default (rule 3)

| Dependency | Where | Default |
|---|---|---|
| n0's public relays (`iroh::RelayMode::Default`) | relay map, NAT probing | on: `RelayPolicy::All` is the default |
| Pubky's pkarr HTTP relays (`pkarr.pubky.app`, `pkarr.pubky.org`) | `Client::builder().build()` in `pkarr_node.rs`; `pkarr = "8.1"` keeps default features (`full-client` = `dht` + `relays`) | on, and nothing turns it off |
| One hard-coded directory relay (`DEFAULT_DIRECTORY_RELAYS`, `network_lobby.rs`) | listing public networks; principals publish to it | on |
| The lobby client's relays | it dials "over n0's relays when no direct path answers" | on |

Pubky's relays see every record published and every key resolved, with the
machine's IP. Nothing in the settings or the docs mentions them.

## 2. Goals

- A member's announce, peer list and addresses reach only the admins of the
  network the member belongs to, over encrypted transport.
- A machine publishes a pkarr record only for a network that needs to be
  found, and a member's record never exists because of a membership.
- Public services (directory host, public relay) and relaying for a network
  run only on admins of that network.
- A default installation contacts no third party for discovery or transport
  except the Mainline DHT (its bootstrap routers included).
- A machine that cannot reach the DHT (no IPv4, or UDP blocked) still
  publishes and resolves records, through pkarr relays run by the admins of
  public networks, never through a built-in third-party relay.

### Non-goals

- Hiding a worker's IP from its pipeline neighbours: hole punching exposes it
  by design (need-to-know spec, 5.4).
- Per-membership identities (a key per network). One key per machine stays
  the invariant; section 7 records what that leaves.
- Downloads, updates, licenses, model providers and MCP servers: these are
  operator actions, not discovery or transport.

## 3. Phase 1 - announces stay inside the network

The regression first; no setting, no new protocol.

### 3.1 Announce targets are per network

- `PolicyState::dialed` becomes a map from network context (the cluster id,
  or the own network) to its dialed endpoints. `spawn_pkarr_bootstrap` sends
  the context with each `EndpointAddr`: the dial channel carries
  `(network id, EndpointAddr)`.
- **Targets are derived from the context alone**:
  - a non-admin: that network's chain admins (principal and latest
    secondary, by key, from the trust document) plus the alive peers of that
    context that are admins;
  - an admin: that network's chain admins plus that context's alive peers.
  - The dialed addresses are **address hints** for those keys only, never
    targets by themselves.
- Targeting chain admins by key, even with no address, lets iroh resolve them
  through mDNS or pkarr at dial time. This replaces what the mDNS arm was
  added for in phase 4 (an all-LAN cluster with no internet finds its admins),
  and is already what `membership_announce_targets` does for remote
  memberships. The three target functions merge into one.

### 3.2 mDNS only resolves

The mDNS arm stops inserting into `dialed`. mDNS stays as an address lookup
on the endpoint (`endpoint.address_lookup().add(mdns)`), so a key named by a
trust document resolves on the LAN.

### 3.3 The receiver checks who is talking

- `handle_announce` receives the connection's `remote_id()` and drops an
  announce whose author is not the caller. A relayed copy of someone else's
  announce is refused.
- The direct path applies `ANNOUNCE_FRESHNESS_SECS`, as the UDP path does.
- **A non-admin context accepts announces only from that network's chain
  admins.** An admin context accepts its members, its chain admins and
  admission candidates (an announce claiming its cluster from an unknown key,
  which is how a candidate asks to join), as today.
- An announce claiming a cluster this machine has no context for is dropped
  before any admission work.

### 3.4 Tests

- A worker's announce targets contain only its network's admins, with an mDNS
  endpoint and a remote membership's principal present in the dial state.
- An own-network announce is never sent to a remote membership's admins, and
  the reverse.
- An announce delivered by an endpoint that is not its author is dropped.
- A non-admin context drops an announce from a non-admin.
- An all-LAN pair with pkarr off still finds the principal by key through
  mDNS.

## 4. Phase 2 - pkarr: the DHT first, our own relays as fallback, and only for a network that needs it

### 4.1 DHT first, relays only when the DHT cannot be reached

`PkarrNode` holds two pkarr clients instead of one: a **DHT client**
(`.no_relays()`), used by default, and a **relay client** (`.no_dht()`)
whose relay list this machine builds itself (4.2). The `relays` feature stays
compiled in; `reqwest` is already a dependency of the node. No client is
built with pkarr's built-in `DEFAULT_RELAYS`.

**The trigger is "the DHT does not answer", not "no IPv4".** An interface
check is wrong both ways: a machine with IPv4 behind a firewall that drops
outbound UDP has an address and no DHT, and an IPv4 address without a route
looks fine. The mainline crate is IPv4 only, so an IPv6-only machine falls in
the same case. The signals:

- the startup bootstrap of the DHT finds no node (`AsyncDht::bootstrapped()`
  is false; the directory rendezvous already runs a mainline client);
- or the DHT client fails publishes and lookups several times in a row (the
  republisher's `PublishBackoff` already counts them).

On either signal the machine switches its publishes and lookups to the relay
client, logs it once, and shows "pkarr through relays" on My Machine with the
relays in use, so the operator sees that this machine talks to relays. It
probes the DHT again every 10 minutes and returns to the DHT client as soon
as the bootstrap finds nodes. A machine that reaches the DHT never contacts a
relay.

### 4.2 Where a relay comes from

A pkarr relay answers `PUT /<key>` (a signed packet) and `GET /<key>`; the
stock client appends the key to a base URL (`relay_client.rs`,
`build_url`), so a base URL with a path works. The relay client's list is
built in this order:

1. **The own networks' admins.** A principal that hosts the directory (6.4)
   puts its relay URL in the trust document's `relay_hints` and in the
   membership feed; a member uses the relays of the admins of every network
   it belongs to first. This covers the main case: a member finding its
   principal again after the principal's addresses changed.
2. **Hosts seen before.** The machine keeps the last directory host list it
   received (`GET /api/public/directory/hosts`, with each host's relay URL)
   in its database and uses those next.
3. **A host reached another way**: through mDNS, a pinned or `--bootstrap`
   address, an invite link (4.3) or a URL the operator typed; its host list
   gives the rest.
4. **Operator-listed relays** (`Config.pkarr_relays`, `--pkarr-relays`): any
   pkarr relay the operator chooses, Pubky's included. Empty by default.

**Order of delivery.** The relay side (the routes a directory host serves)
ships in phase 4 (6.4). Between the two phases the relay client has only
items 3 and 4: a machine without the DHT works only with a relay its
operator lists.

**The cold start has no answer without a seed.** A new machine with no DHT,
no address of any host, no LAN peer and no invite link has no one to ask.
Pubky's client solves that with two built-in URLs; this spec does not ship
any, so such a machine joins only through an invite link, mDNS, or a relay
its operator types in.

**TLS.** A host's gateway certificate derives from its node key, which a
stock HTTPS client refuses. The relay client is built on a `reqwest` client
that verifies the certificate against the host's key from the host list
(`SHA256(pubkey) == node_id`, as between peers): stronger than a web PKI
check, and the only kind of relay URL that carries a key. An operator-listed
relay (item 4) is checked by the web PKI.

### 4.3 Invite links carry a relay

The join link a principal shares (the network's key, as today) gains the
principal's relay URLs when it hosts, so a machine without the DHT can
resolve the principal from the link alone. Optional field: a link without it
works as before.

### 4.4 Who publishes

A machine publishes its record only while its **own network** is `Private`
or `Public`, as today, and adds two rules:

- **A membership never causes a record.** A machine whose own network is
  `Local` publishes nothing, whatever it is elsewhere (true today by accident
  of the detach check; it becomes the stated rule and gets a test).
- **The geo label is published only for a `Public` own network.** Only public
  listings use it; a `Private` network's principal has no reason to say where
  it is.

A secondary admin publishes for the network it is an admin of only through
that network's own needs: it is reached by key from the trust document
(`latest_secondary`), so it keeps a record while it holds that grant, without
the geo label unless that network is `Public`.

### 4.5 The locate route

`locatable_keys` stops accepting live peers' keys: only publishers this node
lists and its own principal. A member's key is never something this node
resolves for a browser.

### 4.6 Tests

- The DHT client has no relays, and no client is ever built with pkarr's
  `DEFAULT_RELAYS`.
- A machine whose DHT bootstrap finds no node switches to the relay client;
  a probe that finds nodes switches it back; a machine whose DHT answers
  never sends a request to a relay (a capturing relay in the test).
- The relay list puts the own networks' admins first, then saved hosts,
  then operator-listed relays.
- The relay client refuses a host whose certificate does not match the key
  in the host list.
- A join link with a relay URL resolves the principal with the DHT off.
- A `Local` own network with a remote worker membership publishes nothing.
- A `Private` own network publishes without the geo label; a `Public` one
  with it.

## 5. Phase 3 - UDP carries no announce

Protocol 3 is not released yet (the last release is v1.0.5, protocol 2), so
this phase ships inside the same break and needs no new protocol number.

- `Announce`, `PeerRequest` and `PeerList` leave UDP. Announces go only over
  `pom/announce-direct/1`; the peers a member needs come only from the
  membership feed. `Network::announce` stops calling `send_to_candidates`
  and `broadcast_local`; the periodic `PeerRequest` sweep is removed.
- `Heartbeat` and `LocalDiscover` keep receive arms in `network.rs`; the
  implementation checks whether anything still sends them and removes both
  if not. Neither is signed.
- `--bootstrap` / `bootstrap_nodes` (`ip:port` of the discovery port) become
  dial hints for the endpoint (`port + 10000`), the way
  `endpoint_dialable_addrs` already maps UDP candidates.
- UDP keeps `LocalAutoDiscovery` only: the first-run handshake, which carries
  the trust document and connection key encrypted after a proof
  (`local_discovery.rs`). Its probe carries the machine card in plain text by
  design; it is sent only from the first-run wizard.
- Direct-only machines (`--no-iroh`) keep an endpoint without relays, so the
  direct announce reaches them on their announced addresses.

### 5.1 Tests

- No `Announce` or `PeerList` leaves the UDP socket in any role
  (`Network::testkit` with a capturing broadcast target).
- Two members on loopback stay alive on direct announces alone.
- A `--bootstrap` address reaches the endpoint.

## 6. Phase 4 - public roles on admins, no third party by default

### 6.1 Relays

- **`RelayPolicy::Members` becomes the default** for networks created from
  now on (`webui::bootstrap_local_network` and the setup paths). A saved
  `relay_policy` is kept as saved; the release notes tell operators how to
  switch an existing network.
- **Relaying for a network is an admin's job.** `RelayGate` offers the
  member relay only on a machine that is an admin of that network. A setting
  `NetworkSettings.worker_relays` (off by default, principal only) lets
  workers relay for networks with no reachable admin.
- **A network with no relay of its own says so.** With `members` and no
  reachable admin, dedicated relay or opted-in worker, machines behind NAT
  cannot meet. The Network settings screen shows that state from the NAT
  report and points to the three ways out: a port forward on an admin, a
  dedicated relay (`relay_peers`), or `worker_relays`.
- Visitors' anonymous relays (`relay.anonymous`) stay as they are: they are
  blind by design and off by default.

### 6.2 Public services

- `directory_host = on` and `serve_relay = everyone` are accepted only on a
  machine that is an admin of a `Public` network (the own network `Public`,
  or a secondary admin of a public remote network). Otherwise the route
  answers `403 public_role_needs_public_admin` and the startup flag is
  ignored with a warning.
- mDNS advertising (`MdnsAddressLookupBuilder::advertise`) is on only while
  the own network is not `Local` or the machine has a remote membership. A
  `Local` machine with no membership puts nothing on the LAN.

### 6.3 Directory and lobby

- **`DEFAULT_DIRECTORY_RELAYS` is emptied.** Public networks come from the
  directory hosts found on the DHT rendezvous (phase 3 of the directory
  work). `POM_DIRECTORY_RELAYS` stays as an operator opt-in.
- **The lobby client dials with the relays the principal's record names**
  (its own relay, a dedicated relay or a member relay), not n0's.
  `LobbyClient` gets the record's relay URLs from `resolve_dial_addr`, which
  it already calls.
- `LobbyRequest::Directory`'s doc comment stops saying relays hear every
  cluster's announces (the gossip topic is gone).

### 6.4 Directory hosts are also pkarr relays

The directory host role (`directory_hosts.rs`) gains the pkarr relay of
4.2: same switch (`directory_host`), same eligibility (6.2), same listing.
There is no separate opt-in: a machine that keeps the public directory for
other networks also proxies their records, and `off` stops both.

- **Routes:** `PUT /api/public/pkarr/<key>` and `GET /api/public/pkarr/<key>`
  on the gateway port, compatible with the pkarr relay protocol, served only
  while `hosting` is true; otherwise `404`.
- **What a host checks:** a PUT is a signed packet of at most 1000 bytes
  whose signature verifies under `<key>`, newer than the one it holds; it is
  stored and written to the DHT through the host's mainline client. A GET
  answers from the cache, else looks the key up on the DHT.
- **Limits:** requests per source IP (a token bucket, the directory
  routes' budget as the model), a capped cache (oldest evicted), and no
  record kept beyond its DHT lifetime.
- **No lookup log.** The host keeps no record of which IP asked for which
  key; the request logs skip these routes.
- **IPv6.** A host offers the relay only while it is reachable over IPv6 as
  well, since the clients it exists for are mostly IPv6-only. Without IPv6
  it hosts the directory and lists no relay URL, and a UDP-blocked IPv4
  client can still use it by an address it knows.
- **Listing:** `GET /api/public/directory/hosts` adds each host's relay URL
  (optional field). A principal that hosts adds it to `relay_hints` and the
  feed (4.2, item 1).

What a relay learns: the IP of each machine that publishes or resolves
through it, and which keys. That is what Pubky's relays learned from every
machine; here only machines that cannot reach the DHT talk to a relay, and
they try their own admins first, who already know them.

### 6.5 Tests

- A new local network starts with `RelayPolicy::Members`; a saved `all`
  stays `all`.
- The pkarr relay routes answer only while hosting, refuse a packet whose
  signature does not verify or that is older than the cached one, and limit
  requests per source.
- A host without IPv6 lists no relay URL.
- A worker never offers the member relay unless `worker_relays` is on.
- `directory_host = on` is refused on a machine that is not an admin of a
  public network.
- A `Local` machine with no membership builds mDNS without advertising.
- The default directory relay list is empty.

## 7. What stays, by design

- **One key per machine links its networks.** A machine that runs a
  `Private` or `Public` own network and is a member of B publishes its record
  under the key B knows it by: B's admins, who already have its addresses
  from its announces, can resolve it. Separating them needs a key per
  membership derived from the node key, which breaks the root invariant
  "`node_id` is the machine's only key"; it is out of scope.
- **Pipeline neighbours see each other's IP** when a direct path is punched.
- **The DHT sees lookups**: whoever runs DHT nodes near a key sees the IPs
  that publish or resolve it. This is the one third party the rules accept.
- **mDNS on a LAN** reveals that a POM machine with a given key is present,
  to anyone on that segment, while it advertises.
- **A pkarr relay sees its clients' lookups**: a machine that cannot reach
  the DHT shows the relay it uses its IP and the keys it publishes or
  resolves. Its own admins are tried first.
- **A cold start without the DHT needs a seed**: an invite link with a relay
  URL, a LAN peer, or a relay the operator types in (4.2).

## 8. Protocol and compatibility

Phases 1, 3 and the target rules of phase 2 change what crosses between
machines. They ship inside protocol 3, which is not released, and the
2026-12-14 release notes gain a privacy section. Phase 4's defaults change
only new networks; saved settings are read as saved. Building pkarr for the
DHT first changes nothing on the wire: records were already published to
the DHT, and the HTTP relays only mirrored them. The pkarr relay routes, the
relay URL in the host list and in join links, and `Config.pkarr_relays` are
new optional fields and routes: an earlier build ignores them.

## 9. Documentation to update

- `docs/subsystems/p2p-network.md`: announce targets and receive checks, UDP
  scope, pkarr publishing rule, relays and the new default, mDNS advertising,
  directory relays.
- `docs/subsystems/security-model.md`: roles and public services, the relay
  default, "What still leaks".
- `docs/subsystems/http-api.md`: the locate route's keys, the new 403, the
  pkarr relay routes and the relay URL in the host list.
- `docs/subsystems/build-and-run.md`: `--bootstrap` semantics,
  `--pkarr-relays` / `POM_PKARR_RELAYS`.
- `docs/guides/screens/my-machine.md` and `.pt-BR.md`: the "pkarr through
  relays" state.
- `crates/node/src/network/AGENTS.md`, `crates/node/src/backend/AGENTS.md`.
- `docs/guides/screens/network-settings.md` and `.pt-BR.md`: relay policy
  default, the "no relay of its own" warning, `worker_relays`.
- `docs/reports/2026-12-14-directory-release-notes.md`: the privacy section.

## 10. Open questions for the operator

1. **The relay default for existing networks.** Recommended: keep the saved
   value and tell operators. The alternative, migrating `all` to `members`
   on load, silently cuts machines behind NAT off a network with no relay of
   its own.
2. **`worker_relays`.** Recommended: keep it as an escape hatch, off.
   Without it, a network whose only reachable machine is a worker needs a
   port forward or a dedicated relay.
3. **Retiring UDP liveness entirely.** Recommended as written. If an
   operator relies on `--bootstrap` across segments with iroh off on one end,
   the endpoint hint covers it only when the other end runs iroh.

Decided with the operator (2026-12-18): public network admins act as pkarr
relays as part of the directory host role, with no separate opt-in (6.4),
and no third-party relay is built in: Pubky's relays are used only if an
operator lists them (4.2, item 4).

## 11. Out of scope

- Per-membership keys (section 7).
- Hiding pipeline neighbours from each other.
- Operator-initiated external services (downloads, updates, licenses,
  providers, MCP).
- Running a public pkarr relay or directory service of POM's own, or
  shipping seed relay URLs in the binary.

## 11. As shipped (2026-12-18)

All four phases are in the branch, inside protocol 3. Where the code differs
from the text above:

- **Phase 3 is narrower.** UDP still carries announces and sweeps to the
  operator's `--bootstrap` nodes: an `ip:port` has no endpoint id to dial, so
  those nodes would otherwise be unreachable. Nothing else goes out on UDP,
  and the `Heartbeat`/`LocalDiscover` messages are gone.
- **Operator relays come from the command line only** (`--pkarr-relays` /
  `POM_PKARR_RELAYS`); there is no `Config.pkarr_relays` field or screen.
- **The admins' pkarr relays travel as a membership feed frame**
  (`pkarr_relays`), not in the vouch or the settings; an earlier member
  skips the unknown frame.
- **Invite links (4.3) are deferred.** A machine with neither the DHT nor an
  admin in reach needs `--pkarr-relays` the first time.
- **`relay_hints` are unchanged.** A host's relay URLs reach the machines
  through the host list and the feed, not the trust document.
- **mDNS advertising is decided at startup** (`mdns_advertises`); joining a
  network while running starts advertising on the next start. Resolved by
  the LAN discovery spec (`2026-12-20-lan-discovery-design.md`): mDNS is now
  switched per network, live, and `mdns_advertises` is gone.
- **No screen state for "pkarr through relays"** on My machine and no "no
  relay of its own" warning on Network settings yet; the relay policy panel
  gained the `worker_relays` switch, and the relay cards lock "relay for
  everyone" off a public network's admin (`public_role` in
  `GET /api/ui/network/relay`).
- **A pkarr relay is listed only with a public IPv6 address**: a machine
  that needs one is usually without IPv4, so an IPv4-only host would not
  help it.
- The "two members stay alive on direct announces" test of 5.1 was not
  added; the phase 1 tests of the direct announce cover the path.
