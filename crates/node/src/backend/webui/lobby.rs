//! The candidate's side of the lobby over HTTP (`network/network_lobby.rs`).
//!
//! These routes make **this** node talk to another network's principal, by
//! its `pk:` key, before joining it. They exist twice, over the same code: on
//! a configured node, behind the operator's session, and in setup mode, on the
//! loopback-only setup router - a machine that has not joined anything yet is
//! exactly the one that wants to ask first. Nothing here touches the local
//! cluster.

use super::*;
use crate::network_lobby::{self, LobbyCard, LobbyRequest};

#[derive(Debug, Deserialize)]
pub struct LobbyQuery {
    /// `pk:` key of the principal publishing the network.
    pub key: String,
    /// On a worker join: the operator confirmed the own slice is unloaded
    /// (single-network workers spec, decision 9.2).
    #[serde(default)]
    pub unload_own: bool,
}

#[derive(Debug, Deserialize)]
pub struct LobbyPost {
    pub key: String,
    pub message_id: String,
    pub text: String,
}

/// How long the sampled card is reused. A poll every few seconds must not
/// re-run the GPU probes behind `sysmon::sample`.
const CARD_TTL: Duration = Duration::from_secs(60);

async fn local_card() -> LobbyCard {
    static CARD: OnceLock<std::sync::Mutex<Option<(Instant, LobbyCard)>>> = OnceLock::new();
    let cache = CARD.get_or_init(|| std::sync::Mutex::new(None));
    if let Some((at, card)) = cache.lock().expect("lobby card lock").clone() {
        if at.elapsed() < CARD_TTL {
            return card;
        }
    }
    let card = LobbyCard::from_system(&sysmon::sample().await);
    *cache.lock().expect("lobby card lock") = Some((Instant::now(), card.clone()));
    card
}

/// What this node asks of a lobby in one exchange.
enum Ask {
    Fetch,
    Post {
        message_id: String,
        text: String,
    },
    Admission {
        role: crate::config::EnrollmentRole,
        home: Option<String>,
        validator: bool,
        admin_delegated: bool,
    },
}

/// An admission request this node made to another network. `grant` is what an
/// approval brought; it stays in memory, never goes to the browser and is not
/// written to the database - the next poll brings it again.
#[derive(Clone)]
struct CandidateRequest {
    key: String,
    name: String,
    role: crate::config::EnrollmentRole,
    status: network_lobby::AdmissionStatus,
    grant: Option<network_lobby::AdmissionGrant>,
    /// Whether this node asked for the admission it now sees. `false` is a
    /// machine that was admitted before, left, and finds the network still
    /// holding its approval: nothing is waiting for an answer, so there is
    /// no notification, and the lobby offers to switch at once.
    asked: bool,
    /// When rejected: the Unix second from which this machine may ask again,
    /// on this node's own clock (now plus what the principal said remains).
    retry_at: Option<i64>,
    /// This machine's operator asked to join with its management delegated
    /// to the admins. It is this node's own consent, kept here and never
    /// taken from the grant: joining writes it to `Config.admin_delegated`.
    admin_delegated: bool,
}

impl CandidateRequest {
    /// An approval this node did not just ask for: credentials it already had.
    fn standing(&self) -> bool {
        self.status == network_lobby::AdmissionStatus::Approved && !self.asked
    }

    fn public_json(&self) -> serde_json::Value {
        json!({
            "key": self.key,
            "name": self.name,
            "role": self.role,
            "status": self.status,
            "asked": self.asked,
            "standing": self.standing(),
            "retry_at": self.retry_at,
            "admin_delegated": self.admin_delegated,
            // What the grant says this machine may do besides its role: a
            // visitor uses the models, a worker only while the network lets
            // workers (`workers_consume`, need-to-know workers spec 12.3).
            "may_consume": self.role == crate::config::EnrollmentRole::Visitor
                || self
                    .grant
                    .as_ref()
                    .and_then(|grant| grant.network.as_ref())
                    .is_some_and(|network| network.workers_consume),
        })
    }
}

#[derive(Default)]
struct CandidateState {
    requests: HashMap<String, CandidateRequest>,
    /// Round trip of the last exchange with each network, in milliseconds.
    rtt_ms: HashMap<String, u32>,
    /// Names typed or listed for each network, to label a request.
    loaded: bool,
}

fn candidate_state() -> &'static std::sync::Mutex<CandidateState> {
    static STATE: OnceLock<std::sync::Mutex<CandidateState>> = OnceLock::new();
    STATE.get_or_init(Default::default)
}

/// Loads the persisted requests once, and writes them back after a change.
fn sync_requests(database: &crate::db::PomDb, changed: bool) {
    let mut state = candidate_state().lock().expect("candidate state lock");
    if !state.loaded {
        state.loaded = true;
        for value in database.lobby_requests().unwrap_or_default() {
            let (Some(key), Ok(role), Ok(status)) = (
                value["key"].as_str(),
                serde_json::from_value(value["role"].clone()),
                serde_json::from_value(value["status"].clone()),
            ) else {
                continue;
            };
            state
                .requests
                .entry(key.to_string())
                .or_insert(CandidateRequest {
                    key: key.to_string(),
                    name: value["name"].as_str().unwrap_or_default().to_string(),
                    role,
                    status,
                    grant: None,
                    // A request kept before this field existed was asked for.
                    asked: value["asked"].as_bool().unwrap_or(true),
                    retry_at: value["retry_at"].as_i64(),
                    admin_delegated: value["admin_delegated"].as_bool().unwrap_or(false),
                });
        }
    }
    if changed {
        let listed: Vec<serde_json::Value> = state
            .requests
            .values()
            .map(CandidateRequest::public_json)
            .collect();
        if let Err(error) = database.save_lobby_requests(&listed) {
            warn!("lobby: could not save the admission requests: {error:#}");
        }
    }
}

