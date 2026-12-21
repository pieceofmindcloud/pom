---
id: getting-started
label: Getting started
summary: From the first machine to a network of two
title: Getting started
order: 20
---

:::lead
A network starts with one administrator machine. The others join by invitation. No model is passed on the command line: everything after the first start happens through this interface.
:::

:::diagram setup
The administrator creates the network and the invitation. The new machine finds the administrator through local discovery, or gets the pasted invitation, and goes from joining to connected.
:::

:::steps
### Start the binary
Run the pom executable with no arguments. Without a configuration file, the node creates a network of its own and goes straight to the interface.
### Open the interface
Go to http://<machine>:8080/. The interface and the API always live on the gateway port, which is 8080 by default.
### Name the machine
The first run asks one name, given to the machine and to its network. This machine is that network's principal administrator: the network is its key, the file `.pom-node.key`. Losing that machine loses the network, so make a backup on My Machine. To bring a network back on a new machine, choose **Restore from a backup** on this first screen instead of naming it, with the file and its passphrase: the machine restarts as the one in the backup and its members find it again. Wipe or turn off the old machine first.
### Let others find the network
In Networks, the quick setup says who sees the network (private, listed on this LAN, or public) and who may join. A private network is found by its card: **Share** on your own row downloads it.
### Bring in the second machine
On the other machine, run the same binary and open Networks. Find the network on the LAN, in the public directory, or with **Add network** and the card, then **Ask to join** with a role. The administrator approves the request, and the machine joins with the key it is handed.
:::

:::note The administrator sees who asks
Each request shows up in the administrator's bell with the machine's name, role, connection and hardware, and is decided in its lobby thread.
:::

:::warn Change the default password
After setup, the panel password is admin and the interface shows a fixed banner until you change it in Preferences. Folders, memory reserves and the thermal limit come from the machine's defaults and can also be adjusted later.
:::

With both machines in the network, the next step is a model: bring a GGUF into the models folder or use Search Models (the Hugging Face plugin, installed from Plugins), then follow the guide From model to serving cluster.

:::note Machines on different networks
Outside the same local network, automatic discovery does not reach the administrator. Start the node with --bootstrap <administrator>:42777 and see the guide Local network and internet.
:::

:::checklist Ready for the next step when
- Both machines show up on the Dashboard.
- The default panel password was changed in Preferences.
- There is a GGUF model in the models folder, or a finished download in Downloads.
:::

:::faq
### Do I need to open router ports?
Not on the same local network: UDP discovery is enough. Across different networks, see the guide Local network and internet, which lists the ports and the advertised address.
### Can I run two nodes on one machine?
Yes, as long as each has its own working directory (POM_HOME) and its own ports, for example --port 42778 --gateway-port 8091 on the second one.
### I lost the invitation. Now what?
On the administrator, My Network > Connection keys shows the connection key again; Networks > Share downloads the network's card.
:::

:::deep docs/subsystems/operations.md
Bringing up a two-machine cluster and checking it
:::

:::deep docs/subsystems/web-ui.md
The first access wizard in the interface
:::
