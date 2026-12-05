//! The models each provider lists for an owner's key, as
//! `<model>@<provider>` ids, cached for ten minutes per owner and provider.

use super::{Providers, PROVIDERS};
use std::time::Instant;

impl Providers {
    /// The ids `<model>@<code>` of every provider this owner has a key for,
    /// the providers asked together.
    pub(crate) async fn models(&self, owner: &str) -> Vec<String> {
        let keyed: Vec<_> = PROVIDERS
            .iter()
            .filter_map(|info| self.store.key(owner, info.code).map(|key| (info, key)))
            .collect();
        let lists = futures::future::join_all(
            keyed
                .iter()
                .map(|(info, key)| self.provider_models(owner, info, key)),
        )
        .await;
        keyed
            .iter()
            .zip(lists)
            .flat_map(|((info, _), list)| {
                list.into_iter().map(move |m| format!("{m}@{}", info.code))
            })
            .collect()
    }

    /// One provider's model names: the cache while it holds, else a fetch.
    /// A failed fetch keeps the last list it had and is remembered for
    /// `FAILED_TTL`, so a provider that is down is not asked on every call.
    pub(crate) async fn provider_models(
        &self,
        owner: &str,
        info: &'static super::ProviderInfo,
        key: &str,
    ) -> Vec<String> {
        let slot = (owner.to_owned(), info.code);
        let cached = self.cache.lock().ok().and_then(|c| c.get(&slot).cloned());
        if let Some((until, list)) = &cached {
            if Instant::now() < *until {
                return list.clone();
            }
        }
        let (list, holds) = match self.fetch_models(info, key).await {
            Ok(list) => (list, self.ttl),
            Err(error) => {
                tracing::warn!(
                    provider = info.code,
                    "could not list the provider's models: {error}"
                );
                (
                    cached.map(|(_, list)| list).unwrap_or_default(),
                    super::FAILED_TTL,
                )
            }
        };
        if let Ok(mut cache) = self.cache.lock() {
            cache.insert(slot, (Instant::now() + holds, list.clone()));
        }
        list
    }

