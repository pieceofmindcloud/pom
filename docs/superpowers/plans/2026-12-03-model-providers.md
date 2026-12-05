# Model providers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Per-owner provider API keys (encrypted with the node key), `<model>@<provider>` models in `/v1/models`, provider requests sent locally and never logged, and a fallback model when POM serves nothing.

**Architecture:** A `providers` module in the node owns the catalog, the encrypted store in `pom.db`, the model cache and the proxy. The `/v1` handlers ask it first for `@<provider>` ids and for the fallback; a Settings screen edits it through `/api/ui/providers`.

**Tech Stack:** Rust (axum, reqwest, rusqlite, chacha20poly1305, sha2), React + TypeScript (vitest).

**Spec:** `docs/superpowers/specs/2026-12-03-model-providers-design.md`

## Global Constraints

- Provider codes: `openai anthropic xai openrouter mistral cerebras groq greenference modelgo meta deepseek opencode`; base URLs exactly as in the spec table.
- Model id format: `<model>@<provider code>`.
- Owner: `""` for the node, `Caller.user_id` for a business pack user; a delegated request (`delegation::Delegated` extension) gets no providers.
- Encryption key: `SHA-256(b"pom/provider-keys/v1" || seed)`, seed = the 32-byte Ed25519 seed of `.pom-node.key`; XChaCha20-Poly1305, random 24-byte nonce, AAD `owner \0 provider`; stored as `v1:` + base64(nonce || ciphertext).
- A provider request never reaches `reqlog`, the logs plugin, telemetry or credits. Tracing on failure: provider code and status only.
- No API response ever carries a key; listings carry `last4`.
- Model list cache: 10 minutes per (owner, provider).
- Additive only (compatibility policy): new tables, new routes, new `/v1/models` entries; nothing existing renamed.
- Docs in English, hyphens not em dashes, no machine names; every touched folder's `AGENTS.md` updated in the same commit.

## Review Focus

- A key pasted with spaces or a trailing newline: trimmed before checking and storing (Task 2 test `save_trims_the_key`).
- A provider down or returning 401 while listing models: `/v1/models` still answers with the POM models and the last cached provider list (Task 3 test `a_failing_provider_keeps_the_last_list`).
- A streamed provider answer cut by the client mid-stream: the upstream request is dropped, nothing panics, nothing logged (Task 4 test `a_client_disconnect_drops_the_upstream`).
- The node identity replaced after keys were saved: listing shows `needs_reentry`, requests to that provider are `model_not_found`, the node starts (Task 1/2 tests).
- A fallback pointing at a provider whose key was removed: the fallback is ignored, the original refusal returned (Task 5 test `a_fallback_without_its_key_is_ignored`).

---

### Task 1: Secret box bound to the node key

**Files:**
- Create: `crates/node/src/provider_secrets.rs` (register in `crates/node/src/main.rs` module list)

**Interfaces:**
- Produces: `pub(crate) struct ProviderSecrets`; `ProviderSecrets::from_seed(seed: &[u8; 32]) -> Self`; `fn seal(&self, owner: &str, provider: &str, plain: &str) -> String`; `fn open(&self, owner: &str, provider: &str, sealed: &str) -> Option<String>` (`None` on any failure).

- [ ] **Step 1: Failing tests** in the module's `#[cfg(test)]`:
  - `sealed_keys_open_with_the_same_seed`: seal then open returns the plain text; the sealed string starts with `"v1:"` and does not contain the plain text.
  - `two_seals_differ`: sealing the same text twice gives different strings (random nonce).
  - `another_seed_cannot_open`: `from_seed(&[2;32])` opens nothing sealed by `from_seed(&[1;32])`.
  - `a_ciphertext_moved_to_another_row_fails`: sealed for `("", "openai")` does not open as `("", "xai")` nor `("u1", "openai")`.
  - `garbage_and_unknown_versions_read_as_none`: `open("", "openai", "v2:abc")`, `"v1:!!"`, `""` all `None`.
- [ ] **Step 2:** `cargo test -p node provider_secrets` - FAIL (missing module).
- [ ] **Step 3:** Implement with `chacha20poly1305::XChaCha20Poly1305`, `sha2::Sha256`, the crate's existing base64 engine.
- [ ] **Step 4:** `cargo test -p node provider_secrets` - PASS.
- [ ] **Step 5:** Commit `providers: secret box keyed by the node identity`.

