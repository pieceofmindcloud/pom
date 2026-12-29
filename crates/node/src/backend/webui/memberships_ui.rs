//! The local operator's view of the networks this machine joined (plan task
//! 6.1): `GET /api/ui/memberships`, `PUT /api/ui/memberships/{id}` (quotas
//! and delegation) and `DELETE /api/ui/memberships/{id}` (leave). All three
//! are `LocalOnly`: no node of any network reaches them.

use super::*;

/// What the backend knows of a membership's link right now. A banned
/// membership is ended at once (plan task 3.3), so it never lists.
fn link_state(running: bool, peers: usize) -> &'static str {
    match (running, peers) {
        (false, _) => "unreachable",
        (true, 0) => "connecting",
        (true, _) => "connected",
    }
}

/// The last balance a network reported for this machine's visits there and
/// what it charged in total, from `x402_spend` (`host` is that network's
/// principal node id). Earnings as a worker are not tracked locally.
fn credit_of(state: &GatewayState, host: &str) -> (Option<i64>, i64) {
    if host.is_empty() {
        return (None, 0);
    }
    state
        .database
        .with_read("read a membership's spend", |c| {
            let spent: i64 = c.query_row(
                "SELECT COALESCE(SUM(charged_micro), 0) FROM x402_spend WHERE host_network = ?",
                [host],
                |row| row.get(0),
            )?;
            let balance: Option<i64> = c
                .query_row(
                    "SELECT balance_micro FROM x402_spend WHERE host_network = ? ORDER BY id DESC LIMIT 1",
                    [host],
                    |row| row.get(0),
                )
                .ok()
                .flatten();
            Ok((balance, spent))
        })
        .unwrap_or((None, 0))
}

/// `GET /api/ui/memberships` - the own network and every membership, with
/// role, link state, quotas, delegation, inference port and credit.
pub(super) async fn list_memberships(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    let config = state.auth.read().await.clone();
    let own_id = crate::memberships::NetworkId::of_document(&state.admin_trust.document());
    let own_peers = state.network.peer_count().await;
    let registry = crate::registry::get();
    let mut remote = Vec::new();
    for membership in &config.memberships.remote {
        let context = registry.and_then(|r| r.get(&membership.network_id));
        let running = context.as_ref().is_some_and(|c| !c.is_stopped());
        let peers = match &context {
            Some(context) => context.peer_count().await,
            None => 0,
        };
        let host = context
            .as_ref()
            .and_then(|c| c.admission_parts())
            .map(|(_, trust)| trust.document().principal().node_id)
            .unwrap_or_default();
        let (balance, spent) = credit_of(&state, &host);
        let loaded = match registry.and_then(|r| r.runtime(&membership.network_id)) {
            Some(runtime) => runtime.config().await.map(|cfg| cfg.model_label),
            None => None,
        };
        remote.push(json!({
            "network_id": membership.network_id.as_str(),
            "name": membership.display_name,
            "label": crate::openai::memberships_label(&config.memberships, membership),
            "role": held_role(membership, context.as_deref()),
            "state": link_state(running, peers),
            // A visitor sees a network's models and nothing of its inside:
            // how many machines it sees there stays on this node.
            "peers": (membership.role != crate::memberships::RemoteRole::Visitor).then_some(peers),
            "delegated": membership.delegated,
            "validator": membership.validator,
            // The one network this machine works for (single-network workers).
            "serving": membership.role == crate::memberships::RemoteRole::Worker && !membership.validator,
            "quotas": membership.quotas,
            "inference_port": membership.inference_port,
            "joined_at": membership.joined_at,
            "metered": crate::metering::context_for(Some(&membership.network_id)).is_some(),
            // Visitor verification (spec 11): whether that network stamps
            // its answers, this machine's opt-in and the network's status.
            "attestations": match context.as_ref().and_then(|c| c.admission_parts()) {
                Some((auth, _)) => auth.read().await.network.metering.visitor_attestations,
                None => membership.network.metering.visitor_attestations,
            },
            "verify_answers": membership.verify_answers,
            "verification_status": (membership.role == crate::memberships::RemoteRole::Visitor).then(|| {
                crate::attestation::visitor_job::status_of(
                    &state.database,
                    membership.network_id.as_str(),
                    membership.verify_answers,
                )
            }),
            "loaded": loaded,
            "credit": { "balance_micro": balance, "spent_micro": spent },
            "earnings_micro": serde_json::Value::Null,
        }));
    }
    Json(json!({
        "own": {
            "network_id": own_id.as_str(),
            "name": config.network.public_name,
            "role": config.profile,
            "state": if own_peers > 0 { "connected" } else { "alone" },
            "peers": own_peers,
        },
        "remote": remote,
        // Networks that ended a membership (banned, expired), until dismissed.
        "ended": config.memberships.ended,
        "worker_network_id": config.memberships.worker().map(|m| m.network_id.as_str().to_string()),
    }))
    .into_response()
}

