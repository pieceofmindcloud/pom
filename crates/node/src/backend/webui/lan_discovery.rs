//! LAN discovery on the operator's side (spec `2026-12-20-lan-discovery-design.md`):
//! what this machine does on the LAN for each network
//! (`GET /api/ui/lan-discovery`), and the admins' LAN addresses a member
//! remembers, so a restart on a LAN without internet finds them again after
//! the pairing window closed (3.8). The mDNS itself is
//! `network/lan_discovery.rs`; the principal's switch is
//! `network::save_lan_discovery`.

use super::*;
use crate::lan_discovery as lan;
use axum::extract::State;

/// How often a member writes down its admins' LAN addresses.
const REMEMBER_EVERY: Duration = Duration::from_secs(60);
/// The admins remembered per network.
const REMEMBERED_ADMINS: usize = 8;

fn remembered_key(network_id: &str) -> String {
    format!("lan_admin_addrs:{network_id}")
}

/// One network's line of `GET /api/ui/lan-discovery`.
async fn network_line(
    network: &crate::network::Network,
    id: Option<String>,
    name: String,
    own: bool,
    running: &std::collections::BTreeMap<String, bool>,
    now: i64,
) -> Option<serde_json::Value> {
    let context = lan::context_of(network, own).await?;
    let active = lan::lan_active(context.mode, context.until, now);
    let service = running.get(&lan::service_name(&context.principal));
    Some(json!({
        "network_id": id,
        "name": name,
        "own": own,
        "mode": context.mode,
        "lan_window_until": context.until,
        "active": active,
        "admin": context.admin,
        "advertising": active && service == Some(&true),
        "listening": active && service.is_some(),
    }))
}

/// `GET /api/ui/lan-discovery`: for the own network and each membership, the
/// mode its principal chose and what this machine does about it: advertise
/// (an admin), listen (a member), or nothing.
pub(crate) async fn lan_discovery_status(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    let now = chrono::Utc::now().timestamp();
    let running = lan::lookup().map(|lookup| lookup.state()).unwrap_or_default();
    let mut networks = Vec::new();
    let registry = crate::registry::get();
    let own_id = registry.and_then(|registry| registry.own_id()).map(|id| id.0);
    let own_name = state.auth.read().await.network.public_name.clone();
    if let Some(line) = network_line(&state.network, own_id, own_name, true, &running, now).await {
        networks.push(line);
    }
    let memberships = state.auth.read().await.memberships.remote.clone();
    for membership in memberships {
        let Some(context) = registry.and_then(|registry| registry.get(&membership.network_id)) else {
            continue;
        };
        if let Some(line) = network_line(
            &context,
            Some(membership.network_id.0.clone()),
            membership.display_name.clone(),
            false,
            &running,
            now,
        )
        .await
        {
            networks.push(line);
        }
    }
    Json(json!({
        "networks": networks,
        "services": running.len(),
    }))
    .into_response()
}

/// The admins of `network` this member sees and their LAN addresses at the
/// endpoint port: endpoint id -> addresses.
async fn admin_lan_addrs(network: &crate::network::Network) -> std::collections::BTreeMap<String, Vec<String>> {
    let mut out = std::collections::BTreeMap::new();
    for peer in network.alive_peers().await {
        if !network.peer_is_admin(&peer) {
            continue;
        }
        let Some(endpoint) = peer.endpoint_id.clone() else {
            continue;
        };
        let addrs: Vec<String> = peer
            .endpoint_dialable_addrs()
            .into_iter()
            .filter(|text| {
                text.parse::<std::net::SocketAddr>()
                    .is_ok_and(|socket| lan_ip(socket.ip()))
            })
            .collect();
        if !addrs.is_empty() {
            out.insert(endpoint, addrs);
        }
        if out.len() >= REMEMBERED_ADMINS {
            break;
        }
    }
    out
}

fn lan_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

/// Hands the remembered addresses of every membership's admins to the
/// endpoint as dial hints. Hints, never identities: the dial still proves
/// the key.
fn offer_remembered(state: &GatewayState, network_ids: &[String]) {
    for network_id in network_ids {
        let Ok(Some(text)) = state.database.local_setting_json(&remembered_key(network_id)) else {
            continue;
        };
        let Ok(saved) = serde_json::from_str::<std::collections::BTreeMap<String, Vec<String>>>(&text)
        else {
            continue;
        };
        for (endpoint, addrs) in saved {
            if let Some(id) = crate::p2p::parse_endpoint_id(&endpoint) {
                crate::registry::dial_hint(crate::p2p::endpoint_addr(id, &addrs));
            }
        }
    }
}

/// A member remembers its admins' LAN addresses for each membership, and
/// offers them to the endpoint at start (LAN discovery spec, 3.8).
pub(crate) fn spawn_lan_address_keeper(state: GatewayState) {
    tokio::spawn(async move {
        let mut offered = false;
        let mut tick = tokio::time::interval(REMEMBER_EVERY);
        loop {
            tick.tick().await;
            let memberships: Vec<String> = state
                .auth
                .read()
                .await
                .memberships
                .remote
                .iter()
                .map(|m| m.network_id.0.clone())
                .collect();
            if !offered {
                offered = true;
                offer_remembered(&state, &memberships);
                continue;
            }
            let Some(registry) = crate::registry::get() else {
                continue;
            };
            for network_id in &memberships {
                let id = crate::memberships::NetworkId::new(network_id.clone());
                let Some(context) = registry.get(&id) else {
                    continue;
                };
                let addrs = admin_lan_addrs(&context).await;
                if addrs.is_empty() {
                    continue;
                }
                let key = remembered_key(network_id);
                let saved = state.database.local_setting_json(&key).ok().flatten();
                let fresh = serde_json::to_string(&addrs).unwrap_or_default();
                if saved.as_deref() != Some(fresh.as_str()) {
                    if let Err(error) = state.database.save_local_setting(&key, &addrs) {
                        warn!("could not remember the admins' LAN addresses: {error:#}");
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::testkit::{body_of, state_with};

    #[tokio::test]
    async fn the_status_names_the_own_network_and_what_this_machine_does() {
        let state = state_with("self", vec![]).await;
        let answer = body_of(
            lan_discovery_status(ConnectionAuth, State(state.clone()))
                .await,
        )
        .await;
        let networks = answer["networks"].as_array().cloned().unwrap_or_default();
        for line in &networks {
            assert_eq!(line["mode"], "off");
            assert_eq!(line["active"], false);
            assert_eq!(line["advertising"], false);
        }
    }

    #[test]
    fn only_lan_addresses_are_remembered() {
        assert!(lan_ip("10.0.0.2".parse().unwrap()));
        assert!(lan_ip("fe80::1".parse().unwrap()));
        assert!(!lan_ip("8.8.8.8".parse().unwrap()));
        assert!(!lan_ip("2001:db8::1".parse().unwrap()));
    }
}