### Task 2: Catalog and encrypted store

**Files:**
- Create: `crates/node/src/providers/mod.rs`, `crates/node/src/providers/catalog.rs`, `crates/node/src/providers/store.rs`
- Modify: `crates/node/src/backend/db.rs` (schema next to `local_secrets`, ~line 1845)

**Interfaces:**
- Consumes: `ProviderSecrets` (Task 1), `PomDb::with_read/with_write`.
- Produces:
  - `pub(crate) struct ProviderInfo { code: &'static str, name: &'static str, base_url: &'static str, keys_url: &'static str }`, `pub(crate) const PROVIDERS: &[ProviderInfo]`, `fn provider(code: &str) -> Option<&'static ProviderInfo>`.
  - `pub(crate) struct ProviderStore { db: Arc<PomDb>, secrets: ProviderSecrets }` with `fn list(&self, owner: &str) -> Result<Vec<ProviderEntry>>`, `fn key(&self, owner: &str, code: &str) -> Option<String>`, `fn save(&self, owner: &str, code: &str, key: &str) -> Result<()>`, `fn remove(&self, owner: &str, code: &str) -> Result<()>`, `fn fallback(&self, owner: &str) -> Option<String>`, `fn set_fallback(&self, owner: &str, model: Option<&str>) -> Result<()>`.
  - `#[derive(Serialize)] pub(crate) struct ProviderEntry { code, name, keys_url, configured: bool, last4: Option<String>, needs_reentry: bool, updated_at: Option<String> }`.
- Tables: `provider_keys(owner TEXT NOT NULL, provider TEXT NOT NULL, sealed TEXT NOT NULL, last4 TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY(owner, provider))`, `provider_settings(owner TEXT PRIMARY KEY, fallback_model TEXT)`.

- [ ] **Step 1: Failing tests** (`store.rs`, temp `PomDb`):
  - `the_catalog_has_the_twelve_providers`: codes equal the Global Constraints list, in that order.
  - `a_saved_key_is_sealed_in_the_database`: after `save("", "openai", "sk-abcd1234")`, the raw `sealed` column does not contain `sk-abcd1234`; `key("", "openai") == Some("sk-abcd1234")`; `list("")` has `configured: true, last4: Some("1234")`.
  - `save_trims_the_key`: `" sk-x9\n"` stored as `sk-x9`.
  - `owners_do_not_see_each_other`: a key saved for `"u1"` is absent for `""`.
  - `a_key_from_another_identity_needs_reentry`: rows sealed with seed A, read with seed B: `configured: false, needs_reentry: true`, `key` is `None`.
  - `unknown_codes_are_refused`: `save("", "nope", "k")` is `Err`.
  - `fallback_round_trip`: set, read, clear.
