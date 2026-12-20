# Spec: network settings remodel - who sees it, who joins, how machines connect

Status: shipped, 2026-12-20 (all four phases; section 8 lists the
differences). Replaces the setting and the screens of the
LAN discovery spec (`2026-12-20-lan-discovery-design.md`), keeps its
mechanism (one switchable mDNS lookup, admins advertise, LAN addresses only,
remembered admin addresses, the lobby's LAN address field). A breaking
change with no compatibility code: network protocol 4.

## 0. Summary

Four settings in two screens answer pieces of one question today: can other
machines find and reach this network. They overlap, two of them switch the
LAN, and "Hidden" means the opposite of what a reader expects. This spec
replaces them with three questions the principal answers on Network
settings, each with options named by what they do:

1. **Who can see this network** - `listing`: `private`, `hidden` (listed on
   this LAN), `public` (listed on this LAN and in the public directory).
2. **Who can join** - `admission`: `closed`, `ask`, `automatic`.
3. **How machines connect** - `connections`: `direct`, `own_relays`,
   `any_relay`, plus `worker_relays`.

A Hidden network shows up in the Networks screen of every POM machine on the
same LAN, and picking it connects to its admin's LAN address directly, with
no internet lookup and no relay. A Private network can open a pairing window
that lists it on the LAN for a few minutes.

Nothing of the old settings is kept: no migration, no reading of the old
fields, no second code path. Existing networks start from the defaults
(`private`, `ask`, `own_relays`) and their principal chooses again.

## 1. What is confusing today (verified in the code, 2026-12-20)

| Setting | Where | What it controls |
|---|---|---|
| `NetworkSettings.visibility`: `local` / `private` / `public`, shown as Off / Hidden / Public | Network settings, quick setup | the public directory listing, and partly who can join (`local` is "this machine only") |
| `NetworkSettings.access_policy`: `authorized` / `auto_approve` / `anyone_with_anchor` / `local_only` | Network settings | who gets in; `local_only` repeats `visibility: local`, `anyone_with_anchor` only means something for a network nobody can see without the trust document |
| `NetworkSettings.lan_discovery`: `off` / `window` / `always` (shipped today, `95767396`) | Administrative preferences | mDNS, only for machines that already hold the network's key |
| `Config.local_auto_discovery` (`network/local_discovery.rs`, `webui/auto_discovery.rs`, `/api/ui/network/auto-discovery`, `/api/setup/auto-discovery/*`) | Administrative preferences | the older UDP LAN broadcast: a second LAN switch |
| `NetworkSettings.relay_policy`: `all` / `members` / `none`, `worker_relays` | Administrative preferences | how machines connect, in a screen apart from the rest |

The quick setup's text for Hidden is "Not listed. Only machines that import
its trust document can ask to join." An operator who wants machines in the
same room to find the network has no option that says so.

## 2. Decisions

1. **Three questions, one screen.** Visibility, admission and connections are
   independent and live together in Network settings and in the quick
   setup, in that order. Each option carries one line saying who it is for.
2. **Hidden means "listed on this LAN".** Not on the internet, visible to
   machines on the same local network. Private is the one nobody sees.
3. **The pairing window belongs to Private.** It is a timer that lists a
   Private network on the LAN, not a mode of its own.
4. **One LAN mechanism.** mDNS only. The UDP broadcast auto-discovery is
   deleted with its routes, its preference and its wizard step.
5. **Per-machine settings stay on My Machine** and read "This machine ...":
   the transport switch (iroh off), relaying for others, hosting the
   directory, admin delegation. None of them is a rule of the network.
6. **No compatibility.** The old fields and values are not read, migrated or
   bridged. The node ignores them on load (section 6) and starts from the
   defaults. The network protocol goes to 4, so machines of different builds
   refuse each other at once instead of failing halfway. This is a dated
   break (2026-12-20) for the release notes.

## 3. Design

### 3.1 The settings

```rust
pub enum NetworkListing { #[default] Private, Hidden, Public }
pub enum Admission { Closed, #[default] Ask, Automatic }
pub enum Connections { Direct, #[default] OwnRelays, AnyRelay }

pub struct NetworkSettings {
    // ... name, organization, description, rules, channels, location ...
    pub listing: NetworkListing,
    /// Private only: listed on the LAN until this Unix time.
    pub lan_window_until: Option<i64>,
    pub admission: Admission,
    pub accepted_enrollments: AcceptedEnrollments,
    pub connections: Connections,
    pub worker_relays: bool,
    // ... public_stats, chat_visitors, workers_consume, privacy,
    //     deployments_visible_to, metering, demo_mode_active ...
}
```

Removed from `NetworkSettings`: `visibility`, `access_policy`,
`lan_discovery`, `relay_policy`. Removed types: `NetworkVisibility`,
`NetworkAccessPolicy`, `LanDiscovery`, `RelayPolicy`. Removed from `Config`:
`local_auto_discovery`.

`public_stats` is shown only under Public, where it means something.

### 3.2 Who can see this network (`listing`)

| Option | On the wire | Use case |
|---|---|---|
| **Private** (default) | Not listed anywhere. The admins advertise under the network's own mDNS name (the hash of the principal's node id, `lan_discovery::service_name`), which only machines holding the key can compute: members find their admins on a LAN without internet. New machines come in with an invite or the trust document. | A team or company cluster; a machine alone |
| **Hidden** | Listed on the LAN only. Besides the network's own name, the admins advertise under the shared listing name (3.5), where every POM machine browses. Nothing goes to the internet: no directory record, no pkarr record beyond what the network privacy spec already publishes for reachability. | A lab, an office, a home; a LAN without internet |
| **Public** | Listed on the LAN and in the public directory (directory hosts, as today). | An open community network |

