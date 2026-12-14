# Spec: Directories without periodic republishing

Date: 2026-12-13. Status: **proposed** - the decisions in section 9 need the
operator's sign-off before a plan is written.

- Problem: every node republishes its full announce every 5 s on one gossip
  topic that every POM network shares, so a node carries traffic in
  proportion to the number of nodes anywhere, not to what changed; and both
  directories (who is in my network, which public networks exist) lean on
  iroh gossip.
- Decision: two directories, each kept by push-on-change instead of
  republishing. **Inside a network** the admins hold the directory and push
  it to members over the membership feed; liveness is the feed's connection.
  **Across networks** the principals' signed directory records (they exist
  today) are kept by volunteer directory hosts that find each other through a
  rendezvous on the Mainline DHT and sync by digest; a built-in seed list is
  the floor. A machine opts out of hosting with `directory_host: off`.
- Invariants kept: mutual TLS between nodes and an identity that is a key,
  never an IP; the trust chain; need to know (a member learns of the network
  only what an admin tells it); no weight transfer; the LAN path (UDP
  broadcast, mDNS) stays.

---

## 1. Today's baseline (what the code does now)

### 1.1 Inside a network

- **The announce.** `P2PMessage::Announce` (`network/network.rs`) carries the
  node's identity and keys, hostname, profile, ports, TLS/QUIC flags,
  addresses and endpoint id, the deployment and layer range, capabilities,
  and three values that change between rounds: `memory_mb`, `disk_free_mb`
  and `timestamp`. Signed, sealed per network, 1.6 to 2.2 KB.
- **The cadence.** `main.rs` sends it every 5 s (`interval(5 s)`) whether
  anything changed or not; a peer is gone after 30 s without one
  (`PEER_TIMEOUT_SECS`). On the LAN the same announce goes out on UDP
  broadcast; across sites it goes on iroh gossip, or, for a node without
  gossip, as a sealed direct announce to each dialed peer
  (`pom/announce-direct/1`).
- **One topic for every network.** `GOSSIP_TOPIC = "pom/announce/1.0.0"`
  (`network/discovery.rs`). A node relays the sealed announces of networks it
  is not in. `2026-12-01-need-to-know-workers-design.md` already takes worker
  announces off that topic.
- **Measured** on a worker in a network of a handful of machines, debug
  logs on, over 2 minutes: 168 announces received (7 senders, one every 5 s
  each, about 300 KB, 2.5 KB/s), 2 broadcasts of its own per 5 s (own network
  and one membership), about 2 `IHave` digests per second each way. Small in
  bytes; what does not scale is the shape: each node's load grows with every
  node on the topic, every 5 s, forever.
- **What already exists to build on.** The membership feed
  (`backend/webui/membership_feed.rs`): a member's long-lived signed
  `POST /api/internal/membership/feed` to an admin, which pushes the chain,
  revocations, vouches, relay passes, settings and the deployment view as
  NDJSON frames when they change, with a `ping` every 30 s of silence and a
  10-minute safety net. It runs over direct HTTPS first and the p2p tunnel
  only when no direct address answers (`peer_client::send_to_gateway_over`).

### 1.2 Across networks (the public network list)

`collect_public_networks` and its callers (`backend/gateway/http.rs`) merge
four sources:

1. this machine's own public network;
2. **the federated directory**: `SignedPublicDirectoryRecord`
   (`network/public_directory.rs`), signed by the principal's authority key,
   proof of work (16 bits), sequence number, at most 7 days of life,
   re-signed on change or at a third of its life
   (`publish_local_directory_record`); read and written at
   `GET/POST /api/public/directory/records` on the replica URLs of the
   directory settings (`POM_PUBLIC_DIRECTORY`), merged and validated against
   the network's trust document by every reader. Plain HTTP, no iroh. Empty
   unless replicas are configured;
