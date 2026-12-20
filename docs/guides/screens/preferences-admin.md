---
id: screen-preferences-admin
label: Administrative preferences
summary: Network-wide switches reserved for the network authority
title: Administrative preferences
route: /config/preferences/admin
order: 270
---

:::lead
Administrative preferences are the switches that change the whole network, not just this machine, and that only the network's authority may turn.
:::

![Administrative preferences: QUIC transport, process logs between nodes and network chat.](../images/en/preferences-admin.webp)

:::cards
### QUIC transport
When on, new inference hops prefer HTTP/3 over QUIC. QUIC always carries TLS 1.3 and falls back to HTTP or HTTPS when a peer cannot use it.
### Process logs between nodes
When on, every node sends a copy of its process log to each administrator over a separate channel; the Cluster console of the Logs screen reads it, with no plugin; the Logs plugin also keeps a history. The queue drops lines under pressure, so inference is never held up.
### Network chat
The low-priority conversation channel between the participants. Messages and files travel over the network and are validated by the principal machine.

How the network is seen, who joins it and how its machines connect are the three questions of the Network information screen, not switches here.
:::

:::deep docs/subsystems/p2p-network.md
Transport, logs and chat between machines
:::