**Pairing window** (Private only): "Show on this LAN for N minutes" (5, 10,
30, 60) sets `lan_window_until`; until then the network is listed like a
Hidden one, then goes back by itself. "Stop showing" clears it. The window
rules of the LAN discovery spec stay (`LAN_SKEW`, `MAX_WINDOW_SECS`).

### 3.3 Who can join (`admission`)

| Option | Use case |
|---|---|
| **Closed** | Nobody new: admission requests are refused with `admissions_closed`. Members keep working. A machine alone, or a network that is complete. |
| **Ask an admin** (default) | Each request waits for an admin's decision in the lobby, as `authorized` does today. |
| **Automatic** | Each request is approved on arrival for a role in `accepted_enrollments`, as `auto_approve` does today; a blocked or recently rejected machine is still refused. A Hidden network on a trusted LAN; a Private network whose trust document is the invitation. |

`anyone_with_anchor` is gone: on a Private network, holding the trust
document is how a machine finds the network, so Automatic gives the same
result. The open mode built on it - admins signing every live peer's announce as a
vouch on a network open to anyone with the anchor - is
deleted with it: `NetworkSettings::open_admission` (`config.rs`, a public
network with `anyone_with_anchor`, which the interface stopped offering) and
every reader of it.

### 3.4 How machines connect (`connections`)

| Option | Use case |
|---|---|
| **Direct only** | The LAN, a VPN, machines with a public address or an open port. No third party sees the traffic; machines behind NAT cannot join from outside. Today's `none`. |
| **Direct, then this network's relays** (default) | Machines in different places. Only admins relay, plus workers with **Workers relay too** (`worker_relays`). Today's `members`. |
| **Direct, then any relay** | Machines behind hard NATs with no admin the internet reaches. A public relay sees who talks to whom, not what. Today's `all`. |

Direct is always tried first; the option only says what comes after.

### 3.5 The LAN listing

- **Two mDNS names.** The network's own name (Private and above, members
  and joiners holding the key) and one shared listing name,
  `<slug>-lan` from `brand.json`, for Hidden, Public and an open pairing
  window.
- **What a listing record carries:** the admin's endpoint id (the record's
  key), its LAN addresses only (`lan_only`), and `user_data` =
  `pom4 net=<principal pk z32>`. No name, no roles: those come from the
  lobby, so the record stays under the mDNS size limit and says nothing a
  listener cannot ask for.
