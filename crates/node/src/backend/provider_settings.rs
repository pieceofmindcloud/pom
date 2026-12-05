//! The Providers settings (`/api/ui/providers`): an owner's provider keys
//! and fallback model (`crate::providers`). The node's operator edits the
//! node's (`""`) through `routes`; a signed-in business pack user edits
//! their own through `crate::user_session` -> `handle_user`. A key is checked
//! against the provider before it is saved and never returned.

use crate::auth::ConnectionAuth;
use crate::gateway::GatewayState;
use axum::{
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use serde_json::json;

/// The operator's routes, for the node's own providers (owner `""`).
pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/api/ui/providers", get(operator))
        .route("/api/ui/providers/:code", put(operator).delete(operator))
        .route("/api/ui/providers-fallback", put(operator))
}

async fn operator(
    auth: ConnectionAuth,
    State(state): State<GatewayState>,
    request: Request,
) -> Response {
    let ConnectionAuth = auth;
    handle_for_owner(&state, "", request).await
}

/// A signed-in business pack user's own providers.
pub(crate) async fn handle_user(
    state: &GatewayState,
    user: &crate::user_session::UserIdentity,
    request: Request,
) -> Response {
    handle_for_owner(state, &user.user_id, request).await
}

fn refuse(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// What the screen shows: every provider without its key, the fallback and
/// the owner's provider models.
async fn listing(state: &GatewayState, owner: &str) -> Response {
    match state.providers.store.list(owner) {
        Ok(providers) => Json(json!({
            "providers": providers,
            "fallback_model": state.providers.store.fallback(owner),
            "models": state.providers.models(owner).await,
        }))
        .into_response(),
        Err(_) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not read the providers",
        ),
    }
}