/// Runs one exchange with the lobby of the network under `key`. `database` is
/// absent in setup mode, where nothing about admission is kept.
async fn exchange(
    key: &str,
    ask: Ask,
    name: Option<&str>,
    database: Option<&crate::db::PomDb>,
) -> Response {
    let key = key.trim();
    let client = match network_lobby::client().await {
        Ok(client) => client,
        Err(error) => {
            warn!("lobby: could not start the client: {error:#}");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "lobby_unavailable" })),
            )
                .into_response();
        }
    };
    if let Some(database) = database {
        sync_requests(database, false);
    }
    let mut card = local_card().await;
    card.rtt_ms = candidate_state()
        .lock()
        .expect("candidate state lock")
        .rtt_ms
        .get(key)
        .copied();
    let identity = client.proof();
    let asking = matches!(ask, Ask::Admission { .. });
    // Opening a network's lobby or asking to join it: listen for that
    // network on the LAN a while, in case its principal opened a pairing
    // window there (LAN discovery spec, 3.4). Only the service name goes out.
    let joining = asking || matches!(ask, Ask::Fetch);
    if joining && crate::lan_discovery::note_join(key) {
        crate::lan_discovery::reconcile_now().await;
    }
    let asked_delegation = match &ask {
        Ask::Admission {
            role,
            admin_delegated,
            ..
        } => Some(*admin_delegated && *role == crate::config::EnrollmentRole::Worker),
        _ => None,
    };
    let request = match ask {
        Ask::Post { message_id, text } => LobbyRequest::Post {
            identity,
            card: card.clone(),
            message_id,
            text,
        },
        Ask::Fetch => LobbyRequest::Fetch {
            identity,
            card: card.clone(),
        },
        Ask::Admission {
            role,
            home,
            validator,
            admin_delegated,
        } => LobbyRequest::Admission {
            identity,
            card: card.clone(),
            role,
            home,
            validator,
            admin_delegated,
        },
    };
    let started = Instant::now();
    match client.request(key, request).await {
        // A refusal by the principal (`accepted: false`) is an answer, not a
        // transport failure: the screen reads `error` and says why.
        Ok(response) => {
            let elapsed = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
            let admission = {
                let mut state = candidate_state().lock().expect("candidate state lock");
                state.rtt_ms.insert(key.to_string(), elapsed);
                if response.accepted {
                    match &response.admission {
                        Some(view) => {
                            let entry =
                                state.requests.entry(key.to_string()).or_insert_with(|| {
                                    CandidateRequest {
                                        key: key.to_string(),
                                        name: String::new(),
                                        role: view.role,
                                        status: view.status,
                                        grant: None,
                                        asked: asking,
                                        retry_at: None,
                                        admin_delegated: false,
                                    }
                                });
                            if asking {
                                entry.asked = true;
                            }
                            if let Some(admin_delegated) = asked_delegation {
                                entry.admin_delegated = admin_delegated;
                            }
                            if let Some(name) = name.filter(|name| !name.trim().is_empty()) {
                                entry.name = name.trim().to_string();
                            }
                            entry.role = view.role;
                            entry.status = view.status;
                            entry.grant = view.grant.clone();
                            entry.retry_at = view
                                .retry_after_secs
                                .filter(|secs| *secs > 0)
                                .map(|secs| chrono::Utc::now().timestamp() + secs as i64);
                        }
                        // The principal no longer has the request.
                        None => {
                            state.requests.remove(key);
                        }
                    }
                }
                state.requests.get(key).map(CandidateRequest::public_json)
            };
            if let Some(database) = database {
                sync_requests(database, response.accepted);
            }
            card.rtt_ms = Some(elapsed);
            Json(json!({
                "accepted": response.accepted,
                "error": response.error,
                "node_id": if response.node_id.is_empty() {
                    client.node_id().to_string()
                } else {
                    response.node_id
                },
                "card": card,
                "messages": response.messages,
                "messages_closed": response.messages_closed,
                // Status and role only: the grant never reaches the browser.
                "admission": admission,
            }))
            .into_response()
        }
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": error.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct LanAddressAsk {
    /// The principal's key (`pk:...`).
    pub key: String,
    /// The principal's address on this LAN: `ip` or `ip:port`, the port
    /// defaulting to the endpoint's default one. Empty forgets it.
    #[serde(default)]
    pub address: String,
}

/// The endpoint port of a node started without `--port`.
const DEFAULT_ENDPOINT_PORT: u16 = 42777 + crate::p2p::P2P_PORT_OFFSET;

