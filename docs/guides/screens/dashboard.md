---
id: screen-dashboard
label: Dashboard
summary: The live map of the network and of the model in service
title: The Dashboard
route: /
order: 10
---

:::lead
The Dashboard is the first screen of an administrator: it shows whether the model in service is complete, which machines carry it, how fast each one answers and how a question travels from the gateway through the machines and back.
:::

![The Dashboard of a network with one machine serving a model and the gateway closing the cycle, in the Flow view, with the deployment properties on the right.](../images/en/dashboard.webp)

## The bar at the top

:::cards
### Coverage
How many of the model's layers are served right now. Below 100% there is no answer: the request fails with the reason instead of answering worse.
### Machines
How many machines the network knows and how many of them are serving.
### Model
The model in service and whether its pipeline is complete.
### In flight
Requests being generated now, in the whole network and on this node.
:::

## Flow and Details

The **Flow** view draws the path of a question: each machine is a card with its VRAM, memory, load, its decode and prefill speeds and the GPU temperature, and the lines between them carry the measured round trip (RTT). The **Gateway** card closes the cycle with the cost of one token through the whole chain. The legend at the bottom tells the live route from a parallel route and from possible traffic.

The **Details** view lists the whole network, not only the pipeline: the machines of the deployment first, in layer order, and then the machines connected without a slice, which are exactly the ones that disappear when only the pipeline is looked at. With no model in service, Details is where the screen opens.

A machine with a GPU whose layers did not all fit in its VRAM shows an amber warning beside its layer range: llama.cpp ran the rest on the CPU, which makes that machine much slower. The warning says how many layers spilled and what to do (free VRAM, lower the context or the sessions, or give that machine fewer layers). Macs, with their unified memory, and machines without a GPU never show it.

For privacy, another machine shares only a summary of itself: its disks come as one **Model storage** gauge, the free space of the volumes that can receive model slices, and its GPU processes list only PoM's, with everything else added up as **Other processes**. Your own machine's card shows you everything, with a note under the disks and in the GPU processes saying that the other machines see only that summary.

:::note The panel on the right
It is the read-only view of the deployment's active version: the same inspector the Deploy screen edits, with the context, sessions, sampling and the PoM settings it came up with.
:::

### When a machine fails to load

If a machine could not load its slice, its card shows a red line with the
engine's own error (for example a CUDA out of memory): at the foot of the card
on the Flow (an alert icon on a compact card) and at the top of the card in
Details. **Details** opens a window with the engine, the attempts, the whole
message, the engine's last log lines and a button to copy it all. No plugin
needed. Every machine's card
shows its own reason, so the administrator reads all of them here. On Windows a
slice that crashed POM is not retried after the restart; deploy it again with
fewer layers or other settings.

## Image models

An image model picked in the model chip (marked with an image icon) shows as its pipeline: the **text encoder**, the **diffusion model** and the **VAE**, in the order the image is made, each stage with the machines that serve it. Each machine is drawn like on a text model's map, with its VRAM, memory, load and GPU temperature, plus whether it is ready, the device it runs on, the round trip from this node and the calls it is serving now. ComfyUI calls each stage from the machine it runs on, and each call goes to the nearest ready replica. **Add replica** puts one more machine on a stage, among those that hold its file; **Undeploy** releases the model on every machine of the list it shows first, from any administrator's node.

## Audio models

A speech to text model sits in the same model chip as the text and image models, marked with an audio icon (text models have a text icon, image models an image one). Picking it shows every machine that runs it, drawn like on the other maps: VRAM, memory, load and GPU temperature, with its state (ready, loading, error, or missing when the machine stopped listing it), the device it runs on and the transcriptions it is doing now. An administrator takes it off the air with the same **Undeploy** button as the other models, after a confirmation naming the machines; the file stays on disk.

## What an administrator can do here

:::steps
### Pick the model on screen
Drag the dotted background to move the map anywhere, past any edge, and drop it where it reads best; a card also goes wherever you drop it; the mouse wheel or a trackpad pinch zooms around the pointer, as on the Deploy map. The model chip at the top of the map chooses which deployment is drawn. Add, Undeploy and the properties panel follow that model.
### Add a machine
**Add** puts one more machine into the deployment; the dialog lists what the chosen machine already has on disk. When the machine has a vision projector for the model, a switch lets it read images; it starts on when the deployment already does.
### Undeploy
**Undeploy** takes the model out of service on every machine of the list it shows first.
### Follow the console
The **Cluster console** at the bottom opens upwards with the process and engine logs of the machines, live. It needs no plugin; turn on the collection in Administrative preferences. The Logs plugin keeps the history in Deployment Logs.
:::

:::note A machine in several networks
A machine that joined other networks shows a **Network** row under the stats bar, one button per network. Each button names the role this machine holds there. Pick one to see that network's Dashboard: read-only where this machine works or visits, and the full admin Dashboard (Details, Add, Undeploy) where that network made it a secondary admin.
:::

:::warn Other profiles see less
A worker or a visitor sees only the Flow, with this machine's own model, slice and requests. A model this machine does not serve shows in the map's bar only when the admin opens the network's deployments to its role; the other machines of that deployment are then drawn by name, layers and whether they are ready, since their hardware is shared only with the network's admins, and a change the admin saves (privacy, who sees the deployments, whether workers may use the models) shows here within a few seconds. The Details view, Add and Undeploy belong to the administrator, and the node refuses those actions to anyone else whatever the screen shows.
:::

:::deep docs/subsystems/web-ui.md
Every panel of the interface
:::

:::deep apps/frontend/src/routes/AGENTS.md
How the Dashboard reads the cluster
:::
