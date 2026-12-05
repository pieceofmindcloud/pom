# Model providers

A node's owner can add API keys for commercial model providers (OpenAI,
Anthropic, xAI, OpenRouter, Mistral, Cerebras, Groq, Greenference, ModelGo,
Meta, DeepSeek, OpenCode). Their models then sit beside the POM network's
models everywhere POM lists models. Spec:
`docs/superpowers/specs/2026-12-03-model-providers-design.md`.

## Where it lives

- `crates/node/src/provider_secrets.rs` - seals and opens keys.
- `crates/node/src/providers/` - `catalog.rs` (the twelve providers and their
  OpenAI-compatible base URLs), `store.rs` (keys and the fallback in
  `pom.db`), `models.rs` (model lists, asked of every provider together with
  a 3 s limit, cached ten minutes per owner and provider; a failed fetch
  keeps the last list and is not retried for a minute), `proxy.rs` (sending a
  chat request; 120 s at most without a byte from the provider), `mod.rs`
  (`Providers`, `owner_of`, `split_id`, `fallback_for`).
- `crates/node/src/backend/provider_settings.rs` - `/api/ui/providers*`.
- `openai::list_models` and `openai::chat_completions_entry` - the `/v1`
  side.
- `apps/frontend/src/routes/Providers.tsx` - Settings -> Providers.

## Owners

Keys and the fallback belong to an owner: `""` for the node itself, or the
`user_id` of a business pack user (`Caller.user_id`). Every local caller
without a user - the operator's panel and Chat, the node's API keys,
plugins such as the harness - uses the node's. A request delegated by
another node (`delegation::Delegated`) has no owner: it never sees a
provider model, never uses a key and never falls back.

## Keys at rest

Tables `provider_keys(owner, provider, sealed, last4, updated_at)` and
`provider_settings(owner, fallback_model)` in `pom.db`. `sealed` is
`v1:` + base64(nonce || ciphertext) of XChaCha20-Poly1305 with a 24-byte
random nonce and the associated data `owner \0 provider`; the key is
`SHA-256("pom/provider-keys/v1" || Ed25519 seed of .pom-node.key)`, derived
in memory from `GatewayState.authority_signing_key`. A row that does not
open (another identity, a moved or altered row) lists as
`needs_reentry`; nothing fails. Listings carry `last4`, never the key.

## Requests

`/v1/models` appends `<model>@<provider>` entries for the caller's owner
(`pom.kind = "provider"`). `/v1/chat/completions` with such an id goes to
`<base>/chat/completions` with `Authorization: Bearer <key>`, `model`
rewritten and `x_pom` removed, before anything is planned or recorded: no
`reqlog` entry, nothing for the logs plugin, telemetry or credits. The
answer comes back unchanged (JSON or SSE); provider errors keep their
status with the code `provider_<status>`, except a 401/403 (the provider
refused the key), which is a 502 so clients do not take it for their own POM
key; an unreachable or stalled provider is `502 provider_unreachable`. Tracing records only the provider code and status of
a failure. `/v1/messages` does not serve provider models yet
(`backend/AGENTS.md`, open items).

## Fallback

When the own network and every remote membership list no model at all, a
request for a POM model or for none goes to the owner's fallback (if its
provider still has a key), marked by `x-pom-fallback: <id>`. While POM
serves any model a missing name is still `model_not_found`.