/// Reads `ip` or `ip:port` (`[v6]:port` too); a LAN address only.
fn parse_lan_address(text: &str) -> Option<std::net::SocketAddr> {
    let text = text.trim();
    let socket = text.parse::<std::net::SocketAddr>().ok().or_else(|| {
        text.trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .ok()
            .map(|ip| std::net::SocketAddr::new(ip, DEFAULT_ENDPOINT_PORT))
    })?;
    let lan = match socket.ip() {
        std::net::IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    };
    lan.then_some(socket)
}

/// `POST /api/ui/network-chat/lobby/lan-address` - the operator typed the
/// principal's address on this LAN, for a network whose principal pkarr and
/// mDNS do not find (LAN discovery spec, 3.7). The lobby dials it for that
/// key only; the dial still proves the key.
pub(super) async fn lobby_lan_address(
    _auth: ConnectionAuth,
    Json(ask): Json<LanAddressAsk>,
) -> Response {
    if crate::pkarr_node::endpoint_id_from_uri(ask.key.trim()).is_none() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_key" })),
        )
            .into_response();
    }
    let client = match network_lobby::client().await {
        Ok(client) => client,
        Err(error) => {
            warn!("lobby: could not start the client: {error:#}");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "lobby_unavailable" })),
            )
                .into_response();
        }
    };
    if ask.address.trim().is_empty() {
        client.set_lan_hint(ask.key.trim(), None);
        return Json(json!({ "address": null })).into_response();
    }
    let Some(address) = parse_lan_address(&ask.address) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "not_a_lan_address" })),
        )
            .into_response();
    };
    client.set_lan_hint(ask.key.trim(), Some(address));
    Json(json!({ "address": address.to_string() })).into_response()
}

/// `GET /api/ui/network-chat/lobby?key=pk:...` - recent lobby history of the
/// network published under `key`, as its principal answers it now, plus the
/// state of this node's admission request there.
pub(super) async fn lobby_fetch(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Query(query): Query<LobbyQuery>,
) -> Response {
    exchange(&query.key, Ask::Fetch, None, Some(&state.database)).await
}

/// `POST /api/ui/network-chat/lobby` - say something in that lobby.
pub(super) async fn lobby_post(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(post): Json<LobbyPost>,
) -> Response {
    exchange(
        &post.key,
        Ask::Post {
            message_id: post.message_id,
            text: post.text,
        },
        None,
        Some(&state.database),
    )
    .await
}

#[derive(Debug, Deserialize)]
pub struct AdmissionAsk {
    pub key: String,
    pub role: crate::config::EnrollmentRole,
    /// The network's name as the screen lists it, to label the request.
    #[serde(default)]
    pub name: String,
    /// Ask to join as a validator (a worker that re-runs sampled work).
    #[serde(default)]
    pub validator: bool,
    /// Ask to join as a worker whose management is delegated to the admins
    /// (`Config.admin_delegated`). Ignored for a visitor.
    #[serde(default)]
    pub admin_delegated: bool,
}

/// `POST /api/ui/network-chat/lobby/admission` - ask the network under `key`
/// to admit this machine as `role`. The answer is the request's state; an
/// admin there decides later.
pub(super) async fn lobby_admission(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(ask): Json<AdmissionAsk>,
) -> Response {
    exchange(
        &ask.key,
        Ask::Admission {
            role: ask.role,
            home: crate::home_statement::own(&state),
            validator: ask.validator,
            admin_delegated: ask.admin_delegated,
        },
        Some(&ask.name),
        Some(&state.database),
    )
    .await
}

/// `GET /api/ui/network-chat/lobby/requests` - the admission requests this
/// node made, with their last known state. Never the grant.
pub(super) async fn lobby_requests(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    sync_requests(&state.database, false);
    let mut listed: Vec<serde_json::Value> = candidate_state()
        .lock()
        .expect("candidate state lock")
        .requests
        .values()
        .map(CandidateRequest::public_json)
        .collect();
    listed.sort_by(|left, right| left["key"].as_str().cmp(&right["key"].as_str()));
    Json(listed).into_response()
}

/// `POST /api/ui/network-chat/lobby/requests/forget` - drop a request from
/// this node's list. It does not withdraw it on the other network.
pub(super) async fn lobby_request_forget(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(query): Json<LobbyQuery>,
) -> Response {
    sync_requests(&state.database, false);
    candidate_state()
        .lock()
        .expect("candidate state lock")
        .requests
        .remove(query.key.trim());
    sync_requests(&state.database, true);
    Json(json!({ "forgotten": true })).into_response()
}

/// Keeps this node's pending admission requests current while no chat window
/// is open: an approval may come hours after the request. One `Fetch` per
/// pending request every 30 s, which also keeps the machine listed there.
pub(crate) fn spawn_admission_poller(state: GatewayState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(30));
        loop {
            ticker.tick().await;
            sync_requests(&state.database, false);
            let pending: Vec<String> = candidate_state()
                .lock()
                .expect("candidate state lock")
                .requests
                .values()
                .filter(|request| {
                    request.status == network_lobby::AdmissionStatus::Pending
                        || (request.status == network_lobby::AdmissionStatus::Approved
                            && request.grant.is_none())
                })
                .map(|request| request.key.clone())
                .collect();
            for key in pending {
                // A pending request keeps this machine listening on the LAN.
                if crate::lan_discovery::note_join(&key) {
                    crate::lan_discovery::reconcile_now().await;
                }
                let _ = exchange(&key, Ask::Fetch, None, Some(&state.database)).await;
            }
        }
    });
}

