//! Membership at run time (network key identity spec, 4.5): every admin
//! holds the network's admission list in the admins' shared database
//! (`network_sync.rs`) and decides on it; a member asks an admin whether a
//! caller it does not know is a member (`POST
//! /api/internal/network/member-status`, `install_member_oracles`) and is
//! told on its feed when one it asked about stops being one
//! (`member_dropped`). A ban or a visitor's expiry is a status of the
//! admission row (`banned`, `expired`); the member it names learns it on its
//! feed (`removed`) or, with no admin in sight, from the principal's lobby
//! (`spawn_removal_check`). The members also keep their relay passes fresh by
//! asking an admin.
//!
//! The lobby is the principal's, and so is rotating the connection key when
//! a member leaves or is banned; a decision any admin takes reaches the
//! principal as a row of the shared database.

use super::*;
use crate::auth::InternalNodeAuth;
use crate::network_lobby::{AdmissionRecord, AdmissionStatus};
use axum::extract::State;
use serde_json::Value;
use tracing::{debug, info, warn};

pub(crate) const RELAYS_PATH: &str = "/api/internal/membership/relays";
/// Where a member asks an admin about another machine.
pub(crate) const MEMBER_STATUS_PATH: &str = "/api/internal/network/member-status";
/// How often a member renews its relay passes and a secondary rereads the
/// list.
const KEEPER_TICK: Duration = Duration::from_secs(30);
/// How soon a member with no passes looks again: for an admin to show up,
/// and after a refused request, doubling up to `KEEPER_TICK`. Right after a
/// join or a boot no admin has been heard yet; waiting the whole tick there
/// left a visitor with no models for up to 30 s.
const RELAY_RETRY_MIN: Duration = Duration::from_secs(2);
const MEMBERSHIP_TIMEOUT: Duration = Duration::from_secs(10);

/// Whether this node is an admin of its own chain.
pub(crate) fn is_admin(state: &GatewayState) -> bool {
    crate::network_authority::control_issuer_is_admin(
        &state.admin_trust.document(),
        &state.authority_principal,
    )
}

/// Whether this node is the chain's principal.
pub(crate) fn is_principal(state: &GatewayState) -> bool {
    is_admin(state) && state.admin_trust.principal().pubkey == state.authority_principal.pubkey
}

fn refused(reason: &'static str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "error": reason, "reason": reason })),
    )
        .into_response()
}

/// The admin who signed `auth`, when it is one of the network's.
pub(crate) fn admin_caller(state: &GatewayState, auth: &InternalNodeAuth) -> bool {
    auth.principal().is_some_and(|issuer| {
        crate::network_authority::control_issuer_is_admin(&state.admin_trust.document(), issuer)
    })
}

/// The role this admin can pass for `caller` with: the one its admission
/// gave it (an instance of a member takes its host's).
async fn role_to_admit(
    state: &GatewayState,
    caller: &crate::network_authority::AuthorityPrincipal,
) -> Option<crate::config::EnrollmentRole> {
    let status = state.network.member_status_here(&caller.node_id, &caller.pubkey).await?;
    status.member.then_some(status.role).flatten()
}

/// The role `member` holds in this admin's network, `None` when it is not
/// (or no longer) admitted: what the membership feed checks on every look.
pub(crate) async fn member_role(
    state: &GatewayState,
    member: &crate::network_authority::AuthorityPrincipal,
) -> Option<crate::config::EnrollmentRole> {
    role_to_admit(state, member).await
}

/// `POST /api/internal/membership/relays` - on an admin: the relay passes it
/// signs for the member that signed the request, for this network's visitor
/// relays. An admin signs its own passes and asks for none; a machine nobody
/// admitted gets none. The membership token this route used to answer with
/// was retired 2026-11-15 (phase C3): the vouches prove membership now.
pub(crate) async fn internal_relays(
    auth: InternalNodeAuth,
    State(state): State<GatewayState>,
) -> Response {
    let Some(caller) = auth.principal().cloned() else {
        return refused("signature_required");
    };
    if !is_admin(&state) {
        return refused("not_an_admin");
    }
    let document = state.admin_trust.document();
    if crate::network_authority::control_issuer_is_admin(&document, &caller) {
        return refused("admins_sign_their_own_passes");
    }
    if role_to_admit(&state, &caller).await.is_none() {
        return refused("not_admitted");
    }
    Json(json!({
        "relays": relay_passes(&state, &caller.node_id).await,
    }))
    .into_response()
}

/// The visitors' anonymous relays this admin sees, each with a fresh pass,
/// for `member` (its own relay left out). On an admin only: passes are
/// signed with the admin's key.
pub(crate) async fn relay_passes(
    state: &GatewayState,
    member: &str,
) -> Vec<crate::network::AnonymousRelay> {
    // A direct-only member (`--no-iroh`) holds no ephemeral endpoint and dials
    // no visitor relay: passes for it would go nowhere (spec 2026-11-15).
    if member == state.network.node_id && state.network.is_direct_only()
        || state.network.peer_direct_only(member).await
    {
        return Vec::new();
    }
    let now = chrono::Utc::now().timestamp();
    let document = state.admin_trust.document();
    let mut relays = Vec::new();
    for peer in state.network.alive_peers().await {
        if peer.node_id == member || !crate::gateway::peer_is_visitor(state, &peer) {
            continue;
        }
        let Some(url) = peer
            .relay
            .as_ref()
            .filter(|offer| offer.anonymous)
            .and_then(|offer| offer.url.clone())
        else {
            continue;
        };
        // The URL is the visitor's own claim: a pass goes only to a relay on a
        // public host the peer is reached at, never one it points elsewhere.
        if !relay_url_is_peers(&url, &peer) {
            debug!(
                "no relay pass for {url}: not a public address of {}",
                peer.node_id
            );
            continue;
        }
        match crate::relay_pass::issue(
            &state.authority_signing_key,
            &state.authority_principal,
            &document,
            &url,
            now,
        ) {
            Ok(pass) => relays.push(crate::network::AnonymousRelay { url, pass }),
            Err(error) => debug!("no relay pass for {url}: {error:#}"),
        }
    }
    relays
}