3. **relay boards**: a public network's principal pushes its listing to the
   directory relays every 90 s (`spawn_directory_publisher`,
   `LobbyRequest::Publish`, `PUBLICATION_INTERVAL`), a relay drops it after
   5 min (`PUBLICATION_TTL`); readers ask `LobbyRequest::Directory`. Over the
   lobby endpoint (iroh, n0's default relays). The built-in relay is one POM
   node addressed by its pkarr key (`DEFAULT_DIRECTORY_RELAYS`);
4. **gossip**: a node in a public network, or a relay, lists the other
   clusters it hears on the shared topic (`public_discovered_peers`), resolves
   each one's pkarr record and asks `GET /api/public/network` or `Describe`.

A machine that joined nothing sees only sources 2 and 3.

### 1.3 Third parties on these paths

- n0's public relays: in the node endpoint's relay map unless the relay
  policy or `--no-default-relays` removes them, and always on the lobby
  endpoint (`RelayMode::Default`). They carry encrypted traffic only.
- pkarr: `Client::builder()` with its defaults (`network/pkarr_node.rs`), so
  the Mainline DHT plus pkarr's default HTTP relays (`pkarr.pubky.app`,
  `pkarr.pubky.org`, run by a third party). Every node's address record goes
  through both; it is republished on change and every 30 min
  (`PKARR_REFRESH`).

## 2. Goals and non-goals

Goals:

- Traffic in proportion to changes, not to node count times time.
- A member learns of its network only from its admins, and only what it needs
  (need to know).
- iroh only for what needs it: NAT traversal. No directory depends on iroh
  gossip.
- A brand-new machine finds the public networks with no server of ours in
  the path, and with one as a fallback.
- A machine decides whether it spends bandwidth hosting the public
  directory.

Non-goals: replacing iroh as the NAT traversal; replacing pkarr for resolving
a key to addresses (section 7 only makes its relays configurable); changing
how a pipeline is planned.

## 3. Part A - the directory inside a network

### 3.1 Who holds it

Every admin holds the directory of its network: one entry per live member,
built from the members' own signed entries. The principal's copy is the
reference; a secondary admin keeps its own from the members connected to it
and from the principal (section 3.5). A member that is not an admin holds
only what its admin pushed to it.

### 3.2 The entry

The entry is the announce without its volatile values: identity and keys,
hostname, profile, ports and flags, addresses and endpoint id, deployment and
layer range, capabilities, `protocol`. It carries a per-node `version`
(monotonic, raised on every change) and is signed by the node key, so an
admin can relay it without being able to alter it.

`memory_mb`, `disk_free_mb`, load and temperatures leave the directory. They
are read on demand where they are shown (the cluster view already reads
`/api/ui/node` of each peer) or carried on traffic that happens anyway
(`/health`, inference responses).

### 3.3 Registering and changing

- A member sends its entry to its admin with a signed
  `POST /api/internal/membership/entry` when its feed opens and again only
  when the entry changes (a deploy, a range, an address, a role). A new
  frame in the request body of the feed would also work; a separate call
  keeps the feed one-way and is easier to retry.
- The admin verifies the signature against the roster (the member must be
  admitted, the same rule as the feed), stores it, and calls
  `feed_changed()`.

### 3.4 Pushing it out, by need to know

New feed frames, beside the existing ones:

- `directory { entries, version }` - the snapshot, sent once after `hello`;
- `entry { entry }` - one member's new or changed entry;
- `gone { node_id, reason }` - a member left, was removed, or its feed
  closed (section 3.6).

What each member is sent follows `2026-12-01-need-to-know-workers-design.md`
and the visitor rule in `Network::hides`:

- an **admin** gets every entry;
- a **worker** gets the admins and the members its own slice talks to: its
  pipeline neighbours, as the deployment view already decides (successor-only
  routing);
- a **visitor** gets the admins only.

The frames are diffed per subscriber with the same `Sent` state the feed
uses today, so a change nobody may see sends nothing.

### 3.5 Admins among themselves

A secondary admin opens a feed to the principal like any member, and gets
every entry. When the principal is out of sight it keeps serving its own
members from what it holds and from the members connected to it, and
reconciles by version when the principal returns: the highest `version` of a
node's signed entry wins. No admin relays an entry it cannot verify.