/// Whether the own network has members besides this machine: a live peer,
/// or a member its admins vouched for whose vouch still holds (records kept
/// from another network, or nobody renews, are no member).
async fn own_network_has_members(state: &GatewayState) -> bool {
    state.network.peer_count().await > 0
        || state
            .admin_trust
            .has_vouched_members(chrono::Utc::now().timestamp())
}

/// `POST /api/ui/network/join` - join the network under `key`, whose admin
/// approved this machine. The own network is untouched: the grant becomes a
/// remote membership in `pom.json`, its trust chain is kept under
/// `networks/<id>/`, and its context starts on this machine's endpoint
/// without a restart. The operator confirms this in the interface; nothing
/// calls it unattended.
pub(super) async fn join_network(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(query): Json<LobbyQuery>,
) -> Response {
    let key = query.key.trim().to_string();
    let refuse = |status: StatusCode, reason: &str, error: String| {
        (status, Json(json!({ "reason": reason, "error": error }))).into_response()
    };
    // The grant is only kept in memory; after a restart, ask for it again.
    let mut request = candidate_state()
        .lock()
        .expect("candidate state lock")
        .requests
        .get(&key)
        .cloned();
    if request
        .as_ref()
        .is_some_and(|request| request.grant.is_none())
        || request.is_none()
    {
        let _ = exchange(&key, Ask::Fetch, None, Some(&state.database)).await;
        request = candidate_state()
            .lock()
            .expect("candidate state lock")
            .requests
            .get(&key)
            .cloned();
    }
    let Some(request) = request else {
        return refuse(
            StatusCode::CONFLICT,
            "no_request",
            "this node has no admission request for that network".into(),
        );
    };
    let Some(grant) = request.grant.clone() else {
        return refuse(
            StatusCode::CONFLICT,
            "not_approved",
            "the network has not approved this machine".into(),
        );
    };
    let document = match crate::admin_trust::parse_transported(&grant.trust_document) {
        Ok(document) => document,
        Err(error) => {
            return refuse(
                StatusCode::BAD_GATEWAY,
                "grant_invalid",
                format!("the granted trust document is invalid: {error:#}"),
            )
        }
    };
    // The grant must be for the network that was asked: the one whose
    // principal key is `key`.
    let granted_key =
        crate::pkarr_node::PkarrNode::public_key_uri_from_hex(&document.primary.pubkey);
    if granted_key.as_deref() != Some(key.as_str()) {
        return refuse(
            StatusCode::BAD_GATEWAY,
            "grant_invalid",
            "the granted trust document belongs to another network".into(),
        );
    }
    let metadata = document.setup.clone();
    // The settings in the grant are the network's current ones; the copy in
    // the trust document dates from when the network was created.
    let Some(mut network) = grant.network.clone().or_else(|| {
        metadata
            .as_ref()
            .map(super::setup::network_from_trust_metadata)
    }) else {
        return refuse(
            StatusCode::BAD_GATEWAY,
            "grant_invalid",
            "the grant carries no network settings".into(),
        );
    };
    // A member of a network is never off the network, whatever was granted.
    if network.visibility == crate::config::NetworkVisibility::Local {
        network.visibility = crate::config::NetworkVisibility::Private;
    }
    if grant.connection_key.trim().is_empty() {
        return refuse(
            StatusCode::BAD_GATEWAY,
            "grant_invalid",
            "the grant carries no connection key".into(),
        );
    }

    // The own network stays as it is and keeps serving: the joined network
    // becomes one more membership, with a context of its own on this
    // machine's endpoint (spec 2026-11-28, plan task 3.1). No restart.
    let own_id = crate::memberships::NetworkId::of_document(&state.admin_trust.document());
    let target_id = crate::memberships::NetworkId::of_document(&document);
    let role = match request.role {
        crate::config::EnrollmentRole::Worker => crate::memberships::RemoteRole::Worker,
        crate::config::EnrollmentRole::Visitor => crate::memberships::RemoteRole::Visitor,
    };
    let mut relay_peers: Vec<String> = Vec::new();
    let relay_hints = metadata
        .map(|metadata| metadata.relay_hints)
        .unwrap_or_default();
    for relay in relay_hints.iter().chain(grant.relay_peers.iter()) {
        if !relay_peers.contains(relay) {
            relay_peers.push(relay.clone());
        }
    }
    let membership = crate::memberships::RemoteMembership {
        network_id: target_id.clone(),
        display_name: network.public_name.clone(),
        role,
        connection_key: grant.connection_key.trim().to_string(),
        network,
        bootstrap_nodes: Vec::new(),
        relay_peers,
        // Admin delegation is this machine's own consent, the choice its
        // operator made when asking: never what the grant says.
        // Only the network this machine works for may manage it.
        delegated: request.admin_delegated
            && role == crate::memberships::RemoteRole::Worker
            && !grant.validator,
        quotas: Default::default(),
        joined_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0),
        inference_port: None,
        validator: grant.validator && role == crate::memberships::RemoteRole::Worker,
    };
    // A machine serves one network (single-network workers spec, section 3).
    let own_serving = state.runtime.config().await.is_some();
    let context = crate::memberships::JoinContext {
        own_has_members: own_network_has_members(&state).await,
        own_serving,
        unload_own: query.unload_own,
    };
    // From here the network is known: what goes wrong is written in its
    // journal, beside the approval.
    let journal_refuse = |status: StatusCode, reason: &str, error: String| {
        crate::network_journal::note_in(
            &state,
            target_id.as_str(),
            crate::network_journal::Level::Error,
            "join.failed",
            &format!("Approved, but joining failed: {error}"),
            json!({ "reason": reason }),
        );
        refuse(status, reason, error)
    };
    let mut config = state.auth.write().await;
    if let Err(refusal) = config
        .memberships
        .check_join(&own_id, &target_id)
        .and_then(|()| {
            config
                .memberships
                .check_worker_join(membership.role, membership.validator, context)
        })
    {
        return journal_refuse(StatusCode::CONFLICT, refusal.code(), refusal.to_string());
    }
    let trust_path = crate::memberships::membership_trust_path(&target_id);
    if let Some(dir) = trust_path.parent() {
        if let Err(error) = std::fs::create_dir_all(dir) {
            return journal_refuse(
                StatusCode::INTERNAL_SERVER_ERROR,
                "trust_not_saved",
                format!("could not create {}: {error}", dir.display()),
            );
        }
    }
    let _ = std::fs::remove_file(&trust_path);
    if let Err(error) = crate::admin_trust::AdminTrust::install_document(&trust_path, document) {
        return journal_refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "trust_not_saved",
            format!("could not keep the granted trust chain: {error:#}"),
        );
    }
    let mut updated = config.clone();
    let mut membership = membership;
    // Only the network this machine works for gets a runtime and a port.
    let serves = membership.role == crate::memberships::RemoteRole::Worker && !membership.validator;
    if serves {
        membership.inference_port = Some(
            updated
                .memberships
                .next_inference_port(updated.inference_port_or_default()),
        );
    }
    // Joining again clears the notice of how it ended before.
    updated
        .memberships
        .ended
        .retain(|entry| entry.network_id != target_id);
    if let Err(refusal) = updated.memberships.insert(&own_id, membership.clone()) {
        return journal_refuse(StatusCode::CONFLICT, refusal.code(), refusal.to_string());
    }
    if let Err(error) = updated.save() {
        return journal_refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "config_not_saved",
            format!("{error:#}"),
        );
    }
    *config = updated.clone();
    drop(config);
    // The operator confirmed it: the own network stops serving, so this
    // machine serves the network it now works for (decision 9.2).
    if serves && own_serving {
        info!(
            "unloading the own network's slice: this machine now works for {}",
            membership.display_name
        );
        state.runtime.stop().await;
    }
    if let Some(registry) = crate::registry::get() {
        if let Err(error) = crate::registry::start_membership(registry, &updated, &membership).await
        {
            warn!(target: crate::cluster_logs::MEMBERSHIP_TARGET, network = %membership.display_name, "joined, but the context did not start: {error:#}");
            crate::network_journal::note_in(
                &state,
                target_id.as_str(),
                crate::network_journal::Level::Error,
                "join.not_started",
                &format!("Joined, but the connection to the network did not start: {error:#}"),
                serde_json::Value::Null,
            );
            return (
                StatusCode::ACCEPTED,
                Json(json!({
                    "joined": true,
                    "restart": false,
                    "started": false,
                    "error": format!("{error:#}"),
                })),
            )
                .into_response();
        }
    }
    // The node's API keys stay: they belong to this machine, not to a
    // network, so a harness keeps working whichever network serves it.
    candidate_state()
        .lock()
        .expect("candidate state lock")
        .requests
        .remove(&key);
    sync_requests(&state.database, true);
    info!(target: crate::cluster_logs::MEMBERSHIP_TARGET, network = %membership.display_name, "admitted: joined the network beside the own one");
    let admitted_as = match (membership.role, membership.validator) {
        (_, true) => "validator",
        (crate::memberships::RemoteRole::Worker, false) => "worker",
        (crate::memberships::RemoteRole::Visitor, false) => "visitor",
    };
    crate::network_journal::note_in(
        &state,
        target_id.as_str(),
        crate::network_journal::Level::Info,
        "join.admitted",
        &format!("Admitted as {admitted_as}: joined the network"),
        json!({ "role": admitted_as }),
    );
    Json(json!({ "joined": true, "restart": false, "network_id": target_id.as_str() }))
        .into_response()
}

