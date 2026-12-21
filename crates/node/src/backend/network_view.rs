//! What a member may see of a network's deployments (need-to-know workers
//! spec, `docs/superpowers/specs/2026-12-01-need-to-know-workers-design.md`,
//! 12.2).
//!
//! Only the admins know the network: a member that is not an admin holds the
//! admins and its successors, nothing else (`Network::peer_list_for`). So the
//! deployed model list a member's dashboard shows comes from an admin, which
//! answers by the network's privacy settings:
//!
//! - **Privacy on** (the default): the deployments the caller serves a part
//!   of, with its own parts. A visitor gets none: it uses the models through
//!   the admin (`/v1/models`), never where they run.
//! - **Privacy off:** the roles in `deployments_visible_to` get every
//!   deployment, as the admin sees them. The others stay on their own parts.
//!
//! No address, hardware or route crosses, only the model, the deployment's
//! name, its layer count, whether it is ready and the caller's own layer
//! ranges. A member the admin opened the whole list to (privacy off, its
//! role in `deployments_visible_to`, worker or visitor) also gets the reduced
//! topology its dashboard draws: each part's node name, layer range and
//! readiness, in layer order (`DeploymentPart`). The admin decides at each
//! answer, so a change of the settings applies to the next read, with no
//! redeploy or rejoin.
//!
//! - `POST /api/internal/network-deployments`: the admin's answer to a signed
//!   member call.
//! - `GET /api/ui/network-deployments?network=<id>`: this machine's operator
//!   asks for the own network (no `network`) or a remote membership; an admin
//!   answers its own network locally, any other node asks that network's
//!   admins.

use std::time::Duration;

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::gateway::GatewayState;
use crate::network::PeerInfo;

pub(crate) const PATH: &str = "/api/internal/network-deployments";
const TIMEOUT: Duration = Duration::from_secs(8);

/// One deployment as a member may see it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct DeploymentEntry {
    pub model: String,
    #[serde(default)]
    pub deployment_name: String,
    #[serde(default)]
    pub deploy_id: String,
    #[serde(default)]
    pub total_layers: u32,
    /// Every part loaded or idle and ready to wake.
    #[serde(default)]
    pub ready: bool,
    /// The layer ranges the caller serves in it, `[start, end]` inclusive.
    #[serde(default)]
    pub own_parts: Vec<[u32; 2]>,
    /// The reduced topology, in layer order: only for a viewer allowed it
    /// (`shows_topology`), empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<DeploymentPart>,
}

/// One part of a deployment, as the reduced topology shows it: the node's
/// name and the layers it serves, never its id, address or hardware.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct DeploymentPart {
    pub node_name: String,
    pub start_layer: u32,
    pub end_layer: u32,
    #[serde(default)]
    pub ready: bool,
    /// This part is the caller's own.
    #[serde(default)]
    pub own: bool,
}

/// The answer: `full` when the caller sees every deployment.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct DeploymentsView {
    pub full: bool,
    pub deployments: Vec<DeploymentEntry>,
}

/// Whom a view is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Viewer {
    Admin,
    Member(crate::config::EnrollmentRole),
}

/// Whether `viewer` sees every deployment under `settings`.
pub(crate) fn sees_all(settings: &crate::config::NetworkSettings, viewer: Viewer) -> bool {
    match viewer {
        Viewer::Admin => true,
        Viewer::Member(role) => !settings.privacy && settings.deployments_visible_to.contains(&role),
    }
}

/// Whether `viewer` gets the reduced topology: an admin, or a member (worker
/// or visitor) the admin opened every deployment to.
pub(crate) fn shows_topology(settings: &crate::config::NetworkSettings, viewer: Viewer) -> bool {
    sees_all(settings, viewer)
}

