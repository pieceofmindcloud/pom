# Network settings remodel - release notes (draft, 2026-12-20)

Text for the notes of the POM release that ships the three network
questions (spec
`docs/superpowers/specs/2026-12-20-network-settings-remodel-design.md`,
phases 1 to 4) and the network as its principal's key (spec
`docs/superpowers/specs/2026-12-20-network-key-identity-design.md`). **This release breaks compatibility with earlier builds and
with the network settings they saved**: read the first two sections first.

## Update every machine together

This release speaks network protocol 4; earlier builds speak protocol 3.
The two refuse each other cleanly, as at the last protocol change:

- a node does not admit a peer on another protocol and lists it on
  **Participants** under "Machines on another release";
- a network refuses a join request from another protocol before any admin
  decides (`incompatible_protocol`);
- **POM Cloud** greys out a network on another protocol, with no join
  button.

Update the admins and their members in the same window.

## Answer the three questions again after updating

The old network fields are not read or migrated. A network saved by an
earlier build comes back as **Private**, **Ask an admin**, **this network's
relays**: a public network stops being listed until its principal opens
Network information and picks Public again. Nothing else is lost - name,
description, rules, location, accepted roles and members stay.

## Three questions in place of four settings

Network information (and the quick setup on the Networks screen) asks:

- **Who can see this network.** *Private*: listed nowhere, machines find it
  through its card, which Share on the Networks screen downloads. *Hidden - listed on this LAN*: every
  machine on the same local network sees it in its Networks screen and
  talks straight to its admins, with nothing going to the internet.
  *Public*: listed on the LAN and in the public directory. A private
  network can be shown on the LAN for up to an hour with **Show on this LAN
  for N minutes**, a pairing window that closes by itself.
- **Who can join.** *Closed*: nobody new, the lobby is off. *Ask an admin*.
  *Automatic*: every request for an accepted role is approved on arrival.
- **How the machines connect.** *Direct only*, *this network's relays* (the
  default, with "Workers relay for the members too") or *any relay*. Direct
  is always tried first; this says what comes after.

## What is gone

- The relay policy, the LAN discovery and the automatic local discovery
  panels of Administrative preferences, and their routes
  (`/api/ui/network/relay-policy`, `/api/ui/network/lan-discovery`,
  `/api/ui/network/auto-discovery`). The pairing window has its own route,
  `POST /api/ui/network/lan-window`.
- The UDP auto-discovery that handed the connection key to a machine on the
  LAN during setup. A machine on the LAN now finds a hidden or public
  network in **On this LAN** and asks to join in its lobby.
- The open admission mode where holding the network's trust document was
  enough to be a member. A network that admits anyone uses *Automatic*.
- The `local_auto_discovery` key in `pom.json`, dropped on load.

## The network is its principal's key

A network is now its principal machine's node key: there is no trust
document, no trust root to install, no principal transfer and no
resignation. The principal signs two things every machine follows - the
**admin roster** (who the secondary admins are) and the **network card**
(name, organization and the three answers) - and the admins share the
admission list in a database of their own, synced between them. A member
no longer keeps a list of revocations: it asks an admin whether a caller is
a member, and a removed member is told on its membership feed.

What this means after updating:

| What | After the update |
|---|---|
| The own network's id, `pk:` key and LAN name | Kept: same key, same id |
| Network settings | Kept; the first start signs card 1 from them |
| The old trust chain file and its ledgers | Ignored |
| The admission list | Moved into the admins' shared database at first start |
| **Secondary admins** | **Lost: the principal promotes them again** |
| **Remote memberships** | **Kept in `pom.json` but must be re-joined** from Networks; the network still has the machine on its admission list, so the request is approved like the first one |
| Imported networks | Dropped: import the network's card again |
| A network that was ever transferred to another principal | Gets a new id (it was the old trust root's); its members re-join |

Keep a backup of the principal machine: the network is its key, and a lost
principal is a lost network.

The Sharing and Trust root screens are gone. **Share** on your own row of
the Networks screen downloads the card, **Add network** imports one, and the
connection key has its own entry under My Network for an admin.

## For integrators

- `NetworkSettings` carries `listing` (`private` / `hidden` / `public`),
  `admission` (`closed` / `ask` / `automatic`), `connections` (`direct` /
  `own_relays` / `any_relay`), `worker_relays` and `lan_window_until`;
  `visibility`, `access_policy`, `relay_policy` and `lan_discovery` are
  ignored. The directory record and the pinned networks carry `admission`
  and `listing` the same way.
- `GET /api/ui/lan-networks` lists the networks heard on the LAN listing;
  each read keeps the node listening for a minute.
- A closed network's lobby answers `lobby_disabled`.
- Public network listings carry `card` (the signed `NetworkCard`) in place
  of `trust_document`; `POST /api/ui/networks/custom` takes `{card}` and
  refuses with `invalid_card`.
- `GET /api/ui/network/card` replaces `GET /api/ui/network/trust-share`; the
  trust anchor, trust sync, resignation and transfer routes are gone.
- `NodeInfo.cluster_version` is `{roster_seq, card_seq}`, and a peer
  announces `"<roster seq>.<card seq>"`.
- The membership feed's `vouches` and `revocations` frames are replaced by
  `you`, `member_dropped` and `removed`; a member asks an admin at
  `POST /api/internal/network/member-status`. Timeline kinds `vouch.*`
  became `standing.*`.
