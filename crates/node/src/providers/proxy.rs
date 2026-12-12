//! Sends a chat request for `<model>@<provider>` from this node straight to
//! the provider, with the owner's key, and hands its answer back unchanged:
//! JSON, or the SSE stream byte for byte. Nothing is logged but a failure's
//! provider and status.

use super::{ProviderInfo, Providers};
use axum::{
    body::Body,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

/// The request fields of OpenAI's Chat Completions that a provider is sent.
/// Every other field of the request is POM's and stays on this node.
const CHAT_COMPLETIONS_PARAMETERS: &[&str] = &[
    "model",
    "messages",
    "stream",
    "stream_options",
    "temperature",
    "top_p",
    "n",
    "stop",
    "max_tokens",
    "max_completion_tokens",
    "presence_penalty",
    "frequency_penalty",
    "logit_bias",
    "logprobs",
    "top_logprobs",
    "seed",
    "user",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "response_format",
    "reasoning_effort",
    "modalities",
    "audio",
    "prediction",
    "service_tier",
    "verbosity",
    "web_search_options",
];

/// POM's error shape for a provider failure.
fn provider_error(status: StatusCode, code: String, message: String) -> Response {
    (
        status,
        Json(json!({"error": {"message": message, "type": "provider_error", "code": code}})),
    )
        .into_response()
}

impl Providers {
    /// Sends `body` to `info` as `model` with `owner`'s key. The caller
    /// checked that the key exists; a key removed meanwhile is a 404.
    pub(crate) async fn forward(
        &self,
        owner: &str,
        info: &'static ProviderInfo,
        model: &str,
        mut body: serde_json::Value,
    ) -> Response {
        let Some(key) = self.store.key(owner, info.code) else {
            return provider_error(
                StatusCode::NOT_FOUND,
                "model_not_found".into(),
                format!("no {} key is saved on this node", info.name),
            );
        };
        if let Some(fields) = body.as_object_mut() {
            // Only the Chat Completions parameters: POM's own fields (`session`,
            // `thinking_enabled`, `x_pom`...) are refused by the providers as
            // unknown arguments.
            fields.retain(|name, _| CHAT_COMPLETIONS_PARAMETERS.contains(&name.as_str()));
            fields.insert("model".into(), json!(model));
            // OpenAI refuses `max_tokens` on its newer models ("Use
            // 'max_completion_tokens' instead"), and takes the new name on all
            // of them. The other providers' compatible APIs keep `max_tokens`.
            if info.code == "openai" {
                if let Some(limit) = fields.remove("max_tokens") {
                    fields.entry("max_completion_tokens").or_insert(limit);
                }
            }
            // A model's thinking passed back on its earlier turns
            // (`reasoning_content`, which DeepSeek requires) is an unknown
            // message field to OpenAI's and Anthropic's strict APIs.
            if matches!(info.code, "openai" | "anthropic") {
                if let Some(messages) = fields.get_mut("messages").and_then(|m| m.as_array_mut()) {
                    for message in messages {
                        if let Some(message) = message.as_object_mut() {
                            message.remove("reasoning_content");
                        }
                    }
                }
            }
        }
        let sent = self
            .http
            .post(format!("{}/chat/completions", self.base_url(info)))
            .bearer_auth(&key)
            .json(&body)
            .send()
            .await;
        let upstream = match sent {
            Ok(upstream) => upstream,
            Err(_) => {
                tracing::warn!(provider = info.code, "the provider could not be reached");
                return provider_error(
                    StatusCode::BAD_GATEWAY,
                    "provider_unreachable".into(),
                    format!("{} could not be reached", info.name),
                );
            }
        };
        let status =
            StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        if !status.is_success() {
            tracing::warn!(
                provider = info.code,
                status = status.as_u16(),
                "the provider refused a request"
            );
            let detail: serde_json::Value = upstream.json().await.unwrap_or_default();
            let message = detail["error"]["message"]
                .as_str()
                .or_else(|| detail["message"].as_str())
                .map(str::to_owned)
                .unwrap_or_else(|| status.canonical_reason().unwrap_or("error").to_owned());
            // A provider's 401/403 is about the provider key, not the
            // caller's POM key: OpenAI clients read a 401 as their own key
            // refused, so it reaches them as a bad gateway. Its 402 is the
            // provider account's credits, not the caller's on this network.
            let shown = if matches!(status.as_u16(), 401 | 402 | 403) {
                StatusCode::BAD_GATEWAY
            } else {
                status
            };
            return provider_error(shown, format!("provider_{}", status.as_u16()), message);
        }
        let content_type = upstream
            .headers()
            .get(header::CONTENT_TYPE)
            .cloned()
            .unwrap_or_else(|| header::HeaderValue::from_static("application/json"));
        // The body streams as it arrives; when the client leaves, axum drops
        // it and the upstream connection with it.
        let mut response = Response::new(Body::from_stream(upstream.bytes_stream()));
        *response.status_mut() = status;
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, content_type);
        response
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::*;
    use axum::response::IntoResponse;
    use std::sync::atomic::{AtomicBool, Ordering};

    pub(crate) const SSE: &str =
        "data: {\"choices\":[{\"delta\":{\"content\":\"Oi\"}}]}\n\ndata: [DONE]\n\n";

    /// A fake provider: `POST /chat/completions` records the body and the
    /// bearer, answers `status` with a JSON body, or the SSE above for a
    /// streamed request.
    pub(crate) struct FakeChat {
        pub url: String,
        pub seen: Arc<Mutex<Option<(serde_json::Value, Option<String>)>>>,
    }

    pub(crate) async fn fake_chat(status: u16) -> FakeChat {
        let seen = Arc::new(Mutex::new(None));
        let s = seen.clone();
        let app = axum::Router::new().route(
            "/chat/completions",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, body: axum::Json<serde_json::Value>| {
                    let s = s.clone();
                    async move {
                        let bearer = headers
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        *s.lock().unwrap() = Some((body.0.clone(), bearer));
                        let status = axum::http::StatusCode::from_u16(status).unwrap();
                        if !status.is_success() {
                            return (
                                status,
                                axum::Json(serde_json::json!({"error": {"message": "bad key"}})),
                            )
                                .into_response();
                        }
                        if body.0["stream"] == true {
                            return ([("content-type", "text/event-stream")], SSE).into_response();
                        }
                        axum::Json(
                            serde_json::json!({"id": "x", "model": body.0["model"], "choices": []}),
                        )
                        .into_response()
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        FakeChat { url, seen }
    }

    async fn bytes_of(response: axum::response::Response) -> String {
        String::from_utf8(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap()
    }

    fn openai() -> &'static ProviderInfo {
        provider("openai").unwrap()
    }

    #[tokio::test]
    async fn a_provider_model_is_sent_with_the_owners_key() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        let fake = fake_chat(200).await;
        providers.override_base_url("openai", &fake.url);
        providers.store.save("", "openai", "k").unwrap();
        let body = serde_json::json!({"model": "gpt-5@openai", "messages": [{"role": "user", "content": "Oi"}], "x_pom": {"rag": false}});
        let response = providers.forward("", openai(), "gpt-5", body).await;
        assert_eq!(response.status(), 200);
        let answer: serde_json::Value = serde_json::from_str(&bytes_of(response).await).unwrap();
        assert_eq!(answer["model"], "gpt-5");
        let (sent, bearer) = fake.seen.lock().unwrap().clone().unwrap();
        assert_eq!(sent["model"], "gpt-5");
        assert!(sent.get("x_pom").is_none());
        assert_eq!(bearer.as_deref(), Some("Bearer k"));
    }

    #[tokio::test]
    async fn the_poms_own_fields_are_not_sent_to_the_provider() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        let fake = fake_chat(200).await;
        providers.override_base_url("openai", &fake.url);
        providers.store.save("", "openai", "k").unwrap();
        let body = serde_json::json!({
            "model": "gpt-4o@openai",
            "messages": [{"role": "user", "content": "Oi"}],
            "temperature": 0.2,
            "max_tokens": 64,
            "session": "s-1",
            "thinking_enabled": true,
        });
        let response = providers.forward("", openai(), "gpt-4o", body).await;
        assert_eq!(response.status(), 200);
        let (sent, _) = fake.seen.lock().unwrap().clone().unwrap();
        let mut names: Vec<&str> = sent
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["max_completion_tokens", "messages", "model", "temperature"]
        );
        assert_eq!(sent["max_completion_tokens"], 64);
    }

    #[tokio::test]
    async fn reasoning_content_goes_to_deepseek_but_not_to_openai() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        let fake = fake_chat(200).await;
        providers.override_base_url("openai", &fake.url);
        providers.override_base_url("deepseek", &fake.url);
        providers.store.save("", "openai", "k").unwrap();
        providers.store.save("", "deepseek", "k").unwrap();
        let body = serde_json::json!({"messages": [
            {"role": "user", "content": "Oi"},
            {"role": "assistant", "content": "", "reasoning_content": "pensando", "tool_calls": []},
        ]});
        providers
            .forward(
                "",
                provider("deepseek").unwrap(),
                "deepseek-chat",
                body.clone(),
            )
            .await;
        let (sent, _) = fake.seen.lock().unwrap().clone().unwrap();
        assert_eq!(sent["messages"][1]["reasoning_content"], "pensando");
        providers.forward("", openai(), "gpt-5", body).await;
        let (sent, _) = fake.seen.lock().unwrap().clone().unwrap();
        assert!(sent["messages"][1].get("reasoning_content").is_none());
    }

    #[tokio::test]
    async fn another_provider_keeps_max_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        let fake = fake_chat(200).await;
        providers.override_base_url("deepseek", &fake.url);
        providers.store.save("", "deepseek", "k").unwrap();
        let body =
            serde_json::json!({"messages": [{"role": "user", "content": "Oi"}], "max_tokens": 64});
        let deepseek = provider("deepseek").unwrap();
        let response = providers.forward("", deepseek, "deepseek-chat", body).await;
        assert_eq!(response.status(), 200);
        let (sent, _) = fake.seen.lock().unwrap().clone().unwrap();
        assert_eq!(sent["max_tokens"], 64);
        assert!(sent.get("max_completion_tokens").is_none());
    }

    #[tokio::test]
    async fn streaming_is_passed_through_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        let fake = fake_chat(200).await;
        providers.override_base_url("openai", &fake.url);
        providers.store.save("", "openai", "k").unwrap();
        let body = serde_json::json!({"model": "gpt-5@openai", "stream": true, "messages": []});
        let response = providers.forward("", openai(), "gpt-5", body).await;
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        assert_eq!(bytes_of(response).await, SSE);
    }

    #[tokio::test]
    async fn upstream_errors_keep_their_status() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        let fake = fake_chat(401).await;
        providers.override_base_url("openai", &fake.url);
        providers.store.save("", "openai", "k").unwrap();
        let response = providers
            .forward("", openai(), "gpt-5", serde_json::json!({"messages": []}))
            .await;
        // Never a 401 on POM's /v1: clients would think their POM key is wrong.
        assert_eq!(response.status(), 502);
        let error: serde_json::Value = serde_json::from_str(&bytes_of(response).await).unwrap();
        assert_eq!(error["error"]["code"], "provider_401");
        assert_eq!(error["error"]["message"], "bad key");
        assert_eq!(error["error"]["type"], "provider_error");
    }

    #[tokio::test]
    async fn an_unreachable_provider_is_a_502() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        providers.override_base_url("openai", "http://127.0.0.1:1");
        providers.store.save("", "openai", "k").unwrap();
        let response = providers
            .forward("", openai(), "gpt-5", serde_json::json!({"messages": []}))
            .await;
        assert_eq!(response.status(), 502);
        assert!(bytes_of(response).await.contains("provider_unreachable"));
    }

    #[tokio::test]
    async fn a_client_disconnect_drops_the_upstream() {
        // An upstream that streams forever and notes when its client is gone.
        let closed = Arc::new(AtomicBool::new(false));
        let c = closed.clone();
        let app = axum::Router::new().route(
            "/chat/completions",
            axum::routing::post(move || {
                let c = c.clone();
                async move {
                    let (tx, rx) = tokio::sync::mpsc::channel::<Result<String, std::io::Error>>(1);
                    tokio::spawn(async move {
                        loop {
                            if tx.send(Ok("data: {}\n\n".into())).await.is_err() {
                                c.store(true, Ordering::SeqCst);
                                return;
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                        }
                    });
                    let stream = futures::stream::unfold(rx, |mut rx| async move {
                        rx.recv().await.map(|item| (item, rx))
                    });
                    (
                        [("content-type", "text/event-stream")],
                        axum::body::Body::from_stream(stream),
                    )
                        .into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        providers.override_base_url("openai", &url);
        providers.store.save("", "openai", "k").unwrap();
        let response = providers
            .forward(
                "",
                openai(),
                "m",
                serde_json::json!({"stream": true, "messages": []}),
            )
            .await;
        let mut body = response.into_body().into_data_stream();
        use futures::StreamExt;
        assert!(body.next().await.is_some());
        drop(body);
        for _ in 0..100 {
            if closed.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the upstream kept streaming after the client left");
    }

    #[tokio::test]
    async fn other_upstream_statuses_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        let fake = fake_chat(429).await;
        providers.override_base_url("openai", &fake.url);
        providers.store.save("", "openai", "k").unwrap();
        let response = providers
            .forward("", openai(), "gpt-5", serde_json::json!({"messages": []}))
            .await;
        assert_eq!(response.status(), 429);
    }

    #[tokio::test]
    async fn a_providers_402_is_not_the_callers_credit() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir);
        let fake = fake_chat(402).await;
        providers.override_base_url("openai", &fake.url);
        providers.store.save("", "openai", "k").unwrap();
        let response = providers
            .forward("", openai(), "gpt-5", serde_json::json!({"messages": []}))
            .await;
        // A 402 on POM's /v1 is this network's credit: the chat offers its top-up.
        assert_eq!(response.status(), 502);
        let error: serde_json::Value = serde_json::from_str(&bytes_of(response).await).unwrap();
        assert_eq!(error["error"]["code"], "provider_402");
    }

    #[tokio::test]
    async fn a_stalled_provider_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let providers = super::super::models::tests::providers(&dir)
            .with_read_timeout(std::time::Duration::from_millis(200));
        providers.override_base_url(
            "openai",
            &super::super::models::tests::silent_server().await,
        );
        providers.store.save("", "openai", "k").unwrap();
        let started = std::time::Instant::now();
        let response = providers
            .forward("", openai(), "gpt-5", serde_json::json!({"messages": []}))
            .await;
        assert_eq!(response.status(), 502);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
