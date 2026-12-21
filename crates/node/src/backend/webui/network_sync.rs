//! Keeping the admins' shared database of each network in step (network key
//! identity spec, 4.6; plan 3.5).
//!
//! Every admin of a network holds the network's `NetworkDb`
//! (`ensure_shared`): the own network's at the project root, a remote one's
//! in its membership folder. A row written here is pushed within a second to
//! every admin in sight (`POST /api/internal/network/rows`), and every 30 s
//! one admin is asked for its digest (`POST /api/internal/network/digest`);
//! only when the digests differ do the two trade rows. Rows another admin
//! wrote are merged by `merge_rows`, which reloads the admission list and
//! runs what a decision changes here: a member that is no longer approved
//! loses its connections, and on the principal the connection key rotates.
use super::*;
use crate::auth::InternalNodeAuth;
use crate::network_lobby::AdmissionStatus;
use axum::extract::State;
use serde_json::Value;
use tracing::{debug, info, warn};
use crate::network_db::{NetworkDb, RowVersion, SharedRow, SharedStore};

pub(crate) const ROWS_PATH: &str = "/api/internal/network/rows";
pub(crate) const DIGEST_PATH: &str = "/api/internal/network/digest";
const PUSH_TICK: Duration = Duration::from_secs(1);
const DIGEST_TICK: Duration = Duration::from_secs(30);
const SYNC_TIMEOUT: Duration = Duration::from_secs(10);

/// Where this network's shared database lives on this machine.
fn db_path(state: &GatewayState, net: &crate::memberships::NetworkId) -> std::path::PathBuf {
    let own = crate::memberships::NetworkId::of_key(&crate::network_authority::NetworkKey(state.authority_principal.pubkey.clone()));
    if &own == net {
        crate::config::network_db_path(net)
    } else {
        crate::memberships::membership_dir(net).join("network.db")
    }
}

/// Opens the shared database when this node is an admin of the network and
/// has none yet; lets it go, and removes the file, when it no longer is.
/// Then sets how the network context judges a caller: the list on an
/// admin, an admin's answer elsewhere (`install_member_oracles`).
pub(crate) fn ensure_shared(state: &GatewayState) {
    hold_shared(state);
    super::install_member_oracles(state);
}

fn hold_shared(state: &GatewayState) {
    let Some(net) = state.admin_trust.network_id() else { return };
    let admin = super::is_admin(state);
    let held = state.network_chat.shared();
    match (admin, held) {
        (true, Some(store)) if store.db().net() == &net => {}
        (true, _) => {
            let path = db_path(state, &net);
            match NetworkDb::open(&path, net.clone()) {
                Ok(db) => {
                    state.network_chat.attach_shared(Arc::new(SharedStore::new(
                        db,
                        (*state.admin_trust).clone(),
                        state.authority_signing_key.clone(),
                        state.authority_principal.clone(),
                    )));
                    info!(network = %net.short(), "holding the admins' shared database");
                }
                Err(error) => warn!("could not open {}: {error:#}", path.display()),
            }
        }
        (false, Some(_)) => {
            state.network_chat.detach_shared();
            let path = db_path(state, &net);
            for suffix in ["", "-wal", "-shm"] {
                let mut file = path.clone().into_os_string();
                file.push(suffix);
                let _ = std::fs::remove_file(std::path::PathBuf::from(file));
            }
            info!(network = %net.short(), "no longer an admin: the shared database is gone");
        }
        (false, None) => {}
    }
}

/// The node's own state, for what a membership's state cannot do alone
/// (`apply_remote_settings` writes the membership into `pom.json`).
static MAIN: std::sync::OnceLock<GatewayState> = std::sync::OnceLock::new();

/// On the principal: writes the network settings, with the connection key
/// and a pending rotation, as the shared database's `settings` row, so a
/// secondary admin - which holds no membership feed - follows them.
pub(crate) async fn share_settings(state: &GatewayState) {
    if !super::is_principal(state) {
        return;
    }
    let Some(store) = state.network_chat.shared() else { return };
    let envelope = super::membership_feed::settings_envelope(state).await;
    let Ok(value) = serde_json::to_value(&envelope) else { return };
    let held = store
        .db()
        .get(crate::network_db::SETTINGS, "")
        .ok()
        .flatten()
        .and_then(|row| row.parse::<Value>().ok());
    if held.as_ref() != Some(&value) {
        if let Err(error) = store.write(crate::network_db::SETTINGS, "", &value) {
            warn!("could not share the network settings: {error:#}");
        }
    }
}

