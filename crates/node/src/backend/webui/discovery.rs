//! `GET /api/ui/discovery`: how this machine is found and finds others -
//! its pkarr record, the pkarr relays it falls back on, the iroh relays its
//! endpoint holds and how each peer is reached, and the directory hosts it
//! syncs with or serves. The store is `network/discovery_log.rs`; this adds
//! what only the gateway knows. My Machine's Discovery card reads it; an
//! admin asks another machine's with `?node_id=`, forwarded signed (the
//! route takes `AnyAdmin` from another node, as `logs/read` does).

use super::*;
use axum::extract::{Query, State};

#[derive(Debug, Deserialize)]
pub(crate) struct DiscoveryQuery {
    #[serde(default)]
    node_id: Option<String>,
}

pub(crate) async fn discovery_status(
    State(state): State<GatewayState>,
    Query(query): Query<DiscoveryQuery>,
) -> Response {
    let target = query
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != state.network.node_id)
        .map(str::to_owned);
    if let Some(node_id) = target {
        if state.auth.read().await.profile != crate::profile::NodeProfile::Admin {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "only an admin reads another machine's discovery." })),
            )
                .into_response();
        }
        return crate::model_provider_backend::forward_to_node(
            &state,
            &node_id,
            reqwest::Method::GET,
            "/api/ui/discovery",
            None,
        )
        .await;
    }
    Json(discovery_view(&state).await).into_response()
}

/// The status of this machine.
pub(crate) async fn discovery_view(state: &GatewayState) -> serde_json::Value {
    let mut view = crate::discovery_log::snapshot();
    let network = &state.network;
    let gate = network.relay_gate();
    let traversal = network.traversal_status();
    let peers = network.alive_peers().await;
    let mut routes: std::collections::BTreeMap<&'static str, usize> = Default::default();
    for peer in peers.iter().filter(|peer| peer.node_id != network.node_id) {
        *routes.entry(network.peer_route(peer).kind).or_default() += 1;
    }
    view["node_id"] = json!(network.node_id);
    view["detached"] = json!(network.is_detached());
    view["direct_only"] = json!(network.is_direct_only());
    view["pkarr"]["enabled"] = json!(state.pkarr_publisher.is_some());
    view["pkarr"]["key"] = json!(state
        .pkarr_publisher
        .as_ref()
        .map(|publisher| publisher.node().public_key_uri()));
    view["relay"]["nat"] = json!(traversal.nat);
    view["relay"]["hole_punch_ok"] = json!(traversal.hole_punch_ok);
    view["relay"]["routes"] = json!(routes);
    view["relay"]["relayed_peers"] = json!(super::cluster::relayed_peers(state, &peers));
    view["relay"]["server"] = json!({
        "serving": gate.serving(),
        "everyone": gate.everyone(),
        "url": gate.offer().and_then(|offer| offer.url),
    });
    view["directory"]["hosting"] = json!(crate::directory_hosts::hosting(state).await);
    view["directory"]["hosts_known"] = json!(crate::directory_hosts::known_count());
    view["directory"]["reach"] = json!(crate::directory_hosts::last_reach());
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_view_carries_the_store_and_the_gateway_parts() {
        let state = crate::gateway::testkit::state_with("self", vec![]).await;
        let view = discovery_view(&state).await;
        assert_eq!(view["node_id"], "self");
        for part in ["pkarr", "relay", "directory"] {
            assert!(view[part].is_object(), "{part} missing: {view}");
        }
        assert!(view["pkarr"]["publish"].is_object());
        assert!(view["relay"]["server"]["serving"].is_boolean());
        assert!(view["directory"]["served"]["records"].is_object());
        assert!(view["directory"]["hosting"].is_boolean());
    }

    #[tokio::test]
    async fn another_machine_is_read_only_by_an_admin() {
        let state = crate::gateway::testkit::state_with("self", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Worker;
        let response = discovery_status(
            State(state),
            Query(DiscoveryQuery {
                node_id: Some("other".into()),
            }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}