    /// `GET <base>/models` with the key. The error says only the status,
    /// never the key or the body.
    pub(crate) async fn fetch_models(
        &self,
        info: &super::ProviderInfo,
        key: &str,
    ) -> Result<Vec<String>, String> {
        let response = self
            .http
            .get(format!("{}/models", self.base_url(info)))
            .bearer_auth(key)
            .timeout(self.list_timeout)
            .send()
            .await
            .map_err(|_| "unreachable".to_owned())?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("HTTP {}", status.as_u16()));
        }
        let body: serde_json::Value = response.json().await.map_err(|_| "not JSON".to_owned())?;
        Ok(body["data"]
            .as_array()
            .map(|data| {
                data.iter()
                    .filter_map(|m| m["id"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A fake provider on loopback: `GET /models` answers `ids` while `ok`
    /// holds, 401 otherwise, and counts the calls and the bearer it saw.
    pub(crate) struct Fake {
        pub url: String,
        pub calls: Arc<AtomicUsize>,
        pub ok: Arc<AtomicBool>,
        pub bearer: Arc<std::sync::Mutex<Option<String>>>,
    }

    pub(crate) async fn fake_models(ids: &[&str]) -> Fake {
        let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        let calls = Arc::new(AtomicUsize::new(0));
        let ok = Arc::new(AtomicBool::new(true));
        let bearer = Arc::new(std::sync::Mutex::new(None));
        let (c, o, b) = (calls.clone(), ok.clone(), bearer.clone());
        let app = axum::Router::new().route(
            "/models",
            axum::routing::get(move |headers: axum::http::HeaderMap| {
                let (c, o, b, ids) = (c.clone(), o.clone(), b.clone(), ids.clone());
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    *b.lock().unwrap() = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    if !o.load(Ordering::SeqCst) {
                        return (axum::http::StatusCode::UNAUTHORIZED, "{}").into_response();
                    }
                    let data: Vec<_> = ids.iter().map(|id| serde_json::json!({"id": id})).collect();
                    axum::Json(serde_json::json!({"object": "list", "data": data})).into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Fake {
            url,
            calls,
            ok,
            bearer,
        }
    }
    use axum::response::IntoResponse;

    pub(crate) fn providers(dir: &tempfile::TempDir) -> Providers {
        let db = Arc::new(crate::db::PomDb::open(dir.path().join("pom.db")).unwrap());
        Providers::new(db, &ed25519_dalek::SigningKey::from_bytes(&[3; 32]))
    }

    #[test]
    fn owner_of_follows_the_caller() {
        let operator = crate::reqlog::Caller::operator();
        assert_eq!(owner_of(&operator, false).as_deref(), Some(""));
        let mut user = crate::reqlog::Caller::operator();
        user.user_id = Some("u1".into());
        assert_eq!(owner_of(&user, false).as_deref(), Some("u1"));
        assert_eq!(
            owner_of(&operator, true),
            None,
            "a delegated request has no providers"
        );
    }

    #[test]
    fn split_id_reads_the_last_at() {
        let (model, info) = split_id("org/model@openrouter").unwrap();
        assert_eq!((model, info.code), ("org/model", "openrouter"));
        assert!(split_id("qwen@ksia").is_none());
        assert!(split_id("gpt-5").is_none());
        let (model, info) = split_id("x@openai@groq").unwrap();
        assert_eq!((model, info.code), ("x@openai", "groq"));
        assert!(split_id("@openai").is_none(), "no model name");
    }

    #[tokio::test]
    async fn models_lists_with_the_provider_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let providers = providers(&dir);
        let fake = fake_models(&["gpt-5", "gpt-5-mini"]).await;
        providers.override_base_url("openai", &fake.url);
        assert!(providers.models("").await.is_empty(), "no key, no models");
        providers.store.save("", "openai", "k").unwrap();
        assert_eq!(
            providers.models("").await,
            ["gpt-5@openai", "gpt-5-mini@openai"]
        );
        assert_eq!(fake.bearer.lock().unwrap().as_deref(), Some("Bearer k"));
        assert!(
            providers.models("u1").await.is_empty(),
            "another owner has no key"
        );
    }

    #[tokio::test]
    async fn the_cache_avoids_a_second_call_within_ten_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let providers = providers(&dir);
        let fake = fake_models(&["m"]).await;
        providers.override_base_url("groq", &fake.url);
        providers.store.save("", "groq", "k").unwrap();
        providers.models("").await;
        providers.models("").await;
        assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
        providers.forget("", "groq");
        providers.models("").await;
        assert_eq!(fake.calls.load(Ordering::SeqCst), 2, "forget refetches");
    }

    #[tokio::test]
    async fn a_failing_provider_keeps_the_last_list() {
        let dir = tempfile::tempdir().unwrap();
        let mut providers = providers(&dir);
        providers.ttl = std::time::Duration::ZERO;
        let fake = fake_models(&["m"]).await;
        providers.override_base_url("groq", &fake.url);
        providers.store.save("", "groq", "k").unwrap();
        assert_eq!(providers.models("").await, ["m@groq"]);
        fake.ok.store(false, Ordering::SeqCst);
        assert_eq!(providers.models("").await, ["m@groq"]);
        assert_eq!(fake.calls.load(Ordering::SeqCst), 2);
    }

    /// A server that accepts connections and never answers.
    pub(crate) async fn silent_server() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                held.push(socket);
            }
        });
        url
    }

    #[tokio::test]
    async fn a_failing_provider_is_not_asked_again_right_away() {
        let dir = tempfile::tempdir().unwrap();
        let providers = providers(&dir);
        let fake = fake_models(&["m"]).await;
        fake.ok.store(false, Ordering::SeqCst);
        providers.override_base_url("groq", &fake.url);
        providers.store.save("", "groq", "k").unwrap();
        assert!(providers.models("").await.is_empty());
        assert!(providers.models("").await.is_empty());
        assert_eq!(
            fake.calls.load(Ordering::SeqCst),
            1,
            "a failure is remembered for a while"
        );
    }

    #[tokio::test]
    async fn a_hanging_provider_does_not_hold_the_list() {
        let dir = tempfile::tempdir().unwrap();
        let mut providers = providers(&dir);
        providers.list_timeout = std::time::Duration::from_millis(200);
        providers.override_base_url("groq", &silent_server().await);
        providers.override_base_url("openai", &silent_server().await);
        providers.store.save("", "groq", "k").unwrap();
        providers.store.save("", "openai", "k").unwrap();
        let started = std::time::Instant::now();
        assert!(providers.models("").await.is_empty());
        assert!(
            started.elapsed() < std::time::Duration::from_millis(350),
            "providers are asked together, briefly"
        );
    }
}