/// `GET /api/ui/memberships/{id}/network` - what a network this machine
/// joined tells its members about itself, read from the copy its principal
/// pushed over the membership feed (`apply_remote_settings`): no call to that
/// network. Only what every member already holds, never a key, plus what its
/// rules mean for this machine's role there (`network_view::sees_all`).
pub(super) async fn membership_network(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
) -> Response {
    let id = crate::memberships::NetworkId::new(id.trim());
    let config = state.auth.read().await;
    let Some(membership) = config.memberships.remote.iter().find(|m| m.network_id == id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "reason": "not_a_member", "error": "this machine is not a member of that network" })),
        )
            .into_response();
    };
    let context = crate::registry::get().and_then(|r| r.get(&membership.network_id));
    let role = held_role(membership, context.as_deref());
    Json(joined_network_view(membership, role)).into_response()
}

/// The role this machine holds in a joined network: its context's profile,
/// which is admin once that network's roster names this machine (a
/// secondary admin, `registry::membership_profile`), else the role it was
/// admitted with. A membership with no context yet shows the admitted one.
pub(super) fn held_role(
    membership: &crate::memberships::RemoteMembership,
    context: Option<&crate::network::Network>,
) -> crate::profile::NodeProfile {
    let admitted = membership.role.profile();
    match context {
        Some(context) if admitted != crate::profile::NodeProfile::Visitor => context.profile(),
        _ => admitted,
    }
}

