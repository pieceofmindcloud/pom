//! Shared network information and administrator editing.
//!
//! The network block is deliberately a first-class control-plane document. A
//! node stores it locally for an always-available read view, while an admin
//! edit is signed and fanned out to the other peers. Public-directory
//! publication is a separate side effect owned by the gateway state.

use super::*;
use crate::auth::{ConnectionAuth, InternalNodeAuth};
use crate::config::{self, NetworkListing, NetworkSettings};
use axum::extract::State;

const NETWORK_SETTINGS_PATH: &str = "/api/internal/network/settings";
pub(crate) const NETWORK_SETTINGS_POLICY_PATH: &str = "/api/cluster/network-settings";

#[derive(Debug, Serialize)]
pub struct NetworkInfoView {
    pub network: NetworkSettings,
    pub can_edit: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct NetworkSettingsEnvelope {
    pub network: NetworkSettings,
    /// Only the shared secret for private networks follows the signed control
    /// envelope. A public node keeps a local admin credential in its config,
    /// but that credential is never sent to peers or shown in this card.
    pub connection_key: String,
    /// When `connection_key` replaces another: the Unix second from which
    /// every node sends the new key (`auth::begin_key_transition`). Absent
    /// when the key is not being rotated.
    #[serde(default)]
    pub key_effective_at: Option<i64>,
}

/// Read-only for node and infer, with the same response used by the admin
/// editor. The capability bit is derived from the signed authority chain, not
/// from the profile string alone.
pub(crate) async fn network_info(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    Json(network_info_view(&state).await).into_response()
}

/// Return the authoritative network document to a node that joined after the
/// last admin edit. Public joins intentionally carry only directory metadata;
/// this signed control read supplies the rest of the read-only UI state.
pub(crate) async fn network_settings_policy(
    _auth: InternalNodeAuth,
    State(state): State<GatewayState>,
) -> Response {
    let configured_network = state.auth.read().await.network.clone();
    let network = state
        .database
        .network_settings()
        .ok()
        .flatten()
        .unwrap_or(configured_network);
    // The key never leaves through this read: it is answered to any
    // well-formed signed envelope, and signing one only takes the trust
    // document. A member that needs the current key claims it from the
    // principal, which checks the member list (`network_lobby::ClaimKey`).
    let connection_key = String::new();
    let mut network = network;
    network.demo_mode_active = crate::user_session::demo_mode_active_env();
    Json(NetworkSettingsEnvelope {
        network,
        connection_key,
        key_effective_at: None,
    })
    .into_response()
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct GeoCitiesQuery {
    country: String,
    #[serde(default)]
    q: String,
    limit: Option<usize>,
}

#[derive(Debug, serde::Deserialize)]
pub(crate) struct GeoNearestQuery {
    latitude: f64,
    longitude: f64,
    limit: Option<usize>,
}

fn geo_unavailable(error: String) -> Response {
    network_error(
        StatusCode::INTERNAL_SERVER_ERROR,
        "geo_database_failed",
        &error,
    )
}

pub(super) fn geo_countries_response() -> Response {
    match crate::geo::database() {
        Ok(database) => Json(json!({
            "countries": database.countries(),
            "release": crate::geo::RELEASE,
        }))
        .into_response(),
        Err(error) => geo_unavailable(error),
    }
}

pub(super) fn geo_cities_response(query: GeoCitiesQuery) -> Response {
    match crate::geo::database() {
        Ok(database) => Json(json!({
            "cities": database.search(&query.country, &query.q, query.limit),
        }))
        .into_response(),
        Err(error) => geo_unavailable(error),
    }
}

pub(super) fn geo_nearest_response(query: GeoNearestQuery) -> Response {
    match crate::geo::database() {
        Ok(database) => Json(json!({
            "cities": database.nearest(query.latitude, query.longitude, query.limit),
        }))
        .into_response(),
        Err(error) => geo_unavailable(error),
    }
}

/// Reads of the offline city database (`geo.rs`) for the location editor.
/// They answer from the binary: nothing is looked up on the internet and
/// nothing is stored.
pub(crate) async fn geo_countries(_auth: ConnectionAuth) -> Response {
    geo_countries_response()
}

/// Cities of one country matching the typed text.
pub(crate) async fn geo_cities(
    _auth: ConnectionAuth,
    axum::extract::Query(query): axum::extract::Query<GeoCitiesQuery>,
) -> Response {
    geo_cities_response(query)
}

/// The cities closest to a coordinate, which is how a pin becomes a city.
pub(crate) async fn geo_nearest(
    _auth: ConnectionAuth,
    axum::extract::Query(query): axum::extract::Query<GeoNearestQuery>,
) -> Response {
    geo_nearest_response(query)
}

pub(crate) async fn save_network_settings(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(mut settings): Json<NetworkSettings>,
) -> Response {
    if !super::local_is_primary(&state).await {
        return network_error(
            StatusCode::FORBIDDEN,
            "admin_authority_required",
            "only an authorized administrator can edit the network",
        );
    }
    // The pairing window has its own route (`save_lan_window`): an edit of
    // the settings never opens or extends one.
    settings.lan_window_until = state.auth.read().await.network.lan_window_until;
    match apply_network_settings_with_key(&state, settings, true, None, None).await {
        Ok(synced_peers) => {
            let view = network_info_view(&state).await;
            Json(json!({
                "network": view.network,
                "can_edit": view.can_edit,
                "synced_peers": synced_peers,
            }))
            .into_response()
        }
        Err(error) => network_error(StatusCode::BAD_REQUEST, "network_settings_invalid", &error),
    }
}

#[derive(Deserialize)]
pub(crate) struct LanWindowRequest {
    /// How long the window stays open; 0 closes it.
    pub minutes: i64,
}

/// The longest pairing window the principal may open, in minutes.
const LAN_WINDOW_MAX_MINUTES: i64 = crate::lan_discovery::MAX_WINDOW_SECS / 60;

/// `POST /api/ui/network/lan-window`: the principal lists a Private network
/// on the LAN for 1 to 60 minutes, or closes the window with 0 (network
/// settings remodel spec, 3.2). The window travels in `NetworkSettings` to
/// the members; it means nothing on a Public network, which is listed anyway.
pub(crate) async fn save_lan_window(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(request): Json<LanWindowRequest>,
) -> Response {
    if !super::local_is_primary(&state).await {
        return network_error(
            StatusCode::FORBIDDEN,
            "admin_authority_required",
            "only the principal admin opens a pairing window",
        );
    }
    let mut settings = state.auth.read().await.network.clone();
    if settings.listing != config::NetworkListing::Private {
        return network_error(
            StatusCode::CONFLICT,
            "lan_window_not_private",
            "a public network is already listed on the LAN",
        );
    }
    if !(0..=LAN_WINDOW_MAX_MINUTES).contains(&request.minutes) {
        return network_error(
            StatusCode::BAD_REQUEST,
            "lan_window_invalid",
            "a pairing window lasts from 1 to 60 minutes",
        );
    }
    let until = (request.minutes > 0)
        .then(|| chrono::Utc::now().timestamp() + request.minutes * 60);
    settings.lan_window_until = until;
    match apply_network_settings_with_key(&state, settings, true, None, None).await {
        Ok(synced_peers) => {
            info!(until, synced_peers, "LAN pairing window set from the interface");
            crate::lan_discovery::reconcile(&state.network).await;
            Json(json!({
                "lan_window_until": until,
                "synced_peers": synced_peers,
            }))
            .into_response()
        }
        Err(error) => network_error(StatusCode::BAD_REQUEST, "network_settings_invalid", &error),
    }
}

/// Saves and fans out `settings` from the principal (the payments runtime
/// mirrors a deployment's price this way).
pub(crate) async fn apply_network_settings(
    state: &GatewayState,
    settings: NetworkSettings,
) -> Result<usize, String> {
    apply_network_settings_with_key(state, settings, true, None, None).await
}

fn roles_text(roles: &[crate::config::EnrollmentRole]) -> String {
    let names: Vec<&str> = roles
        .iter()
        .map(|role| match role {
            crate::config::EnrollmentRole::Worker => "workers",
            crate::config::EnrollmentRole::Visitor => "visitors",
        })
        .collect();
    if names.is_empty() {
        "nobody".to_string()
    } else {
        names.join(" and ")
    }
}

/// What changed between two copies of the network settings, in words, for
/// the network's timeline. Only what a member or the operator would care
/// about; the demonstration flag, which only the principal's environment
/// sets, is left out.
pub(crate) fn settings_changes(before: &NetworkSettings, after: &NetworkSettings) -> Vec<String> {
    use crate::config::{Admission, Connections};
    let mut out = Vec::new();
    let flag = |on: bool, yes: &str, no: &str| if on { yes.to_string() } else { no.to_string() };
    if before.public_name != after.public_name {
        out.push(format!("renamed to \"{}\"", after.public_name));
    }
    if before.privacy != after.privacy {
        out.push(flag(
            after.privacy,
            "privacy turned on: members see only the deployments they serve",
            "privacy turned off",
        ));
    }
    let shown_before = if before.privacy { Vec::new() } else { before.deployments_visible_to.clone() };
    let shown_after = if after.privacy { Vec::new() } else { after.deployments_visible_to.clone() };
    if shown_before != shown_after {
        out.push(format!(
            "every deployment is now visible to {}",
            roles_text(&shown_after)
        ));
    }
    if before.workers_consume != after.workers_consume {
        out.push(flag(
            after.workers_consume,
            "workers may now use the network's models",
            "workers may no longer use the network's models",
        ));
    }
    if before.chat_visitors != after.chat_visitors {
        out.push(flag(
            after.chat_visitors,
            "visitors may now use the network Chat",
            "visitors may no longer use the network Chat",
        ));
    }
    if before.listing != after.listing {
        out.push(
            match after.listing {
                NetworkListing::Private => "now private: listed nowhere",
                NetworkListing::Public => "now public: listed on the LAN and in the directory",
            }
            .to_string(),
        );
    }
    if before.admission != after.admission {
        out.push(format!(
            "who can join: {}",
            match after.admission {
                Admission::Closed => "nobody new",
                Admission::Ask => "approved by an admin",
                Admission::Automatic => "anyone, without approval",
            }
        ));
    }
    if before.accepted_enrollments != after.accepted_enrollments {
        out.push(if after.accepted_enrollments.0.is_empty() {
            "closed to new members".to_string()
        } else {
            format!("accepting new {}", roles_text(&after.accepted_enrollments.0))
        });
    }
    if before.public_stats != after.public_stats {
        out.push(flag(after.public_stats, "publishes its statistics", "stopped publishing its statistics"));
    }
    if before.connections != after.connections {
        out.push(format!(
            "connections: {}",
            match after.connections {
                Connections::AnyRelay => "direct, then any relay",
                Connections::OwnRelays => "direct, then the network's own relays",
                Connections::Direct => "direct only",
            }
        ));
    }
    if before.worker_relays != after.worker_relays {
        out.push(flag(after.worker_relays, "workers relay for the members", "only admins relay for the members"));
    }
    if before.lan_window_until != after.lan_window_until {
        out.push(
            if after.lan_window_until.is_some() {
                "a LAN pairing window opened"
            } else {
                "the LAN pairing window closed"
            }
            .to_string(),
        );
    }
    for (name, old, new) in [
        ("description", &before.description, &after.description),
        ("rules", &before.rules, &after.rules),
        ("channels", &before.channels, &after.channels),
        ("organization", &before.organization, &after.organization),
    ] {
        if old != new {
            out.push(format!("{name} updated"));
        }
    }
    if before.location != after.location || before.city != after.city {
        out.push("location changed".to_string());
    }
    if as_json(&before.metering) != as_json(&after.metering) {
        out.push("metering settings changed".to_string());
    }
    if as_json(&before.payments) != as_json(&after.payments) {
        out.push("payment settings changed".to_string());
    }
    out
}

/// A settings block compared through its JSON, so it needs no `PartialEq`.
fn as_json<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).unwrap_or_default()
}

