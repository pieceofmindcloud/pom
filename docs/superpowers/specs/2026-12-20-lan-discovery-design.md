# Spec: LAN discovery on demand - mDNS only when the principal asks for it

Status: shipped, 2026-12-20 (section 8 lists the differences). Its setting
and screens are replaced by `2026-12-20-network-settings-remodel-design.md`;
the mechanism stays. Builds on the network privacy spec
(`2026-12-18-network-privacy-design.md`, section 6.2 and the "mDNS decided
at startup" item of its section 11).

## 0. Summary

mDNS is useful in one narrow case: machines of the same network on the same
LAN with no internet (no relay, no DHT) that need to find each other's
addresses. Everywhere else the node already learns LAN paths without it.
Yet today every machine in a reachable network advertises its endpoint id on
every LAN it joins, all the time.

This spec turns mDNS into a **per-network setting the principal controls**,
off by default, with a time-boxed **pairing window** for the common "set up a
lab" moment and an **always on** mode for LANs without internet. When it is
on, **only the network's admins advertise**, under a **service name of the
network's own**, and the members only listen. The setting applies live, with
no restart. Where no admin answers on the LAN, the joiner types the admin's
LAN address.

## 1. What mDNS does today (verified in the code, 2026-12-20)

- `network/discovery.rs`, `Discovery::new` builds one
  `iroh_mdns_address_lookup::MdnsAddressLookup` (crate 0.6.0) and adds it to
  the endpoint's address lookups. It is built once, at startup.
- **Lookups are always on.** After phase 3 of the privacy spec mDNS only
  resolves keys the node already knows; an endpoint it finds is never an
  announce target.
- **Advertising** follows `discovery::mdns_advertises`: on whenever the own
  network is not detached or the machine has a remote membership. The crate
  fixes `advertise` at build time, so the decision holds until the next start.
- The service name is the crate's default, `irohv1`, shared by every iroh
  program. The advertisement carries the endpoint id in clear (which is the
  `node_id`, the pkarr key and the authority key), the machine's addresses,
  its first relay URL and the endpoint's user data.

### 1.1 Why that is a problem

1. **A stable identifier on every LAN.** A laptop in a cafe, a hotel or an
   office network announces the same key everywhere it goes. Anyone listening
   for `irohv1` can tell the machine is there and follow it from LAN to LAN.
2. **More than the address.** The relay URL can name the operator's own relay
   host, and the advertisement says the machine runs iroh.
3. **Workers advertise too.** The privacy rule is that only admins publish
   about a network. A worker's mDNS advertisement is the one place a
   non-admin still tells strangers it exists.
4. **Mostly redundant.** With internet:
   - a member's private addresses already reach its admins in the
     `addr_candidates` of its announces, and the admins pass them on to the
     members that need them in the membership feed's `Directory` frame
     (`PeerInfo.addr_candidates`, need to know);
   - iroh's NAT traversal exchanges local candidates through the relay, so
     two machines on the same LAN end up on the direct LAN path anyway.

   mDNS is needed only where there is no relay and no DHT: to find the
   admin's address the first time, and again after DHCP moves it.

## 2. Decisions

1. **Off by default, for every network.** A network that never asks for it
   puts nothing on the LAN and opens no mDNS socket: neither advertising nor
   listening.
2. **The principal decides, per network.** A new field in `NetworkSettings`,
   pushed to the members by the signed settings envelope like the relay
   policy. Secondary admins do not change it (settings come from the
   principal, root invariant).
3. **Three modes.**
   - `off`: the default.
   - `window`: on until a deadline the principal set (default 10 minutes from
     the click), then off by itself. The principal can close it early.
   - `always`: for a LAN without internet, where machines restart and DHCP
     moves addresses.
4. **Only admins advertise.** While a network's mode is active, its principal
   and secondary admins advertise; workers and visitors only listen. A member
   that reached an admin learns the other members' LAN addresses from the
   `Directory` frame, over the connection mDNS helped it open, so a worker
   never needs to put its own key on the LAN.
5. **A service name per network.** Each active network gets its own DNS-SD
   service name, derived from its `NetworkId` (section 3.2). Members listen
   and admins answer only under that name. Other iroh programs stop seeing
   POM machines, and a machine in two networks advertises only for the
   network whose admin turned it on. This does not hide the endpoint id from
   someone who listens on purpose under that name; that is accepted (section
   7).
6. **A machine asking to join listens.** While a join request is pending, the
   joiner listens under the target network's name, bounded by the request's
   life. It never advertises.
7. **Live.** The node reconciles its mDNS state on every settings change,
   membership change and window deadline. This closes the "decided at
   startup" deviation of the privacy spec.
8. **Existing networks read as `off`.** A saved `NetworkSettings` without the
   field deserializes to `off`. With internet nothing breaks (section 1.1,
   point 4). A network that runs on a LAN without internet must have its
   principal pick `always` after updating; the release notes say so.
9. **Typing the address is the fallback.** On the Networks screen, when the
   joiner finds no admin, it can enter the admin's LAN address (`ip:port`)
   instead of waiting for mDNS.

## 3. Design

### 3.1 The setting

In `utils/config.rs`:

```rust
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanDiscovery {
    #[default]
    Off,
    Window,
    Always,
}

pub struct NetworkSettings {
    // ...
    #[serde(default)]
    pub lan_discovery: LanDiscovery,
    /// The end of the pairing window, unix seconds; read only in `Window`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_window_until: Option<i64>,
}
```

`new_local_network_settings` keeps the default, `off`.

A pure function decides whether a network's mode is active at a given time:

```rust
fn lan_active(settings: &NetworkSettings, now: i64) -> bool
```

`Window` is active while `now < lan_window_until + LAN_SKEW` (`LAN_SKEW` = 120
s, for member clocks that drift). A missing deadline in `Window` means off.
The window is capped at one hour from the time it was set, so a deadline far
in the future cannot act as a silent `always`.

### 3.2 The service name

```rust
fn lan_service_name(network: &NetworkId) -> String
```

- It is the brand slug's first three characters followed by the hex of
  `SHA256("lan-discovery/v1" || network_id)`, truncated so the whole name has
  15 characters: RFC 6335 caps a DNS-SD service name at 15.
- It is stable, so every member computes the same name without exchanging
  anything.
- The `NetworkId` is the fingerprint of the trust anchor, so a joiner that
  knows the principal's key can compute it too.
- The name is not a secret and does not need to be one: it scopes, it does
  not authenticate. What authenticates is unchanged: mutual TLS keyed by the
  node key, and the roster.

### 3.3 One switchable lookup on the endpoint

iroh 1.4 can `add` an address lookup and `clear` all of them, but cannot
remove one. So the node registers **one wrapper** at startup and never
replaces it:

```rust
/// The endpoint's mDNS address lookup, switched on and off per network.
pub(crate) struct LanLookup {
    inner: RwLock<HashMap<String, MdnsAddressLookup>>, // service name -> lookup
}

impl iroh::address_lookup::AddressLookup for LanLookup {
    // `resolve` merges the streams of the inner lookups;
    // `publish` forwards to the inner ones that advertise.
}
```

- Dropping an inner `MdnsAddressLookup` aborts its discoverer task (the
  crate's `AbortOnDropHandle`). Taking a network out of the map therefore
  stops its sockets, because the endpoint holds only the wrapper.
- With the map empty, `resolve` returns nothing and the node sends no
  multicast.
- `Discovery` keeps an `Arc<LanLookup>` instead of the current `_mdns`
  field.

### 3.4 Reconciliation

A pure function computes the wanted state from what the node knows:

```rust
struct LanWant { service: String, advertise: bool }

fn lan_wanted(contexts: &[LanContext], now: i64) -> Vec<LanWant>
```

`LanContext` describes, for each network context (the own network and each
remote membership, plus each pending join):

- the `NetworkId`;
- the signed settings the node holds for it;
- whether this machine is an admin of it (principal or a secondary in the
  chain);
- whether it is only a pending join.

The rules:

| Context | Mode active | Wanted |
|---|---|---|
| admin of the network | yes | listen and advertise |
| worker or visitor | yes | listen |
| pending join | (not read) | listen, until the request ends |
| any | no | nothing |

- A pending join listens whatever the mode, because the joiner does not hold
  the settings yet. The listening is harmless and bounded.
- A detached own network with no members (the default local network) never
  appears: it has nobody to find.
- When two contexts want the same name (a pending join to a network the
  machine already belongs to), advertise wins over listen.

`LanLookup::reconcile(wanted)` builds the lookups that are missing, drops the
ones no longer wanted and rebuilds one whose `advertise` changed, since the
crate fixes it at build time.

**When it runs:**
- on each settings envelope applied (own network or membership feed);
- on each membership change (join, leave, role change);
- when a join request is created or ends;
- on a timer set to the earliest `lan_window_until` among the active
  windows, plus `LAN_SKEW`.

There is no polling.

### 3.5 What an admin advertises

- The inner lookup is built with `addr_filter` keeping only **private and
  link-local addresses**: RFC 1918, IPv6 ULA and link-local. A public
  address, or a relay URL, has nothing to do with finding a machine on the
  LAN.
- Phase 1 verifies whether the crate's filter also drops the relay
  attribute; if it does not, the published `EndpointData` is built without
  relay URLs.
- No user data is set.

### 3.6 What a listener sends

- The crate's interactive discoverer takes the node's own id as its peer
  name, used to recognise its own answers. Phase 1 checks with a packet
  capture whether a listen-only discoverer puts that name in its queries.
- If it does, listeners build their lookup with a throwaway random id, since
  a lookup matches answers by the responder's id, not its own.

### 3.7 The routes and the screens

**Routes:**
- `POST /api/ui/network/lan-discovery` (principal only, the same gate as the
  relay policy route) takes one of:
  - `{"mode": "off"}`;
  - `{"mode": "always"}`;
  - `{"mode": "window", "minutes": 10}`, where `minutes` is in `1..=60`.

  It answers `{lan_discovery, lan_window_until, active}`.
- `GET /api/ui/network` includes `lan_discovery` and `lan_window_until` in
  `network`.

**Administrative preferences**, a "Find each other on the LAN" panel beside
the relay policy:
- Off, "Open a pairing window" (a button with a countdown while it is open
  and a "Close now" action) and Always on.
- A hint that says when it is needed: "Only for machines on the same local
  network without internet. With internet they already find each other."

**My Machine**, one line per network with an active mode:
- "Advertising on this LAN until 14:32" (admin), or
- "Listening on this LAN" (member or joiner).

**Networks screen, joining:**
- When the request is pending and no admin was reached after 15 s, offer
  "Enter the admin's address on this LAN".
- It takes `ip` or `ip:port`, the port defaulting to the endpoint port.
- It dials that address for the principal's key through the
  existing direct-address path (`EndpointAddr` with the key and the address).
- An address never becomes an identity: the dial still checks the key.

**i18n:** every new string in `messages.csv` (en, pt-BR).

### 3.8 Remembered addresses

To survive a restart on a LAN without internet even after the window closed,
a member keeps the last `addr_candidates` it saw for each admin of each
network:
- They are saved in that membership's record in `pom.json`, or for the own
  network in its context's state.
- They are offered to the endpoint as hints at start.
- They are hints, not identities, and are replaced by whatever the feed sends
  next.

Phase 3 first checks what the address book keeps already and adds only what
is missing.

## 4. Phases

**Phase 1 - the mechanics, default off.**
- `LanDiscovery` and `lan_window_until` in `NetworkSettings`, with `off`
  when missing.
- `lan_service_name`, `lan_active`, `lan_wanted`.
- `LanLookup` with reconcile, registered once.
- Only admins advertise, with the address filter.
- Reconcile on settings, membership and join changes, and on the window
  timer.
- `mdns_advertises` and the `irohv1` service name removed.
- Checks of 3.5 and 3.6 (packet capture on a test LAN, written into the
  report).
- The route of 3.7 with `off` and `always` only.

**Phase 2 - the pairing window.**
- `window` with its deadline, the one-hour cap and the skew.
- The pending-join listening.
- The Administrative preferences panel and the My Machine line.

**Phase 3 - the fallbacks.**
- Joining by LAN address on the Networks screen.
- The remembered admin addresses (3.8).
- The release notes entry: existing networks become `off`; a LAN without
  internet needs `always`.

Each phase updates `docs/subsystems/p2p-network.md` (the mDNS item and the
"UDP + mDNS" row), `http-api.md` (the new route), the screen guides
(`preferences-admin`, `my-machine`, `networks`, English and Portuguese) and
the folder `AGENTS.md` files it touches, in the same commit.

## 5. Tests

- **Unit tests:**
  - `lan_service_name` is stable, at most 15 characters, valid DNS-SD, and
    different for two networks.
  - `lan_active` at the edges of the window, with skew, a missing deadline
    and the one-hour cap.
  - `lan_wanted` over the table of 3.4, including two memberships with
    different modes and a pending join.
  - `NetworkSettings` without the field reads `off`.
- **`LanLookup.reconcile`**, tested with a fake inner lookup behind a small
  trait so no test opens multicast sockets (root invariant: route tests never
  use real UDP):
  - it builds the missing lookups and drops the ones no longer wanted;
  - it rebuilds a lookup whose `advertise` changed.
- **Routes**, through `gateway::testkit`:
  - only the principal changes the mode;
  - a secondary admin gets 403;
  - `minutes` outside `1..=60` is refused;
  - the settings envelope carries the new fields to a member.
- **Frontend (Vitest):**
  - the panel posts each mode;
  - the countdown shows and "Close now" posts `off`;
  - My Machine shows the line;
  - the join screen offers the address field after the timeout.
- **Manual, once, on two machines on a LAN without internet:**
  - pairing works inside the window and stops after it;
  - a worker never answers under the network's name;
  - a restart after the window still reconnects through the remembered
    addresses.

## 6. Compatibility

- `NETWORK_PROTOCOL` 3 is not released yet and this ships with it, so no
  bridge to the `irohv1` advertisements of earlier builds is needed: an
  earlier build cannot join a protocol 3 network anyway.
- The new `NetworkSettings` fields are optional and default to `off`. An
  earlier node reading a newer `pom.json` ignores them.
- The behaviour change for existing networks (mDNS stops) is a decision
  written in the release notes (decision 8), not a side effect.

## 7. Limits and rejected options

- **The endpoint id is still visible while the mode is on**, to anyone who
  listens under the network's service name on that LAN. Keeping the window
  short is the mitigation.
- **An encrypted beacon of our own** (UDP multicast sealed with a key derived
  from the network's secret, so strangers see only packets they cannot link)
  would hide even that. It was not chosen: it is custom code to maintain, it
  brings back a LAN broadcast the privacy spec removed, and the window
  already limits the exposure. It stays the answer if a hostile LAN becomes a
  real case.
- **A rotating service name** (hashed with the date) was rejected. It scopes
  no better than a fixed one, and it breaks across midnight and across clock
  drift.
- **Listen-only everywhere, with no advertising**, does not work: someone has
  to answer.

## 8. As shipped

All three phases shipped on 2026-12-20. Where the code differs from the
text above:

- **The service name hashes the principal's node id**, not the `NetworkId`:
  a joiner holds only the `pk:` key, from which it computes the node id, and
  the principal is fixed for the network's life (a principal transfer changes
  the name, and the members follow it with the settings).
- **Reconciliation runs on the discovery policy tick** (5 s) rather than on
  event hooks: a saved setting, a join, a leave or a role change reaches the
  service set within one tick, and the save route also reconciles at once.
- **Checks 3.5 and 3.6 hold by construction**, not by a packet capture in
  the test suite: `lan_only` keeps private, link-local and ULA addresses only
  and strips relay URLs and user data before anything is published, and a
  listener's service is built under a throwaway id.
- **The joiner's fallback appears on a lobby failure**, not after 15 s: the
  lobby reports an unreachable network at once, and the same view offers the
  LAN address field (`POST /api/ui/network-chat/lobby/lan-address`, `{key,
  address}`, LocalOnly; an empty address forgets it). The address is a dial
  hint for the lobby client; the key is still what the connection checks.
- **Listening for a join starts when the lobby is opened**, not only when the
  admission is asked, so the lobby itself can reach a principal on a LAN
  without internet.
- **Remembered addresses live in `pom.db` `local_settings`**
  (`lan_admin_addrs:<network_id>`), refreshed every minute from the admins in
  sight, and offered to the endpoint once at startup.
- **`GET /api/ui/lan-discovery`** (LocalOnly) was added for My Machine: per
  network, the mode, whether it is active, and whether this machine
  advertises or listens. The save route also answers `synced_peers`.

