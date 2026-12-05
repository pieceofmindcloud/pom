//! Commercial model providers (OpenAI, Anthropic, ...) next to the POM
//! network's models: per-owner API keys sealed with the node key, their
//! models as `<model>@<provider>` in `/v1/models`, requests sent from this
//! node only and never logged, and a fallback model for when POM serves
//! none. Spec: `docs/superpowers/specs/2026-12-03-model-providers-design.md`.

pub(crate) mod catalog;
pub(crate) mod models;
pub(crate) mod proxy;
pub(crate) mod store;

pub(crate) use catalog::{provider, ProviderInfo, PROVIDERS};
pub(crate) use store::{ProviderEntry, ProviderStore};

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a provider's model list is reused.
const MODELS_TTL: Duration = Duration::from_secs(10 * 60);
/// How long a failed listing is remembered before the provider is asked again.
pub(crate) const FAILED_TTL: Duration = Duration::from_secs(60);
/// The longest a model listing may take: `/v1/models` waits for it.
const LIST_TIMEOUT: Duration = Duration::from_secs(3);
/// The longest silence from a provider while it answers a chat request.
const READ_TIMEOUT: Duration = Duration::from_secs(120);

fn http_client(read_timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(read_timeout)
        .build()
        .unwrap_or_default()
}

/// The node's providers: the store, the HTTP client and the model cache.
pub(crate) struct Providers {
    pub(crate) store: ProviderStore,
    pub(crate) http: reqwest::Client,
    /// `(owner, code)` -> until when the entry holds and the provider's
    /// model names (after a failure: the last list it had).
    pub(crate) cache: Mutex<HashMap<(String, &'static str), (Instant, Vec<String>)>>,
    /// Tests point a provider at a fake server.
    base_overrides: Mutex<HashMap<&'static str, String>>,
    pub(crate) ttl: Duration,
    pub(crate) list_timeout: Duration,
}

impl Providers {
    /// The store keyed by the node identity (`authority_signing_key`).
    pub(crate) fn new(db: Arc<crate::db::PomDb>, node_key: &ed25519_dalek::SigningKey) -> Self {
        let secrets = crate::provider_secrets::ProviderSecrets::from_seed(&node_key.to_bytes());
        Self {
            store: ProviderStore::new(db, secrets),
            http: http_client(READ_TIMEOUT),
            cache: Mutex::new(HashMap::new()),
            base_overrides: Mutex::new(HashMap::new()),
            ttl: MODELS_TTL,
            list_timeout: LIST_TIMEOUT,
        }
    }

    /// The same, with another chat read timeout (tests).
    #[cfg(test)]
    pub(crate) fn with_read_timeout(mut self, timeout: Duration) -> Self {
        self.http = http_client(timeout);
        self
    }

    /// The provider's API base, or a test's fake server.
    pub(crate) fn base_url(&self, info: &ProviderInfo) -> String {
        self.base_overrides
            .lock()
            .ok()
            .and_then(|o| o.get(info.code).cloned())
            .unwrap_or_else(|| info.base_url.to_owned())
    }

    #[cfg(test)]
    pub(crate) fn override_base_url(&self, code: &str, url: &str) {
        let info = provider(code).expect("a catalog provider");
        self.base_overrides
            .lock()
            .unwrap()
            .insert(info.code, url.to_owned());
    }

    /// The owner's fallback model, only while its provider still has a key.
    pub(crate) fn fallback_for(&self, owner: &str) -> Option<(String, &'static ProviderInfo)> {
        let id = self.store.fallback(owner)?;
        let (model, info) = split_id(&id)?;
        self.store.key(owner, info.code)?;
        Some((model.to_owned(), info))
    }

    /// Drops the cached list, after a key is saved or removed.
    pub(crate) fn forget(&self, owner: &str, code: &str) {
        if let Some(info) = provider(code) {
            if let Ok(mut cache) = self.cache.lock() {
                cache.remove(&(owner.to_owned(), info.code));
            }
        }
    }
}

/// Whose providers a request may use: the business pack user's, or the
/// node's (`""`) for every other local caller. A request delegated by
/// another node uses none.
pub(crate) fn owner_of(caller: &crate::reqlog::Caller, delegated: bool) -> Option<String> {
    if delegated {
        return None;
    }
    Some(caller.user_id.clone().unwrap_or_default())
}

/// `"<model>@<code>"` for a catalog provider -> the model and the provider.
/// The last `@` splits, so a model name may itself hold one.
pub(crate) fn split_id(id: &str) -> Option<(&str, &'static ProviderInfo)> {
    let (model, code) = id.rsplit_once('@')?;
    if model.is_empty() {
        return None;
    }
    Some((model, provider(code)?))
}