/// On a secondary admin of a remote network: applies the principal's
/// settings row as the feed's `settings` frame would.
async fn take_settings(state: &GatewayState, row: &SharedRow) {
    if super::is_principal(state) {
        return;
    }
    let Ok(envelope) = row.parse::<super::network::NetworkSettingsEnvelope>() else { return };
    let Some(net) = state.admin_trust.network_id() else { return };
    let remote = crate::registry::get().is_some_and(|registry| registry.remote_ids().contains(&net));
    match (remote, MAIN.get()) {
        (true, Some(main)) => super::network::apply_remote_settings(main, &net, &state.network, envelope).await,
        (true, None) => {}
        (false, _) => super::network::apply_settings_from_feed(state, envelope).await,
    }
}

/// Acts on the members no longer approved on the admission list (a
/// decision here or rows from another admin): their connections close, the
/// machines that asked about them are told on their feeds
/// (`member_dropped`), a ban or an expiry goes into the network's timeline,
/// and the principal rotates the connection key.
pub(crate) async fn settle_changes(state: &GatewayState) {
    let network_id = crate::network_journal::network_of(state);
    for node_id in state.network_chat.take_unapproved() {
        state.network.drop_revoked(&node_id).await;
        let stopped = crate::gateway::stop_generations_through(&node_id);
        if stopped > 0 {
            info!("stopped {stopped} generation(s) running through {}", crate::network::short(&node_id));
        }
        super::membership_feed::note_dropped(&network_id, &node_id, super::take_askers(&network_id, &node_id));
        let status = state.network_chat.admission_of(&node_id).map(|record| record.status);
        let why = match status {
            Some(AdmissionStatus::Banned) => Some("banned"),
            Some(AdmissionStatus::Expired) => Some("its visitor approval expired"),
            _ => None,
        };
        if let Some(why) = why {
            warn!("member {} removed: {why}", crate::network::short(&node_id));
            crate::network_journal::note(
                state,
                crate::network_journal::Level::Info,
                "revocation",
                &format!("{} removed ({why})", crate::network::short(&node_id)),
                json!({ "node_id": node_id, "status": status }),
            );
        }
        if super::is_principal(state) {
            state.network_chat.request_rotation(&node_id);
        }
    }
    super::feed_changed();
}

/// Merges rows another admin sent and acts on what they changed. Answers
/// how many were taken.
pub(crate) async fn merge_rows(state: &GatewayState, rows: Vec<SharedRow>) -> usize {
    let Some(store) = state.network_chat.shared() else { return 0 };
    let roster_before = state.admin_trust.version();
    let taken = match store.merge(rows) {
        Ok(taken) => taken,
        Err(error) => {
            debug!("network rows refused: {error:#}");
            return 0;
        }
    };
    if taken.is_empty() {
        return 0;
    }
    if taken.iter().any(|row| row.table == crate::network_db::ADMISSIONS) {
        state.network_chat.reload_admissions();
        settle_changes(state).await;
    }
    if let Some(row) = taken.iter().find(|row| row.table == crate::network_db::SETTINGS) {
        take_settings(state, row).await;
    }
    if state.admin_trust.version() != roster_before {
        crate::admin::publish_chain_version(state);
        super::feed_changed();
        ensure_shared(state);
    }
    taken.len()
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct RowsExchange {
    #[serde(default)]
    pub rows: Vec<SharedRow>,
    /// Rows the caller wants back.
    #[serde(default)]
    pub want: Vec<RowVersion>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct DigestExchange {
    pub digest: String,
    /// The answering admin's row versions, when the digests differ.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<Vec<RowVersion>>,
}

fn not_an_admin() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "error": "admin_required", "reason": "admin_required" })),
    )
        .into_response()
}