/// `GET /api/ui/network/admissions` - the admission requests this network
/// received, for an admin to decide. Each carries the candidate's declared
/// hardware, the latency it measured and whether it reaches the principal
/// directly or through a relay. On a secondary admin it is its copy of the
/// principal's list, read again first when the principal answers.
pub(super) async fn admissions(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    if super::is_principal(&state) {
        return Json(state.network_chat.admissions()).into_response();
    }
    match super::refresh_roster(&state).await {
        Ok(records) => Json(records).into_response(),
        Err(_) => Json(state.network_chat.roster_mirror()).into_response(),
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AdmissionDecision {
    pub node_id: String,
    /// `approve`, `reject` or `forget`.
    pub decision: String,
    /// Credit granted to the candidate's account on approval
    /// (`docs/subsystems/payments.md`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant_micro: Option<i64>,
}

/// `POST /api/ui/network/admissions` - an admin's decision on one request.
/// Approving does not send anything: the candidate collects the grant on its
/// next poll. A secondary admin's decision goes to the principal, which
/// keeps the list (`membership::forward_decision`).
///
/// Removing an approved member is a ban, and a secondary signs that itself
/// before forwarding (`membership::ban`): it holds on every node even when
/// the principal is unreachable, and the principal applies it to its list
/// when it hears of it.
pub(super) async fn decide_admission(
    _auth: ConnectionAuth,
    State(state): State<GatewayState>,
    Json(decision): Json<AdmissionDecision>,
) -> Response {
    if super::is_principal(&state) {
        return super::apply_decision(&state, decision).await;
    }
    let node_id = decision.node_id.trim().to_string();
    let banned =
        decision.decision == "forget"
            && super::is_approved_member(&state, &node_id)
            && match super::ban(&state, &node_id).await {
                Ok(_) => true,
                Err(error) => return (
                    StatusCode::CONFLICT,
                    Json(json!({ "error": format!("{error:#}"), "reason": "revocation_refused" })),
                )
                    .into_response(),
            };
    let response = super::forward_decision(&state, &decision).await;
    if banned && !response.status().is_success() {
        // The ban already holds; the principal catches up from the
        // revocation exchange when it is back.
        return Json(state.network_chat.roster_mirror()).into_response();
    }
    response
}

/// `GET /api/setup/lobby?key=pk:...` - the same, from the setup wizard.
pub async fn setup_lobby_fetch(Query(query): Query<LobbyQuery>) -> Response {
    exchange(&query.key, Ask::Fetch, None, None).await
}

/// `POST /api/setup/lobby`.
pub async fn setup_lobby_post(Json(post): Json<LobbyPost>) -> Response {
    exchange(
        &post.key,
        Ask::Post {
            message_id: post.message_id,
            text: post.text,
        },
        None,
        None,
    )
    .await
}

async fn info_exchange(key: &str) -> Response {
    let client = match network_lobby::client().await {
        Ok(client) => client,
        Err(error) => {
            warn!("lobby: could not start the client: {error:#}");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "lobby_unavailable" })),
            )
                .into_response();
        }
    };
    match client.request(key.trim(), LobbyRequest::Info).await {
        Ok(response) => Json(json!({
            "accepted": response.accepted,
            "error": response.error,
            "info": response.info,
        }))
        .into_response(),
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": error.to_string() })),
        )
            .into_response(),
    }
}

