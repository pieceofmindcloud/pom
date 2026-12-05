# Model providers - design

Date: 2026-12-03. Status: approved approach (in the node), design for review.

## Intent

A node's owner wants the models of commercial AI providers (OpenAI,
Anthropic, xAI, ...) next to the models the POM network serves, everywhere
POM lists models: the Chat, the harness's `/model` (pi, OpenCode, Goose read
the node's `/v1/models`), plugins and outside apps on `/v1`. They bring
their own API keys. When the POM network serves no model at all, their
requests should still be answered, by a fallback model they choose.

A node is its owner's machine: the owner already controls it (they can
change its admin password), so whatever runs on the node - the Chat, the
harness, plugins, the node's API keys - acts as that owner and uses the
owner's provider keys. With the logs plugin's business pack and its OAuth
sign-in, several people use one node; each of them then keeps their own
provider keys.

## Goals

- Settings -> **Providers**: one card per provider with the key, "Get a key"
  link, save and remove. The same twelve providers as OpenMausBot.
- `GET /v1/models` lists `<model>@<provider>` for every provider with a key
  (e.g. `gpt-5@openai`, `claude-sonnet-4-5@anthropic`), beside the POM
  models (`<model>` / `<model>@<network>`).
- `POST /v1/chat/completions` for a `@<provider>` model is sent by this
  node, directly to the provider, with the caller's key. Streaming and tool
  calls pass through. `/v1/responses` and `/v1/messages` get the same where
  they already reduce to a chat completion inside the node (builder: verify
  each; one that does not is a follow-up, not part of this change).
- A **fallback model** (any `<model>@<provider>` the owner has): when no POM
  model is being served, a request for a POM model or for no model goes to
  it. The response's `model` names the model that answered.
- Business pack users (`Caller.user_id` set) have their own keys and fallback,
  edited on the same screen while signed in as themselves.

## Non-goals

- Subscriptions (Claude Pro/Max, ChatGPT) instead of keys. Anthropic's terms
  do not allow a Claude subscription in third-party apps; dropped.
- Sharing provider models with other nodes. A provider request never leaves
  through the POM network, is never announced, never delegated.
- Billing provider usage in POM credits or budgets.
- Images, audio, embeddings through providers (chat only, for now).

## Anti-goals

- A request that reaches this node from another node (delegated, a network
  member's) using this node's keys.
- One person's key used for, or visible to, another person.
- Silently replacing a POM model while the network serves models (the
  fallback is only for "no POM model at all").
- A key ever returned by an API, written to a log, or readable by a plugin.
- A key stored in clear text, or a provider request recorded anywhere.

## Constraints found in the code

- Model naming today: `resolve_model_and_head` (`backend/openai.rs`) resolves
  `<model>` and `<model>@<network label>`; `/v1/models` lists the same.
- Callers: `backend/reqlog.rs::Caller` carries `user_id` only for business
  pack users (`user_session`); node, operator and plugin keys have none.
- Local secrets live in `pom.db`'s `local_secrets` (the Hugging Face token);
  `pom.db` is outside every plugin sandbox.
- A delegated request (`delegation::Delegated`) is marked before it reaches
  the handlers.

## Approaches

1. **In the node (chosen).** Keys in `pom.db` by owner; `/v1/models` adds
   provider models; the chat handler sends `@<provider>` requests to the
   provider; fallback at the same decision point. Only way that keeps
   providers local and per user, and every client sees the models unchanged.
2. A `pom-plugin-providers` plugin serving the models as an inference
   service. Rejected: plugin inference services are network deployments
   that can be announced to other nodes, the plugin never learns which user
   made a request, and the fallback would still need the node.

## Design

### Providers (built-in table, `crates/node/src/providers.rs`)

| code | name | OpenAI-compatible base URL | get a key |
|---|---|---|---|
| openai | OpenAI | https://api.openai.com/v1 | https://platform.openai.com/api-keys |
| anthropic | Anthropic | https://api.anthropic.com/v1 (OpenAI SDK compatibility) | https://console.anthropic.com/settings/keys |
| xai | xAI | https://api.x.ai/v1 | https://console.x.ai |
| openrouter | OpenRouter | https://openrouter.ai/api/v1 | https://openrouter.ai/keys |
| mistral | Mistral | https://api.mistral.ai/v1 | https://console.mistral.ai/api-keys |
| cerebras | Cerebras | https://api.cerebras.ai/v1 | https://cloud.cerebras.ai |
| groq | Groq | https://api.groq.com/openai/v1 | https://console.groq.com/keys |
| greenference | Greenference | https://llm.eu.greenference.com/v1 | (builder: from Greenference's site) |
| modelgo | ModelGo | https://api.modelgo.ai/v1 | (console, API Keys) |
| meta | Meta Model API | https://api.meta.ai/v1 | (builder: Meta's developer site) |
| deepseek | DeepSeek | https://api.deepseek.com/v1 | https://platform.deepseek.com/api_keys |
| opencode | OpenCode (Zen/Go) | builder: verify (OpenCode Zen's OpenAI-compatible URL) | https://opencode.ai |

Endpoints come from OpenMausBot's own drivers (`openmausbot` npm package).
All are reached through their OpenAI-compatible chat API, so one client
covers all; Anthropic's compatibility layer lacks some features (e.g.
prompt caching control) - acceptable for a first version, a native
Anthropic path can come later.

### Storage

`pom.db`, new table `provider_keys(owner TEXT, provider TEXT, api_key TEXT,
updated_at TEXT, PRIMARY KEY(owner, provider))` and
`provider_settings(owner TEXT PRIMARY KEY, fallback_model TEXT)`. `owner` is
`""` for the node owner, the `user_id` for a business pack user. Never
returned: reads give `{provider, configured, last4, updated_at}` (`last4`
stored beside the ciphertext so listing never decrypts).

**Encryption with the node's own key** (`crates/node/src/provider_secrets.rs`):

- Key: `SHA-256("pom/provider-keys/v1" || node Ed25519 seed)` from
  `.pom-node.key` (the seed is 32 uniform bytes, so a domain-separated hash
  is enough; no new dependency). Derived once at start, kept in memory only.
- Cipher: XChaCha20-Poly1305 (`chacha20poly1305`, already a dependency),
  random 24-byte nonce per write, associated data `owner \0 provider` so a
  ciphertext copied to another row or owner fails to open.
- Stored text: `v1:` + base64(nonce || ciphertext). The prefix leaves room
  for a later scheme.
- A key that fails to open (the node's identity was replaced, the row was
  tampered with) reads as not configured with `needs_reentry: true`; the
  screen asks to paste it again. Never an error that stops the node.

### Who a request belongs to

- `Caller.user_id = Some(id)` -> owner `id`.
- Any other local caller (operator session, node API keys, plugin keys, the
  Chat) -> owner `""`.
- A delegated request or one from another node -> no providers at all: a
  `@<provider>` model is `model_not_found`, the fallback never applies.

### API (node, admin or signed-in user, scoped to the caller's owner)

- `GET /api/providers` -> the twelve providers with `configured`, `last4`,
  `docs_url`, and `fallback_model`.
- `PUT /api/providers/{code}` `{api_key}` -> checks the key with the
  provider's `GET /models` (refuses with the provider's error if it fails),
  saves, refreshes that owner's model cache.