/// Host of `http(s)://host:port/`, without IPv6 brackets.
fn url_host(url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))?;
    let authority = rest.split('/').next()?;
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host),
    };
    (!host.is_empty()).then_some(host)
}

/// Whether `url` names a relay on a public host that is one of `peer`'s own
/// addresses (announced, or the source its packets came from).
fn relay_url_is_peers(url: &str, peer: &crate::network::PeerInfo) -> bool {
    let Some(host) = url_host(url) else {
        return false;
    };
    if crate::addrs::is_private_or_local(host) {
        return false;
    }
    std::iter::once(&peer.addr)
        .chain(peer.addr_candidates.iter())
        .filter_map(|addr| addr.parse::<std::net::SocketAddr>().ok())
        .any(|addr| addr.ip().to_string() == host)
}

#[cfg(test)]
mod relay_url_tests {
    use super::*;

    fn peer(addrs: &[&str]) -> crate::network::PeerInfo {
        let mut peer = crate::gateway::testkit::peer("visitor", "visitor", 8080);
        peer.addr = addrs[0].to_string();
        peer.addr_candidates = addrs.iter().map(|a| a.to_string()).collect();
        peer
    }

    #[test]
    fn a_pass_goes_only_to_a_relay_on_the_peers_own_public_address() {
        let visitor = peer(&["203.0.113.5:42777", "[2001:db8::5]:42777"]);
        assert!(relay_url_is_peers("http://203.0.113.5:52000/", &visitor));
        assert!(relay_url_is_peers("http://[2001:db8::5]:52000/", &visitor));
        // Another host, a private one, or no URL at all.
        assert!(!relay_url_is_peers("http://198.51.100.9:52000/", &visitor));
        assert!(!relay_url_is_peers(
            "http://10.0.0.5:52000/",
            &peer(&["10.0.0.5:42777"])
        ));
        assert!(!relay_url_is_peers("relay.example", &visitor));
    }
}

/// Applies one decision on the network's admission list, on any admin.
/// Forgetting a machine that was approved takes its membership away, and it
/// still holds the connection key: same treatment as a departure. An admin
/// is not removed this way: its role is the chain's, and only the principal
/// demotes.
pub(crate) async fn apply_decision(state: &GatewayState, decision: AdmissionDecision) -> Response {
    let status = match decision.decision.as_str() {
        "approve" => Some(AdmissionStatus::Approved),
        "reject" => Some(AdmissionStatus::Rejected),
        "forget" => None,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "decision must be approve, reject or forget" })),
            )
                .into_response()
        }
    };
    let node_id = decision.node_id.trim();
    let document = state.admin_trust.document();
    if document.admins().iter().any(|admin| admin.node_id == node_id)
    {
        return (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "an admin is not removed through admissions",
                "reason": "admin_target",
            })),
        )
            .into_response();
    }
    // Forgetting an approved member is a ban: the row stays, so the lobby
    // refuses it until an admin approves it again.
    let status = match status {
        None if state
            .network_chat
            .admission_of(node_id)
            .is_some_and(|record| record.status == AdmissionStatus::Approved) =>
        {
            Some(AdmissionStatus::Banned)
        }
        other => other,
    };
    if !state.network_chat.decide_admission(node_id, status) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let decided = match status {
        Some(AdmissionStatus::Approved) => "approved",
        Some(AdmissionStatus::Rejected) => "declined",
        Some(AdmissionStatus::Banned) => "banned",
        _ => "removed",
    };
    let role = state
        .network_chat
        .admission_of(node_id)
        .map(|record| match record.role {
            crate::config::EnrollmentRole::Worker => "worker",
            crate::config::EnrollmentRole::Visitor => "visitor",
        });
    crate::network_journal::note(
        state,
        crate::network_journal::Level::Info,
        "admission.decided",
        &match role {
            Some(role) => format!(
                "Admission {decided}: {} as {role}",
                crate::network::short(node_id)
            ),
            None => format!("Admission {decided}: {}", crate::network::short(node_id)),
        },
        json!({ "node_id": node_id, "decision": decided }),
    );
    if status == Some(AdmissionStatus::Approved) {
        let account = state
            .network_chat
            .admission_of(node_id)
            .and_then(|r| r.account);
        if let Some(account) = account {
            crate::payments::runtime::open_account(
                &account,
                decision.grant_micro.unwrap_or(0),
                node_id,
            );
        }
    }
    super::network_sync::settle_changes(state).await;
    Json(state.network_chat.admissions()).into_response()
}

