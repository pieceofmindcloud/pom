//! The post-plan hop measurement (need-to-know workers).
//!
//! A worker measures only the machines it knows - its admins and its
//! successors - so before a plan exists the admin has no reading between two
//! workers and the survey estimates them (`PairwiseRtt::estimate_missing`).
//! Once the planner has chosen the order, the admin asks the source machine of
//! each chosen link to measure the one machine that will follow it, and
//! replaces the estimate with that reading. The worker learns only the
//! endpoint of the successor the plan gives it, which serving the plan would
//! tell it anyway; nothing about any other node crosses.
//!
//! - `POST /api/internal/deploy/hop-rtt` `{endpoint_id}` -> `{rtt_ms}`: an
//!   admin's signed call; the node measures over the same endpoint path that
//!   carries the inference frames (`infer_tunnel::measure_rtt`).

use super::*;

pub(crate) const HOP_RTT_PATH: &str = "/api/internal/deploy/hop-rtt";
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const CALL_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct HopRttRequest {
    pub endpoint_id: String,
}

/// This node's reading of the endpoint `endpoint_id`, in milliseconds.
async fn measure_endpoint(endpoint_id: &str) -> Option<f64> {
    let peer_id = crate::p2p::parse_endpoint_id(endpoint_id)?;
    let sender = crate::infer_tunnel::tunnel_sender()?;
    crate::infer_tunnel::measure_rtt(sender, peer_id, PROBE_TIMEOUT).await
}

/// `POST /api/internal/deploy/hop-rtt`: only an admin of the chain asks.
pub(crate) async fn hop_rtt_route(
    auth: crate::auth::InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(request): Json<HopRttRequest>,
) -> Response {
    let Some(principal) = auth.principal() else {
        return refuse(axum::http::StatusCode::FORBIDDEN, "signed_call_required");
    };
    let document = state.admin_trust.document();
    if !crate::network_authority::control_issuer_is_admin(&document, principal) {
        return refuse(axum::http::StatusCode::FORBIDDEN, "admin_required");
    }
    match measure_endpoint(&request.endpoint_id).await {
        Some(rtt_ms) => Json(json!({ "rtt_ms": rtt_ms })).into_response(),
        None => refuse(axum::http::StatusCode::BAD_GATEWAY, "unreachable"),
    }
}

fn refuse(status: axum::http::StatusCode, code: &str) -> Response {
    (status, Json(json!({ "error": { "code": code } }))).into_response()
}

/// Replaces the estimate of every chosen link with the source machine's own
/// reading. A link between two nodes of one machine keeps the loopback
/// estimate, and a link nobody could measure keeps what it had.
pub(super) async fn measure_chosen_hops(state: &GatewayState, machines: &[Machine], plan: &mut Plan) {
    let self_id = state.network.node_id.clone();
    let peers = state.all_peers().await;
    let calls = plan
        .route_options
        .iter()
        .enumerate()
        .filter(|(_, route)| route.selected && (route.estimated || route.rtt_ms.is_none()))
        .filter_map(|(index, route)| {
            let from = machines.iter().find(|m| m.node_id == route.from_node_id)?;
            let to = machines.iter().find(|m| m.node_id == route.to_node_id)?;
            if from.machine_id == to.machine_id {
                return None;
            }
            let endpoint_id = to.endpoint_id.clone()?;
            let source = (from.node_id != self_id)
                .then(|| peers.iter().find(|p| p.node_id == from.node_id).cloned())
                .map(|peer| peer.map(Some))
                .unwrap_or(Some(None))?;
            Some((index, endpoint_id, source))
        })
        .map(|(index, endpoint_id, source)| async move {
            let rtt = match source {
                None => measure_endpoint(&endpoint_id).await,
                Some(peer) => {
                    let body = HopRttRequest { endpoint_id };
                    match crate::admin::post_internal_json(state, &peer, HOP_RTT_PATH, &body, CALL_TIMEOUT).await {
                        Ok(answer) if answer.status().is_success() => answer
                            .json::<serde_json::Value>()
                            .await
                            .ok()
                            .and_then(|value| value.get("rtt_ms").and_then(|v| v.as_f64())),
                        _ => None,
                    }
                }
            };
            (index, rtt)
        });
    for (index, rtt) in futures::future::join_all(calls).await {
        let Some(rtt_ms) = rtt else { continue };
        let route = &mut plan.route_options[index];
        if let Some(estimate) = route.rtt_ms.filter(|_| route.estimated) {
            if rtt_ms > estimate * 2.0 + 5.0 {
                warn!(
                    "hop {} -> {} measured {rtt_ms:.1} ms, estimated {estimate:.1} ms",
                    crate::network::short(&route.from_node_id),
                    crate::network::short(&route.to_node_id)
                );
            }
        }
        route.rtt_ms = Some(rtt_ms);
        route.estimated = false;
        route.note = "chosen route, measured on the source machine".to_string();
    }
}