/// `POST /api/internal/network/rows` - another admin's rows: merged, and
/// the rows it asked for answered.
pub(crate) async fn internal_rows(
    auth: InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(exchange): Json<RowsExchange>,
) -> Response {
    if !super::admin_caller(&state, &auth) {
        return not_an_admin();
    }
    ensure_shared(&state);
    let Some(store) = state.network_chat.shared() else {
        return not_an_admin();
    };
    let taken = merge_rows(&state, exchange.rows).await;
    let rows = store.db().rows_for(&exchange.want).unwrap_or_default();
    Json(json!({ "taken": taken, "rows": rows })).into_response()
}

/// `POST /api/internal/network/digest` - whether another admin holds the
/// same rows; when not, the versions this admin holds.
pub(crate) async fn internal_digest(
    auth: InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(exchange): Json<DigestExchange>,
) -> Response {
    if !super::admin_caller(&state, &auth) {
        return not_an_admin();
    }
    ensure_shared(&state);
    let Some(store) = state.network_chat.shared() else {
        return not_an_admin();
    };
    let digest = store.db().digest().unwrap_or_default();
    let versions = (digest != exchange.digest).then(|| store.db().versions().unwrap_or_default());
    Json(DigestExchange { digest, versions }).into_response()
}

/// The other admins of this network in sight.
async fn admins_in_sight(state: &GatewayState) -> Vec<crate::network::PeerInfo> {
    let document = state.admin_trust.document();
    state
        .network
        .alive_peers()
        .await
        .into_iter()
        .filter(|peer| peer.pubkey != state.authority_principal.pubkey)
        .filter(|peer| crate::network_authority::is_admin_key(&document, &peer.node_id, &peer.pubkey))
        .collect()
}

async fn post(
    state: &GatewayState,
    peer: &crate::network::PeerInfo,
    path: &str,
    body: &impl Serialize,
) -> anyhow::Result<Value> {
    let response = crate::admin::post_internal_json(state, peer, path, body, SYNC_TIMEOUT).await?;
    if !response.status().is_success() {
        anyhow::bail!("{} answered {}", peer.node_id, response.status());
    }
    Ok(response.json().await?)
}

/// Sends the rows written here to every admin in sight.
async fn push_outbox(state: &GatewayState, store: &SharedStore) {
    let rows = store.take_outbox();
    if rows.is_empty() {
        return;
    }
    let exchange = RowsExchange { rows, want: Vec::new() };
    for peer in admins_in_sight(state).await {
        if let Err(error) = post(state, &peer, ROWS_PATH, &exchange).await {
            debug!("could not push network rows to {}: {error:#}", peer.node_id);
        }
    }
}

/// One digest exchange with `peer`: equal digests end it; otherwise the
/// rows newer here are sent and the rows newer there are asked for.
pub(crate) async fn sync_with(state: &GatewayState, peer: &crate::network::PeerInfo) -> anyhow::Result<()> {
    let Some(store) = state.network_chat.shared() else { return Ok(()) };
    let asked = DigestExchange { digest: store.db().digest()?, versions: None };
    let answer: DigestExchange = serde_json::from_value(post(state, peer, DIGEST_PATH, &asked).await?)?;
    let Some(theirs) = answer.versions else { return Ok(()) };
    let exchange = RowsExchange {
        rows: store.db().newer_than(&theirs)?,
        want: store.db().wanted_from(&theirs)?,
    };
    if exchange.rows.is_empty() && exchange.want.is_empty() {
        return Ok(());
    }
    let answer: Value = post(state, peer, ROWS_PATH, &exchange).await?;
    let rows: Vec<SharedRow> = serde_json::from_value(answer.get("rows").cloned().unwrap_or(Value::Null))
        .unwrap_or_default();
    merge_rows(state, rows).await;
    Ok(())
}

/// The own network's state and every membership's.
fn network_states(state: &GatewayState) -> Vec<GatewayState> {
    let mut states = vec![state.clone()];
    if let Some(registry) = crate::registry::get() {
        states.extend(registry.remote_ids().iter().filter_map(|id| state.for_membership(id)));
    }
    states
}

