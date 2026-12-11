//! Settings -> MCP servers (`/api/ui/mcp-servers`): the remote MCP servers
//! whose tools the node's `/mcp` offers (`crate::mcp_servers`). The node's
//! operator only; a server is kept after it answers, and header values are
//! never returned.

use std::collections::BTreeMap;

use crate::auth::ConnectionAuth;
use crate::gateway::GatewayState;
use crate::mcp_servers::ServerInput;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

pub(crate) fn routes() -> Router<GatewayState> {
    Router::new()
        .route("/api/ui/mcp-servers", get(list).post(create))
        .route("/api/ui/mcp-servers/:id", put(update).delete(remove))
        .route("/api/ui/mcp-servers/:id/refresh", post(refresh))
}

/// The body of an add or a change. `headers` absent keeps the saved ones.
#[derive(Debug, Deserialize)]
pub(crate) struct ServerBody {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
}

fn enabled_by_default() -> bool {
    true
}

impl From<ServerBody> for ServerInput {
    fn from(body: ServerBody) -> Self {
        ServerInput {
            name: body.name,
            url: body.url,
            headers: body.headers,
            enabled: body.enabled,
        }
    }
}

fn refuse(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

/// Every tool the node's own `/mcp` offers: the built-ins, then each
/// plugin's and each remote server's group.
async fn pom_tools(state: &GatewayState) -> serde_json::Value {
    let mut tools: Vec<serde_json::Value> = crate::mcp::built_in_summaries()
        .into_iter()
        .map(|(name, description)| json!({ "group": "pom", "name": name, "description": description }))
        .collect();
    for group in crate::plugin_tools::all_groups(state).await {
        for tool in group.tools {
            tools.push(json!({
                "group": group.code,
                "name": format!("{}.{}", group.code, tool.name),
                "description": tool.description,
            }));
        }
    }
    json!({ "path": "/mcp", "tools": tools })
}

async fn listing(state: &GatewayState) -> Response {
    // Lists every enabled server whose cached tools expired, so the screen
    // shows them after a restart too.
    let pom = pom_tools(state).await;
    match state.mcp_servers.list() {
        Ok(servers) => Json(json!({ "servers": servers, "pom": pom })).into_response(),
        Err(_) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not read the MCP servers",
        ),
    }
}

async fn list(_auth: ConnectionAuth, State(state): State<GatewayState>) -> Response {
    listing(&state).await
}

async fn create(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(body): Json<ServerBody>,
) -> Response {
    match state.mcp_servers.save(None, body.into()).await {
        Ok(_) => {
            state.mcp.tools_changed();
            listing(&state).await
        }
        Err(error) => refuse(StatusCode::BAD_REQUEST, error.to_string()),
    }
}

async fn update(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
    Json(body): Json<ServerBody>,
) -> Response {
    match state.mcp_servers.save(Some(&id), body.into()).await {
        Ok(_) => {
            state.mcp.tools_changed();
            listing(&state).await
        }
        Err(error) => refuse(StatusCode::BAD_REQUEST, error.to_string()),
    }
}

async fn remove(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
) -> Response {
    match state.mcp_servers.remove(&id) {
        Ok(true) => {
            state.mcp.tools_changed();
            listing(&state).await
        }
        Ok(false) => refuse(StatusCode::NOT_FOUND, "no such MCP server"),
        Err(_) => refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not remove the MCP server",
        ),
    }
}

async fn refresh(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
) -> Response {
    if let Err(error) = state.mcp_servers.refresh(&id).await {
        return refuse(StatusCode::BAD_GATEWAY, error.to_string());
    }
    state.mcp.tools_changed();
    listing(&state).await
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
        auth: bool,
    ) -> (StatusCode, serde_json::Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if auth {
            request = request.header("authorization", "Bearer chave");
        }
        let request = request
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
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    #[tokio::test]
    async fn the_operator_adds_changes_and_removes_a_server_without_seeing_its_headers() {
        let state = crate::gateway::testkit::state_with("eu", vec![]).await;
        let (status, _) = call(&state, "GET", "/api/ui/mcp-servers", None, false).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // a disabled server is saved without being reached
        let (status, body) = call(
            &state,
            "POST",
            "/api/ui/mcp-servers",
            Some(json!({
                "name": "Docs", "url": "https://docs.example/mcp", "enabled": false,
                "headers": {"Authorization": "Bearer secret-token"}
            })),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["servers"][0]["id"], "docs");
        assert_eq!(body["servers"][0]["header_names"][0], "Authorization");
        assert!(!body.to_string().contains("secret-token"));
        // a change without headers keeps them
        let (status, body) = call(
            &state,
            "PUT",
            "/api/ui/mcp-servers/docs",
            Some(json!({
                "name": "Docs 2", "url": "https://docs.example/mcp", "enabled": false
            })),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["servers"][0]["name"], "Docs 2");
        assert_eq!(body["servers"][0]["header_names"][0], "Authorization");
        // an enabled server that does not answer is refused
        let (status, body) = call(
            &state,
            "POST",
            "/api/ui/mcp-servers",
            Some(json!({
                "name": "Down", "url": "http://127.0.0.1:9/mcp"
            })),
            true,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].as_str().unwrap().contains("did not answer"));
        let (status, body) = call(&state, "DELETE", "/api/ui/mcp-servers/docs", None, true).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["servers"], json!([]));
    }
}
