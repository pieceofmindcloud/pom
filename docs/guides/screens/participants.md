---
id: screen-participants
label: Network participants
summary: The machines of the network and how each one is reached
title: Network participants
route: /config/network/participants
order: 230
---

:::lead
Network participants lists the machines this one knows in the network: their name, whether their identity was verified, the PoM version they run, the route in use to reach them, the layers they serve and whether they are connected.
:::

:::note Visitors are listed apart
Visitors use the network's models through an admin and serve nothing, so they are not part of the cluster. They have a list of their own below the members, and no count, total or map of the network includes them: the top bar, the Dashboard and the network's published numbers show them apart or not at all.
:::

![Network participants: one row per machine with its badges, the layers it serves, its state and the Block button.](../images/en/participants.webp)

:::cards
### verified
The machine proved its identity: its certificate derives from its key, and the roster vouches what it is.
### Version
The PoM release it announces. Amber means it is not the same as this machine's.
### Route
How this machine reaches it right now: **Direct**, **Direct (P2P)**, **Direct (hole punch)** or through a relay, and which kind of relay. The advertised address only goes into the tooltip; the route shown is the one in use.
### Block
Refuses that machine in the handshake from now on. It is an administrator's action; the button only shows for one.
:::

:::note Visitors' reports
On a network that stamps its answers, the principal also sees **Visitors' reports**: answers whose check failed on a visitor's machine, with the model, what the visitor found and, for an answer this machine stamped, the machines that ran it and their layers. **Run again here** runs the same check on this machine: **Confirmed here** means it fails here too, **Passes here** that it does not. Nothing is refunded or removed by itself; when a report is confirmed, blocking the machine to blame is the Block button above.
:::

:::note Identity, not address
A machine is its key. The same machine may change its IP and stays the same row; deleting its key makes a new one.
:::

:::deep docs/subsystems/security-model.md
Membership, revocation and blocking
:::