async fn apply_network_settings_with_key(
    state: &GatewayState,
    mut settings: NetworkSettings,
    fanout: bool,
    incoming_connection_key: Option<&str>,
    key_effective_at: Option<i64>,
) -> Result<usize, String> {
    settings.public_name = settings.public_name.trim().to_string();
    settings.organization = settings.organization.trim().to_string();
    settings.description = settings.description.trim().to_string();
    settings.rules = settings.rules.trim().to_string();
    settings.channels = settings.channels.trim().to_string();
    crate::geo::apply_location(&mut settings)?;
    settings.accepted_enrollments = settings.accepted_enrollments.normalized();
    let settings_before = state.auth.read().await.network.clone();
    let has_members = super::lobby::own_network_has_members(state).await;
    // `--public-roles` keeps the machine on the network whatever is saved.
    let public_roles = state.network.relay_gate().public_roles();
    let discovery_before = public_roles || !settings_before.stands_alone(has_members);
    let workers_consume_before = state.auth.read().await.network.workers_consume;
    let discovery_after = public_roles || !settings.stands_alone(has_members);
    if settings.listing == NetworkListing::Public {
        settings.geo_label = config::geo_network_label(
            &settings.country_code,
            &settings.city,
            &state.network.node_id,
        );
    } else {
        settings.geo_label.clear();
    }
    config::validate_network_settings(&settings).map_err(|error| error.to_string())?;

    // The principal's own edit (`fanout`) never decides the demonstration;
    // what it receives from the principal does.
    // A demonstration that serves a worker membership takes its answer from
    // that network's principal (`spawn_demo_membership_authorizer`).
    if !fanout && state.auth.read().await.memberships.worker().is_none() {
        crate::user_session::set_demo_authorized(settings.demo_mode_active);
    }
    let connection_key = {
        let mut cfg = state.auth.write().await;
        cfg.network = settings.clone();
        if let Some(incoming) = incoming_connection_key {
            let incoming = incoming.trim();
            if !incoming.is_empty() && incoming != cfg.connection_key {
                // A rotation: keep the old key in use until the instant the
                // principal named, so nothing in flight is refused.
                if let Some(effective_at) = key_effective_at {
                    crate::auth::begin_key_transition(&cfg.connection_key, incoming, effective_at);
                }
                cfg.connection_key = incoming.to_string();
            }
        }
        if cfg.connection_key.trim().is_empty() {
            cfg.connection_key = crate::webui::fresh_connection_key();
        }
        cfg.save()
            .map_err(|error| format!("save network configuration: {error:#}"))?;
        cfg.connection_key.clone()
    };
    state
        .database
        .save_network_settings(&settings)
        .map_err(|error| format!("save network details: {error:#}"))?;
    let changes = settings_changes(&settings_before, &settings);
    if !changes.is_empty() {
        // The principal's own edit, or what reached this node from it.
        let (kind, who) = if super::membership::is_principal(state) {
            ("settings.saved", "Network settings saved")
        } else {
            ("settings.changed", "The network's admins changed its settings")
        };
        crate::network_journal::note(
            state,
            crate::network_journal::Level::Info,
            kind,
            &format!("{who}: {}", changes.join("; ")),
            json!({ "changes": changes }),
        );
    }
    if !changes.is_empty() {
        super::feed_changed();
        crate::gateway::directory_record_changed();
    }
    // The next policy round puts the relay map in line with it.
    state.network.relay_gate().set_policy(settings.connections);
    state.network.relay_gate().set_worker_relays(settings.worker_relays);
    // "Workers may use the models" is in every worker's standing: the feeds
    // tell each worker its new one (`you`).
    if settings.workers_consume != workers_consume_before {
        super::feed_changed();
    }

    // The signed card follows the principal's edit, so what members, the
    // directory and an exported card show is the network as it is now.
    if !changes.is_empty() {
        if let Err(error) = super::card::refresh_card(state).await {
            warn!("could not re-sign the network card: {error:#}");
        }
        super::network_sync::share_settings(state).await;
    }

    // A network that stands alone (`NetworkSettings::stands_alone`) announces
    // nothing and no key lookup finds it; once it is opened, it goes looking
    // for the network again.
    if discovery_before && !discovery_after {
        state.network.detach().await;
    } else if !discovery_before && discovery_after {
        let assignment = state.local_assignment.read().await.clone();
        if let Err(error) = state.network.rejoin(assignment.as_ref()).await {
            warn!("could not resume announcing the network: {error:#}");
        }
    }

    if let Some(publisher) = &state.pkarr_publisher {
        if let Err(error) = publisher.set_geo_label(&settings.geo_label).await {
            warn!("could not republish the geo label on pkarr: {error:#}");
        }
    }

    if !fanout {
        return Ok(0);
    }
    Ok(fanout_network_settings(state, &settings, &connection_key, None, None).await)
}

