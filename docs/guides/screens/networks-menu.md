---
id: screen-networks-menu
label: Networks icon
summary: The networks this machine is in, from the top bar
title: The networks icon
route: /
order: 22
---

:::lead
The networks icon in the top bar shows up once this machine is in a network besides its own. A click lists your own network and every network it joined, how each one is doing, and leaves any of them.
:::

![The networks icon open: the own network on top, then the network this machine works for (serving), one it validates for and one it visits.](../images/en/networks-menu.webp)

:::cards
### State
**connected** when the network's machines are in sight, **connecting** while this machine is reaching them, **unreachable** when that network is not running here. While any network is not connected, the icon is crossed out with an amber dot.
### Role
What this machine is in that network: worker (it serves layers there), secondary admin (that network promoted it: it deploys models there and decides admissions), validator (it re-runs sampled work there) or visitor (it asks that network's models). The one network the machine serves, its own or the one it works for, is marked **serving**.
### Machines
How many machines of that network this machine sees, where it works or validates. A network you only visit shows no count: as a visitor you see its models, not its inside.
### Open
A click on a network's name opens its settings: Network information for your own network, the network's own page for one it joined.
### Leave
Leaves that network after asking. Your own network and the other networks keep running, and nothing restarts. Joining again needs a new approval.
:::

:::note Your own network
Your own network cannot be left: it is always on.
:::

:::deep docs/subsystems/http-api.md
The memberships routes
:::