- **Who advertises:** the network's admins, as today. A worker or visitor
  never does.
- **Who browses:** every machine, but only while its Networks screen is open
  (`GET /api/ui/lan-networks` starts a subscription that ends 60 s after the
  last read). The node subscribes to the listing service
  (`MdnsAddressLookup::subscribe`), groups the records by `net=`, asks each
  network's lobby for its card (`/api/ui/network-chat/lobby/info`, which now
  dials the admin's LAN address first), and answers
  `{networks: [{key, name, organization, accepted_enrollments, admission,
  admins_in_sight, lan_addrs}]}`.
- **Direct connect:** picking a LAN-listed network opens its lobby with the
  record's addresses as the dial hint (`LobbyClient::set_lan_hint`, shipped
  today), so the lobby, the admission and the join reach the admin over the
  LAN without pkarr or a relay. The key is still what the connection checks:
  an address is never an identity.
- **The manual LAN address field** (shipped today) stays in the lobby for a
  LAN where multicast does not cross (Wi-Fi client isolation, VLANs).

### 3.6 Screens

- **Network settings and the quick setup:** three sections in the order of
  section 3, each a set of cards with the one-line use case of the tables
  above. The pairing window is a button under Private. The relay cards and
  "Workers relay too" move here from Administrative preferences.
- **Administrative preferences:** loses the relay policy panel, the LAN
  discovery panel and "Automatic local discovery".
- **Networks screen:** an **On this LAN** section above the directory's
  results, with the LAN-listed networks; a network found both ways shows
  once, marked "on this LAN".
- **My Machine:** the LAN panel shipped today stays, saying per network
  whether this machine advertises (and under which listing) or listens.

### 3.7 Routes

| Route | Change |
|---|---|
| `POST /api/ui/network/settings` | carries `listing`, `admission`, `connections`, `worker_relays` |
| `POST /api/ui/network/lan-window` | new, PrincipalOnly: `{minutes}` opens, `{minutes: 0}` closes; refused unless `listing` is Private |
| `GET /api/ui/lan-networks` | new, LocalOnly: the browse of 3.5 |
| `POST /api/ui/network/lan-discovery` | deleted (shipped today) |
| `POST /api/ui/network/relay-policy` | deleted: the settings route carries it |
| `GET/POST /api/ui/network/auto-discovery`, `/api/setup/auto-discovery/*` | deleted |

### 3.8 What is deleted

- `network/local_discovery.rs` and its tests, `webui/auto_discovery.rs`,
  `Network::{set_local_auto_discovery, local_auto_discovery_status,
  begin_local_auto_discovery_search}`, the startup argument that turns it
  on (`main.rs`) and its preference.
- `NetworkVisibility`, `NetworkAccessPolicy`, `LanDiscovery`, `RelayPolicy`
  and every match on them; `save_lan_discovery`, `save_relay_policy`.
- The frontend's `LanDiscoveryPanel`, `RelayPolicyPanel`, the auto-discovery
  panel, the visibility and access selects, and their i18n keys.
- The settings-change timeline lines for the removed fields, replaced by
  lines for the new ones.

## 4. Phases

1. **Settings and enforcement.** The new types and fields, every reader of
   the old ones moved over (directory publishing reads `listing == Public`,
   admission reads `admission`, the relay map reads `connections`), the
   deleted code of 3.8 on the backend, protocol 4, the settings route.
2. **The LAN listing.** The shared listing name in `lan_discovery::wanted`,
   the `user_data` tag, the browse subscription and `GET
   /api/ui/lan-networks`, the lobby dialing a listed admin's LAN address,
   the pairing window route.
3. **Screens.** Network settings and the quick setup rebuilt around the
   three questions, the Networks screen's On this LAN section,
   Administrative preferences trimmed, i18n (en, pt-BR).
4. **Docs.** Subsystems, folder `AGENTS.md`, screen guides in both
   languages, the root `AGENTS.md` compatibility list (protocol 4), and the
   release notes of the break.