async fn fanout_network_settings(
    state: &GatewayState,
    settings: &NetworkSettings,
    connection_key: &str,
    exclude: Option<&str>,
    key_effective_at: Option<i64>,
) -> usize {
    let mut synced = 0;
    for peer in state.all_peers().await {
        if peer.node_id == state.network.node_id || Some(peer.node_id.as_str()) == exclude {
            continue;
        }
        let Ok(client) = state.peer_http.for_peer(&peer.node_id) else {
            warn!(peer = %peer.node_id, "could not create a client to sync the network details");
            continue;
        };
        let mut updated = false;
        for base in state.gateway_bases(&peer) {
            let request = match state
                .control_json_request(
                    client
                        .post(format!("{base}{NETWORK_SETTINGS_PATH}"))
                        .timeout(crate::webui::PEER_TIMEOUT),
                    NETWORK_SETTINGS_PATH,
                    &NetworkSettingsEnvelope {
                        network: NetworkSettings {
                            demo_mode_active: crate::user_session::demo_mode_active_env(),
                            ..settings.clone()
                        },
                        connection_key: connection_key.to_string(),
                        key_effective_at,
                    },
                )
                .await
            {
                Ok(request) => request,
                Err(error) => {
                    warn!(peer = %peer.node_id, "could not sign the network details: {error:#}");
                    break;
                }
            };
            if request
                .send()
                .await
                .is_ok_and(|response| response.status().is_success())
            {
                updated = true;
                break;
            }
        }
        if updated {
            synced += 1;
        } else {
            warn!(peer = %peer.node_id, "peer did not confirm the updated network details");
        }
    }
    synced
}

pub(crate) const MEMBER_LEFT_PATH: &str = "/api/cluster/member-left";

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct MemberLeft {
    pub node_id: String,
}

/// The departure notice by the principal's key, over the lobby connection:
/// it needs no admission on either side. Also how a remote membership tells
/// its network's principal it is leaving (plan task 3.2).
pub(crate) async fn notify_departure_over_lobby(primary_pubkey: &str) {
    let Some(key) = crate::pkarr_node::PkarrNode::public_key_uri_from_hex(primary_pubkey) else {
        return;
    };
    let Ok(client) = crate::network_lobby::client().await else {
        return;
    };
    let request = crate::network_lobby::LobbyRequest::Leave {
        identity: client.proof(),
    };
    match tokio::time::timeout(Duration::from_secs(10), client.request(&key, request)).await {
        Ok(Ok(response)) if response.accepted => {}
        Ok(Ok(response)) => warn!(
            "leaving the network: the principal refused the notice: {:?}",
            response.error
        ),
        Ok(Err(error)) => warn!("leaving the network: the principal is unreachable: {error:#}"),
        Err(_) => warn!("leaving the network: the notice to the principal exceeded the deadline"),
    }
}

/// Rotates the connection key for departures the transport task heard on the
/// lobby connection (`LobbyRequest::Leave`): it can record them, but pushing
/// a new key is the gateway's work.
pub(crate) fn spawn_departure_worker(state: GatewayState) {
    tokio::spawn(async move {
        loop {
            for node_id in state.network_chat.rotations_wanted().await {
                match rotate_connection_key(&state, &node_id).await {
                    Ok(Some(synced)) => {
                        info!(node = %node_id, synced, "member left: connection key renewed")
                    }
                    Ok(None) => {}
                    Err(error) => warn!("could not renew the connection key: {error}"),
                }
            }
        }
    });
}