/// `GET /api/ui/network-chat/lobby/info?key=pk:...` - models, node count and
/// VRAM the network published under `key` chose to show, asked from its
/// principal now. `info: null` with `accepted: true` means it is still being
/// computed there.
pub(super) async fn lobby_info(_auth: ConnectionAuth, Query(query): Query<LobbyQuery>) -> Response {
    info_exchange(&query.key).await
}

/// How long a measured latency is answered again without asking the network.
const LATENCY_TTL: Duration = Duration::from_secs(60);
/// How many measured networks are remembered.
const LATENCY_CACHE_MAX: usize = 1024;

/// `GET /api/ui/network-chat/lobby/latency?key=pk:...` - the round trip from
/// this node to the node that publishes the network under `key`, over the
/// same keyed connection the lobby uses (direct or through a relay).
///
/// The question asked is `Describe`, which every node answers and which
/// leaves no presence in the other network's lobby. It is asked twice: the
/// first exchange pays for resolving the key and opening the connection, so
/// the smaller of the two is the round trip. Any answer counts, a refusal
/// included; only silence is `502`.
pub(super) async fn lobby_latency(
    _auth: ConnectionAuth,
    Query(query): Query<LobbyQuery>,
) -> Response {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<HashMap<String, (Instant, u32)>>> =
        std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = query.key.trim().to_string();
    if let Some((at, rtt_ms)) = cache.lock().expect("latency cache lock").get(&key).copied() {
        if at.elapsed() < LATENCY_TTL {
            return Json(json!({ "rtt_ms": rtt_ms })).into_response();
        }
    }
    let client = match network_lobby::client().await {
        Ok(client) => client,
        Err(error) => {
            warn!("lobby: could not start the client: {error:#}");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({ "error": "lobby_unavailable" })),
            )
                .into_response();
        }
    };
    let mut best: Option<u32> = None;
    let mut failure = String::new();
    for _ in 0..2 {
        let started = Instant::now();
        match client.request(&key, LobbyRequest::Describe).await {
            Ok(_) => {
                let elapsed = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
                best = Some(best.map_or(elapsed, |known| known.min(elapsed)));
            }
            Err(error) => {
                failure = error.to_string();
                break;
            }
        }
    }
    let Some(rtt_ms) = best else {
        return (StatusCode::BAD_GATEWAY, Json(json!({ "error": failure }))).into_response();
    };
    let mut cache = cache.lock().expect("latency cache lock");
    if cache.len() >= LATENCY_CACHE_MAX {
        cache.retain(|_, (at, _)| at.elapsed() < LATENCY_TTL);
    }
    cache.insert(key, (Instant::now(), rtt_ms));
    Json(json!({ "rtt_ms": rtt_ms })).into_response()
}