/// The member-facing portrait of a joined network, from its stored settings,
/// for the role this machine holds there (`held_role`).
pub(super) fn joined_network_view(
    membership: &crate::memberships::RemoteMembership,
    held: crate::profile::NodeProfile,
) -> serde_json::Value {
    let network = &membership.network;
    let visitor = held == crate::profile::NodeProfile::Visitor;
    let admin = held == crate::profile::NodeProfile::Admin;
    let role = if visitor {
        crate::config::EnrollmentRole::Visitor
    } else {
        crate::config::EnrollmentRole::Worker
    };
    // An admin holds the network's whole view and plans its own requests.
    let sees_all_deployments =
        admin || crate::network_view::sees_all(network, crate::network_view::Viewer::Member(role));
    json!({
        "network_id": membership.network_id.as_str(),
        "name": if network.public_name.is_empty() { membership.display_name.clone() } else { network.public_name.clone() },
        "organization": network.organization,
        "description": network.description,
        "rules": network.rules,
        "channels": network.channels,
        "listing": network.listing,
        "admission": network.admission,
        "connections": network.connections,
        "city": network.city,
        "country_name": network.country_name,
        "role": held,
        "validator": membership.validator,
        // What the admins' rules give this machine there.
        "sees_all_deployments": sees_all_deployments,
        "may_use_models": visitor || admin || network.workers_consume,
        "chat_open_to_visitors": network.chat_visitors,
        "metering": network.metering.enabled,
        "payments": network.payments.enabled,
        // The network lets visitors check their answers (its card's flag).
        "attestations": network.metering.visitor_attestations,
    })
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct MembershipUpdate {
    #[serde(default)]
    pub quotas: Option<crate::memberships::MembershipQuotas>,
    #[serde(default)]
    pub delegated: Option<bool>,
    /// Check this network's answers on this machine (visitor verification).
    #[serde(default)]
    pub verify_answers: Option<bool>,
    /// Asks per day for stamped answers' material; `null` keeps it.
    #[serde(default)]
    pub asks_per_day: Option<u32>,
}

/// `PUT /api/ui/memberships/{id}` - changes a membership's quotas and
/// delegation, saved in `pom.json` and applied at once to every running
/// membership context (the delegation limit depends on all of them).
pub(super) async fn update_membership(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
    Json(update): Json<MembershipUpdate>,
) -> Response {
    let id = crate::memberships::NetworkId::new(id.trim());
    let mut config = state.auth.write().await;
    let mut updated = config.clone();
    let Some(membership) = updated.memberships.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "reason": "not_a_member", "error": "this machine is not a member of that network" })),
        )
            .into_response();
    };
    if let Some(quotas) = update.quotas {
        membership.quotas = quotas;
    }
    if let Some(delegated) = update.delegated {
        // Only the network this machine works for may manage it.
        if delegated
            && (membership.role != crate::memberships::RemoteRole::Worker || membership.validator)
        {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "reason": "not_the_worker_network", "error": "only the network this machine works for can manage it" })),
            )
                .into_response();
        }
        membership.delegated = delegated;
    }
    if let Some(verify) = update.verify_answers {
        // Only a visitor's answers are stamped.
        if verify && membership.role != crate::memberships::RemoteRole::Visitor {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "reason": "not_a_visitor", "error": "only a visitor's answers are stamped" })),
            )
                .into_response();
        }
        membership.verify_answers = verify;
    }
    if let Some(asks) = update.asks_per_day {
        membership.asks_per_day = Some(asks.min(crate::attestation::MAX_ASKS_PER_DAY));
    }
    let saved = membership.clone();
    if let Err(error) = updated.save() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("could not save the config: {error:#}") })),
        )
            .into_response();
    }
    *config = updated.clone();
    drop(config);
    apply_to_contexts(&updated).await;
    Json(json!({
        "network_id": saved.network_id.as_str(),
        "quotas": saved.quotas,
        "delegated": saved.delegated,
        "verify_answers": saved.verify_answers,
        "asks_per_day": saved.asks_per_day.unwrap_or(crate::attestation::DEFAULT_ASKS_PER_DAY),
    }))
    .into_response()
}

/// Copies the saved quotas and delegation into each running membership
/// context's config, so nothing waits for a restart.
async fn apply_to_contexts(own: &crate::config::Config) {
    let Some(registry) = crate::registry::get() else {
        return;
    };
    for membership in &own.memberships.remote {
        let Some(context) = registry.get(&membership.network_id) else {
            continue;
        };
        let Some((auth, _)) = context.admission_parts() else {
            continue;
        };
        // The announce carries the delegation too, so the admins see it.
        context.set_admin_delegated(membership.delegated);
        let mut config = auth.write().await;
        config.admin_delegated = membership.delegated;
        config.serving_quotas = membership.quotas;
    }
}

/// `DELETE /api/ui/memberships/ended/{id}` - dismisses the notice of a
/// membership that network ended.
pub(super) async fn dismiss_ended(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
) -> Response {
    let id = crate::memberships::NetworkId::new(id.trim());
    let mut config = state.auth.write().await;
    let mut updated = config.clone();
    let before = updated.memberships.ended.len();
    updated
        .memberships
        .ended
        .retain(|entry| entry.network_id != id);
    if updated.memberships.ended.len() == before {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "reason": "no_notice" })),
        )
            .into_response();
    }
    if let Err(error) = updated.save() {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("{error:#}") })),
        )
            .into_response();
    }
    *config = updated;
    Json(json!({ "dismissed": id.as_str() })).into_response()
}