- `DELETE /api/providers/{code}`.
- `PUT /api/providers/fallback` `{model: "<model>@<provider>" | null}`.

### Models

Per owner and provider, `GET <base>/models` with the key, cached 10 minutes
in memory (refreshed on save; a failure keeps the last list and logs it).
`/v1/models` appends `{id: "<model>@<provider>", owned_by: "<provider>",
pom: {kind: "provider", provider}}` for the caller's owner. OpenRouter lists
hundreds: list them all (clients already handle long lists).

Name resolution order in `resolve_model_and_head`: an id ending in
`@<provider code>` where the owner has that key is a provider model; else
today's rules. A network whose label equals a provider code is still
reachable as `<model>@<label> (<short id>)` (labels already disambiguate);
builder's call, noted.

### Sending

`backend/providers_proxy.rs`: rewrite `model` to the provider's id, set
`Authorization: Bearer <key>` (Anthropic: `x-api-key` plus `anthropic-version`
if its compatibility layer needs them), POST to `<base>/chat/completions`,
stream the body back unchanged (SSE), map the upstream status and error
into POM's error shape. Strip POM-only fields (`x_pom`). Timeouts as for POM
backends.

**Not logged.** A provider request never enters the request log (`reqlog`),
the logs plugin's API, telemetry or credits: no prompt, no answer, no
record of the call. Only failures to reach the provider are logged by the
node's tracing, with the provider code and status, never the key or body.

### Fallback (option 1)

At the chat handler, before `resolve_model_and_head` refuses: if the
requested model is a POM model (no `@<provider>`) or absent, and **no POM
model is served at all** (own network and memberships list no ready model,
the same set `/v1/models` lists today), and the owner has a fallback, send
the request to the fallback. The response's `model` is the fallback id and
a header `x-pom-fallback: <fallback id>` marks it. If POM serves any model,
nothing changes (a missing model is still `model_not_found`).

### Screens

Settings -> **Providers** (`/config/providers`, `routes/Providers.tsx`):
title "Provedores de IA" and subtitle; one card per provider (name, one-line
description from the list the operator pasted, key field, "Obter uma chave"
link, Salvar; when saved: "•••• last4", Trocar, Remover; an inline error
from the key check). Below: **Modelo de fallback**, a select of the
`@<provider>` models the owner has, plus "Nenhum". Same page for a business
pack user, showing their own. Strings in `messages.csv` (en, pt-BR).

```
Provedores de IA
Chaves para os modelos que você usa no POM. Só este nó usa estas chaves.
┌──────────────────────────────────────────────┐
│ OpenAI    Modelos da OpenAI        •••• 9f2c │
│                              [Trocar][Remover]│
├──────────────────────────────────────────────┤
│ Anthropic Modelos do Claude, por token        │
│ [ Cole sua chave           ] [Salvar]         │
│ Obter uma chave ↗                             │
└──────────────────────────────────────────────┘
Modelo de fallback  [ claude-sonnet-4-5@anthropic ▾ ]
Usado quando a rede POM não serve nenhum modelo.
```

Model pickers (Chat, deploy screens that list `/v1/models`) show provider
models in a group of their own, labelled by provider.

### Harness

No change needed: pi/OpenCode/Goose read `/v1/models` through the plugin's
key (owner `""`). Verify the `/model` list shows `@<provider>` ids.

## Calls made without the operator (check these)

- Fallback and provider keys are per owner (node, or business pack user).
- A network whose label equals a provider code stays reachable by its
  disambiguated label; provider codes win for `<model>@<code>`.
- Keys encrypted with a key derived from the node's identity key.
- Saving a key checks it against the provider's `/models` first.
- Model lists cached 10 minutes per owner and provider.
- Anthropic through its OpenAI compatibility layer in this first version.

## Left to the builder

- Exact key URLs for Greenference, Meta, OpenCode, and OpenCode's base URL.
- Whether Anthropic's compatibility layer needs `anthropic-version`.
- Tests: resolution order, owner scoping (node vs user vs delegated),
  fallback only when no POM model, key never in responses/logs, proxy
  streaming with a fake upstream.
- Docs: `docs/subsystems/` page for providers; the guide page for the new
  settings screen (en, pt-BR).