/// Approved visitors unseen for `membership::VISITOR_EXPIRY_SECS`, by the last
/// time they were live (or their approval, before the first sighting).
/// Workers and validators never expire, and neither does anyone seen in this
/// tick.
pub(crate) fn expired_visitors(
    records: &[AdmissionRecord],
    alive: &std::collections::HashSet<String>,
    now: i64,
) -> Vec<String> {
    records
        .iter()
        .filter(|record| {
            record.status == AdmissionStatus::Approved
                && record.role == crate::config::EnrollmentRole::Visitor
                && !alive.contains(&record.node_id)
        })
        .filter(|record| {
            let since = record.last_seen_at.or_else(|| {
                record
                    .decided_at
                    .as_deref()
                    .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                    .map(|at| at.timestamp())
            });
            since.is_some_and(|at| now - at > crate::membership::VISITOR_EXPIRY_SECS)
        })
        .map(|record| record.node_id.clone())
        .collect()
}

/// How often the principal looks for visitors to expire.
const EXPIRY_TICK: Duration = Duration::from_secs(5 * 60);

/// The principal's visitor expiry: each tick it notes which approved
/// visitors are live, and marks expired every one unseen for a day. The
/// visitor learns it like a ban (`removed`), and only a new approval by an
/// admin lets it back. Workers are exempt.
pub(crate) fn spawn_visitor_expiry(state: GatewayState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(EXPIRY_TICK);
        loop {
            ticker.tick().await;
            if !is_principal(&state) {
                continue;
            }
            let now = chrono::Utc::now().timestamp();
            let alive: std::collections::HashSet<String> = state
                .network
                .alive_peers()
                .await
                .into_iter()
                .map(|peer| peer.node_id)
                .collect();
            state.network_chat.note_visitors_seen(&alive, now);
            for node_id in expired_visitors(&state.network_chat.admissions(), &alive, now) {
                if expire_visitor(&state, &node_id).await {
                    info!(
                        "visitor {} not seen for a day: its approval expired",
                        crate::network::short(&node_id)
                    );
                }
            }
        }
    });
}

/// Marks a visitor expired for inactivity.
pub(crate) async fn expire_visitor(state: &GatewayState, node_id: &str) -> bool {
    let decided = state.network_chat.decide_admission(node_id, Some(AdmissionStatus::Expired));
    super::network_sync::settle_changes(state).await;
    decided
}

// ── Members ask an admin ─────────────────────────────────────────────────────

/// Who asked this admin about whom, per network, for `MEMBER_STATUS_TTL`: the
/// machines told when that member stops being one (`member_dropped`).
fn askers() -> &'static std::sync::Mutex<
    std::collections::HashMap<(String, String), std::collections::HashMap<String, std::time::Instant>>,
> {
    static ASKERS: std::sync::OnceLock<
        std::sync::Mutex<
            std::collections::HashMap<(String, String), std::collections::HashMap<String, std::time::Instant>>,
        >,
    > = std::sync::OnceLock::new();
    ASKERS.get_or_init(Default::default)
}

fn note_asker(network: &str, subject: &str, asker: &str) {
    let mut askers = askers().lock().unwrap_or_else(|e| e.into_inner());
    askers
        .entry((network.to_string(), subject.to_string()))
        .or_default()
        .insert(asker.to_string(), std::time::Instant::now());
}