/// `GET /api/setup/lobby/info?key=pk:...` - the same, from the setup wizard.
pub async fn setup_lobby_info(Query(query): Query<LobbyQuery>) -> Response {
    info_exchange(&query.key).await
}

/// The three facts of a cluster view that a network publishes, computed the
/// way the Public networks screen computes them for the local network
/// (`apps/frontend/src/lib/networkStats.ts`), so both rows agree.
pub(crate) fn network_info_from_cluster(cluster: &serde_json::Value) -> network_lobby::NetworkInfo {
    // Visitors are not part of the network: its published machines and VRAM
    // are its members' (admins and workers).
    let peers: Vec<serde_json::Value> = cluster["peers"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|peer| !is_visitor_peer(peer))
        .collect();
    let mut models = std::collections::BTreeSet::new();
    let mut add = |value: &serde_json::Value| {
        if let Some(model) = value.as_str().filter(|model| !model.is_empty()) {
            models.insert(model.to_string());
        }
    };
    for entry in cluster["model_inventory"].as_array().into_iter().flatten() {
        add(&entry["model_id"]);
    }
    for peer in &peers {
        add(&peer["model"]);
    }
    add(&cluster["active_model"]);
    let mut vram_total_mb = None;
    for peer in &peers {
        for gpu in peer["node"]["system"]["gpus"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(total) = gpu["vram_total_mb"].as_f64().filter(|mb| *mb > 0.0) {
                *vram_total_mb.get_or_insert(0_u64) += total as u64;
            }
        }
    }
    network_lobby::NetworkInfo {
        models: models.into_iter().collect(),
        node_count: peers.len() as u32,
        vram_total_mb,
    }
}

/// A peer of the cluster view the network admitted as a visitor.
fn is_visitor_peer(peer: &serde_json::Value) -> bool {
    peer["node"]["profile"].as_str() == Some("visitor")
}

/// Fills `PublicStats` on demand. The transport task cannot compute the stats
/// (they need the cluster view, which reads every peer over HTTP), so it wakes
/// this task when a request finds them stale; at most one cluster read per
/// [`network_lobby::INFO_REFRESH`], and none while nobody asks.
pub(crate) fn spawn_public_stats_publisher(state: GatewayState) {
    tokio::spawn(async move {
        loop {
            state.network_chat.public_stats().wanted().await;
            if !state.network_chat.public_stats_enabled().await {
                state.network_chat.public_stats().clear();
                continue;
            }
            let response = cluster(HeaderMap::new(), State(state.clone())).await;
            let view = match axum::body::to_bytes(response.into_body(), usize::MAX).await {
                Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes).ok(),
                Err(_) => None,
            };
            if let Some(view) = view.filter(|view| view["peers"].is_array()) {
                state
                    .network_chat
                    .public_stats()
                    .publish(network_info_from_cluster(&view));
            }
            tokio::time::sleep(network_lobby::INFO_REFRESH).await;
        }
    });
}

#[derive(Debug, Default, Deserialize)]
pub struct SetupPublicNetworksQuery {
    /// Directory ingresses typed in the wizard, comma separated. They add to
    /// the ones already configured for this installation.
    #[serde(default)]
    pub replicas: String,
}

