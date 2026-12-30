---
id: screen-plugins
label: Plugins
summary: Install, activate, update and build the plugins of this machine
title: Plugins
route: /plugins
order: 130
---

:::lead
Plugins is the store of this machine: every plugin of the catalog, free or paid, with its state here - installed, licensed, up to date - and the actions to install, activate, update or remove it. Each plugin is independent and runs in a process of its own beside the node.
:::

![Plugins: one card per plugin with its badges, screenshots, version and platforms, and on the right the card to add a plugin from GitHub.](../images/en/plugins.webp)

## A plugin card

:::cards
### Badges
**License active** or **No license required**, **Featured** and **PoM team** for plugins published by the PoM team, and where it came from: GitHub, or a **Local build**.

An installed plugin also says whether it runs isolated: **Not sandboxed** for a plugin that declares no sandbox, which runs like any program of the machine, as plugins always have; **Sandbox declared** for one that declares what it needs (network, GPU, folders) but that this version of POM does not isolate yet; **Sandbox** once POM runs it in its own sandbox (on Linux, macOS and Windows; on Windows the first start of each sandboxed plugin asks your permission, through the Windows administrator prompt, for it to keep talking to POM on this machine). A sandboxed plugin cannot touch other processes or reach the node's files and other plugins' folders; where the machine allows it, it does not even see other processes. Its network is not isolated yet. Point at the badge to see what the plugin asks for. Before installing a plugin from GitHub that declares a sandbox, the dialog lists what it asks for, and an update that asks for more than the installed version (or leaves the sandbox) is marked in amber, in that dialog and in the updates list.
### Version and platforms
The installed version (or the newest this machine can install) and the systems the plugin supports. A release built for another system is never offered.
### Activations
For a licensed plugin, how many of the license's activations are in use and when the license expires.
### Actions
**Refresh**, **Deactivate**, **Uninstall plugin**, or **Install** for one not installed yet. A plugin with settings has a gear that opens them.
:::

## Getting a plugin

:::steps
### From the store
Free plugins install with one click. A paid plugin opens the purchase page in your browser; the license key it gives you is pasted in the license form here and activates every plugin that key grants. A plugin marked **Coming soon** is already announced but has no release yet: it shows in the list with nothing to buy or install.
### From GitHub
**Add from GitHub** takes the address of a public repository and installs its newest release compatible with this machine. A plugin outside the PoM team asks for a confirmation first: its code was not reviewed.
### Keeping them current
**Check for updates** asks every installed plugin and PoM itself at once, and lists what is newer. PoM installs last, because it restarts the node.
### The cluster
Install and the other card buttons act on this machine. On an admin, when workers have delegated their management, each plugin card also gets **Cluster** and a line saying on how many machines it is installed. Cluster opens a window with the version on every machine and the step it can take - install, update to the newest version for that machine, or activate the license - and uninstall it, one machine at a time or several checked at once. Workers that did not delegate are listed greyed: their operator manages their plugins.
:::

:::note Develop your plugin
The second tab points to the example plugin and to the page where a plugin is submitted to the store. On a machine in development mode, a plugin with mounted sources also gets **Rebuild and reinstall**; a local build grants no licensed feature.
:::

:::diagram plugins
Each plugin runs in a process of its own beside the node. The license or the GitHub repository counts for this machine only.
:::

:::deep docs/subsystems/enterprise-licensing.md
Licenses, the process host and updates
:::

:::deep docs/subsystems/plugins-ui.md
How a plugin adds menus and screens
:::
