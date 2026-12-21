//! Authenticated ratchet of the network Chat policy.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::network_chat::NetworkChat;
use crate::peer_client::PeerClients;

pub const NETWORK_CHAT_POLICY_PATH: &str = "/api/cluster/network-chat";

#[derive(Debug, PartialEq)]
pub enum PolicyOutcome {
    Unchanged,
    Fetch { principal: String },
    Adopt(bool),
}

pub fn on_announce(
    local: bool,
    announced: bool,
    from_principal: bool,
    principal_id: &str,
) -> PolicyOutcome {
    if !from_principal || announced == local {
        PolicyOutcome::Unchanged
    } else {
        PolicyOutcome::Fetch {
            principal: principal_id.to_string(),
        }
    }
}

pub fn adopt_or_keep(local: bool, fetched: Result<bool>) -> PolicyOutcome {
    match fetched {
        Ok(value) if value != local => PolicyOutcome::Adopt(value),
        Ok(_) => PolicyOutcome::Unchanged,
        Err(error) => {
            warn!("network Chat policy fetch failed, keeping {local}: {error}");
            PolicyOutcome::Unchanged
        }
    }
}

#[derive(Deserialize)]
struct NetworkChatReply {
    network_chat_enabled: bool,
}

pub(crate) async fn fetch_from_principal_candidates(
    clients: &PeerClients,
    principal_id: &str,
    base_urls: &[String],
    connection_key: &str,
    signing_key: &ed25519_dalek::SigningKey,
    authority_principal: &crate::network_authority::AuthorityPrincipal,
    trust: &crate::network_authority::NetworkAuthority,
    tunnel: Option<&crate::peer_client::TunnelPeer>,
) -> Result<bool> {
    let headers = crate::gateway::GatewayState::signed_control_headers_for(
        signing_key,
        authority_principal.clone(),
        trust,
        "GET",
        NETWORK_CHAT_POLICY_PATH,
        &[],
    )?;
    let response = clients
        .get_internal_from_candidates(
            principal_id,
            base_urls,
            NETWORK_CHAT_POLICY_PATH,
            connection_key,
            &headers,
            tunnel,
        )
        .await
        .context("could not reach the principal")?;
    Ok(response
        .json::<NetworkChatReply>()
        .context("network Chat response did not parse")?
        .network_chat_enabled)
}

pub fn spawn_ratchet(
    net: Arc<crate::network::Network>,
    _clients: Arc<PeerClients>,
    auth: Arc<RwLock<crate::config::Config>>,
    chat: Arc<NetworkChat>,
    signing_key: Arc<ed25519_dalek::SigningKey>,
    authority_principal: crate::network_authority::AuthorityPrincipal,
    trust: Arc<crate::network_authority::NetworkAuthority>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, bool)>();
    net.set_network_chat_probe(tx);
    tokio::spawn(async move {
        while let Some((principal, announced_tls)) = rx.recv().await {
            let Some(peer) = net
                .alive_peers()
                .await
                .into_iter()
                .find(|peer| peer.node_id == principal)
            else {
                continue;
            };
            let candidates = net.order_gateway_bases(
                &peer.node_id,
                peer.gateway_candidates_with_tls(announced_tls),
            );
            if candidates.is_empty() {
                warn!("principal {principal} does not announce a gateway port; network Chat policy could not be confirmed");
                continue;
            }
            let (local, connection_key) = {
                let cfg = auth.read().await;
                (
                    net.network_chat_enabled(),
                    crate::auth::internal_node_token(&cfg).unwrap_or_default(),
                )
            };
            let probe = PeerClients::new(std::time::Duration::from_secs(10));
            probe.set_tls(announced_tls);
            let fetched = fetch_from_principal_candidates(
                &probe,
                &principal,
                &candidates,
                &connection_key,
                &signing_key,
                &authority_principal,
                &trust,
                crate::peer_client::TunnelPeer::from_peer(&peer).as_ref(),
            )
            .await;
            if let PolicyOutcome::Adopt(value) = adopt_or_keep(local, fetched) {
                {
                    let mut cfg = auth.write().await;
                    cfg.network_chat_enabled = value;
                    if let Err(error) = cfg.save() {
                        warn!("network Chat policy confirmed but not written: {error}");
                    }
                }
                net.set_network_chat_enabled(value);
                chat.set_enabled(value);
                info!(
                    "network Chat policy adopted from the principal: {}",
                    if value { "on" } else { "off" }
                );
            }
        }
    });
}