- [ ] **Step 2:** `cargo test -p node providers::store` - FAIL.
- [ ] **Step 3:** Implement; descriptions and `keys_url`s from the spec table (Greenference, Meta, OpenCode: their sites' key pages, verified while implementing; OpenCode base URL verified against opencode.ai docs).
- [ ] **Step 4:** PASS.
- [ ] **Step 5:** Commit `providers: catalog and encrypted per-owner store`.

### Task 3: Wiring, owner resolution and `/v1/models`

**Files:**
- Create: `crates/node/src/providers/models.rs`
- Modify: `crates/node/src/backend/gateway/state.rs` (field `pub providers: Arc<crate::providers::Providers>`), `crates/node/src/main.rs:~1976` (build `ProviderSecrets::from_seed(&identity.signing_key.to_bytes())`), `crates/node/src/backend/openai.rs::list_models` (~816)

**Interfaces:**
- Produces:
  - `pub(crate) struct Providers { store: ProviderStore, http: reqwest::Client, cache: Mutex<HashMap<(String, String), (Instant, Vec<String>)>> }`.
  - `pub(crate) fn owner_of(caller: &Caller, delegated: bool) -> Option<String>` (`None` = no providers).
  - `async fn models(&self, owner: &str) -> Vec<String>` (ids already `<model>@<code>`).
  - `fn split_id(id: &str) -> Option<(&str, &'static ProviderInfo)>` (`"gpt-5@openai"` -> `("gpt-5", openai)`; the last `@` splits).
  - Test hook: `Providers::with_base_url_override(code, url)` for fake upstreams.
- `list_models` gains `Option<Extension<delegation::Delegated>>` and appends `{id, object: "model", created, owned_by: code, pom: {kind: "provider", provider: code}}`.

- [ ] **Step 1: Failing tests:**
  - `owner_of`: operator caller -> `Some("")`; caller with `user_id: Some("u1")` -> `Some("u1")`; delegated -> `None`.
  - `split_id`: `"org/model@openrouter"` -> `("org/model", openrouter)`; `"qwen@ksia"` -> `None`; `"x@openai@groq"` -> `("x@openai", groq)`.
  - `models_lists_with_the_provider_suffix` (fake upstream via `gateway::testkit` serving `/models` with `{"data":[{"id":"gpt-5"}]}` and asserting `Authorization: Bearer k`): `["gpt-5@openai"]`.
  - `the_cache_avoids_a_second_call_within_ten_minutes`.
  - `a_failing_provider_keeps_the_last_list`: first call ok, upstream then returns 401 after cache expiry (inject clock): previous list returned.
  - Route test `v1_models_includes_provider_models_for_local_callers_only` (testkit gateway): local key sees `gpt-5@openai`; delegated request does not.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `providers: model ids in /v1/models for the caller's owner`.

### Task 4: Sending to the provider, unlogged

**Files:**
- Create: `crates/node/src/providers/proxy.rs`
- Modify: `crates/node/src/backend/openai.rs::chat_completions` (~903): before `resolve_model_and_head`, when `split_id(model)` matches and `owner_of` gives an owner with that key, return `providers.forward(owner, body).await` and skip everything after (no reqlog entry, no credits, no telemetry).

**Interfaces:**
- Produces: `async fn forward(&self, owner: &str, info: &ProviderInfo, model: &str, body: serde_json::Value) -> Response`.
- Behavior: set `body.model = model`, remove `x_pom`; POST `<base>/chat/completions` with `Authorization: Bearer <key>` (Anthropic additionally `anthropic-version: 2023-06-01` only if its compatibility endpoint needs it, verified); stream=true -> pass the SSE bytes through unchanged with `content-type: text/event-stream`; stream=false -> pass JSON through; upstream 4xx/5xx -> same status with body `{"error":{"message":<upstream message or status text>,"type":"provider_error","code":"provider_<status>"}}`; unreachable -> 502 `provider_unreachable`.

- [ ] **Step 1: Failing tests** (fake upstream):
  - `a_provider_model_is_sent_with_the_owners_key`: upstream receives `model: "gpt-5"`, bearer `k`, no `x_pom`; client gets the upstream JSON.
  - `streaming_is_passed_through_byte_for_byte`.
  - `upstream_errors_keep_their_status`: 401 -> 401 with code `provider_401`.
  - `provider_requests_are_not_logged`: after a call, the testkit's reqlog has no entry.
  - `a_delegated_request_cannot_use_providers`: `model_not_found`.
  - `a_client_disconnect_drops_the_upstream`: drop the client mid-stream; upstream sees the connection closed; no panic.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** Check `/v1/responses` and `/v1/messages`: if either builds a chat completion internally, route `@<provider>` the same way with a test; if not, add an `## Open items` line in `crates/node/src/backend/AGENTS.md`.
- [ ] **Step 6:** Commit `providers: send @provider requests from this node, unlogged`.

### Task 5: Fallback when POM serves no model

**Files:**
- Modify: `crates/node/src/providers/mod.rs` (`async fn fallback_for(&self, owner: &str) -> Option<(String, &'static ProviderInfo)>` - the stored fallback only if its provider still has a key), `crates/node/src/backend/openai.rs::chat_completions`.

**Interfaces:**
- POM-serves-nothing test: `model_ids_from_peers(&state.all_peers().await).is_empty() && remote_model_objects(&state, 0).await.is_empty()`.
- When the request names no `@<provider>` model (or none) and POM serves nothing and `fallback_for` is `Some`: forward to it and add header `x-pom-fallback: <fallback id>`; the upstream's `model` field is left as the provider returns it.

- [ ] **Step 1: Failing tests:**
  - `with_no_pom_model_a_request_goes_to_the_fallback` (header present).
  - `with_a_pom_model_served_nothing_changes`: a missing name is still `model_not_found`.
  - `a_fallback_without_its_key_is_ignored`.
  - `delegated_requests_never_fall_back`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** Commit `providers: fallback model when the POM network serves none`.

### Task 6: Settings API

**Files:**
- Create: `crates/node/src/backend/webui/providers.rs`
- Modify: `crates/node/src/backend/webui/routes/mod.rs` (`RouteRule { prefix: "/api/ui/providers", method: None, scope: RouteScope::LocalOnly }` beside `/api/ui/my-keys`), the router that mounts `/api/ui/my-keys`.

**Interfaces:**
- Owner from the session exactly as `/api/ui/my-keys` resolves its person (operator session -> `""`, signed-in user -> their id).
- `GET /api/ui/providers` -> `{providers: [ProviderEntry], fallback_model: Option<String>, models: [String]}`.
- `PUT /api/ui/providers/{code}` `{api_key}` -> checks with the provider's `/models` (refuses `400 {error: <provider message>}` on failure), saves, clears that cache entry, returns the GET body.
- `DELETE /api/ui/providers/{code}`; `PUT /api/ui/providers-fallback` `{model: string|null}` (must be one of the owner's provider models or null).

- [ ] **Step 1: Failing route tests:** list without keys; save with a fake upstream accepting the key -> `configured`; a rejected key -> 400 and nothing stored; no response body contains the key; another node's request -> refused by `LocalOnly`; fallback must be a listed model.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS.
- [ ] **Step 5:** Update `docs/subsystems/http-api.md` (the routes) and `crates/node/src/backend/AGENTS.md` / `crates/node/src/AGENTS.md` (new modules). Commit `providers: settings routes`.

### Task 7: Providers screen

**Files:**
- Create: `apps/frontend/src/routes/Providers.tsx`, `apps/frontend/src/routes/Providers.test.tsx`, `apps/frontend/src/lib/providers.ts` (API client)
- Modify: `apps/frontend/src/App.tsx` (route `/config/providers` beside `/config/my-keys`), `apps/frontend/src/components/nav.ts` (settings entry), `apps/frontend/src/lib/access.ts` (`/config/providers` open to the node operator and signed-in users), `apps/frontend/src/i18n/messages.csv` (en, pt-BR; pt-BR copy as the operator pasted: "Provedores de IA", "Cole sua chave", "Obter uma chave", "Salvar", each provider's description)

**Interfaces:**
- Consumes the Task 6 routes.
- Layout as the spec sketch: one card per provider (name, description, key input type=password, Salvar, "Obter uma chave" link with `rel="noreferrer"` to `keys_url`; when configured `•••• last4`, Trocar, Remover; `needs_reentry` shows "Cole a chave de novo"); below, "Modelo de fallback" select of `models` plus "Nenhum".

- [ ] **Step 1: Failing tests:** renders 12 cards from a mocked GET; saving calls PUT with the trimmed key and clears the input; a 400 shows the provider's message on that card; configured shows last4 and never the key; changing the fallback calls the fallback PUT.
- [ ] **Step 2:** `npx vitest run src/routes/Providers.test.tsx` FAIL. **Step 3:** Implement. **Step 4:** PASS, then `npx tsc --noEmit -p .` and the full `npx vitest run`.
- [ ] **Step 5:** Guides: `docs/guides/screens/providers.md` and `providers.pt-BR.md`; update `apps/frontend/src/routes/AGENTS.md` and `docs/subsystems/web-ui.md`. Commit `providers: settings screen`.

### Task 8: End-to-end check and docs

- [ ] **Step 1:** New `docs/subsystems/providers.md` (what, owners, encryption, no logging, fallback) and a line for it in the root `AGENTS.md` table.
- [ ] **Step 2:** `cargo test -p node providers` and the frontend suite pass.
- [ ] **Step 3:** With a real key on a dev node: `/v1/models` shows `@openai` ids; a chat through `gpt-…@openai` streams; the request log has no entry; the harness's pi `/model` lists them (`withPomProvider` reads `/v1/models`).
- [ ] **Step 4:** Commit `docs: providers subsystem`.