/// `POST /api/cluster/member-left` - a member says it is leaving. Only the
/// principal acts on it, and only for the member that signed the request:
/// the issuer must be the node named in the body and a peer this node
/// currently admits. Its admission is forgotten and, unless the network is in
/// the open mode, the connection key is replaced and pushed to everyone
/// else, so the departed machine has to ask to be admitted again.
pub(crate) async fn member_left(
    auth: InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(body): Json<MemberLeft>,
) -> Response {
    if state.admin_trust.principal().pubkey != state.authority_principal.pubkey {
        return network_error(
            StatusCode::CONFLICT,
            "not_principal",
            "only the principal handles a departure",
        );
    }
    let Some(issuer) = auth.principal() else {
        return network_error(
            StatusCode::FORBIDDEN,
            "signature_required",
            "a departure must be signed by the node that is leaving",
        );
    };
    // The issuer's `node_id` has to be the one its key gives, or the member
    // list (keyed by `node_id`) could be matched under a borrowed name.
    let named_by_key = crate::session::node_id_matches_pubkey(&issuer.node_id, &issuer.pubkey);
    let is_member = state.network_chat.admission_of(&body.node_id).is_some()
        || state
            .network
            .alive_peers()
            .await
            .iter()
            .any(|peer| peer.node_id == body.node_id && peer.pubkey == issuer.pubkey);
    if issuer.node_id != body.node_id || !named_by_key || !is_member {
        return network_error(
            StatusCode::FORBIDDEN,
            "not_the_member",
            "a node can only announce its own departure from a network it is in",
        );
    }
    state.network_chat.member_departed(&body.node_id);
    // Out of the peers at once, as the lobby's Leave does: asking to join
    // again right after was refused as `already_member` until its last
    // announce aged out.
    state.network.drop_departed(&body.node_id).await;
    match rotate_connection_key(&state, &body.node_id).await {
        Ok(Some(synced)) => {
            info!(node = %body.node_id, synced, "member left: connection key renewed");
            Json(json!({ "rotated": true, "synced_peers": synced })).into_response()
        }
        Ok(None) => Json(json!({ "rotated": false })).into_response(),
        Err(error) => network_error(StatusCode::INTERNAL_SERVER_ERROR, "rotation_failed", &error),
    }
}

/// Replaces the network's connection key and pushes it, in the admin-signed
/// settings envelope, to every admitted peer except `departed`. `None` when
/// the network admits without a key and there is nothing to rotate.
async fn rotate_connection_key(
    state: &GatewayState,
    departed: &str,
) -> Result<Option<usize>, String> {
    let effective_at = chrono::Utc::now().timestamp() + crate::auth::KEY_TRANSITION_LEAD_SECS;
    let (settings, connection_key) = {
        let mut config = state.auth.write().await;
        let previous = std::mem::replace(
            &mut config.connection_key,
            crate::webui::fresh_connection_key(),
        );
        // Everyone, this node included, keeps sending the old key until
        // `effective_at` and accepts both a while longer: the rotation cuts
        // nothing that is running.
        crate::auth::begin_key_transition(&previous, &config.connection_key, effective_at);
        config
            .save()
            .map_err(|error| format!("save the new connection key: {error:#}"))?;
        super::note_key_rotation(effective_at);
        (config.network.clone(), config.connection_key.clone())
    };
    let settings = state
        .database
        .network_settings()
        .ok()
        .flatten()
        .unwrap_or(settings);
    Ok(Some(
        fanout_network_settings(
            state,
            &settings,
            &connection_key,
            Some(departed),
            Some(effective_at),
        )
        .await,
    ))
}

/// Keeps the principal's member list complete: every peer it currently
/// admits has an approved record, so it can claim the key after a rotation.
/// This is what puts members that joined before admission requests on the
/// list. Only the principal of a key-gated network keeps one.
pub(crate) fn spawn_member_list_keeper(state: GatewayState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        loop {
            ticker.tick().await;
            if state.admin_trust.principal().pubkey != state.authority_principal.pubkey {
                continue;
            }
            for peer in state.network.alive_peers().await {
                let role = if peer.profile == crate::profile::NodeProfile::Visitor {
                    crate::config::EnrollmentRole::Visitor
                } else {
                    crate::config::EnrollmentRole::Worker
                };
                if state
                    .network_chat
                    .record_member(&peer.node_id, &peer.hostname, role)
                {
                    info!(node = %peer.node_id, "member recorded in the network list");
                }
            }
        }
    });
}

/// On a member: when the principal is not among the admitted peers - the
/// usual sign that this node's connection key is no longer the network's -
/// asks the principal for the current key and adopts it. A member that was
/// offline during a rotation gets back in by itself this way; one that was
/// removed is answered without a grant and stays out.
pub(crate) fn spawn_key_reclaimer(state: GatewayState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        loop {
            ticker.tick().await;
            if state.network.is_detached() {
                continue;
            }
            let primary = state.admin_trust.principal();
            if primary.pubkey == state.authority_principal.pubkey {
                continue;
            }
            if state
                .network
                .alive_peers()
                .await
                .iter()
                .any(|peer| peer.node_id == primary.node_id)
            {
                continue;
            }
            let Some(key) = crate::pkarr_node::PkarrNode::public_key_uri_from_hex(&primary.pubkey)
            else {
                continue;
            };
            let Ok(client) = crate::network_lobby::client().await else {
                continue;
            };
            let request = crate::network_lobby::LobbyRequest::ClaimKey {
                identity: client.proof(),
            };
            let granted = match client.request(&key, request).await {
                Ok(response) => {
                    // A removal of this machine reaches it here when the
                    // admins already stopped counting it as a peer.
                    if let Some(reason) = response.removed {
                        state.network.set_own_status(Some(crate::network::MemberStatus::NOT_A_MEMBER));
                        crate::network_journal::note(
                            &state,
                            crate::network_journal::Level::Error,
                            "revocation.self",
                            &format!("This machine was removed from the network ({reason})"),
                            json!({ "reason": reason }),
                        );
                    }
                    response.admission.and_then(|view| view.grant)
                }
                Err(error) => {
                    tracing::debug!("network key: the principal did not answer: {error:#}");
                    crate::network_journal::note(
                        &state,
                        crate::network_journal::Level::Warn,
                        "principal.unreachable",
                        "The principal is not in sight and did not answer over the lobby",
                        json!({ "error": format!("{error:#}") }),
                    );
                    continue;
                }
            };
            let Some(grant) = granted else {
                tracing::debug!("network key: this machine is not in the member list");
                crate::network_journal::note(
                    &state,
                    crate::network_journal::Level::Warn,
                    "key.refused",
                    "The principal answered, but this machine is not in its member list: no connection key",
                    serde_json::Value::Null,
                );
                continue;
            };
            let new_key = grant.connection_key.trim();
            let mut config = state.auth.write().await;
            if new_key.is_empty() || config.connection_key == new_key {
                continue;
            }
            config.connection_key = new_key.to_string();
            match config.save() {
                Ok(()) => {
                    info!("network connection key renewed from the principal");
                    crate::network_journal::note(
                        &state,
                        crate::network_journal::Level::Info,
                        "key.renewed",
                        "Connection key renewed from the principal",
                        serde_json::Value::Null,
                    );
                }
                Err(error) => {
                    warn!("could not save the new connection key: {error:#}");
                    crate::network_journal::note(
                        &state,
                        crate::network_journal::Level::Error,
                        "key.not_saved",
                        &format!("Could not save the connection key the principal sent: {error:#}"),
                        serde_json::Value::Null,
                    );
                }
            }
        }
    });
}

