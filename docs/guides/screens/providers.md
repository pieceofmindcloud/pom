---
id: screen-providers
label: Providers
summary: API keys of commercial model providers and the fallback model
title: AI providers
route: /config/providers
order: 283
---

:::lead
Providers is where you add your own API keys for commercial model providers: OpenAI, Anthropic, xAI, OpenRouter, Mistral, Cerebras, Groq, Greenference, ModelGo, Meta, DeepSeek and OpenCode. Their models then appear beside the POM network's models, named `model@provider` (for example `gpt-5@openai`), in the Chat, in the coding agents' model list and in every app that reads this node's `/v1/models`. Only this node uses these keys: requests go from this machine straight to the provider, other machines of the network never reach them, and nothing about those requests is logged.
:::

:::steps
### Add a key
Paste the key in the provider's card and press **Save**. POM checks it with the provider first; a key the provider refuses is not saved and the card shows why. **Get a key** opens the provider's page where keys are made.
### See what is saved
A saved key shows only its last four characters. **Change** pastes a new one; **Remove** forgets it.
### Pick a fallback model
**Fallback model** is used when the POM network serves no model at all: a request for a POM model, or for none, goes to it instead of failing. While POM serves any model, nothing changes.
:::

:::note
The keys are stored encrypted with this machine's identity key. If the machine's identity is replaced, the saved keys can no longer be read and each card asks to paste the key again. A person signed in to this node with their own account (the logs plugin's business pack) sees and edits only their own keys here.
:::

:::deep docs/subsystems/providers.md
How providers work: owners, encryption, routing and the fallback
:::