/// `GET /api/setup/public-networks` - the public networks a machine in setup
/// mode can learn about. It has no cluster and no pkarr discovery, so it asks
/// the addresses it was given, each in both ways: as a directory replica
/// (signed records, merged with the local cache) and as a node (the networks
/// that node lists, accepted only when they certify themselves). With no
/// address there is nobody to ask and the list is empty.
pub async fn setup_public_networks(
    State(state): State<SetupState>,
    Query(query): Query<SetupPublicNetworksQuery>,
) -> Response {
    let mut replicas = state
        .database
        .public_directory_settings()
        .ok()
        .flatten()
        .unwrap_or_default()
        .replicas;
    // The same field takes relay keys (`pk:...`) and addresses. Keys are the
    // normal case: a relay is found by its key, like every other node.
    let mut relay_keys = network_lobby::default_directory_relays();
    // `relay_peers` holds relay URLs for the endpoint; only an entry that is
    // a node key names a directory to ask.
    relay_keys.extend(
        state
            .config
            .read()
            .await
            .relay_peers
            .iter()
            .filter(|entry| entry.starts_with("pk:"))
            .cloned(),
    );
    for entry in query
        .replicas
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if entry.starts_with("pk:") {
            relay_keys.push(entry.to_string());
        } else {
            replicas.push(entry.to_string());
        }
    }
    relay_keys.sort();
    relay_keys.dedup();
    let replicas =
        match crate::public_directory::PublicDirectorySettings::from_urls(replicas.iter())
            .and_then(|settings| settings.effective_with_env())
        {
            Ok(settings) => settings.replicas,
            Err(error) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": error.to_string() })),
                )
                    .into_response()
            }
        };
    // A node with cluster TLS presents a certificate derived from its own
    // key, which no public authority signs. Accepting it here is safe for this
    // read only: every entry is checked against its own trust document.
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap_or_default();
    let mut networks =
        crate::gateway::directory_public_networks(&state.database, &client, replicas.clone()).await;
    for network in crate::gateway::listed_public_networks(&client, replicas).await {
        crate::gateway::add_or_upgrade(&mut networks, network);
    }
    let from_relays = futures::future::join_all(
        relay_keys
            .iter()
            .map(|key| crate::gateway::relay_directory(key)),
    )
    .await;
    for network in from_relays.into_iter().flatten() {
        crate::gateway::add_or_upgrade(&mut networks, network);
    }
    crate::gateway::resolve_places(&mut networks);
    crate::webui::remember_public_networks(&state.database, &networks);
    Json(networks).into_response()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_typed_lan_address_is_a_lan_address_with_a_port() {
        use super::parse_lan_address;
        assert_eq!(
            parse_lan_address("192.168.0.7").unwrap().to_string(),
            format!("192.168.0.7:{}", super::DEFAULT_ENDPOINT_PORT)
        );
        assert_eq!(parse_lan_address(" 10.1.2.3:5000 ").unwrap().port(), 5000);
        assert!(parse_lan_address("[fe80::1]:52777").is_some());
        assert!(parse_lan_address("fd00::2").is_some());
        assert!(parse_lan_address("8.8.8.8").is_none(), "a public address is not this LAN");
        assert!(parse_lan_address("nas.local").is_none(), "a name is not resolved here");
    }

    use super::*;

    #[test]
    fn an_approval_this_node_did_not_ask_for_is_standing_not_news() {
        let request = |status, asked| CandidateRequest {
            key: "pk:x".into(),
            name: "Rede".into(),
            role: crate::config::EnrollmentRole::Worker,
            status,
            grant: None,
            asked,
            retry_at: None,
            admin_delegated: false,
        };
        use network_lobby::AdmissionStatus::{Approved, Pending, Rejected};
        // Admitted before, left, came back: the approval is still there.
        assert_eq!(request(Approved, false).public_json()["standing"], true);
        // Asked and then approved: that is an answer, and it is announced.
        assert_eq!(request(Approved, true).public_json()["standing"], false);
        assert_eq!(request(Pending, true).public_json()["standing"], false);
        assert_eq!(request(Rejected, false).public_json()["standing"], false);
    }

    #[test]
    fn published_stats_match_what_the_local_row_shows() {
        let cluster = json!({
            "active_model": "qwen3",
            "model_inventory": [{ "model_id": "qwen3" }, { "model_id": "gemma" }],
            "peers": [
                { "model": "qwen3", "node": { "system": { "gpus": [
                    { "vram_total_mb": 16000.0 }, { "vram_total_mb": 8000.5 }
                ] } } },
                // Unified memory reports no dedicated VRAM, and is not a zero.
                { "model": "", "node": { "system": { "gpus": [{ "vram_total_mb": null }] } } },
                // A peer that could not be read still counts as a node.
                { "model": "llama", "node": null },
                // A visitor is not part of the network: neither its machine
                // nor its VRAM is published as the network's.
                { "model": "", "node": { "profile": "visitor", "system": { "gpus": [{ "vram_total_mb": 24000.0 }] } } },
            ],
        });
        let info = network_info_from_cluster(&cluster);
        assert_eq!(info.models, vec!["gemma", "llama", "qwen3"]);
        assert_eq!(info.node_count, 3);
        assert_eq!(info.vram_total_mb, Some(24_000));

        let empty = network_info_from_cluster(&json!({ "peers": [] }));
        assert_eq!(empty.node_count, 0);
        assert_eq!(empty.vram_total_mb, None);
        assert!(empty.models.is_empty());
    }
}

/// Leaving and asking to join again: the principal must not keep calling the
/// machine a member once it said it left.
#[cfg(test)]
mod leave_tests {
    use crate::gateway::testkit;

    #[tokio::test]
    async fn a_member_that_left_is_an_outsider_at_once_until_approved_again() {
        let state = testkit::state_with("principal", vec![testkit::peer("visitor-1", "visitor", 9)]).await;
        let chat = &state.network_chat;
        chat.request_admission("visitor-1", Default::default(), crate::config::EnrollmentRole::Visitor)
            .unwrap();
        assert!(chat.decide_admission("visitor-1", Some(crate::network_lobby::AdmissionStatus::Approved)));
        assert!(!chat.left_and_not_readmitted("visitor-1"));

        // The lobby's Leave: forgotten, and out of the peers table.
        chat.member_departed("visitor-1");
        state.network.drop_departed("visitor-1").await;
        assert!(chat.left_and_not_readmitted("visitor-1"));
        assert!(state.network.alive_peers().await.iter().all(|p| p.node_id != "visitor-1"));

        // Asking again and being approved makes it a member again.
        chat.request_admission("visitor-1", Default::default(), crate::config::EnrollmentRole::Visitor)
            .unwrap();
        assert!(chat.decide_admission("visitor-1", Some(crate::network_lobby::AdmissionStatus::Approved)));
        assert!(!chat.left_and_not_readmitted("visitor-1"));
    }
}