/// The deployments in `peers`, as `viewer_node` may see them: every one when
/// `full`, else only those it serves a part of; with `topology`, each with
/// its parts.
pub(crate) fn deployments_in(
    peers: &[PeerInfo],
    viewer_node: &str,
    full: bool,
    topology: bool,
) -> Vec<DeploymentEntry> {
    let mut keys: Vec<(String, String)> = peers
        .iter()
        .filter(|p| p.is_alive() && !p.model.is_empty())
        .map(|p| (p.model.clone(), p.deploy_id.clone()))
        .collect();
    keys.sort();
    keys.dedup();
    let mut out = Vec::new();
    for (model, deploy_id) in keys {
        let group: Vec<&PeerInfo> = peers
            .iter()
            .filter(|p| p.is_alive() && p.model == model && p.deploy_id == deploy_id)
            .collect();
        let mut own_parts: Vec<[u32; 2]> = group
            .iter()
            .filter(|p| p.node_id == viewer_node)
            .map(|p| [p.start_layer, p.end_layer])
            .collect();
        own_parts.sort();
        own_parts.dedup();
        if !full && own_parts.is_empty() {
            continue;
        }
        let mut parts: Vec<DeploymentPart> = if topology {
            group
                .iter()
                .map(|p| DeploymentPart {
                    node_name: p.hostname.clone(),
                    start_layer: p.start_layer,
                    end_layer: p.end_layer,
                    ready: p.runtime_capacity.is_some() || p.idle,
                    own: p.node_id == viewer_node,
                })
                .collect()
        } else {
            Vec::new()
        };
        parts.sort_by_key(|part| (part.start_layer, part.end_layer, part.node_name.clone()));
        out.push(DeploymentEntry {
            deployment_name: group
                .iter()
                .map(|p| p.deployment_name.clone())
                .find(|name| !name.is_empty())
                .unwrap_or_default(),
            total_layers: group.iter().map(|p| p.total_layers).max().unwrap_or(0),
            ready: crate::openai::group_ready(&group),
            model,
            deploy_id,
            own_parts,
            parts,
        });
    }
    out
}

/// The admin's own view of its network: every deployment, with its own parts.
async fn own_admin_view(state: &GatewayState) -> DeploymentsView {
    let peers = state.all_peers().await;
    DeploymentsView {
        full: true,
        deployments: deployments_in(&peers, &state.network.node_id, true, true),
    }
}

/// `POST /api/internal/network-deployments`: an admin answers a member.
pub(crate) async fn network_deployments_route(
    auth: crate::auth::InternalNodeAuth,
    State(state): State<GatewayState>,
) -> Response {
    let Some(principal) = auth.principal() else {
        return refuse(StatusCode::FORBIDDEN, "signed_call_required", "a signed peer call is required");
    };
    if !crate::webui::is_admin(&state) {
        return refuse(StatusCode::CONFLICT, "not_an_admin", "only an admin knows the network's deployments");
    }
    let document = state.admin_trust.document();
    let viewer = if crate::network_authority::control_issuer_is_admin(&document, principal) {
        Viewer::Admin
    } else {
        let Some(peer) = state
            .network
            .alive_peers()
            .await
            .into_iter()
            .find(|p| p.node_id == principal.node_id)
        else {
            return refuse(StatusCode::FORBIDDEN, "not_a_member", "this node does not know the caller as a member");
        };
        if crate::gateway::peer_is_visitor(&state, &peer) {
            Viewer::Member(crate::config::EnrollmentRole::Visitor)
        } else if crate::gateway::peer_role_is_attested(&state, &peer).await {
            Viewer::Member(crate::config::EnrollmentRole::Worker)
        } else {
            return refuse(StatusCode::FORBIDDEN, "not_a_member", "this node does not know the caller as a member");
        }
    };
    let (full, topology) = {
        let settings = &state.auth.read().await.network;
        (sees_all(settings, viewer), shows_topology(settings, viewer))
    };
    let peers = state.all_peers().await;
    Json(DeploymentsView {
        full,
        deployments: deployments_in(&peers, &principal.node_id, full, topology),
    })
    .into_response()
}

#[derive(Debug, Deserialize)]
pub(crate) struct ViewQuery {
    /// A remote membership's network id; absent, the own network.
    #[serde(default)]
    pub network: Option<String>,
}

/// Asks the admins of the own network (`None`) or of a remote membership for
/// this machine's view of the deployments: the first admin that answers.
/// `Err` is the refusal to hand the screen.
async fn ask_admins(
    state: &GatewayState,
    remote: Option<&crate::memberships::NetworkId>,
) -> Result<reqwest::Response, Response> {
    let mut last = None;
    let Some(network) = remote else {
        for peer in crate::delegation::entry_nodes(state).await {
            match crate::admin::post_internal_json(state, &peer, PATH, &json!({}), TIMEOUT).await {
                Ok(answer) => return Ok(answer),
                Err(error) => last = Some(error.to_string()),
            }
        }
        return Err(refuse(
            StatusCode::SERVICE_UNAVAILABLE,
            "no_admin",
            &last.unwrap_or_else(|| "no admin of this network is in sight".into()),
        ));
    };
    let Some(context) = crate::registry::get().and_then(|registry| registry.get(network)) else {
        return Err(refuse(StatusCode::NOT_FOUND, "network_unknown", "this machine is not a member of that network"));
    };
    for peer in crate::delegation::membership_entry_nodes(&context).await {
        match crate::admin::post_internal_json_in(state, &context, network, &peer, PATH, &json!({}), TIMEOUT).await {
            Ok(answer) => return Ok(answer),
            Err(error) => last = Some(error.to_string()),
        }
    }
    Err(refuse(
        StatusCode::SERVICE_UNAVAILABLE,
        "no_admin",
        &last.unwrap_or_else(|| "no admin of that network is in sight".into()),
    ))
}

