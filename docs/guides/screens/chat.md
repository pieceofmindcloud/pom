---
id: screen-chat
label: Chat
summary: Talk to the model the network serves
title: The Chat
route: /chat
order: 30
---

:::lead
The Chat talks to the model your network serves, through the same OpenAI-compatible route any other app would use. Every answer can show which machines worked on it and how long each step took.
:::

![The model picker with a model of another network chosen, named after that network.](../images/en/chat-network-models.webp)

![The Chat with an empty conversation: the box to write in, the model picker and the inference head picker below it.](../images/en/chat.webp)

## Below the box

:::cards
### Agents
When a plugin of this machine serves an agent (the Goose plugin), the Chat talks to that agent instead of the model directly, with the same box: attachments, `@` plugins, dictation and Think all keep working, and the agent's earlier sessions show in the conversation list. The agent works in the machine's projects folder, shows each tool it runs and asks before doing anything risky; close it in Settings > Services.
### Model
Which model answers. Only models some machine of the network is serving show up here. When this machine is in other networks, their models follow yours, named **network - model**; one whose network cannot be reached right now is greyed out. Asking one of them goes through that network, and it is charged there when that network charges visitors.
### Inference head
When more than one machine holds the first layer, this picker chooses through which one the question enters. **Auto** balances by the queue of each one.
### Think
Shows up only for a model that can think before answering. The choice stays with the conversation until you change it.
### Widgets
On by default. The model may answer with widgets besides text - cards, tables, charts, metrics, steps, tabs, forms and suggestion buttons - drawn right inside the answer. A widget's button sends its message as your next question; a form sends what you filled in. Turning it off saves the few thousand tokens of instructions each message carries; the choice stays with the conversation.
### Pages and files
A file name in an answer opens the file beside the conversation. Every block of HTML code in an answer has a **Preview** button beside copy, which draws the page there without saving anything, and a link to a page that was never saved shows that code instead of an error. To keep a page, ask the model to save it: it writes the file in this machine's workspace, after you confirm.
### Attachments
The clip adds one or more files to the message; images go to models that have vision. A PDF is turned into text before it is sent, and scanned pages are read by OCR, which takes a few seconds per page and can misread a word, so that attachment shows an OCR mark. A PDF can have up to 100 MB, 1000 pages and 100 scanned pages.
### Files beside the chat
When an answer names a file of this machine's workspace, like `snake.html` or a report PDF, the name is a link: clicking it opens the file in a panel beside the conversation, a web page running, a PDF or an image shown. The top bar reloads it after the agent changes it, opens it in a new tab, widens the panel or closes it. A web page runs closed off from the panel: it cannot use your session.
### Internet and MCP servers
The model can search the web and read pages by itself. Tell it to register an MCP server, with its address, and its tools join the Chat and every agent of the machine; see Settings > MCP servers.
:::

## Generating images

When the network serves an image model, a **Generate image** menu appears below the box. In **Automatic** (the default) just ask for a picture: the model writes a detailed prompt from the conversation and makes the image, and **Prompt** under the images shows what it wrote. **Always image** sends every message straight to the workflow, and **Text only** never makes images. The same menu picks the workflow - each image model offers a ready text-to-image one, and an administrator can publish any ComfyUI workflow with **PoM > Publish to Chat**. While it works the answer shows the pieces coming together with the step, then the images as thumbnails. A click opens one full size with **Download**. The same menu picks the image size. Attach an image to the message to use it as the base: the new image starts from it (with the ready workflow, or a published one that takes an image). The images are copied to this node and kept in `.comfyui/images` inside the workspace, named by their content, so they stay when the machine that made them goes away; the conversation keeps only that name. **Text answer** goes back to the language model.

An administrator who publishes a ComfyUI workflow chooses which of its inputs the Chat fills (a text, a number, a switch, a list of options, an image) and writes what it does. Each such workflow becomes a function: in **Automatic** the model calls it when the conversation asks for it, filling the values itself, and under **Functions** in the same menu **Run...** opens a form with a field per input, already set to the workflow's values. A workflow can make images, video or audio; video and audio play in the answer with **Download**. The same functions work through the API with any key of this node, for programs that call tools themselves.

## Plugin tools

Type **@** in the box to list this machine's plugins that offer tools (the harness, for example) and pick one: it shows as a chip above the box, the conversation remembers it, and the model can use that plugin's tools while it answers. The X on the chip takes it out. Without a pick the model only sees the tools that list and open plugins, so it can still ask for one by itself. A tool that can change or delete something asks you first in a card above the box, inside the conversation: the arguments are folded to one line and open in a box that scrolls, so a long command never hides the buttons. **Run** runs it, **Deny** tells the model you said no, and **Always allow** turns on **Auto-approve** and runs it. The **Auto-approve** button in the title bar (kept in this browser) runs those tools without asking, allows a coding agent's permission requests and approves a plugin's command approvals as they arrive (Hermes Agent asking to run a command shows as one short "approved automatically" line you can open to see the command, and nothing at all in **Calm mode**; the model is not told about these approvals, so it does not ask you to authorize them, and the bell does not pop up for them); a plugin's question with other answers still waits for you. Turn it off to be asked again. Each tool the model called shows under the answer, folded, with what it sent and what came back. While a plugin is in the conversation, the events it publishes (an agent that finished, for example) show as cards in the conversation. The Chat talks to its own node with your panel session; plugin confirmations with buttons still arrive in the bell.

## After an answer

Each answer carries a short line with the time to the first token and the speed of the generation. Opening it shows the full telemetry: the machines of the path, the network time between them, how long each hop took and the format of the hidden state that crossed the network. A thought, when the model thinks, stays closed above the answer and opens on a click.

:::note When the Chat shows a missing piece
No machine of the network is serving a model yet. An administrator sees the three steps that are missing - download a model, deploy it, talk - and where each one is done. A machine that has just joined a network sees "Connecting" until the network lets it in.
:::

:::note Enter sends
Enter sends the message, Shift+Enter starts a new line. Conversations stay on the left, in this browser.
:::

:::deep docs/subsystems/inference.md
What happens to a question between the gateway and the last machine
:::
