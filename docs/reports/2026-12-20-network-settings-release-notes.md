# Network settings remodel - release notes (draft, 2026-12-20)

Text for the notes of the POM release that ships the three network
questions (spec
`docs/superpowers/specs/2026-12-20-network-settings-remodel-design.md`,
phases 1 to 4). **This release breaks compatibility with earlier builds and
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

- **Who can see this network.** *Private*: listed nowhere, machines come in
  with an invite or the trust file. *Hidden - listed on this LAN*: every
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
- The open admission mode where holding the trust anchor was enough to be a
  member. A network that admits anyone uses *Automatic*.
- The `local_auto_discovery` key in `pom.json`, dropped on load.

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
