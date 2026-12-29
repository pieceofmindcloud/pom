---
id: screen-networks
label: POM Cloud
summary: Find other networks, share yours, join several and leave them
title: POM Cloud
route: /public-networks
order: 20
---

:::lead
POM Cloud (Networks, in earlier releases) is the directory: your own network sits at the top, and below it the public networks this machine has found, with where they are, how many machines they have, which models they serve and how far they are from you.
:::

![POM Cloud on a machine in three private networks: the totals, the map (a private network publishes no place, so it draws no dot), your networks with the one this machine works for marked serving, and the list with the measured latency.](../images/en/networks.webp)

When no directory answered this machine (no directory host and no directory relay could be reached), a yellow notice above the list says so: the list then shows only the networks this machine already knew, which is nothing on a new machine. Check the machine's internet access and whether a firewall blocks UDP or HTTPS, then press Refresh.

## The map

Over the list, POM Cloud shows totals - networks, machines, VRAM and models as the networks publish them, how many take new members (press it to show only those) and the nearest one - and a map of the world with every network that published where it is. A dot's size is its machine count and its colour the latency this machine measured (press **Measure latency**; grey until then); a teal ring means it takes new members, a dashed hollow dot that it runs another release, a soft halo that it published only its city. Your machine is the **You** pin, with a line to each network you are in. Hover a dot for its numbers, click it to open its panel. Scroll or use **+** and **-** to zoom, drag to move; networks close together show as one numbered dot until you zoom in. On a wide screen the list sits beside the map: **Your networks** first (your own, the one this machine works for marked serving, the ones you visit or validate, each with its Chat), then the others in compact rows you can sort; pointing at a row lights up its dot, and the other way round. **Hide map** keeps the map closed in this browser and brings back the full table.

## Models

The **Models** tab answers "where can I run this model?": every model the networks publish, and every one a network you joined serves you even when it publishes nothing, with how many networks and machines serve it and the best latency measured to one of them. Models you can use already - on your own network or one you joined - come first. **Use in Chat** opens the Chat with that model chosen; for a model only other networks serve, it opens the best one's lobby so you can ask to join. Selecting a model lists every network that serves it.

![The Models tab: each model with its networks, machines and best latency, and the networks serving the selected one - here a model of a private network this machine visits.](../images/en/cloud-models.webp)

## Several networks at once

Your own network is always on. Joining another network adds it beside yours, and nothing restarts. A machine works for one network at a time: joining one as a worker stops your own network from serving (you are asked first, and refused while your own network has other members, since it keeps serving them). As a visitor or a validator it can join any number of networks. The networks icon in the top bar lists them and leaves any of them; My Machine sets what each one may use here.

## Reading a row

:::cards
### Name and place
The public name, and the city the network published, with the distance from your network below it.
### Reachability and latency
Whether the network published a direct route or only a relay. After **Measure latency**, the time it takes to answer, colored green under 60 ms, amber under 150 ms, orange under 300 ms and red above that. No IP is ever shown.
### Nodes and VRAM
How many machines the network has and how much graphics memory they add up to. A dash means the network does not publish that number.
### Served models
The models in service there, three at most in the row and the full list in the side panel.
:::

Clicking a row opens a panel on the right with the description, the rules and the roles the network accepts, and the actions: **Ask to join**, **Lobby** to talk to its administrators before asking, **Leave network** for a network you are in, **More details** with every technical field, and **Timeline**: what this machine saw happen in that network, newest first - the approval, changes to this machine's standing, admins coming in and out of sight, changes to the network's card, an expiry or a ban, key renewals and the errors met on the way. A line that keeps repeating shows once, with how many times and when it last did; **Warnings and errors only** hides the rest. When a network's admins change something about how this machine takes part - its settings, whether it sees every deployment or only its own, whether a worker may use the models - the bell says so too, with a button to the timeline. Once this machine is in more than one network, the networks icon in the top bar also opens each one's timeline. When a lobby cannot reach its network - machines on a local network without internet - it offers a field for the principal's address on this LAN (`192.168.0.10`, or with a port).

A shield beside a network's roles means it stamps the answers it gives visitors, so they can be checked. Asking to join one as a visitor shows **Check this network's answers with my own models**, checked by default: now and then this machine asks for an answer's proof and runs it again on a model it holds. The choice stays on this machine; it is never sent to the network, and it can be changed later on the network's page.

**On this LAN**, above the list, shows the networks whose admins announce themselves on this local network - public networks, and a private one while its principal keeps a pairing window open - leaving out the ones this machine is already in. **Talk** opens that network's lobby, which reaches its admin straight over the LAN, with no internet. The section is only looked for while this screen is open.

## Toolbar

:::steps
### Search
Type a name, an organization or a city and press **Search**.
### Filter
**Filters** opens country, city, distance radius and order. Any change goes back to the first page.
### Measure latency
Measures how long each network on the page takes to answer and reorders by it.
### Add network or share yours
**Add network** reads the card file a machine of another network gave you. **Share** (on your own row) downloads your network's card - its key, name and public settings, signed - to take to another machine. A card holds no secret.
:::

:::note Closer is better
A question crosses one machine at a time, so the distance between machines weighs on every token. Prefer networks in your city or region.
:::

:::warn A public network sees your questions
On a public network your machine also works for others, and theirs work for you. Keep sensitive data on a private network.
:::

:::deep docs/subsystems/p2p-network.md
Discovery, the public directory and how a network is reached
:::
