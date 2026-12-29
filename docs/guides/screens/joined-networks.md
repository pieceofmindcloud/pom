---
id: screen-joined-networks
label: Joined networks
summary: The networks this machine joined, their rules and what each may use here
title: Joined networks
route: /config/networks
order: 205
---

:::lead
Joined networks lists the networks this machine joined besides its own, under Settings > This machine. Each one has its own page: what its principal published, what its rules give this machine, and what it may use here.
:::

## Which settings belong to which network

A machine in several networks has three kinds of settings, and each settings screen says under its title which kind it is.

:::cards
### My Network
Your own network's pages: information, participants, administrators and the connection key. They read "Network: <name>, this machine's own network".
### This machine
What applies to this machine in every network it is in: My machine, Joined networks and API keys, and in Settings the preferences, storage, providers and MCP servers. With more than one network they read "Applies to this machine in every network it is in". An API key works on this machine only and reaches the models of your network and of every network it joined.
### A joined network
Its settings are its principal's, read here as they were last sent to this machine. Only what it may use here is yours to change.
:::

## A network's page

:::cards
### This machine there
Its role (worker, secondary admin, validator or visitor, and **serving** for the one network it works for), the link, the machines in sight, the model it serves there and when it joined.
### What its rules give this machine
Decided by that network's admins for this machine's role: whether it may use the network's models (a worker may only when the admins let workers consume), whether it sees every deployment or only those it serves a part of, whether a visitor may use the network Chat, and whether GPU work is metered and visitors pay.
### About the network
Its description, rules and channels, its listing, admission and connections, and its location, as its principal published them.
### Verification
On a network where this machine is a visitor: whether that network stamps its answers, and whether this machine checks them (**Check this network's answers**, applied at once). The status says what the checks found in the last week: **Verified**, **Suspicious** (a sampled answer missed), **Failing** (a proof not handed over within an hour, a tampered one, a greedy answer that missed, or three sampled misses), **Cannot check here** (this machine lacks the model or its backend is not calibrated), **Not checked yet** or **Not checked here**. Below, the counts, the answers asked for per day (spread at random; zero asks nothing; off, the machine still asks some without checking so the network never learns who checks) and each check, which opens on the tokens that missed. A failure also rings the bell and is reported to the network's principal, which can run it again before blocking a machine; each check says whether its report was taken, is waiting for the principal or was refused. Nothing is refunded: a network you do not trust, you leave. Checks run one at a time while this machine is idle.
### What it may use here
For the network this machine works for and for any network where it validates: the most disk the models it brings may take here (empty is no limit). Only the network it works for may also manage this machine. Changes show the save bar at the bottom; **Save** applies them at once. Going to another screen before saving asks first: **Stay** keeps you there to save, **Leave without saving** drops the changes. Below, the credit left there and what was spent; what this machine earned as a worker is not recorded on it yet.
:::

**Timeline** shows what happened in that network, and **Open its Dashboard** shows its deployments as its admins answer them. Where that network made this machine a secondary admin, the page says so, its Dashboard is the admin one, and **Deploy on it** opens Deploy on that network.

:::note Out of sight
When the network's principal is out of sight, the page shows the last settings it sent. Leaving a network is done from the networks icon in the top bar or the Networks screen.
:::

:::deep docs/subsystems/http-api.md
The memberships routes
:::
