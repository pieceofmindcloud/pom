---
id: screen-my-machine
label: My machine
summary: This machine's identity, name, advertised address and how it connects
title: My machine
route: /config/my-machine
order: 200
---

:::lead
My machine shows who this machine is in the network - its key, its ports, its profile and its authority - and lets you change the three things about it that are yours to change: its name, the address it advertises, and how it connects.
:::

![My machine: the identity panel at the top, then the backup card and the machine name.](../images/en/my-machine.webp)

:::cards
### node_id
The machine's identity in the network, derived from its key file. It is never the IP: deleting that key makes a new machine in the eyes of the others.
### Ports
P2P (discovery), gateway (this interface and the API) and inference (the hops between machines).
### Profile and authority
Administrator, worker, validator or visitor, and whether this machine is the principal administrator, a secondary one or neither. A validator is a worker that re-runs sampled work to check the others and serves no model.
### Machine name
Only a label for the others. Left empty, the system's hostname is used.
### Advertised address
An optional address or DNS name the others try first. Empty, the node finds its own addresses: the public one the relays observed, else the local network one. It is a hint, never the identity. **Announce only this address** makes it the only direct address the others get: when the address belongs to one of this machine's interfaces, the node also listens on it and on its local network address only (from the next start), so two nodes on one computer - one on the host network, one in a container - stop switching between several equal paths, which kept the processor busy, while machines on the same LAN still find it. Relays stay as a fallback.
### Connections
How this machine reaches the network. With iroh on, it uses discovery, relays and hole punching. With iroh off, it keeps none of that: it speaks and is reached on its announced addresses only - the worker the outside world never sees, for a machine the hub or the local network dials directly. Turning iroh off applies at once; turning it back on takes effect on the next start, and a mode the command line turned on stays until the flag is removed. A machine behind a NAT cannot have iroh off: with no hole punching its addresses stop answering and the hub refuses it.
### On the local network
For each network: whether this machine announces itself to the network's members on the LAN (an admin), is also listed for every machine on the LAN - a public network, or a private one with a pairing window open, and until when - or only listens (any other machine, or one asking to join). The principal decides how a network is listed in Network information. When the machine has no address on the LAN at all - it announces only an address that is not on it and finds no LAN address of its own beside it, as inside a container - an amber line says so: what it announces there carries no address, so no machine can list or reach it.
### Back up this machine
The file this card saves restores this machine's key, its own network (admins, card, admission list and bans), the connection key and its name - no models, API keys, provider keys, conversations or other networks. It is sealed with a passphrase of at least 12 characters, which is saved nowhere, and making it asks for the panel password again. The file and its passphrase are the network: keep them apart and safe. The card shows when the last backup was made, with an amber dot once the admins, the card or the admission list changed since. To restore, see Getting started; never restore while this machine still runs, because two machines with one key break each other's connections.
### Discovery
How this machine is found and finds the others, part by part, each with when it last worked or since when it fails, and the host or relay involved. **pkarr**: the record this machine publishes so others find it by its key, whether it went over the DHT or through a pkarr relay, whether the DHT answers, the last lookups and the pkarr relays it falls back on, with where each came from. **Relays**: the relays it holds a connection to (in amber when it should hold one and holds none), its NAT, how it reaches each peer and which go through a relay. **Directory hosts**: the hosts of the public networks' directory it syncs with, and what it serves when it hosts one itself. An admin picks another machine of the network at the top. Every attempt is in the Discovery tab of Logs, and a failure that lasts lands in the network's timeline and the bell.
### Admin delegation
On a worker of its own network: whether that network's admins may download models and manage plugins on this machine from their own dashboard. It was chosen when joining; **Delegate to admins** and **Withdraw delegation** change it at once. Without delegation, this machine refuses those requests from any other node, an admin's included.
:::

## Joined networks

When this machine is in networks besides its own, **Joined networks** lists them, the same list as Settings > This machine > Joined networks: each one with this machine's role there, its link and the credit left and spent, with a total below. A machine works for one network at a time: either its own, or one network it joined as a worker, marked **serving**. A click on a network opens its own page, where its disk limit and delegation are set. A network whose answers this machine checks shows its verification status beside its name, and **Verification work** below the list says how many answers this machine re-ran in the last day, for how long, and how many wait for it to be idle.

:::note Working for another network
While this machine works for another network, your own network stays on but serves no model, and its Deploy screen says so. Leave that network to serve your own again.
:::

:::warn Leave network
**Leave network** disconnects this machine from the network it joined. Its own local network comes back exactly as it was.
:::

:::deep docs/subsystems/p2p-network.md
Identity, addresses and how peers are reached
:::