/// The machines that asked about `subject` in the last `MEMBER_STATUS_TTL`,
/// forgotten once returned.
pub(crate) fn take_askers(network: &str, subject: &str) -> Vec<String> {
    let mut askers = askers().lock().unwrap_or_else(|e| e.into_inner());
    askers
        .remove(&(network.to_string(), subject.to_string()))
        .map(|asked| {
            asked
                .into_iter()
                .filter(|(_, at)| at.elapsed() < crate::network::MEMBER_STATUS_TTL)
                .map(|(asker, _)| asker)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct MemberStatusQuery {
    pub node_id: String,
    pub pubkey: String,
}

/// `POST /api/internal/network/member-status` - on an admin: whether
/// `{node_id, pubkey}` is a member, its role and whether it may consume, for
/// a caller that is itself a member. The call is mTLS between members, so
/// the answer needs no signature. The asker is remembered, to be told when
/// the answer stops holding.
pub(crate) async fn internal_member_status(
    auth: InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(query): Json<MemberStatusQuery>,
) -> Response {
    let Some(caller) = auth.principal().cloned() else {
        return refused("signature_required");
    };
    if !is_admin(&state) {
        return refused("not_an_admin");
    }
    let caller_is_member = admin_caller(&state, &auth)
        || state
            .network
            .member_status_here(&caller.node_id, &caller.pubkey)
            .await
            .is_some_and(|status| status.member);
    if !caller_is_member {
        return refused("not_admitted");
    }
    let Some(status) = state.network.member_status_here(&query.node_id, &query.pubkey).await else {
        return refused("not_an_admin");
    };
    note_asker(&crate::network_journal::network_of(&state), &query.node_id, &caller.node_id);
    Json(status).into_response()
}

/// Asks the admins in sight about `(node_id, pubkey)`, the one this machine
/// holds a feed with first. `None` when none answered.
async fn ask_admins(state: &GatewayState, node_id: String, pubkey: String) -> Option<crate::network::MemberStatus> {
    let document = state.admin_trust.document();
    let held = super::membership_feed::held_of(&crate::network_journal::network_of(state));
    let mut admins: Vec<_> = state
        .network
        .alive_peers()
        .await
        .into_iter()
        .filter(|peer| {
            peer.node_id != state.network.node_id
                && peer.gateway_port.is_some()
                && crate::network_authority::is_admin_key(&document, &peer.node_id, &peer.pubkey)
        })
        .collect();
    admins.sort_by_key(|peer| !held.contains(&peer.node_id));
    let query = MemberStatusQuery { node_id, pubkey };
    for admin in admins {
        let sent = crate::admin::post_in_network(state, &admin, MEMBER_STATUS_PATH, &query, MEMBERSHIP_TIMEOUT).await;
        match sent {
            Ok(response) if response.status().is_success() => {
                if let Ok(status) = response.json::<crate::network::MemberStatus>().await {
                    return Some(status);
                }
            }
            Ok(response) => debug!("{} answered {} to a member-status question", admin.node_id, response.status()),
            Err(error) => debug!("member-status question to {} failed: {error:#}", admin.node_id),
        }
    }
    None
}

/// Gives `state`'s network context what it needs to judge a caller: on an
/// admin the admission list, elsewhere a way to ask an admin. Called at the
/// start and on every sync tick, so a promotion or demotion switches it.
pub(crate) fn install_member_oracles(state: &GatewayState) {
    if state.network_chat.shared().is_some() {
        let chat = state.network_chat.clone();
        let auth = state.auth.clone();
        state.network.set_member_source(Some(Arc::new(move |node_id: &str| {
            let record = chat.admission_of(node_id)?;
            let workers_consume = auth.try_read().map(|config| config.network.workers_consume).unwrap_or(false);
            Some(crate::network::ListEntry {
                status: record.status,
                role: record.role,
                consume: record.role == crate::config::EnrollmentRole::Visitor
                    || (record.role == crate::config::EnrollmentRole::Worker && workers_consume),
            })
        })));
        state.network.set_member_asker(None);
    } else {
        state.network.set_member_source(None);
        let asking = state.clone();
        state.network.set_member_asker(Some(Arc::new(move |node_id, pubkey| {
            let state = asking.clone();
            Box::pin(async move { ask_admins(&state, node_id, pubkey).await })
        })));
    }
}

/// Ends a remote membership an admin removed (`removed` on the feed, or the
/// principal's lobby answer) and keeps the notice for the operator.
pub(crate) async fn end_removed_membership(state: &GatewayState, id: &crate::memberships::NetworkId, reason: &str) {
    warn!(target: crate::cluster_logs::MEMBERSHIP_TARGET, network = %id.short(), reason, "a remote network ended this membership");
    let name = state
        .auth
        .read()
        .await
        .memberships
        .get(id)
        .map(|m| m.display_name.clone())
        .unwrap_or_else(|| id.short().to_string());
    crate::network_journal::note_in(
        state,
        id.as_str(),
        crate::network_journal::Level::Error,
        "membership.ended",
        if reason == crate::membership::REASON_EXPIRED {
            "Membership ended: the visitor approval expired (unseen for a day); ask to join again"
        } else {
            "Membership ended: an admin removed this machine"
        },
        json!({ "reason": reason }),
    );
    let _ = super::lifecycle::end_membership(state, id, false).await;
    let mut config = state.auth.write().await;
    let mut updated = config.clone();
    updated.memberships.note_ended(crate::memberships::EndedMembership {
        network_id: id.clone(),
        name,
        reason: reason.to_string(),
        at: chrono::Utc::now().timestamp(),
    });
    if updated.save().is_ok() {
        *config = updated;
    }
}

/// How often a membership with no admin in sight asks its principal, over
/// the lobby, whether it was removed.
const LOBBY_REMOVAL_CHECK: Duration = Duration::from_secs(60);

/// A membership whose admins are all out of sight may have been removed
/// while it was away (a visitor that expired offline): the admins then stop
/// counting it as a peer, and no feed reaches it. Once a minute it asks the
/// principal over the lobby (`ClaimKey`), whose answer says whether it was
/// removed.
pub(crate) fn spawn_removal_check(state: GatewayState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(LOBBY_REMOVAL_CHECK);
        loop {
            ticker.tick().await;
            let Some(registry) = crate::registry::get() else { continue };
            for id in registry.remote_ids() {
                let Some(context) = registry.get(&id) else { continue };
                if context.is_detached() {
                    continue;
                }
                let Some((_, trust)) = context.admission_parts() else { continue };
                let document = trust.document();
                let admin_in_sight = context.alive_peers().await.iter().any(|peer| {
                    peer.node_id != context.node_id
                        && crate::network_authority::is_admin_key(&document, &peer.node_id, &peer.pubkey)
                });
                if admin_in_sight {
                    continue;
                }
                claim_from_principal(&state, &id, &context, &trust).await;
            }
        }
    });
}

/// Asks the principal over the lobby (`ClaimKey`) where this membership
/// stands: removed (the membership ends with its reason), or admitted, with
/// the roster, card and settings it holds now (adopted, the connection key
/// included). Run by the removal check with no admin in sight, and by the
/// membership feed when the principal refuses it (the key was rotated while
/// this node's feed sat on a secondary admin, which hands no settings).
pub(crate) async fn claim_from_principal(
    state: &GatewayState,
    id: &crate::memberships::NetworkId,
    context: &crate::network::Network,
    trust: &crate::network_authority::NetworkAuthority,
) {
    let document = trust.document();
    let Some(key) = crate::pkarr_node::PkarrNode::public_key_uri_from_hex(&document.key.0) else {
        return;
    };
    let Ok(client) = crate::network_lobby::client().await else { return };
    let request = crate::network_lobby::LobbyRequest::ClaimKey { identity: client.proof() };
    match client.request(&key, request).await {
        Ok(response) => {
            if let Some(reason) = response.removed {
                end_removed_membership(state, id, &reason).await;
            } else if let Some(grant) = response.admission.and_then(|view| view.grant) {
                adopt_claimed_grant(state, id, context, trust, grant).await;
            }
        }
        Err(error) => {
            debug!("removal check: the principal did not answer: {error:#}");
            crate::network_journal::record(
                id.as_str(),
                crate::network_journal::Level::Warn,
                "principal.unreachable",
                "No admin in sight, and the principal did not answer over the lobby",
                json!({ "error": format!("{error:#}") }),
            );
        }
    }
}

/// What the principal handed a membership that claimed its key: the roster
/// and card it holds now, and the settings with the connection key. A
/// member that was away while the key was rotated (a ban, a member that
/// left) is refused by every admin's probe until it adopts the new key,
/// and this is the only way it learns it: no admin lets it in to open a
/// feed.
async fn adopt_claimed_grant(
    state: &GatewayState,
    id: &crate::memberships::NetworkId,
    context: &crate::network::Network,
    trust: &crate::network_authority::NetworkAuthority,
    grant: crate::network_lobby::AdmissionGrant,
) {
    let mut document = trust.document();
    document.roster = grant.roster;
    document.card = Some(grant.card);
    if let Err(error) = trust.reconcile(document) {
        debug!("removal check: the principal's roster or card was refused: {error:#}");
        return;
    }
    let renewed = state
        .auth
        .read()
        .await
        .memberships
        .get(id)
        .is_some_and(|membership| {
            let key = grant.connection_key.trim();
            !key.is_empty() && membership.connection_key != key
        });
    super::network::apply_remote_settings(
        state,
        id,
        context,
        super::network::NetworkSettingsEnvelope {
            network: grant.network,
            connection_key: grant.connection_key,
            key_effective_at: None,
        },
    )
    .await;
    if renewed {
        info!(network = %id.short(), "network connection key renewed from the principal");
        crate::network_journal::record(
            id.as_str(),
            crate::network_journal::Level::Info,
            "key.renewed",
            "Connection key renewed from the principal",
            Value::Null,
        );
    }
}

/// Ask admins in order until one hands over the relay passes it signs
/// for this node.
async fn request_membership(
    state: &GatewayState,
) -> anyhow::Result<Vec<crate::network::AnonymousRelay>> {
    let document = state.admin_trust.document();
    let mut admins: Vec<_> = state
        .network
        .alive_peers()
        .await
        .into_iter()
        .filter(|peer| {
            peer.node_id != state.network.node_id
                && peer.gateway_port.is_some()
                && crate::network_authority::is_admin_key(&document, &peer.node_id, &peer.pubkey)
        })
        .collect();
    // The principal first: it holds the list the others mirror.
    admins.sort_by_key(|peer| peer.pubkey != document.key.0);
    let mut last = anyhow::anyhow!("no admin of the network is reachable");
    for peer in admins {
        let sent = crate::admin::post_internal_json(
            state,
            &peer,
            RELAYS_PATH,
            &json!({}),
            MEMBERSHIP_TIMEOUT,
        )
        .await;
        match sent {
            Ok(response) if response.status().is_success() => {
                let answer = response.json::<Value>().await?;
                let relays = answer
                    .get("relays")
                    .cloned()
                    .and_then(|relays| serde_json::from_value(relays).ok())
                    .unwrap_or_default();
                return Ok(relays);
            }
            Ok(response) => {
                last = anyhow::anyhow!("{} answered {}", peer.node_id, response.status())
            }
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// Keeps this node's relay passes fresh, and its standing in the network
/// visible to the interface. An admin signs its own passes every tick. A
/// member asks an admin for them every tick; the passes are what let it dial
/// the network's visitor relays through the anonymous tunnel. Membership
/// itself is no longer carried by the node: the roster vouches, pushed and
/// exchanged by the other keepers, decide it on every node.
pub(crate) fn spawn_membership_keeper(state: GatewayState) {
    tokio::spawn(async move {
        let mut wait = Duration::ZERO;
        let mut backoff = RELAY_RETRY_MIN;
        loop {
            tokio::time::sleep(wait).await;
            wait = KEEPER_TICK;
            if state.network.is_detached() || is_admin(&state) {
                if !state.network.is_detached() {
                    // An admin signs its own passes, renewed every tick.
                    let relays = relay_passes(&state, &state.network.node_id).await;
                    state.network.set_anonymous_relays(relays);
                }
                note_membership_error(None);
                refresh_connection_phase(&state).await;
                continue;
            }
            // No admin heard yet: nobody to ask, so only look again soon.
            if !admin_in_sight(&state).await {
                note_membership_error(None);
                refresh_connection_phase(&state).await;
                wait = RELAY_RETRY_MIN;
                continue;
            }
            if !super::safety_net_due("relays", &crate::network_journal::network_of(&state)) {
                // The feed hands the passes over as they change.
                note_membership_error(None);
                refresh_connection_phase(&state).await;
                continue;
            }
            match request_membership(&state).await {
                Ok(relays) => {
                    state.network.set_anonymous_relays(relays);
                    note_membership_error(None);
                    backoff = RELAY_RETRY_MIN;
                    debug!("relay passes renewed");
                }
                Err(error) => {
                    crate::network_journal::note(
                        &state,
                        crate::network_journal::Level::Warn,
                        "membership.request_failed",
                        &format!("An admin did not renew this machine's relay passes: {error:#}"),
                        Value::Null,
                    );
                    note_membership_error(Some(format!("{error:#}")));
                    wait = backoff;
                    backoff = (backoff * 2).min(KEEPER_TICK);
                    debug!("could not renew the relay passes: {error:#}");
                }
            }
            refresh_connection_phase(&state).await;
        }
    });
}

/// Where this node stands on its way into the network, for the interface:
/// without it a visitor that had just joined saw no models and was told the
/// network serves none, while it was still looking for the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConnectionPhase {
    /// An admin of its own chain, or off the network: it needs nothing.
    Standalone,
    /// A member that has heard no admin of its network yet.
    Discovering,
    /// An admin is in sight, but no roster vouch names this node yet.
    Authenticating,
    /// A member the roster vouches.
    Connected,
}

struct ConnectionTrack {
    phase: Option<ConnectionPhase>,
    since: i64,
    last_error: Option<String>,
}

fn connection_track() -> &'static std::sync::Mutex<ConnectionTrack> {
    static TRACK: std::sync::OnceLock<std::sync::Mutex<ConnectionTrack>> =
        std::sync::OnceLock::new();
    TRACK.get_or_init(|| {
        std::sync::Mutex::new(ConnectionTrack {
            phase: None,
            since: chrono::Utc::now().timestamp(),
            last_error: None,
        })
    })
}

/// The last refused membership request, kept to explain a wait.
fn note_membership_error(error: Option<String>) {
    if let Ok(mut track) = connection_track().lock() {
        track.last_error = error;
    }
}

/// Whether an admin of this node's chain is among the live peers.
async fn admin_in_sight(state: &GatewayState) -> bool {
    let document = state.admin_trust.document();
    state.network.alive_peers().await.iter().any(|peer| {
        peer.node_id != state.network.node_id
            && peer.gateway_port.is_some()
            && crate::network_authority::is_admin_key(&document, &peer.node_id, &peer.pubkey)
    })
}

/// Reads the phase from the node's state now, and starts its clock when it
/// changed. Called by the keeper every tick and by `GET /api/ui/connection`.
async fn refresh_connection_phase(state: &GatewayState) -> (ConnectionPhase, i64, Option<String>) {
    let phase = if state.network.is_detached() || is_admin(state) {
        ConnectionPhase::Standalone
    } else if state.network.own_status().is_some_and(|own| own.member) {
        ConnectionPhase::Connected
    } else if admin_in_sight(state).await {
        ConnectionPhase::Authenticating
    } else {
        ConnectionPhase::Discovering
    };
    let Ok(mut track) = connection_track().lock() else {
        return (phase, chrono::Utc::now().timestamp(), None);
    };
    if track.phase != Some(phase) {
        track.phase = Some(phase);
        track.since = chrono::Utc::now().timestamp();
    }
    (phase, track.since, track.last_error.clone())
}

/// `GET /api/ui/connection` - this node's phase on the way into its network
/// (`ConnectionPhase`), since when (unix seconds), the last refused
/// membership request, and how much of the cluster it sees now: the other
/// live peers and whether an admin is among them.
pub(super) async fn connection_status(State(state): State<GatewayState>) -> Json<Value> {
    let (phase, since, last_error) = refresh_connection_phase(&state).await;
    // The machines of the network a member sees; visitors are not part of
    // it and are counted apart.
    let others: Vec<_> = state
        .network
        .alive_peers()
        .await
        .into_iter()
        .filter(|peer| peer.node_id != state.network.node_id)
        .collect();
    let visitors = others.iter().filter(|peer| state.network.peer_is_visitor(peer)).count();
    let peers = others.len() - visitors;
    Json(json!({
        "phase": phase,
        "since": since,
        "last_error": last_error,
        "peers": peers,
        "visitors": visitors,
        "admin_in_sight": admin_in_sight(&state).await,
    }))
}

#[cfg(test)]
mod connection_tests {
    use super::*;
    use crate::network_authority::AuthorityPrincipal;

    /// A visitor of a principal's network walks the three phases as it hears
    /// the admin and then holds its vouch; an admin needs none of them.
    #[tokio::test]
    async fn a_member_goes_from_discovering_to_connected() {
        let principal_key = ed25519_dalek::SigningKey::from_bytes(&[31; 32]);
        let principal =
            AuthorityPrincipal::from_signing_key("principal", "peer-principal", &principal_key);
        let trust = crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(principal.clone(),
            &principal_key,
        )
        .unwrap();

        let admin = crate::gateway::testkit::state_with("peer-principal", vec![]).await;
        let mut admin = admin;
        admin.admin_trust = std::sync::Arc::new(
            crate::network_authority::NetworkAuthority::in_memory(trust.document()).unwrap(),
        );
        admin.authority_principal = principal.clone();
        assert_eq!(
            refresh_connection_phase(&admin).await.0,
            ConnectionPhase::Standalone
        );

        let visitor_key = ed25519_dalek::SigningKey::from_bytes(&[32; 32]);
        let mut visitor = crate::gateway::testkit::state_with("peer-visitor", vec![]).await;
        visitor.admin_trust = std::sync::Arc::new(
            crate::network_authority::NetworkAuthority::in_memory(trust.document()).unwrap(),
        );
        visitor.authority_principal =
            AuthorityPrincipal::from_signing_key("visitor", "peer-visitor", &visitor_key);
        assert_eq!(
            refresh_connection_phase(&visitor).await.0,
            ConnectionPhase::Discovering
        );

        let mut heard = crate::gateway::testkit::peer(&principal.node_id, "principal", 8090);
        heard.pubkey = principal.pubkey.clone();
        visitor
            .network
            .peers
            .write()
            .await
            .insert(heard.node_id.clone(), heard);
        assert_eq!(
            refresh_connection_phase(&visitor).await.0,
            ConnectionPhase::Authenticating
        );

        // An admin's feed told this node its standing: a member now.
        visitor.network.set_own_status(Some(crate::network::MemberStatus {
            member: true,
            role: Some(crate::config::EnrollmentRole::Visitor),
            consume: true,
        }));
        assert_eq!(
            refresh_connection_phase(&visitor).await.0,
            ConnectionPhase::Connected
        );
        let Json(status) = connection_status(State(visitor.clone())).await;
        assert_eq!(status["phase"], "connected");
        assert_eq!(status["peers"], 1);
        assert_eq!(status["visitors"], 0);
        assert_eq!(status["admin_in_sight"], true);

        // Another visitor is never shown to a visitor: it is not a machine
        // of the network, and visitors do not see each other.
        let mut other = crate::gateway::testkit::peer("another-visitor", "phone", 8093);
        other.profile = crate::profile::NodeProfile::Visitor;
        visitor.network.peers.write().await.insert(other.node_id.clone(), other);
        let Json(status) = connection_status(State(visitor.clone())).await;
        assert_eq!(status["peers"], 1);
        assert_eq!(status["visitors"], 0);
    }
}

#[cfg(test)]
mod visitor_expiry_tests {
    use super::*;
    use crate::config::EnrollmentRole;

    fn record(id: &str, role: EnrollmentRole, last_seen_at: Option<i64>) -> AdmissionRecord {
        let mut r: AdmissionRecord = serde_json::from_value(serde_json::json!({
            "node_id": id, "card": {}, "role": role, "status": "approved",
            "requested_at": "2026-11-01T00:00:00Z", "decided_at": "2026-11-01T00:00:00Z",
        })).unwrap_or_else(|e| panic!("record: {e}"));
        r.last_seen_at = last_seen_at;
        r
    }

    /// Visitors unseen for a day expire; workers, live visitors and those
    /// seen within the day do not.
    #[test]
    fn only_visitors_unseen_for_a_day_expire() {
        let now = 1_900_000_000;
        let day = crate::membership::VISITOR_EXPIRY_SECS;
        let records = vec![
            record("stale", EnrollmentRole::Visitor, Some(now - day - 1)),
            record("fresh", EnrollmentRole::Visitor, Some(now - day + 60)),
            record("live", EnrollmentRole::Visitor, Some(now - 10 * day)),
            record("worker", EnrollmentRole::Worker, Some(now - 10 * day)),
            record("never-seen", EnrollmentRole::Visitor, None),
        ];
        let alive = std::collections::HashSet::from(["live".to_string()]);
        assert_eq!(expired_visitors(&records, &alive, now), vec!["stale", "never-seen"]);
    }
}

#[cfg(test)]
mod relay_pass_tests {
    use super::*;
    use crate::network_authority::AuthorityPrincipal;
    use crate::profile::NodeProfile;

    /// An admin hands out a pass for each visitor relay that takes passes,
    /// and none for a worker's relay, one that does not, or the asker's own.
    #[tokio::test]
    async fn an_admin_hands_out_passes_for_visitor_relays_only() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[41; 32]);
        let principal = AuthorityPrincipal::from_signing_key("principal", "peer-principal", &key);
        let trust = crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(principal.clone(),
            &key,
        )
        .unwrap();
        let offer = |url: &str, anonymous: bool| {
            Some(crate::network::RelayOffer {
                transfers: false,
                url: Some(url.to_string()),
                anonymous,
            })
        };
        let with = |id: &str, profile: NodeProfile, relay| {
            let mut peer = crate::gateway::testkit::peer(id, id, 8090);
            peer.profile = profile;
            // Each relays from its own address, but "liar" points elsewhere.
            let n = id.len() % 200;
            peer.addr = format!("198.51.100.{n}:42777");
            peer.addr_candidates = vec![peer.addr.clone()];
            peer.relay = relay;
            peer
        };
        let peers = vec![
            with(
                "visitor-relay",
                NodeProfile::Visitor,
                offer("http://198.51.100.13:52000/", true),
            ),
            with(
                "visitor-plain",
                NodeProfile::Visitor,
                offer("http://198.51.100.13:52000/", false),
            ),
            with(
                "worker-relay",
                NodeProfile::Worker,
                offer("http://198.51.100.12:52000/", true),
            ),
            with(
                "asker",
                NodeProfile::Visitor,
                offer("http://198.51.100.5:52000/", true),
            ),
            with(
                "liar",
                NodeProfile::Visitor,
                offer("http://203.0.113.9:52000/", true),
            ),
        ];
        let mut admin = crate::gateway::testkit::state_with("peer-principal", peers).await;
        admin.admin_trust = std::sync::Arc::new(
            crate::network_authority::NetworkAuthority::in_memory(trust.document()).unwrap(),
        );
        admin.authority_principal = principal;
        admin.authority_signing_key = std::sync::Arc::new(key);

        let relays = relay_passes(&admin, "asker").await;
        assert_eq!(
            relays
                .iter()
                .map(|relay| relay.url.as_str())
                .collect::<Vec<_>>(),
            vec!["http://198.51.100.13:52000/"]
        );
        let now = chrono::Utc::now().timestamp();
        assert!(crate::relay_pass::verify(
            &relays[0].pass,
            &trust.document(),
            "http://198.51.100.13:52000/",
            now
        )
        .is_ok());

        // A peer whose announce said it runs with iroh off (`--no-iroh`) is
        // handed no passes: it holds no ephemeral endpoint and dials no
        // visitor relay (spec 2026-11-15).
        admin
            .network
            .peers
            .write()
            .await
            .get_mut("asker")
            .expect("asker is on the table")
            .direct_only = true;
        assert!(relay_passes(&admin, "asker").await.is_empty());

        // The same node asking for itself while direct-only: the same answer.
        let mut self_direct = crate::gateway::testkit::state_with("self-direct", vec![]).await;
        self_direct.admin_trust = std::sync::Arc::new(
            crate::network_authority::NetworkAuthority::in_memory(trust.document()).unwrap(),
        );
        self_direct.network.set_direct_only(true);
        let own = self_direct.network.node_id.clone();
        assert!(relay_passes(&self_direct, &own).await.is_empty());
    }
}

