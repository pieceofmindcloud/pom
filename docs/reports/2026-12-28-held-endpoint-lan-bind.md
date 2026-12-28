# A held endpoint also binds the LAN: the live run (2026-12-28)

`advertise_only` with an address on one of this machine's interfaces holds
the iroh endpoint to that address (`discovery::held_bind_ip`), so a node on
the host network beside nodes in Docker bridges stops offering iroh about
ten equal-RTT candidates, the path flapping fixed in commit `1a9ac7b5`. A
machine pinned to an overlay address (a Tailscale one) then had no address
on its LAN: its mDNS records carried a TXT and no SRV or A record, every
listener dropped them, and no machine on the LAN could list or reach it.
The split keeps the pin for what is announced (announces, pkarr, the
HTTP/QUIC candidates) and also binds the machine's physical LAN IPv4
addresses, each routed to its private range only (`p2p-network.md`,
"endpoint_addrs").

## Setup

Two release builds of `pom` on one machine, with their own `POM_HOME`,
ports, `--no-pkarr` and `--no-default-relays`, so no running cluster was
touched and no record went to the DHT:

| Node | Where | Role |
|---|---|---|
| A | the host network: a LAN address, a Tailscale address, `docker0`, two Docker bridges, a libvirt bridge, global IPv6 | principal of a private network, `advertise_addr` the Tailscale address |
| B | a container on Docker's default bridge | admitted to A's network as a worker |

B reached A through the lobby (`POM_LOBBY_DIAL`, development mode) and
polled A's lobby every 5 s, which kept one iroh connection between the two
endpoints. Path changes were counted from iroh's
`iroh::_events::path::selected` events, plus the `could not close last
open path` and `missed a PathEvent, RemoteStateActor lagging` lines of the
original defect, over 5 minutes per run.

## Results

| Run | A's endpoint sockets | Path switches on A | After the first 5 s | CPU (A / B) |
|---|---|---|---|---|
| Pinned, with the LAN bind | the Tailscale address, `192.168.x.x/16` | 2 (Tailscale -> LAN -> Tailscale) | none | 0.1% / 0.4% of a core |
| Control: no `advertise_only` | every interface | 11, through six local addresses | none | 0.1% / 0.4% of a core |

Neither run logged `could not close last open path` or a lagging remote
state. With the pin and the LAN bind, A's mDNS answers carry an SRV record
on the endpoint port and an A record for the LAN address, and
`GET /api/ui/lan-discovery` answers `lan_address: true`.

Limits of the bench: the only traffic was the lobby polls, so the sustained
flapping of the original defect, seen under gossip and inference load on a
long-lived cluster, did not appear even in the control. The run shows the
candidate count (two against six local IPv4 addresses) and a short startup
burst in both cases; the cluster's own pair of nodes is the test of the
sustained case.

## Defects found

1. **iroh refused the LAN socket.** The first build bound the pin and then
   the LAN addresses; iroh 1.4 refuses any socket of a family added after
   that family's default ("Only a single default address can be set per IP
   family"), and the endpoint came up in UDP-only mode. Fixed in the same
   change: `discovery::held_bind` adds the LAN sockets first, with a test
   that builds the sockets.
2. **A node started with `--no-pkarr` drops every dial hint.** Noted in
   `crates/node/src/network/AGENTS.md`, "Defects noted": the dialer that
   `registry::dial_hint` sends to is installed only with a pkarr node, so a
   member's saved LAN addresses of its admins are never offered. B could
   not reach A through them in this run.
