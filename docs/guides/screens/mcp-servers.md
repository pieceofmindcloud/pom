---
id: screen-mcp-servers
label: MCP servers
summary: Remote MCP servers whose tools the Chat and the agents use
title: MCP servers
route: /config/mcp-servers
order: 284
---

:::lead
MCP servers is where you add remote MCP servers by their address. Their tools then reach the Chat, the coding agents and every plugin agent of this machine, with nothing to set up in each of them: POM calls the server for them. Each server shows up as one more tool group, named `mcp-` and the server's id, beside the plugins.
:::

:::steps
### Add a server
Give it a name and the server's MCP address (for example `https://example.com/mcp`). If the server asks for a key, put it in a header, usually **Authorization** with `Bearer` and the key. Press **Add server**: POM connects first, and a server that does not answer is not saved.
### See what it offers
Each server shows how many tools it has, or why the last attempt failed; **See the tools** lists them with what each one does. **Test** connects again now.
### See this node's own MCP
The first panel is POM's own MCP: its address and every tool it offers, the built-in ones, each plugin's and each server's. **Connect a pi agent** explains how to point a pi agent at it.
### Change or remove
**Change** edits the name, address or whether it is enabled; the saved headers stay unless you replace them. **Remove** forgets the server.
:::

:::note
You can also ask the Chat to register an MCP server, giving its address. Only you, at this machine's panel, can add or remove servers: agents and plugins can use the tools but cannot register a server. Header values are stored encrypted with this machine's identity and are never shown again.
:::

:::deep docs/subsystems/mcp-servers.md
How remote MCP servers, the web tools and the file viewer work
:::