#[cfg(test)]
mod claimed_grant_tests {
    use super::*;
    use crate::memberships::{NetworkId, RemoteMembership, RemoteRole};
    use crate::network_authority::{AuthorityPrincipal, NetworkAuthority};

    /// A member that was away while the principal rotated the key and changed
    /// its roster takes both from the grant its key claim brings back: the
    /// new key in the saved membership, the newer roster and card in the
    /// membership's authority.
    #[tokio::test]
    async fn a_claimed_grant_renews_the_key_and_the_roster() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[43; 32]);
        let principal = NetworkAuthority::empty_at(None);
        principal.found(&key).unwrap();
        principal
            .refresh_card(&key, crate::network_authority::test_card_fields("prime"))
            .unwrap();
        let held = NetworkAuthority::in_memory(principal.document()).unwrap();
        let second = ed25519_dalek::SigningKey::from_bytes(&[44; 32]);
        principal
            .add_admin(&key, AuthorityPrincipal::from_signing_key("second", "peer-second", &second))
            .unwrap();
        principal
            .refresh_card(&key, crate::network_authority::test_card_fields("prime renamed"))
            .unwrap();

        let state = crate::gateway::testkit::state_with("me", vec![]).await;
        let id = NetworkId::new("prime-net");
        state
            .auth
            .write()
            .await
            .memberships
            .remote
            .push(RemoteMembership {
                network_id: id.clone(),
                display_name: "prime".into(),
                role: RemoteRole::Worker,
                connection_key: "old-key".into(),
                network: Default::default(),
                bootstrap_nodes: vec![],
                relay_peers: vec![],
                delegated: false,
                quotas: Default::default(),
                joined_at: 0,
                inference_port: None,
                validator: false,
                verify_answers: false,
                asks_per_day: None,
            });
        let document = principal.document();
        let grant = crate::network_lobby::AdmissionGrant {
            card: document.card.clone().unwrap(),
            roster: document.roster.clone(),
            connection_key: "new-key".into(),
            relay_peers: vec![],
            network: Default::default(),
            validator: false,
        };
        adopt_claimed_grant(&state, &id, &state.network, &held, grant).await;

        let config = state.auth.read().await.clone();
        assert_eq!(config.memberships.get(&id).unwrap().connection_key, "new-key");
        let saved: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(config.saved_at.as_ref().unwrap()).unwrap()).unwrap();
        assert_eq!(saved["memberships"]["remote"][0]["connection_key"], "new-key");
        assert_eq!(held.document().roster.seq, 1);
        assert_eq!(held.document().card.unwrap().name, "prime renamed");
    }

    /// A grant of another network leaves the membership as it was.
    #[tokio::test]
    async fn a_grant_of_another_network_changes_nothing() {
        let key = ed25519_dalek::SigningKey::from_bytes(&[45; 32]);
        let held = NetworkAuthority::empty_at(None);
        held.found(&key).unwrap();
        held.refresh_card(&key, crate::network_authority::test_card_fields("prime")).unwrap();
        let state = crate::gateway::testkit::state_with("me", vec![]).await;
        let id = NetworkId::new("prime-net");
        state
            .auth
            .write()
            .await
            .memberships
            .remote
            .push(RemoteMembership {
                network_id: id.clone(),
                display_name: "prime".into(),
                role: RemoteRole::Visitor,
                connection_key: "old-key".into(),
                network: Default::default(),
                bootstrap_nodes: vec![],
                relay_peers: vec![],
                delegated: false,
                quotas: Default::default(),
                joined_at: 0,
                inference_port: None,
                validator: false,
                verify_answers: false,
                asks_per_day: None,
            });
        let stranger = NetworkAuthority::empty_at(None);
        let other = ed25519_dalek::SigningKey::from_bytes(&[46; 32]);
        stranger.found(&other).unwrap();
        stranger.refresh_card(&other, crate::network_authority::test_card_fields("else")).unwrap();
        let document = stranger.document();
        let grant = crate::network_lobby::AdmissionGrant {
            card: document.card.clone().unwrap(),
            roster: document.roster.clone(),
            connection_key: "stolen".into(),
            relay_peers: vec![],
            network: Default::default(),
            validator: false,
        };
        adopt_claimed_grant(&state, &id, &state.network, &held, grant).await;
        assert_eq!(state.auth.read().await.memberships.get(&id).unwrap().connection_key, "old-key");
    }
}