pub(crate) async fn internal_network_settings(
    auth: InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(envelope): Json<NetworkSettingsEnvelope>,
) -> Response {
    // Network settings come from the principal alone.
    let is_admin = auth
        .principal()
        .is_some_and(|issuer| crate::gateway::issuer_is_principal(&state, issuer));
    if !is_admin {
        return network_error(
            StatusCode::FORBIDDEN,
            "admin_authority_required",
            "the network change must be signed by an administrative authority",
        );
    }
    match apply_network_settings_with_key(
        &state,
        envelope.network,
        false,
        Some(&envelope.connection_key),
        envelope.key_effective_at,
    )
    .await
    {
        Ok(_) => Json(json!({ "saved": true })).into_response(),
        Err(error) => network_error(StatusCode::BAD_REQUEST, "network_settings_invalid", &error),
    }
}

/// The settings the principal's membership feed handed over, applied as its
/// push is (`internal_network_settings`) when they differ from what this
/// node holds: the feed sends them whole on every new stream.
pub(crate) async fn apply_settings_from_feed(state: &GatewayState, envelope: NetworkSettingsEnvelope) {
    let same = {
        let config = state.auth.read().await;
        let key = envelope.connection_key.trim();
        serde_json::to_value(&config.network).ok() == serde_json::to_value(&envelope.network).ok()
            && (key.is_empty() || key == config.connection_key)
    };
    if same {
        return;
    }
    if let Err(error) = apply_network_settings_with_key(
        state,
        envelope.network,
        false,
        Some(&envelope.connection_key),
        envelope.key_effective_at,
    )
    .await
    {
        warn!("the network settings from the membership feed were not applied: {error}");
    }
}

/// A remote membership's settings from its principal's feed: kept in that
/// membership (`pom.json` `memberships.remote[].network`, its connection key
/// too) and in its context's configuration, and written in its timeline. The
/// own network's settings are not touched.
pub(crate) async fn apply_remote_settings(
    state: &GatewayState,
    id: &crate::memberships::NetworkId,
    context: &crate::network::Network,
    envelope: NetworkSettingsEnvelope,
) {
    let key = envelope.connection_key.trim().to_string();
    let before = {
        let mut config = state.auth.write().await;
        let Some(index) = config.memberships.remote.iter().position(|m| &m.network_id == id) else {
            return;
        };
        let current = &config.memberships.remote[index];
        let same = serde_json::to_value(&current.network).ok() == serde_json::to_value(&envelope.network).ok()
            && (key.is_empty() || key == current.connection_key);
        if same {
            return;
        }
        let before = current.network.clone();
        let mut updated = config.clone();
        updated.memberships.remote[index].network = envelope.network.clone();
        if !key.is_empty() {
            updated.memberships.remote[index].connection_key = key.clone();
        }
        if let Err(error) = updated.save() {
            warn!("the settings of network {} were not saved: {error:#}", id.short());
            return;
        }
        *config = updated;
        before
    };
    if let Some((auth, _)) = context.admission_parts() {
        let mut config = auth.write().await;
        if !key.is_empty() && key != config.connection_key {
            if let Some(effective_at) = envelope.key_effective_at {
                crate::auth::begin_key_transition(&config.connection_key, &key, effective_at);
            }
            config.connection_key = key;
        }
        config.network = envelope.network.clone();
    }
    let changes = settings_changes(&before, &envelope.network);
    if !changes.is_empty() {
        crate::network_journal::note_in(
            state,
            id.as_str(),
            crate::network_journal::Level::Info,
            "settings.changed",
            &format!("The network's admins changed its settings: {}", changes.join("; ")),
            json!({ "changes": changes }),
        );
    }
}

/// Ask the current principal for the complete network document after a node
/// first sees its authenticated Announce. The task is deliberately attached
/// to `GatewayState` so it can persist both Config and the local DB snapshot,
/// exactly like the admin fan-out path.
pub(crate) fn spawn_network_settings_ratchet(state: GatewayState) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, bool)>();
    state.network.set_network_settings_probe(tx);
    tokio::spawn(async move {
        // The principal authorizes a demonstration on itself from its own
        // environment; every other node waits for the principal's answer.
        // A node that works for another network serves the demonstration
        // of that network, whose principal decides it: the own network
        // never overrides it.
        let (profile, served) = {
            let config = state.auth.read().await;
            (
                config.profile,
                config
                    .memberships
                    .worker()
                    .map(|m| m.network.demo_mode_active),
            )
        };
        let own_principal = state
            .admin_trust
            .effective_authority(&state.authority_principal, profile)
            == Some(crate::network_authority::EffectiveAuthority::Principal);
        if let Some(allowed) = crate::user_session::demo_authorization(
            crate::user_session::demo_mode_active_env(),
            served,
            own_principal,
        ) {
            crate::user_session::set_demo_authorized(allowed);
        }
        let mut last_attempt: Option<(String, Instant)> = None;
        // Consecutive failures: the trigger arrives on every Announce (~5 s)
        // until the sync succeeds, and only the 1st, 2nd, 4th, 8th... becomes
        // a `warn`.
        let mut failures: u32 = 0;
        while let Some((principal, announced_tls)) = rx.recv().await {
            if last_attempt
                .as_ref()
                .is_some_and(|(previous, at)| previous == &principal && at.elapsed() < PEER_TIMEOUT)
            {
                continue;
            }
            last_attempt = Some((principal.clone(), Instant::now()));

            let Some(peer) = state
                .network
                .alive_peers()
                .await
                .into_iter()
                .find(|peer| peer.node_id == principal)
            else {
                continue;
            };
            let probe = crate::peer_client::PeerClients::new(PEER_TIMEOUT);
            probe.set_tls(announced_tls);
            let Ok(client) = probe.for_peer(&principal) else {
                warn!(principal = %principal, "could not create a client to sync the network");
                continue;
            };
            let mut fetched = None;
            for base in state.network.order_gateway_bases(
                &peer.node_id,
                peer.gateway_candidates_with_tls(announced_tls),
            ) {
                let Ok(request) = state
                    .control_get_request(
                        client.get(format!("{base}{NETWORK_SETTINGS_POLICY_PATH}")),
                        NETWORK_SETTINGS_POLICY_PATH,
                    )
                    .await
                else {
                    continue;
                };
                let response = tokio::time::timeout(PEER_TIMEOUT, request.send()).await;
                let Ok(Ok(response)) = response else {
                    continue;
                };
                if !response.status().is_success() {
                    continue;
                }
                if let Ok(envelope) = response.json::<NetworkSettingsEnvelope>().await {
                    fetched = Some(envelope);
                    break;
                }
            }
            // No direct address answered: the p2p tunnel, like the other
            // policy ratchets. A node that only reaches the principal through
            // the relay (Docker bridge, NAT) has no other path.
            let mut tunnel_error = None;
            if fetched.is_none() {
                match state
                    .control_get_via_tunnel(&peer, NETWORK_SETTINGS_POLICY_PATH, PEER_TIMEOUT)
                    .await
                {
                    Ok(response) if response.status().is_success() => {
                        match response.json::<NetworkSettingsEnvelope>().await {
                            Ok(envelope) => fetched = Some(envelope),
                            Err(error) => tunnel_error = Some(format!("invalid response: {error}")),
                        }
                    }
                    Ok(response) => tunnel_error = Some(format!("HTTP {}", response.status())),
                    Err(error) => tunnel_error = Some(format!("{error:#}")),
                }
            }

            let Some(envelope) = fetched else {
                failures = failures.saturating_add(1);
                let reason = tunnel_error.unwrap_or_else(|| "no route".to_string());
                if failures.is_power_of_two() {
                    warn!(
                        principal = %principal,
                        "could not fetch the network details from the principal (consecutive failure #{failures}): {reason}"
                    );
                } else {
                    tracing::debug!(
                        principal = %principal,
                        "could not fetch the network details from the principal (consecutive failure #{failures}): {reason}"
                    );
                }
                continue;
            };
            failures = 0;
            match apply_network_settings_with_key(
                &state,
                envelope.network,
                false,
                Some(&envelope.connection_key),
                envelope.key_effective_at,
            )
            .await
            {
                Ok(_) => {
                    // A node asked to run as a demonstration keeps asking, so
                    // the principal can withdraw it (`DEMO_MODE_ACTIVE`).
                    if !crate::user_session::demo_requested() {
                        state.network.mark_network_settings_synced();
                    }
                    info!(principal = %principal, "complete network details adopted from the principal");
                }
                Err(error) => {
                    warn!(principal = %principal, "network details received but invalid: {error}");
                }
            }
        }
    });
}