### 3.6 Liveness

A member is live while its feed to an admin is open. The feed already writes
a `ping` after 30 s of silence and the member already drops a feed silent for
90 s (`FEED_SILENCE`); the admin side adds the mirror: a subscriber whose
stream fails to write, or that has not reconnected 90 s after its stream
ended, is marked gone and pushed as `gone`. A member with feeds to several
admins counts as live while any is open; admins tell each other through
their own feeds.

Cost of liveness: one `ping` line per 30 s per member, a few bytes, against
1.8 KB per 5 s per node today.

### 3.7 The peers table

The 100 or so readers of `Network::alive_peers` (the planner, the cluster
view, the role gates) keep working: entries pushed by an admin are written
into the same `peers` table as `PeerInfo`, with `last_seen` refreshed while
the feed is live instead of by each announce. `is_alive` reads that. The UDP
LAN announce keeps writing into the same table (section 3.8).

### 3.8 What stays

- **LAN.** UDP broadcast and mDNS stay: they are local, they need nothing
  outside the LAN, and they are how two machines in the same room find each
  other. The UDP announce moves to change plus a 15 s floor (section 8,
  phase 1).
- **pkarr** for resolving an admin's key to its addresses (section 4.2).
- **The bootstrap of the own network**, which needs no directory: a machine
  alone in its network.

## 4. Part A, continued - reaching the admins

### 4.1 A member of the network

1. The trust chain names every admin by key (the member holds it since its
   admission).
2. Last-known addresses first: the admin addresses the member last connected
   to, kept locally.
3. Then pkarr: the admin's key resolved to its signed record (addresses and
   gateway port).
4. Then the LAN: mDNS and the UDP announce find an admin in the same room
   with no internet.
5. Dial direct HTTPS with mutual TLS; the p2p tunnel (relay, hole punching)
   only when no direct address answers.

### 4.2 A machine that just joined

It has just talked to the principal over the lobby connection to get its
grant, so it already holds a working path: the join seeds the last-known
addresses with it.

### 4.3 What it depends on

The Mainline DHT is needed only when every shortcut fails: a fresh restart of
a member whose admins all changed addresses while it was down, with no admin
on its LAN. Pinned `bootstrap_nodes` stay the operator's override.

## 5. Part B - finding the public networks

### 5.1 The record

Unchanged: `SignedPublicDirectoryRecord`, signed by the principal's authority
key, proof of work, sequence number, at most 7 days of life, validated by
every reader against the network's trust document (only the principal of the
chain the record carries may publish it). A host can withhold a record but
cannot forge or alter one. A network that turns discovery off publishes a
signed withdrawal (a record with an empty listing and a higher sequence) so
hosts drop it before it expires.

### 5.2 Directory hosts

A directory host keeps the records it learns (capped at
`PUBLIC_DIRECTORY_MAX_RECORDS`) and answers `GET /api/public/directory/records`
for anyone. It is the existing replica role, made something any node can take
on instead of a URL someone configured.

Who hosts, by default (`directory_host: auto`, section 6): the principal of a
public network whose NAT report says the internet reaches it (`reachable`),
the same rule that makes a node relay for its own network by default.

### 5.3 Finding a host: the rendezvous

- Each host runs `announce_peer` on the Mainline DHT under a fixed info hash,
  `SHA1("pom-directory/1")`, with its gateway port, and repeats it every
  30 min (DHT peers keep an announce for about that long).
- A machine that wants the list runs `get_peers` on the same hash and gets
  host addresses. The `mainline` crate (8.0.1, already a dependency through
  pkarr) has both calls.
- Answers are not authenticated, and they do not need to be: every record a
  host returns is validated. A host that answers garbage is skipped and
  remembered for a while.