/// `GET /api/ui/providers`, `PUT|DELETE /api/ui/providers/<code>`,
/// `PUT /api/ui/providers-fallback`, for `owner`.
pub(crate) async fn handle_for_owner(
    state: &GatewayState,
    owner: &str,
    request: Request,
) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let body: serde_json::Value = if method == Method::PUT {
        let bytes = axum::body::to_bytes(request.into_body(), 16 * 1024)
            .await
            .unwrap_or_default();
        serde_json::from_slice(&bytes).unwrap_or_default()
    } else {
        serde_json::Value::Null
    };
    if path == "/api/ui/providers" && method == Method::GET {
        return listing(state, owner).await;
    }
    if path == "/api/ui/providers-fallback" && method == Method::PUT {
        let model = body["model"].as_str().filter(|m| !m.is_empty());
        if let Some(model) = model {
            if !state
                .providers
                .models(owner)
                .await
                .iter()
                .any(|m| m == model)
            {
                return refuse(
                    StatusCode::BAD_REQUEST,
                    "the fallback must be one of your provider models",
                );
            }
        }
        if state.providers.store.set_fallback(owner, model).is_err() {
            return refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not save the fallback",
            );
        }
        return listing(state, owner).await;
    }
    let Some(code) = path.strip_prefix("/api/ui/providers/") else {
        return refuse(StatusCode::NOT_FOUND, "not found");
    };
    let Some(info) = crate::providers::provider(code) else {
        return refuse(StatusCode::NOT_FOUND, "unknown provider");
    };
    if method == Method::DELETE {
        if state.providers.store.remove(owner, info.code).is_err() {
            return refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "could not remove the key",
            );
        }
        state.providers.forget(owner, info.code);
        return listing(state, owner).await;
    }
    if method == Method::PUT {
        let key = body["api_key"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if key.is_empty() {
            return refuse(StatusCode::BAD_REQUEST, "paste the API key");
        }
        // The provider must accept the key before it is kept.
        if let Err(error) = state.providers.fetch_models(info, &key).await {
            return refuse(
                StatusCode::BAD_REQUEST,
                format!("{} refused the key ({error})", info.name),
            );
        }
        if state.providers.store.save(owner, info.code, &key).is_err() {
            return refuse(StatusCode::INTERNAL_SERVER_ERROR, "could not save the key");
        }
        state.providers.forget(owner, info.code);
        return listing(state, owner).await;
    }
    refuse(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn call(
        state: &GatewayState,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, String) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", "Bearer chave")
            .header("content-type", "application/json")
            .body(
                body.map(|b| Body::from(b.to_string()))
                    .unwrap_or_else(Body::empty),
            )
            .unwrap();
        let response = routes()
            .with_state(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    async fn state_with_openai(ok: bool) -> GatewayState {
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let fake = crate::providers::models::tests::fake_models(&["gpt-5"]).await;
        fake.ok.store(ok, std::sync::atomic::Ordering::SeqCst);
        state.providers.override_base_url("openai", &fake.url);
        state
    }

    #[tokio::test]
    async fn the_list_needs_the_operator() {
        let state = state_with_openai(true).await;
        let request = Request::get("/api/ui/providers")
            .body(Body::empty())
            .unwrap();
        let response = routes().with_state(state).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn lists_the_twelve_providers_without_keys() {
        let state = state_with_openai(true).await;
        let (status, body) = call(&state, "GET", "/api/ui/providers", None).await;
        assert_eq!(status, StatusCode::OK);
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["providers"].as_array().unwrap().len(), 12);
        assert_eq!(body["providers"][0]["configured"], false);
        assert!(body["fallback_model"].is_null());
        assert_eq!(body["models"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn saving_a_good_key_configures_it_and_never_echoes_it() {
        let state = state_with_openai(true).await;
        let (status, body) = call(
            &state,
            "PUT",
            "/api/ui/providers/openai",
            Some(serde_json::json!({"api_key": " sk-secret-9f2c "})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!body.contains("sk-secret"), "{body}");
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["providers"][0]["configured"], true);
        assert_eq!(body["providers"][0]["last4"], "9f2c");
        assert_eq!(body["models"], serde_json::json!(["gpt-5@openai"]));
        assert_eq!(
            state.providers.store.key("", "openai").as_deref(),
            Some("sk-secret-9f2c")
        );
    }

    #[tokio::test]
    async fn a_rejected_key_is_refused_and_not_stored() {
        let state = state_with_openai(false).await;
        let (status, body) = call(
            &state,
            "PUT",
            "/api/ui/providers/openai",
            Some(serde_json::json!({"api_key": "sk-bad"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("401"), "{body}");
        assert!(!body.contains("sk-bad"));
        assert_eq!(state.providers.store.key("", "openai"), None);
    }

    #[tokio::test]
    async fn an_unknown_provider_is_404() {
        let state = state_with_openai(true).await;
        let (status, _) = call(
            &state,
            "PUT",
            "/api/ui/providers/nope",
            Some(serde_json::json!({"api_key": "k"})),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn removing_a_key() {
        let state = state_with_openai(true).await;
        state.providers.store.save("", "openai", "k").unwrap();
        let (status, _) = call(&state, "DELETE", "/api/ui/providers/openai", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(state.providers.store.key("", "openai"), None);
    }

    #[tokio::test]
    async fn the_fallback_must_be_one_of_the_owners_models() {
        let state = state_with_openai(true).await;
        state.providers.store.save("", "openai", "k").unwrap();
        let (status, _) = call(
            &state,
            "PUT",
            "/api/ui/providers-fallback",
            Some(serde_json::json!({"model": "nope@openai"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, body) = call(
            &state,
            "PUT",
            "/api/ui/providers-fallback",
            Some(serde_json::json!({"model": "gpt-5@openai"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.contains("\"fallback_model\":\"gpt-5@openai\""),
            "{body}"
        );
        let (status, _) = call(
            &state,
            "PUT",
            "/api/ui/providers-fallback",
            Some(serde_json::json!({"model": null})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(state.providers.store.fallback(""), None);
    }

    #[test]
    fn the_routes_stay_on_this_node() {
        use crate::webui::{route_scope, RouteScope};
        for (method, path) in [
            (Method::GET, "/api/ui/providers"),
            (Method::PUT, "/api/ui/providers/openai"),
            (Method::DELETE, "/api/ui/providers/openai"),
            (Method::PUT, "/api/ui/providers-fallback"),
        ] {
            assert!(
                matches!(route_scope(&method, path), RouteScope::LocalOnly),
                "{method} {path}"
            );
        }
    }

    #[test]
    fn a_signed_in_user_may_call_them_outside_demo_mode() {
        use crate::user_session::user_may_call;
        for (method, path) in [
            (Method::GET, "/api/ui/providers"),
            (Method::PUT, "/api/ui/providers/openai"),
            (Method::DELETE, "/api/ui/providers/openai"),
            (Method::PUT, "/api/ui/providers-fallback"),
        ] {
            assert!(user_may_call(&method, path, false), "{method} {path}");
            assert!(!user_may_call(&method, path, true), "demo: {method} {path}");
        }
    }

    #[tokio::test]
    async fn a_signed_in_user_edits_only_their_own() {
        let state = state_with_openai(true).await;
        let request = Request::put("/api/ui/providers/openai")
            .body(Body::from(
                serde_json::json!({"api_key": "sk-u1"}).to_string(),
            ))
            .unwrap();
        let response = handle_for_owner(&state, "u1", request).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            state.providers.store.key("u1", "openai").as_deref(),
            Some("sk-u1")
        );
        assert_eq!(state.providers.store.key("", "openai"), None);
    }
}