/// `GET /api/ui/network-deployments`: the deployments this machine may see
/// in its own network or in one of its remote memberships.
pub(crate) async fn ui_network_deployments(
    State(state): State<GatewayState>,
    Query(query): Query<ViewQuery>,
) -> Response {
    let remote = query
        .network
        .filter(|id| !id.trim().is_empty())
        .map(crate::memberships::NetworkId::new);
    if remote.is_none() && crate::webui::is_admin(&state) {
        return Json(own_admin_view(&state).await).into_response();
    }
    let network_id = remote
        .as_ref()
        .map(|id| id.as_str().to_string())
        .unwrap_or_else(|| crate::network_journal::network_of(&state));
    match ask_admins(&state, remote.as_ref()).await {
        Ok(answer) => relay_view(&state, &network_id, answer).await,
        Err(refusal) => refusal,
    }
}

/// Asks the admins again and notes a change of what this machine may see
/// (`note_access`). Run by the network watch for a member, so the change is
/// heard even with no screen open.
pub(crate) async fn refresh_access(
    state: &GatewayState,
    network_id: &str,
    remote: Option<&crate::memberships::NetworkId>,
) {
    let Ok(answer) = ask_admins(state, remote).await else { return };
    if !answer.status().is_success() {
        return;
    }
    if let Ok(view) = answer.json::<DeploymentsView>().await {
        note_access(state, network_id, view.full);
    }
}

/// `local_settings` key of the last view this machine had of a network.
fn access_key(network_id: &str) -> String {
    format!("network_access:{network_id}")
}

/// Notes in the network's timeline when the admins opened every deployment
/// to this machine, or took that back. The last view is kept in `pom.db`, so
/// a change made while this machine was off is heard at the next read; the
/// first view of a network is only kept.
pub(crate) fn note_access(state: &GatewayState, network_id: &str, full: bool) {
    let key = access_key(network_id);
    let before = state
        .database
        .local_setting_json(&key)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<bool>(&text).ok());
    if before == Some(full) {
        return;
    }
    if let Err(error) = state.database.save_local_setting(&key, &full) {
        tracing::debug!("could not keep the network view: {error:#}");
    }
    if before.is_none() {
        return;
    }
    crate::network_journal::note_in(
        state,
        network_id,
        crate::network_journal::Level::Info,
        "access.deployments",
        if full {
            "The network's admins opened every deployment to this machine: its Dashboard shows them all, with the machines and layers of each"
        } else {
            "The network's admins closed the deployment list: this machine now sees only the deployments it serves a part of"
        },
        json!({ "full": full }),
    );
}

/// An admin's answer, read whole and checked against the shape before it
/// reaches the screen.
async fn relay_view(state: &GatewayState, network_id: &str, answer: reqwest::Response) -> Response {
    if !answer.status().is_success() {
        let status = StatusCode::from_u16(answer.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        let body = answer.json::<serde_json::Value>().await.unwrap_or_else(|_| json!({}));
        return (status, Json(body)).into_response();
    }
    match answer.json::<DeploymentsView>().await {
        Ok(view) => {
            note_access(state, network_id, view.full);
            Json(view).into_response()
        }
        Err(error) => refuse(StatusCode::BAD_GATEWAY, "invalid_answer", &error.to_string()),
    }
}

fn refuse(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({ "error": { "code": code, "message": message } }))).into_response()
}

#[cfg(test)]
mod access_tests {
    use super::*;
    use crate::gateway::testkit::state_with;