- The address is not the host's to choose: the DHT nodes store the IP the
  `announce_peer` came from (the host's public IPv4, after any NAT); only the
  port is explicit. The host announces its gateway port, which its NAT report
  already shows reachable.

#### IPv4 only

The rendezvous finds IPv4 hosts only, for two reasons:

- **The protocol.** A BEP 5 `get_peers` answer carries each peer as 6 bytes,
  4 of IPv4 address and 2 of port. IPv6 came later as BEP 32, a separate and
  much smaller DHT with 18-byte entries.
- **The crate.** `mainline` 8.0.1 implements the IPv4 DHT only: its socket
  refuses IPv6 (`rpc/socket.rs`, "KrpcSocket does not support Ipv6") and it
  rejects an 18-byte entry (`Ipv6Unsupported`, `common/messages.rs`).

pkarr's DHT path has the same limit today: a machine with no IPv4 resolves
keys through pkarr's HTTP relays.

What this means:

- **Dual-stack machines** lose nothing: the rendezvous gives them an IPv4 host,
  and everything after it, IPv6 addresses included, comes from the hosts
  (section 5.4).
- **IPv6-only hosts** are found through the host exchange: its entries carry
  the host's pkarr key, and the key resolves to every address (section 5.4).
- **IPv6-only clients** cannot use the rendezvous at all and rely on the
  seeds, so every seed must be reachable over IPv6 (section 5.4).

Rejected: a DHT crate with BEP 32 (none mature in Rust, and the IPv6 DHT has
few nodes); a shared signed entry under one well-known key (BEP 44, as pkarr
uses), which would make every host hold the same private key.

### 5.4 Seeds and host exchange

- A built-in seed list, as `DEFAULT_DIRECTORY_RELAYS` is today, plus
  `POM_PUBLIC_DIRECTORY` and the directory settings: the floor when the DHT is
  blocked or empty, and the only way in for a machine with no IPv4. **Every
  built-in seed must be reachable over IPv6 as well as IPv4**; a seed is
  named by its pkarr key (resolved to all its addresses), not by an IPv4
  literal.
- Each host also answers `GET /api/public/directory/hosts`: the hosts it
  synced with recently, each as `{pkarr_key, addrs, gateway_port, seen_at}`.
  The client prefers the key: resolved through pkarr it gives every address
  the host publishes, IPv6 included, and the host must then prove that key
  on the connection (its node certificate, as between nodes), so a host
  list cannot point a client at an impostor. `addrs` is a hint for a client
  that cannot resolve the key at that moment. A machine that reaches one host
  learns the others, IPv6-only hosts included.

### 5.5 Keeping hosts in sync without heartbeats

- The principal pushes its record (`POST /api/public/directory/records`, as
  today) to up to 3 hosts when it changes and when it re-signs at a third of
  its life; it does not push on a timer.
- Hosts compare digests every 10 min: `GET /api/public/directory/digest`
  answers `{fingerprint: sequence}` for every record held (about 70 bytes a
  network). A host fetches only the records where the other side is newer
  (`GET /api/public/directory/records?fingerprints=...`).
- Traffic: one digest exchange per host pair per 10 min, a few KB for a
  thousand networks, plus the records that actually changed.

### 5.6 The lookup

1. Cached `known_public_networks` show at once.
2. Ask one or two hosts (rendezvous, seeds, hosts learned before), merge,
   validate, cache.
3. Joining is unchanged: the principal found by its key through pkarr and
   reached over the lobby connection.

This replaces source 4 (gossip) and turns source 3 (relay boards, every 90 s)
into a host like any other, fed by push-on-change.

## 6. Opting out of hosting

- `pom.json` `directory_host: "auto" | "on" | "off"`, default `auto`, a
  property of the machine (it spends this machine's bandwidth), not of the
  network. Command line `--directory-host` overrides it for a run, and the
  screen shows it locked then, like the relay options.
- Screen: one card in the relay options panel (`RelayOptions`), "Help other
  machines find public networks", with the state in words (hosting, not
  hosting, not reachable from the internet). Saved live.
- `off`: the machine stops announcing on the rendezvous (its DHT entry ages
  out in about 30 min), stops answering directory queries for other networks
  and stops syncing. Its own network's record is still pushed to other hosts,
  so it stays listed.
- `on` with the machine not reachable from the internet: it hosts for the LAN
  and for whoever reaches it, and does not announce on the rendezvous.
- Limits while hosting: `PUBLIC_DIRECTORY_MAX_RECORDS`, a rate limit per
  caller (as `LobbyLimits` does for the relay board), and a cap on sync
  bandwidth per hour.
- Private networks never publish; a network with discovery off withdraws
  (section 5.1).

If every machine opts out, the seeds remain: the design falls back to the
central host it has today.

## 7. Third parties, made configurable

- pkarr relays: a `pkarr_relays` setting (empty keeps pkarr's defaults,
  `none` uses the DHT only), so an operator can run their own.
- The lobby endpoint follows the machine's relay policy instead of always
  using n0's relays.
- Neither changes a default in this spec.

## 8. Compatibility and transition

Each phase ships alone and works in a network of mixed builds.

1. **Announce on change.** Send the announce when the entry changes and
   otherwise every 15 s; raise `PEER_TIMEOUT_SECS` to 60. Older builds keep
   sending every 5 s and accept the slower cadence (they time a peer out at
   30 s, so the floor stays under it until phase 4). About 3x less traffic.
2. **Directory over the feed.** `entry`/`directory`/`gone` frames and
   `POST .../membership/entry`. A member whose feed is live fills its peers
   table from it and drops the gossip announce to a 60 s floor; with an admin
   on an earlier build (it refuses the route) the member keeps gossip as
   today.
3. **Public directory hosts.** `directory_host`, the rendezvous, digest sync,
   host exchange; the relay board publisher switches to push-on-change.
   Additive: old readers keep reading replicas and relays.
4. **Retire the shared topic** (breaking, `NETWORK_PROTOCOL` 3, a dated
   decision in the release notes). No gossip subscription; the gossip source
   of the public list goes; `PEER_TIMEOUT_SECS` no longer applies to feed
   members.

## 9. Decisions for the operator

1. Admin-held directory with need-to-know filtering (section 3.4), instead of
   version-digest gossip among all members.
2. Liveness by the feed connection, with a 90 s grace (section 3.6).
3. Volatile values leave the directory and are read on demand (section 3.2).
4. Directory hosting by volunteers found through a Mainline DHT rendezvous,
   with a built-in seed list as the floor (section 5).
5. `directory_host` is a per-machine choice, default `auto` (section 6).
6. The breaking phase 4 is taken with the next protocol bump, not before.

## 10. Risks

- **All admins out of sight.** Members keep the last directory and keep
  serving; routing is decided by admins, so nothing new is planned until one
  returns. Same as the admin-hub routing line accepts today.
- **Feed connections at scale.** One long-lived stream per member per admin.
  A member keeps one feed per network to one admin (principal first), so an
  admin with N members holds N streams; measure memory per stream before
  phase 2 ships.
- **DHT rendezvous poisoning.** Anyone can announce under the hash. Bounded by
  validation of every record, by skipping hosts that answer garbage, and by
  the seeds.
- **IPv6-only machines.** They depend on the seeds being up and reachable over
  IPv6 (section 5.3, "IPv4 only"); a seed outage leaves them with their cached
  list until it returns.
- **Clock skew** on record expiry: already handled by
  `PUBLIC_DIRECTORY_CLOCK_SKEW_SECS`.

## 11. Measurements to take

- Bytes per node per hour before and after each phase, on a three-machine
  network and on the shared topic as it is.
- Time for a member to see another member's new deployment (today up to 5 s;
  target under 1 s through the feed).
- Time for a brand-new machine to show the public list, DHT only, seeds only,
  and cached; and from an IPv6-only machine, seeds only.

## Out of scope

- Replacing iroh's NAT traversal or pkarr's key-to-address resolution.
- Searching inside the public directory on the hosts (filtering stays local,
  as `matches_geo_label` does today).
- Paying directory hosts.