/// How often a demonstration asks the principal of the network it serves
/// whether it may run.
const DEMO_AUTHORIZATION_EVERY: Duration = Duration::from_secs(30);

/// Consecutive ticks without an answer from that principal (10 x 30 s = 5
/// min) after which the demonstration stops, unless `DEMO_MODE_ACTIVE` is set
/// on the node itself: a principal that withdrew it and then went silent
/// must not leave it running.
pub(crate) const DEMO_FAIL_CLOSED_AFTER: u32 = 10;

/// What one tick of the authorizer saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DemoTick {
    /// The node has no worker membership.
    NoWorker,
    /// The worker network's principal answered `demo_mode_active`.
    Answer(bool),
    /// The principal was not in sight or did not answer.
    Unreachable,
}

/// The authorizer's memory between ticks.
#[derive(Debug, Default)]
pub(crate) struct DemoAuthorizer {
    failures: u32,
    had_worker: bool,
}

impl DemoAuthorizer {
    /// The authorization to set after a tick, or `None` to leave it.
    pub(crate) fn tick(&mut self, seen: DemoTick, env: bool, own_principal: bool) -> Option<bool> {
        match seen {
            DemoTick::NoWorker => {
                self.failures = 0;
                // Leaving the worker network: the own network decides again,
                // and a plain member there waits for its principal (false).
                std::mem::take(&mut self.had_worker).then(|| {
                    crate::user_session::demo_authorization(env, None, own_principal)
                        .unwrap_or(false)
                })
            }
            DemoTick::Answer(allowed) => {
                self.had_worker = true;
                self.failures = 0;
                crate::user_session::demo_authorization(env, Some(allowed), own_principal)
            }
            DemoTick::Unreachable => {
                self.had_worker = true;
                self.failures = self.failures.saturating_add(1);
                (self.failures >= DEMO_FAIL_CLOSED_AFTER && !env).then_some(false)
            }
        }
    }
}

/// A demonstration node that works for another network (its worker
/// membership) asks that network's principal whether it may run, the way a
/// single-network member hears it in the network settings: the answer's
/// `demo_mode_active` (the principal's `DEMO_MODE_ACTIVE`) starts or stops
/// it, and is kept in the membership so a restart starts from it. See
/// `DemoAuthorizer::tick` for leaving the network and an unreachable
/// principal.
pub(crate) fn spawn_demo_membership_authorizer(state: GatewayState) {
    if !crate::user_session::demo_requested() {
        return;
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(DEMO_AUTHORIZATION_EVERY);
        let mut authorizer = DemoAuthorizer::default();
        loop {
            tick.tick().await;
            let (profile, worker) = {
                let config = state.auth.read().await;
                (
                    config.profile,
                    config.memberships.worker().map(|m| m.network_id.clone()),
                )
            };
            let seen = match &worker {
                None => DemoTick::NoWorker,
                Some(id) => match state.for_membership(id) {
                    Some(member) => match demo_allowed_by_principal(&member).await {
                        Some(allowed) => DemoTick::Answer(allowed),
                        None => DemoTick::Unreachable,
                    },
                    None => DemoTick::Unreachable,
                },
            };
            let own_principal = state
                .admin_trust
                .effective_authority(&state.authority_principal, profile)
                == Some(crate::network_authority::EffectiveAuthority::Principal);
            if let Some(allowed) = authorizer.tick(
                seen,
                crate::user_session::demo_mode_active_env(),
                own_principal,
            ) {
                crate::user_session::set_demo_authorized(allowed);
            }
            let (DemoTick::Answer(allowed), Some(id)) = (seen, worker) else {
                continue;
            };
            // Saved outside the config lock: a disk write never holds it.
            let to_save = {
                let mut config = state.auth.write().await;
                match config.memberships.get_mut(&id) {
                    Some(membership) if membership.network.demo_mode_active != allowed => {
                        membership.network.demo_mode_active = allowed;
                        Some(config.clone())
                    }
                    _ => None,
                }
            };
            if let Some(config) = to_save {
                if let Err(error) = config.save() {
                    warn!("demo mode: could not keep the network's answer: {error:#}");
                }
            }
        }
    });
}

