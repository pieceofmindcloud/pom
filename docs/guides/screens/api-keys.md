---
id: screen-api-keys
label: API keys
summary: The tokens your apps and harnesses use to call this node
title: API keys
route: /config/keys/api
order: 280
---

:::lead
API keys are the tokens an app, a harness or a coding agent uses to call this node's OpenAI- and Anthropic-compatible routes. One token per tool or person makes every request show up attributed to it in the Logs. A token works on this machine only and reaches the models of your own network and of every network this machine joined.
:::

![API keys: the list of tokens with when each was created, for which machine, for what purpose, and its hint.](../images/en/api-keys.webp)

:::steps
### Create a token
**Create token**, with a purpose that tells you later what it is for.
### Copy it once
The secret appears only once, in the window right after creation. The list keeps only a hint of it.
### Use it
Point the app at `http://<node>:8080/v1` and give it the token, as Bearer or as `x-api-key`.
:::

:::note Plugin tools are a separate permission
A new token only calls the models. Tick **Can call this machine's plugin tools** when creating it to let a harness run the tools of this machine's plugins at `/mcp`, with this machine's data; such tokens carry a *plugin tools* badge. For a token that already exists, use the **Plugin tools** checkbox on its row to turn the permission on or off at any time. Leave it off for a token you hand to someone only to use the models. The panel's own Chat reaches the tools with your panel session, and no other machine can call them.
:::

:::note A key never leaves its node
A token is valid only on the node that minted it, and it survives a change of network. The other machines accept the work because the gateway is a member, not because of the client's key.
:::

:::diagram api
The client calls any gateway with an API key; the answer comes back with x_pom.source telling which machines worked.
:::

:::deep docs/subsystems/http-api.md
Every route and how it authenticates
:::