/// The sync task: pushes what was written every second and trades digests
/// with one admin of each network every 30 s.
pub(crate) fn spawn_network_sync(state: GatewayState) {
    let _ = MAIN.set(state.clone());
    tokio::spawn(async move {
        let mut push = tokio::time::interval(PUSH_TICK);
        let mut digest = tokio::time::interval(DIGEST_TICK);
        let mut turn = 0usize;
        loop {
            tokio::select! {
                _ = push.tick() => {
                    for state in network_states(&state) {
                        if let Some(store) = state.network_chat.shared() {
                            push_outbox(&state, &store).await;
                        }
                    }
                }
                _ = digest.tick() => {
                    turn = turn.wrapping_add(1);
                    for state in network_states(&state) {
                        ensure_shared(&state);
                        let Some(store) = state.network_chat.shared() else { continue };
                        if let Err(error) = store.publish_principal_state() {
                            warn!("could not write the roster and card into the shared database: {error:#}");
                        }
                        share_settings(&state).await;
                        let admins = admins_in_sight(&state).await;
                        if admins.is_empty() {
                            continue;
                        }
                        let peer = &admins[turn % admins.len()];
                        if let Err(error) = sync_with(&state, peer).await {
                            debug!("network sync with {} failed: {error:#}", peer.node_id);
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::testkit;

    fn principal_of(key: &ed25519_dalek::SigningKey, node_id: &str) -> crate::network_authority::AuthorityPrincipal {
        crate::network_authority::AuthorityPrincipal::from_signing_key(
            node_id,
            crate::identity::trust_peer_id(key.verifying_key().as_bytes()),
            key,
        )
    }

    /// A member asks an admin about another; when that one is banned, the
    /// asker is told on its feed (`member_dropped`), and the admin answers
    /// no from then on (network key identity spec, 4.5).
    #[tokio::test]
    async fn an_admin_answers_who_is_a_member_and_tells_the_askers_of_a_ban() {
        let asker_key = ed25519_dalek::SigningKey::from_bytes(&[41; 32]);
        let subject_key = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
        let asker = principal_of(&asker_key, "asker");
        let subject_pubkey = hex::encode(subject_key.verifying_key().as_bytes());
        let subject = metering_core::node_id_of_pubkey_hex(&subject_pubkey).unwrap();
        let asker = crate::network_authority::AuthorityPrincipal {
            node_id: metering_core::node_id_of_pubkey_hex(&asker.pubkey).unwrap(),
            ..asker
        };
        let admin = testkit::state_with("admin", vec![]).await;
        testkit::admit(&admin, &asker.node_id, crate::config::EnrollmentRole::Worker);
        testkit::admit(&admin, &subject, crate::config::EnrollmentRole::Worker);
        let ask = |state: GatewayState| {
            let query = super::super::MemberStatusQuery { node_id: subject.clone(), pubkey: subject_pubkey.clone() };
            let auth = InternalNodeAuth { principal: Some(asker.clone()) };
            async move { super::super::internal_member_status(auth, State(state), Json(query)).await }
        };
        let answer = testkit::body_of(ask(admin.clone()).await).await;
        assert_eq!(answer["member"], true);
        assert_eq!(answer["role"], "worker");

        assert!(admin.network_chat.decide_admission(&subject, Some(AdmissionStatus::Banned)));
        settle_changes(&admin).await;
        let network_id = crate::network_journal::network_of(&admin);
        assert_eq!(super::super::membership_feed::take_dropped(&network_id, &asker.node_id), vec![subject.clone()]);
        let answer = testkit::body_of(ask(admin.clone()).await).await;
        assert_eq!(answer["member"], false);

        // A caller that is not a member gets no answer.
        let stranger = principal_of(&ed25519_dalek::SigningKey::from_bytes(&[43; 32]), "stranger");
        let refused = super::super::internal_member_status(
            InternalNodeAuth { principal: Some(stranger) },
            State(admin.clone()),
            Json(super::super::MemberStatusQuery { node_id: subject.clone(), pubkey: subject_pubkey.clone() }),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    }

    /// The bench's principal and a secondary admin of its network, each with
    /// its own key and its own shared database.
    async fn principal_and_secondary() -> (GatewayState, GatewayState) {
        let principal = testkit::state_with("principal", vec![]).await;
        let mut secondary = testkit::state_with("secondary", vec![]).await;
        let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        secondary.authority_principal = principal_of(&key, "secondary");
        secondary.authority_signing_key = Arc::new(key);
        principal
            .admin_trust
            .add_admin(&principal.authority_signing_key, secondary.authority_principal.clone())
            .unwrap();
        secondary.admin_trust = Arc::new(
            crate::network_authority::NetworkAuthority::in_memory(principal.admin_trust.document()).unwrap(),
        );
        testkit::reattach_shared(&secondary);
        (principal, secondary)
    }

    fn signed_by(state: &GatewayState) -> InternalNodeAuth {
        InternalNodeAuth { principal: Some(state.authority_principal.clone()) }
    }

    async fn deliver(from: &GatewayState, to: &GatewayState) -> StatusCode {
        let rows = from.network_chat.shared().unwrap().take_outbox();
        internal_rows(signed_by(from), State(to.clone()), Json(RowsExchange { rows, want: vec![] }))
            .await
            .status()
    }

    /// The principal's settings reach a secondary admin as the shared
    /// database's `settings` row, with no membership feed.
    #[tokio::test]
    async fn the_principals_settings_reach_a_secondary() {
        let (principal, secondary) = principal_and_secondary().await;
        let settings = crate::config::NetworkSettings { workers_consume: true, ..Default::default() };
        principal.database.save_network_settings(&settings).unwrap();
        principal.auth.write().await.network = settings;
        share_settings(&principal).await;
        let rows = principal.network_chat.shared().unwrap().take_outbox();
        assert!(rows.iter().any(|row| row.table == crate::network_db::SETTINGS));
        assert!(!secondary.auth.read().await.network.workers_consume);
        let status = internal_rows(
            signed_by(&principal),
            State(secondary.clone()),
            Json(RowsExchange { rows, want: vec![] }),
        )
        .await
        .status();
        assert_eq!(status, StatusCode::OK);
        assert!(secondary.auth.read().await.network.workers_consume);
        // Unchanged, nothing is written again.
        share_settings(&principal).await;
        assert!(principal.network_chat.shared().unwrap().take_outbox().is_empty());
    }

    /// A ban a demoted admin wrote still holds on an admin that learns it
    /// after the demotion: the principal signs that admin's rows as its own
    /// before it signs the roster without it (plan 3.4).
    #[tokio::test]
    async fn a_ban_a_demoted_admin_wrote_survives_the_demotion() {
        let (principal, secondary) = principal_and_secondary().await;
        let chat = &secondary.network_chat;
        chat.request_admission("worker-1", Default::default(), crate::config::EnrollmentRole::Worker)
            .unwrap();
        assert!(chat.decide_admission("worker-1", Some(AdmissionStatus::Banned)));
        assert_eq!(deliver(&secondary, &principal).await, StatusCode::OK);

        let store = principal.network_chat.shared().unwrap();
        let _ = store.take_outbox();
        assert_eq!(store.adopt_rows_of(&secondary.authority_principal.pubkey).unwrap(), 1);
        principal
            .admin_trust
            .remove_admin(&principal.authority_signing_key, &secondary.authority_principal)
            .unwrap();
        store.publish_principal_state().unwrap();

        // A fresh admin of the network takes every row the principal holds.
        let late = crate::network_db::NetworkDb::in_memory(principal.admin_trust.network_id().unwrap()).unwrap();
        let taken = late.merge(store.db().rows().unwrap(), &principal.admin_trust.document()).unwrap();
        assert!(taken.iter().any(|row| row.table == crate::network_db::ADMISSIONS && row.key == "worker-1"));
        assert_eq!(
            late.admissions().unwrap().iter().find(|r| r.node_id == "worker-1").map(|r| r.status),
            Some(AdmissionStatus::Banned)
        );
    }

    #[tokio::test]
    async fn a_secondarys_decisions_reach_the_principal_and_a_ban_rotates_the_key() {
        let (principal, secondary) = principal_and_secondary().await;
        let chat = &secondary.network_chat;
        chat.request_admission("worker-1", Default::default(), crate::config::EnrollmentRole::Worker)
            .unwrap();
        assert!(chat.decide_admission("worker-1", Some(AdmissionStatus::Approved)));
        assert_eq!(deliver(&secondary, &principal).await, StatusCode::OK);
        assert_eq!(
            principal.network_chat.admission_of("worker-1").map(|record| record.status),
            Some(AdmissionStatus::Approved)
        );

        // Removing the member on the secondary bans it on the principal's
        // list too, and the principal rotates the connection key.
        let _ = apply_decision(
            &secondary,
            AdmissionDecision { node_id: "worker-1".into(), decision: "forget".into(), grant_micro: None },
        )
        .await;
        assert_eq!(deliver(&secondary, &principal).await, StatusCode::OK);
        assert_eq!(
            principal.network_chat.admission_of("worker-1").map(|record| record.status),
            Some(AdmissionStatus::Banned)
        );
        let rotated = tokio::time::timeout(
            Duration::from_secs(1),
            principal.network_chat.rotations_wanted(),
        )
        .await
        .expect("a rotation is asked");
        assert_eq!(rotated, vec!["worker-1".to_string()]);
    }

    #[tokio::test]
    async fn two_admins_trade_only_what_differs_after_a_digest() {
        let (principal, secondary) = principal_and_secondary().await;
        principal
            .network_chat
            .request_admission("visitor-1", Default::default(), crate::config::EnrollmentRole::Visitor)
            .unwrap();
        secondary
            .network_chat
            .request_admission("visitor-2", Default::default(), crate::config::EnrollmentRole::Visitor)
            .unwrap();
        // The secondary asks the principal, as `sync_with` does over HTTP.
        let ours = secondary.network_chat.shared().unwrap();
        let asked = DigestExchange { digest: ours.db().digest().unwrap(), versions: None };
        let answer = internal_digest(signed_by(&secondary), State(principal.clone()), Json(asked)).await;
        let answer: DigestExchange = serde_json::from_slice(
            &axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap(),
        )
        .unwrap();
        let theirs = answer.versions.expect("the digests differ");
        let exchange = RowsExchange {
            rows: ours.db().newer_than(&theirs).unwrap(),
            want: ours.db().wanted_from(&theirs).unwrap(),
        };
        let answer = internal_rows(signed_by(&secondary), State(principal.clone()), Json(exchange)).await;
        let answer: Value =
            serde_json::from_slice(&axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap()).unwrap();
        let rows: Vec<SharedRow> = serde_json::from_value(answer["rows"].clone()).unwrap();
        merge_rows(&secondary, rows).await;

        for state in [&principal, &secondary] {
            assert!(state.network_chat.admission_of("visitor-1").is_some());
            assert!(state.network_chat.admission_of("visitor-2").is_some());
        }
        assert_eq!(
            principal.network_chat.shared().unwrap().db().digest().unwrap(),
            ours.db().digest().unwrap()
        );
    }

    #[tokio::test]
    async fn a_promotion_reaches_a_secondary_through_the_roster_row() {
        let (principal, secondary) = principal_and_secondary().await;
        let third = principal_of(&ed25519_dalek::SigningKey::from_bytes(&[10; 32]), "third");
        principal.admin_trust.add_admin(&principal.authority_signing_key, third.clone()).unwrap();
        principal.network_chat.shared().unwrap().publish_principal_state().unwrap();
        assert_eq!(deliver(&principal, &secondary).await, StatusCode::OK);
        assert!(secondary
            .admin_trust
            .document()
            .admins()
            .iter()
            .any(|admin| admin.pubkey == third.pubkey));
    }

    #[tokio::test]
    async fn a_member_may_not_send_rows() {
        let (principal, _) = principal_and_secondary().await;
        let member = principal_of(&ed25519_dalek::SigningKey::from_bytes(&[11; 32]), "member");
        let refused = internal_rows(
            InternalNodeAuth { principal: Some(member) },
            State(principal.clone()),
            Json(RowsExchange::default()),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let refused = internal_digest(
            InternalNodeAuth { principal: None },
            State(principal),
            Json(DigestExchange::default()),
        )
        .await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    }
}