/// The `demo_mode_active` the principal of `member`'s network answers, or
/// `None` when it is not in sight or does not answer.
async fn demo_allowed_by_principal(member: &GatewayState) -> Option<bool> {
    let primary = member.admin_trust.principal();
    let peer = member
        .network
        .alive_peers()
        .await
        .into_iter()
        .find(|peer| peer.node_id == primary.node_id && peer.pubkey == primary.pubkey)?;
    let response = member
        .control_get(&peer, NETWORK_SETTINGS_POLICY_PATH, PEER_TIMEOUT)
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let envelope = response.json::<NetworkSettingsEnvelope>().await.ok()?;
    Some(envelope.network.demo_mode_active)
}

async fn network_info_view(state: &GatewayState) -> NetworkInfoView {
    let config = state.auth.read().await;
    // A membership's context (`serving_network`) shares this machine's
    // database, which holds the own network's details: its own are the
    // ones its config carries.
    let network = if config.serving_network.is_some() {
        config.network.clone()
    } else {
        state
            .database
            .network_settings()
            .ok()
            .flatten()
            .unwrap_or_else(|| config.network.clone())
    };
    let can_edit = state
        .admin_trust
        .effective_authority(&state.authority_principal, config.profile)
        == Some(crate::network_authority::EffectiveAuthority::Principal);
    NetworkInfoView { network, can_edit }
}

#[cfg(test)]
pub(crate) async fn network_info_for_test(State(state): State<GatewayState>) -> Response {
    Json(network_info_view(&state).await).into_response()
}

