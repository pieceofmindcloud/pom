---
id: screen-network-settings
label: Network information
summary: Who sees your network, who may join, how its machines connect and where it is
title: Network information
route: /config/network
order: 220
---

:::lead
This screen is the portrait of the network this machine is in: who sees it, what it tells them, who may join and in which role, how its machines connect, and where it is. An authorized administrator edits it; everyone else reads it.
:::

![Network information: who can see the network, with the pairing window under the two choices, and its public name and organization.](../images/en/network-settings.webp)

:::steps
### Who sees this network
**Private** is listed nowhere: a new machine finds it through its card, which **Share** on the Networks screen downloads. It fits a team, a home, a company cluster or a machine alone, and is how a new installation starts. **Public** is listed on the LAN and in the public directory, where any POM machine finds it. Under the two choices, **Pairing window** - **Show on this LAN for N minutes** - lists a private network in the Networks screen of every machine on the same local network until the window closes by itself, long enough to bring a machine in: it talks straight to the network's admins, with nothing going to the internet. Outside a window nobody on the LAN sees a private network. Unlike the rest of the screen, **Show** and **Close now** take effect at once, with no Save; a network just switched to Private opens its window once that change is saved. On a public network it stays greyed out, since a public network is listed on the LAN all the time. When this machine has no address on the LAN, an amber line under the window says so, since a window would then list nothing anyone can reach (My machine explains why).
### Tell people about your network
The public name, the organization, the description and the rules are what others read before asking to join. Description and rules accept Markdown.
### Who can join
**Closed**: nobody new, and current members keep working. **Ask an admin**: each request waits for an admin to approve it. **Automatic**: every request for an accepted role is approved on arrival, with no admin looking - for a private network on a trusted LAN. Then which roles are accepted: worker, visitor, administrator. Unchecking every role advertises the network as closed.
### How the machines connect
Direct is always tried first; this says what comes after. **Direct only** uses the LAN, a VPN, a public address or an open port, and no third party sees the traffic, but a machine behind NAT cannot join from outside. **This network's relays** (the default) lets only the admins, the dedicated relays and, if you allow it, the workers relay. **Any relay** adds the public relays, for machines behind hard NATs. A relay cannot read the traffic, but it sees which machines talk, when and how much.
### Where it is
On a public network, the location on a map, which the directory uses for the distance between networks.
:::

:::note Saving
As soon as something changes, **Save network details** appears at the bottom of the screen and stays there while you scroll, with **Discard changes** beside it; it leaves once the change is saved or discarded. GPU work metering saves the same way. Going to another screen before saving asks first: **Stay** keeps you there to save, **Leave without saving** drops the changes.
:::

:::cards
### Relay
When the internet reaches an admin, it relays for the members of its own network by default (a worker only when the principal lets workers relay); relaying for everyone is an option here, open only to an admin of a public network. Like every other question on this screen, the relay and directory choices below take effect only when you press Save.
### Public directory
Below the relay, "Help other machines find public networks" decides whether this machine keeps the signed list of public networks and answers the machines looking for one. A host also passes pkarr records to the DHT for machines the DHT does not answer. It is one switch, on by default: this machine hosts while it is an admin of a public network the internet reaches, and starts or stops by itself as that changes. Under the switch, three boxes pick what a host serves, each on its own: the public network records, the list of the other directory hosts it knows, and the pkarr relay. While the machine cannot host, the boxes are greyed out and an amber line says why (not an admin of a public network, or the internet does not reach it). A machine serving the records or the list announces itself on the DHT so new machines find it. A machine that does not host, whether switched off, waiting for those conditions or with all three boxes cleared, serves nothing for other networks: it answers only with its own network's record. A cleared box stops that part the same way.
### NAT traversal
The panel tells, for two machines that cannot see each other, at which of the three steps it fails: the NAT report, the relays or the hole punch.
### Admitted machines
The approved admissions, each with **Revoke** behind a confirmation.
### GPU work metering
The principal turns metering on or off here, at any time: the payout cycle, the grace before a cycle closes, samples and challenges per machine, the penalty, the verifier, and whether Strata stages are re-executed. Every machine follows within seconds. The ledger itself is the metering plugin on one admin; the panel warns when this machine does not run it.
:::

:::note Saving propagates
A change is written on this node, signed, sent to every peer and published to the directory.
:::

:::deep docs/subsystems/p2p-network.md
Listing, relays and NAT traversal
:::

:::deep docs/subsystems/security-model.md
Who may change what in a network
:::