    /// The first view of a network is only kept; a later change is written in
    /// that network's timeline, and the same view again writes nothing.
    #[tokio::test]
    async fn a_change_of_what_the_admins_show_is_written_once() {
        let state = state_with("me", vec![]).await;
        note_access(&state, "net", false);
        note_access(&state, "net", false);
        let entries = || crate::network_journal::read(&state.database, "net", &Default::default()).unwrap();
        assert!(entries().is_empty());
        note_access(&state, "net", true);
        note_access(&state, "net", true);
        let written = entries();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0]["kind"], "access.deployments");
        assert_eq!(written[0]["detail"]["full"], true);
        note_access(&state, "net", false);
        assert_eq!(entries().len(), 2);
        // Another network starts from its own first view.
        note_access(&state, "other", true);
        assert!(crate::network_journal::read(&state.database, "other", &Default::default()).unwrap().is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{EnrollmentRole, NetworkSettings};

    fn serving(id: &str, model: &str, deploy: &str, start: u32, end: u32) -> PeerInfo {
        let mut peer = crate::gateway::testkit::peer(id, id, 9);
        peer.model = model.into();
        peer.deploy_id = deploy.into();
        peer.start_layer = start;
        peer.end_layer = end;
        peer.total_layers = 30;
        peer
    }

    /// Privacy on, a worker sees only the deployments it serves a part of,
    /// with its own parts; an admin, or a role the admin opened while privacy
    /// is off, sees them all. Nothing in the answer names another node.
    #[test]
    fn a_member_sees_its_own_parts_unless_the_admin_opens_the_list() {
        let peers = vec![
            serving("w1", "m1", "d1", 0, 14),
            serving("w2", "m1", "d1", 15, 29),
            serving("w3", "m2", "d2", 0, 29),
        ];
        let own = deployments_in(&peers, "w1", false, false);
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].model, "m1");
        assert_eq!(own[0].own_parts, vec![[0, 14]]);
        assert_eq!(deployments_in(&peers, "w1", true, false).len(), 2);
        assert!(deployments_in(&peers, "visitor", false, false).is_empty());
        let text = serde_json::to_string(&deployments_in(&peers, "w1", true, false)).unwrap();
        assert!(!text.contains("w2") && !text.contains("w3"));

        let mut settings = NetworkSettings::default();
        assert!(settings.privacy);
        assert!(sees_all(&settings, Viewer::Admin));
        assert!(!sees_all(&settings, Viewer::Member(EnrollmentRole::Worker)));
        settings.deployments_visible_to = vec![EnrollmentRole::Worker];
        // Privacy on wins over the list.
        assert!(!sees_all(&settings, Viewer::Member(EnrollmentRole::Worker)));
        settings.privacy = false;
        assert!(sees_all(&settings, Viewer::Member(EnrollmentRole::Worker)));
        assert!(!sees_all(&settings, Viewer::Member(EnrollmentRole::Visitor)));
    }

    /// A member the admin opened the list to, worker or visitor, gets each
    /// part's node name and layers, in layer order, with its own marked; the
    /// ids stay out. Privacy on, or a role left out, gets none.
    #[test]
    fn an_opened_list_gives_a_worker_the_reduced_topology() {
        let mut second = serving("w2-id", "m1", "d1", 15, 29);
        second.hostname = "gpu-b".into();
        let mut first = serving("w1-id", "m1", "d1", 0, 14);
        first.hostname = "gpu-a".into();
        let peers = vec![second, first];
        let view = deployments_in(&peers, "w1-id", true, true);
        let parts = &view[0].parts;
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].node_name, "gpu-a");
        assert_eq!((parts[0].start_layer, parts[0].end_layer), (0, 14));
        assert!(parts[0].own);
        assert_eq!(parts[1].node_name, "gpu-b");
        assert_eq!(parts[1].start_layer, 15);
        assert!(!parts[1].own);
        let text = serde_json::to_string(&view).unwrap();
        assert!(!text.contains("w2-id"), "no node id crosses");

        let worker = Viewer::Member(EnrollmentRole::Worker);
        let visitor = Viewer::Member(EnrollmentRole::Visitor);
        let mut settings = NetworkSettings::default();
        assert!(!shows_topology(&settings, worker));
        settings.privacy = false;
        settings.deployments_visible_to = vec![EnrollmentRole::Worker];
        assert!(shows_topology(&settings, worker));
        assert!(!shows_topology(&settings, visitor));
        settings.deployments_visible_to = vec![EnrollmentRole::Worker, EnrollmentRole::Visitor];
        assert!(shows_topology(&settings, visitor));
        assert!(shows_topology(&settings, Viewer::Admin));
    }
}