fn network_error(status: StatusCode, reason: &'static str, message: &str) -> Response {
    (status, Json(json!({ "error": message, "reason": reason }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::testkit::{body_of, state_with};

    #[tokio::test]
    async fn network_info_reads_the_database_snapshot_for_every_profile() {
        let state = state_with("eu", vec![]).await;
        let settings = NetworkSettings {
            public_name: "Rede Curitiba".into(),
            organization: "POM".into(),
            description: "Rede local de teste".into(),
            country_code: "BR".into(),
            country_name: "Brasil".into(),
            city: "Curitiba".into(),
            ..NetworkSettings::default()
        };
        state.database.save_network_settings(&settings).unwrap();

        let body = body_of(network_info(ConnectionAuth, State(state)).await).await;
        assert_eq!(body["network"]["public_name"], "Rede Curitiba");
        assert_eq!(body["network"]["city"], "Curitiba");
        assert_eq!(body["can_edit"], false);
    }

    #[tokio::test]
    async fn policy_read_returns_full_public_metadata_without_the_connection_key() {
        let state = state_with("admin", vec![]).await;
        let settings = NetworkSettings {
            public_name: "Rede Curitiba".into(),
            organization: "POM".into(),
            description: "Inferência distribuída".into(),
            rules: "Respeite a rede".into(),
            channels: "Discord: pom".into(),
            country_code: "BR".into(),
            country_name: "Brasil".into(),
            city: "Curitiba".into(),
            listing: NetworkListing::Public,
            ..NetworkSettings::default()
        };
        state.database.save_network_settings(&settings).unwrap();

        let response = network_settings_policy(
            InternalNodeAuth {
                principal: Some(state.authority_principal.clone()),
            },
            State(state),
        )
        .await;
        let body = body_of(response).await;

        assert_eq!(body["network"]["public_name"], "Rede Curitiba");
        assert_eq!(body["network"]["organization"], "POM");
        assert_eq!(body["network"]["description"], "Inferência distribuída");
        assert_eq!(body["network"]["rules"], "Respeite a rede");
        assert_eq!(body["network"]["channels"], "Discord: pom");
        assert_eq!(body["network"]["listing"], "public");
        assert_eq!(body["network"]["country_name"], "Brasil");
        assert_eq!(body["network"]["city"], "Curitiba");
        assert_eq!(body["connection_key"], "");
    }

    #[tokio::test]
    async fn a_departure_is_only_accepted_from_the_member_that_is_leaving() {
        let state = state_with("admin", vec![]).await;
        let key_before = state.auth.read().await.connection_key.clone();
        let leaving = || {
            Json(MemberLeft {
                node_id: "quem-sai".into(),
            })
        };

        // Not signed: the shared key alone cannot say who is leaving.
        let unsigned = member_left(
            InternalNodeAuth { principal: None },
            State(state.clone()),
            leaving(),
        )
        .await;
        assert_eq!(unsigned.status(), StatusCode::FORBIDDEN);

        // Signed by someone else, about a node that is not a member here.
        let stranger = member_left(
            InternalNodeAuth {
                principal: Some(state.authority_principal.clone()),
            },
            State(state.clone()),
            leaving(),
        )
        .await;
        assert_eq!(stranger.status(), StatusCode::FORBIDDEN);
        // Neither attempt cost the network its key.
        assert_eq!(state.auth.read().await.connection_key, key_before);
    }

    #[tokio::test]
    async fn saving_a_public_network_requires_the_geo_fields() {
        let state = state_with("eu", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        let response = save_network_settings(
            ConnectionAuth,
            State(state),
            Json(NetworkSettings {
                public_name: "Rede sem cidade".into(),
                listing: NetworkListing::Public,
                ..NetworkSettings::default()
            }),
        )
        .await;

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn the_principal_opens_a_pairing_window_on_a_private_network_only() {
        let state = state_with("eu", vec![]).await;
        let window = |minutes: i64| Json(LanWindowRequest { minutes });
        // Not the principal: refused.
        let refused = save_lan_window(ConnectionAuth, State(state.clone()), window(10)).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);

        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        let too_long = save_lan_window(ConnectionAuth, State(state.clone()), window(61)).await;
        assert_eq!(too_long.status(), StatusCode::BAD_REQUEST);

        let opened = save_lan_window(ConnectionAuth, State(state.clone()), window(10)).await;
        assert_eq!(opened.status(), StatusCode::OK);
        let until = crate::gateway::testkit::body_of(opened).await["lan_window_until"]
            .as_i64()
            .unwrap();
        let now = chrono::Utc::now().timestamp();
        assert!((now + 590..=now + 610).contains(&until), "ten minutes");
        assert_eq!(state.auth.read().await.network.lan_window_until, Some(until));

        // A settings edit never opens, extends or closes the window.
        let name = state.auth.read().await.network.public_name.clone();
        let saved = save_network_settings(
            ConnectionAuth,
            State(state.clone()),
            Json(NetworkSettings {
                public_name: if name.is_empty() { "lan".into() } else { name },
                lan_window_until: None,
                ..NetworkSettings::default()
            }),
        )
        .await;
        assert_eq!(saved.status(), StatusCode::OK);
        assert_eq!(state.auth.read().await.network.lan_window_until, Some(until));

        let closed = save_lan_window(ConnectionAuth, State(state.clone()), window(0)).await;
        assert_eq!(closed.status(), StatusCode::OK);
        assert_eq!(state.auth.read().await.network.lan_window_until, None);

        // A public network is listed anyway: no window to open.
        {
            let mut auth = state.auth.write().await;
            auth.network.listing = NetworkListing::Public;
            auth.network.public_name = "Lab".into();
        }
        let listed = save_lan_window(ConnectionAuth, State(state.clone()), window(10)).await;
        assert_eq!(listed.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn a_pin_is_answered_with_the_cities_around_it() {
        let response = geo_nearest_response(GeoNearestQuery {
            latitude: -25.43,
            longitude: -49.27,
            limit: Some(2),
        });
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let cities = body["cities"].as_array().unwrap();
        assert_eq!(cities.len(), 2);
        assert_eq!(cities[0]["name"], "Curitiba");
        assert_eq!(cities[0]["country_code"], "BR");
        assert!(cities[0]["distance_km"].as_f64().unwrap() < 5.0);

        let response = geo_cities_response(GeoCitiesQuery {
            country: "br".into(),
            q: "curitib".into(),
            limit: None,
        });
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["cities"][0]["name"], "Curitiba");
    }

    /// The exported card names the network as its principal last saved it,
    /// not the machine name it was created with: that is what a node
    /// importing the file shows in its network list.
    #[tokio::test]
    async fn an_exported_card_carries_the_saved_name() {
        let _env_lock = crate::config::TEST_ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = state_with("host-a", vec![]).await;
        state.auth.write().await.profile = crate::profile::NodeProfile::Admin;
        struct RestoreConfig(Option<std::ffi::OsString>);
        impl Drop for RestoreConfig {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(value) => std::env::set_var("POM_CONFIG", value),
                    None => std::env::remove_var("POM_CONFIG"),
                }
            }
        }
        let _restore_config = RestoreConfig(std::env::var_os("POM_CONFIG"));
        let config_path = std::env::temp_dir().join(format!(
            "pom-network-export-{}-{}.json",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::env::set_var("POM_CONFIG", &config_path);

        let exported_name = |state: GatewayState| async move {
            let body = body_of(super::super::card::network_card(State(state)).await).await;
            let card = serde_json::from_value(body["card"].clone())
                .unwrap_or_else(|error| panic!("the exported card: {error} {body}"));
            super::super::networks::network_from_card(card)
                .expect("the exported card imports")
                .network
                .name
        };
        apply_network_settings_with_key(
            &state,
            NetworkSettings {
                public_name: "host-a".into(),
                ..NetworkSettings::default()
            },
            false,
            None,
            None,
        )
        .await
        .expect("the first name");
        assert_eq!(exported_name(state.clone()).await, "host-a");

        apply_network_settings_with_key(
            &state,
            NetworkSettings {
                public_name: "Lab cluster".into(),
                organization: "Lab".into(),
                listing: NetworkListing::Private,
                ..NetworkSettings::default()
            },
            false,
            None,
            None,
        )
        .await
        .expect("the rename");
        let card = state.admin_trust.card().expect("a signed card");
        assert_eq!(card.name, "Lab cluster", "re-signed on save");
        assert_eq!(card.organization, "Lab");
        assert_eq!(card.listing, NetworkListing::Private);
        assert_eq!(exported_name(state.clone()).await, "Lab cluster");
        let _ = std::fs::remove_file(&config_path);
    }

    #[tokio::test]
    async fn changing_visibility_preserves_the_internal_credential() {
        let _env_lock = crate::config::TEST_ENVIRONMENT_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = state_with("admin", vec![]).await;
        struct RestoreConfig(Option<std::ffi::OsString>);
        impl Drop for RestoreConfig {
            fn drop(&mut self) {
                match self.0.take() {
                    Some(value) => std::env::set_var("POM_CONFIG", value),
                    None => std::env::remove_var("POM_CONFIG"),
                }
            }
        }
        let _restore_config = RestoreConfig(std::env::var_os("POM_CONFIG"));
        let config_path = std::env::temp_dir().join(format!(
            "pom-network-visibility-{}-{}.json",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::env::set_var("POM_CONFIG", &config_path);

        let private = NetworkSettings {
            public_name: "Rede de teste".into(),
            listing: NetworkListing::Private,
            ..NetworkSettings::default()
        };
        apply_network_settings_with_key(&state, private.clone(), false, None, None)
            .await
            .expect("rede privada inicial");
        assert_eq!(state.auth.read().await.connection_key, "chave");

        let public = NetworkSettings {
            city_id: Some(crate::geo::test_city_id()),
            listing: NetworkListing::Public,
            ..private.clone()
        };
        apply_network_settings_with_key(&state, public, false, None, None)
            .await
            .expect("transition to a public network");
        let public_config = state.auth.read().await;
        assert_eq!(public_config.connection_key, "chave");
        assert_eq!(
            crate::auth::internal_node_token(&public_config).as_deref(),
            Some("chave")
        );
        drop(public_config);

        apply_network_settings_with_key(&state, private, false, None, None)
            .await
            .expect("return to a private network");
        let private_config = state.auth.read().await;
        assert_eq!(private_config.connection_key, "chave");
        assert_eq!(
            crate::auth::internal_node_token(&private_config).as_deref(),
            Some("chave")
        );
        drop(private_config);

        std::fs::remove_file(config_path).ok();
    }
}

#[cfg(test)]
mod settings_changes_tests {
    use super::settings_changes;
    use crate::config::{EnrollmentRole, NetworkSettings};

    #[test]
    fn the_privacy_options_are_named_in_words() {
        let before = NetworkSettings::default();
        let mut after = before.clone();
        assert!(settings_changes(&before, &after).is_empty());
        after.privacy = false;
        after.deployments_visible_to = vec![EnrollmentRole::Worker, EnrollmentRole::Visitor];
        after.workers_consume = !before.workers_consume;
        let changes = settings_changes(&before, &after);
        assert!(changes.contains(&"privacy turned off".to_string()));
        assert!(changes.contains(&"every deployment is now visible to workers and visitors".to_string()));
        assert!(changes.iter().any(|c| c.starts_with("workers may")));
    }

    #[test]
    fn the_three_questions_are_named_in_the_timeline() {
        let before = NetworkSettings::default();
        let mut after = before.clone();
        after.listing = crate::config::NetworkListing::Public;
        after.admission = crate::config::Admission::Automatic;
        after.connections = crate::config::Connections::Direct;
        after.lan_window_until = Some(1);
        assert_eq!(
            settings_changes(&before, &after),
            vec![
                "now public: listed on the LAN and in the directory".to_string(),
                "who can join: anyone, without approval".to_string(),
                "connections: direct only".to_string(),
                "a LAN pairing window opened".to_string(),
            ]
        );
    }

    #[test]
    fn the_visible_roles_do_not_count_while_privacy_is_on() {
        let before = NetworkSettings::default();
        assert!(before.privacy);
        let mut after = before.clone();
        after.deployments_visible_to = vec![EnrollmentRole::Worker];
        assert!(settings_changes(&before, &after).is_empty());
    }
}