/// `DELETE /api/ui/memberships/{id}` - leaves that membership, as
/// `POST /api/ui/network/leave` with its id.
pub(super) async fn delete_membership(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Path(id): Path<String>,
) -> Response {
    let own_id = crate::memberships::NetworkId::of_document(&state.admin_trust.document());
    if own_id.as_str() == id.trim() {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "reason": "own_network", "error": "the own network is always on; it cannot be left" })),
        )
            .into_response();
    }
    leave_membership(&state, id.trim()).await
}

#[cfg(test)]
mod memberships_ui_tests {
    use super::link_state;

    #[test]
    fn link_state_follows_context_and_peers() {
        assert_eq!(link_state(false, 3), "unreachable");
        assert_eq!(link_state(true, 0), "connecting");
        assert_eq!(link_state(true, 2), "connected");
    }
}

#[cfg(test)]
mod joined_network_tests {
    use super::*;
    use crate::memberships::{NetworkId, RemoteMembership, RemoteRole};

    fn membership(role: RemoteRole, network: crate::config::NetworkSettings) -> RemoteMembership {
        RemoteMembership {
            network_id: NetworkId::new("net-b"),
            display_name: "saved name".into(),
            role,
            connection_key: "secret-key".into(),
            network,
            bootstrap_nodes: vec![],
            relay_peers: vec![],
            delegated: false,
            quotas: Default::default(),
            joined_at: 0,
            inference_port: None,
            validator: false,
            verify_answers: false,
            asks_per_day: None,
        }
    }

    /// A joined network's portrait comes from the settings its principal
    /// pushed, says what its rules give this machine's role there, and never
    /// carries that network's connection key.
    #[test]
    fn a_joined_network_tells_what_its_rules_give_this_role() {
        let network = crate::config::NetworkSettings {
            public_name: "POM-NETWORK".into(),
            rules: "- Be kind".into(),
            privacy: false,
            deployments_visible_to: vec![crate::config::EnrollmentRole::Worker],
            workers_consume: false,
            ..Default::default()
        };
        use crate::profile::NodeProfile;
        let worker = joined_network_view(&membership(RemoteRole::Worker, network.clone()), NodeProfile::Worker);
        assert_eq!(worker["name"], "POM-NETWORK");
        assert_eq!(worker["rules"], "- Be kind");
        assert_eq!(worker["role"], "worker");
        assert_eq!(worker["sees_all_deployments"], true);
        assert_eq!(worker["may_use_models"], false);
        assert!(!worker.to_string().contains("secret-key"));

        let visitor = joined_network_view(&membership(RemoteRole::Visitor, network.clone()), NodeProfile::Visitor);
        assert_eq!(visitor["sees_all_deployments"], false);
        assert_eq!(visitor["may_use_models"], true);

        // A worker that network promoted to secondary admin: its page says
        // admin, with the whole view and the models, whatever the rules give
        // a worker.
        let closed = crate::config::NetworkSettings { deployments_visible_to: vec![], ..network };
        let admin = joined_network_view(&membership(RemoteRole::Worker, closed), NodeProfile::Admin);
        assert_eq!(admin["role"], "admin");
        assert_eq!(admin["sees_all_deployments"], true);
        assert_eq!(admin["may_use_models"], true);

        // A network that named itself nothing keeps the name saved at join.
        let unnamed = joined_network_view(&membership(RemoteRole::Worker, Default::default()), NodeProfile::Worker);
        assert_eq!(unnamed["name"], "saved name");
    }

    /// The role shown for a joined network is the one held there: no
    /// context yet shows the admitted role, and a visitor never rises.
    #[test]
    fn the_held_role_is_the_admitted_one_without_a_context() {
        use crate::profile::NodeProfile;
        let worker = membership(RemoteRole::Worker, Default::default());
        assert_eq!(held_role(&worker, None), NodeProfile::Worker);
        let visitor = membership(RemoteRole::Visitor, Default::default());
        assert_eq!(held_role(&visitor, None), NodeProfile::Visitor);
    }
}
