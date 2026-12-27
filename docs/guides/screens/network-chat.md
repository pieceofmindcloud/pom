---
id: screen-network-chat
label: Network Chat
summary: Talk to the people of the machines in your network
title: The Network Chat
route: /network-chat
order: 40
---

:::lead
The Network Chat is a conversation between the machines of the network, not with a model: the people operating each machine write here, and files can go along. On the right, who is online.
:::

![The Network Chat, with the messages in the middle and the machines online on the right.](../images/en/network-chat.webp)

:::cards
### Network
The room every member of the network reads. Messages and files travel over the network itself, and the principal machine validates them.
### Lobby
The administrator's room with the machines that are asking to join. Each candidate has a thread of its own, with **Approve** and **Decline** above the messages. It shows only when the network keeps its lobby open.
:::

:::note Low priority on purpose
Chat traffic yields to inference: a message never slows a question being answered.
:::

:::note Unread messages
Network Chat is a tab of the Networks screen. The Networks menu entry, its dock icon and the tab count the messages you have not read (the lobby included, for an admin); opening the tab marks them as read.

On a machine that joined other networks, a row of buttons under the header picks whose Chat you read, your own network first, each with the role you hold there, as on the Dashboard and the Deploy screen. Another network's Chat has the main room only.
:::

:::deep docs/subsystems/p2p-network.md
How the chat travels between machines
:::