## 5. Tests

- Each `listing` value gives the right service set (`wanted`): Private
  advertises the own name only; Hidden and Public add the listing name; an
  open window on Private adds it until `lan_window_until + LAN_SKEW`.
- A listing record carries only LAN addresses and the `pom4 net=` tag.
- The browse groups records of two admins of one network into one entry and
  drops a record without a valid tag.
- Directory publishing happens for Public only.
- `admission`: Closed refuses with `admissions_closed`, Ask holds the
  request, Automatic approves an accepted role and refuses a blocked machine.
- `connections` builds the relay map as `none` / `members` / `all` did.
- A `pom.json` holding `local_auto_discovery` and the old network fields
  loads, with the new defaults.
- Route scopes: `/api/ui/network/lan-window` PrincipalOnly,
  `/api/ui/lan-networks` LocalOnly; the deleted routes answer 404.
- Frontend: the three sections post the right fields; the window button
  shows only under Private; the On this LAN section opens the lobby with the
  addresses.

## 6. Compatibility

None, on purpose (decision 6). The only trace of the old schema is that
loading must not fail: `Config` is `deny_unknown_fields`, so the loader
removes `local_auto_discovery` before parsing, and `NetworkSettings` (not
strict) ignores `visibility`, `access_policy`, `lan_discovery` and
`relay_policy`. A saved network comes back as Private, Ask an admin, this
network's relays, and the next save writes the new form. Machines on
protocol 3 and 4 refuse each other (`network::NETWORK_PROTOCOL`), so a
network updates all its machines together.

## 7. Out of scope

- Listing on a LAN segment multicast does not reach: the manual address
  field covers it.
- A Hidden network across sites (a "listed to this organization" scope).
- Rotating or hashing the listing name: a listed network wants to be found,
  and the record carries no more than its lobby already answers.

## 8. As shipped

All four phases shipped on 2026-12-20. Where the code differs from the
design above:

- **The listing tag carries names.** One admin may list several networks
  (its own and a membership it administers), so one record carries them
  all: `pom4 <z32 key>=<name> <z32 key>=<name> ...`, each name cut to 32
  bytes and the tag to the 245 bytes mDNS user data allows
  (`lan_discovery::listing_tag`, `parse_listing_tag`). The name is the
  public name the network already shows in its lobby.
- **`GET /api/ui/lan-networks` does not ask the lobbies.** It answers
  `{networks: [{key, name, admins: {pk: [addrs]}, member}], browsing}` from
  the heard records alone (`member`: the own or a membership's trust chain
  names that principal); the card, roles and admission come when the lobby
  is opened. The screen leaves out the networks this machine is in, and a
  network found both ways shows only in On this LAN, not marked in the list.
- **The lobby dials heard LAN addresses itself.** `network_lobby::dial_address`
  tries `lan_discovery::heard_addrs` before pkarr, so a LAN-listed principal
  needs no `set_lan_hint`; the manual field still sets one.
- **Closed answers `lobby_disabled`**, the code the lobby already had for a
  network with its lobby off (`NetworkChat::lobby_enabled` is `admission !=
  closed`), not a new `admissions_closed`.
- **A new network is Private, Closed, this network's relays.** A first
  launch stands alone (`NetworkSettings::stands_alone`: private, closed, no
  members), which replaces the old `local` visibility's detach; the quick
  setup starts its draft on Public and Ask. A network saved by an earlier
  build reads as Private, Ask, this network's relays (section 6).
- **The open mode is gone too.** `anyone_with_anchor` (the anchor alone
  admitted, and admins signed live peers' announces as vouches) was deleted
  with the rest: a network that admits anyone uses Automatic.
- **This machine's relay options stay on Network settings**, as the last
  section, where they already were; decision 5 is kept for the transport
  switch, the directory host and admin delegation.
- **The deprecated wizard** lost its LAN handshake panel with the routes it
  called.
- `GET /api/ui/lan-discovery` stays, with `listing`, `listed` and
  `listed_here` in place of `mode` and `active`.
