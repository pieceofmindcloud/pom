//! The membership feed: one long-lived stream from each member to an admin
//! of its network, over which the admin pushes what the member needs to
//! hold - the admin roster and card, the member's own standing (`you`), the
//! members it asked about that were dropped (`member_dropped`), its relay
//! passes, the network settings (from the principal only), what the member
//! may see of the deployments and the member directory - the moment any of
//! it changes. A removed member gets `removed` with the reason, and the
//! stream ends.
//!
//! `POST /api/internal/membership/feed` is an ordinary signed internal call
//! (`InternalNodeAuth`), so it reaches the admin the way every other one
//! does: a direct HTTPS address, else the streamed p2p tunnel. Its answer
//! never ends on its own account: one JSON object per line
//! (`FeedFrame`), first a snapshot of what the member lacks, then each
//! change, and a `ping` every `FEED_TICK` so a dead stream is noticed.
//! The admin closes it after `FEED_LIFETIME` and the member opens another,
//! which re-signs the call.
//!
//! The roster and card are signed by the network key and checked on their
//! own; the rest is trusted because the stream is mutual TLS to an admin
//! the roster names. The relay pass exchange stays as the safety net: while
//! a network's feed is live it runs once every `SAFETY_NET`
//! (`safety_net_due`).

use super::*;
use crate::auth::InternalNodeAuth;
use axum::extract::State;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use crate::network_lobby::AdmissionStatus;
use tracing::{debug, warn};

pub(crate) const FEED_PATH: &str = "/api/internal/membership/feed";

/// Where a member hands its admin its own signed announce (directory spec
/// 2026-12-13, phase 2): when its feed opens, when the announce changes,
/// and every `ENTRY_RESEND` otherwise.
pub(crate) const ENTRY_PATH: &str = "/api/internal/membership/entry";

/// How often the admin looks for directory changes for one subscriber, and
/// marks that subscriber seen. Local work only: nothing is sent unless a
/// listed member changed.
const DIRECTORY_TICK: Duration = Duration::from_secs(5);

/// How often a member re-sends an unchanged entry.
const ENTRY_RESEND: Duration = Duration::from_secs(10 * 60);
/// How often the admin looks at a subscriber's view with nothing changed:
/// relay passes getting old, a peer that left. Local work;
/// the line it writes when nothing changed is the `ping`.
const FEED_TICK: Duration = Duration::from_secs(30);
/// How long one stream lives before the admin ends it and the member opens
/// another.
const FEED_LIFETIME: Duration = Duration::from_secs(20 * 60);
/// How long the member waits for a line before it takes the stream for dead.
const FEED_SILENCE: Duration = Duration::from_secs(90);
/// The exchanges' pace while the feed of their network is live.
pub(crate) const SAFETY_NET: Duration = Duration::from_secs(10 * 60);
/// How long an admin without the feed route is left alone before the member
/// asks it again (an older build, which may be updated meanwhile).
const REFUSED_WAIT: Duration = Duration::from_secs(10 * 60);
/// How long an admin that refused this member is left alone: a refusal is
/// often brief (a key just renewed, an admission still settling), and a
/// member without a feed misses its own removal and the principal's
/// settings.
const DENIED_WAIT: Duration = Duration::from_secs(60);
/// Relay passes are sent again at half their life.
const PASSES_RESEND_SECS: i64 = crate::relay_pass::PASS_TTL_SECS / 2;

// ── Change signal (admin side) ───────────────────────────────────────────────

/// Per network and asker: the machines it asked about that stopped being
/// members, waiting for its feed (`member_dropped`).
fn dropped() -> &'static Mutex<HashMap<(String, String), Vec<String>>> {
    static DROPPED: OnceLock<Mutex<HashMap<(String, String), Vec<String>>>> = OnceLock::new();
    DROPPED.get_or_init(Default::default)
}

/// Tells `askers` of network `network_id`, on their feeds, that `subject` is
/// no longer a member.
pub(crate) fn note_dropped(network_id: &str, subject: &str, askers: Vec<String>) {
    if askers.is_empty() {
        return;
    }
    let mut dropped = dropped().lock().expect("dropped lock");
    for asker in askers {
        let entry = dropped.entry((network_id.to_string(), asker)).or_default();
        if !entry.iter().any(|known| known == subject) {
            entry.push(subject.to_string());
        }
    }
    drop(dropped);
    feed_changed();
}

pub(crate) fn take_dropped(network_id: &str, asker: &str) -> Vec<String> {
    dropped()
        .lock()
        .expect("dropped lock")
        .remove(&(network_id.to_string(), asker.to_string()))
        .unwrap_or_default()
}

fn changes() -> &'static tokio::sync::watch::Sender<u64> {
    static CHANGES: OnceLock<tokio::sync::watch::Sender<u64>> = OnceLock::new();
    CHANGES.get_or_init(|| tokio::sync::watch::channel(0).0)
}

/// Something a member holds changed on this node: every open feed looks at
/// its subscriber's view now instead of at its next tick.
pub(crate) fn feed_changed() {
    changes().send_modify(|count| *count = count.wrapping_add(1));
}

fn key_rotation() -> &'static Mutex<Option<i64>> {
    static ROTATION: OnceLock<Mutex<Option<i64>>> = OnceLock::new();
    ROTATION.get_or_init(|| Mutex::new(None))
}

/// The principal rotated the connection key, effective at `effective_at`:
/// the feed hands the new key with that instant while it is ahead, as the
/// settings push does.
pub(crate) fn note_key_rotation(effective_at: i64) {
    if let Ok(mut rotation) = key_rotation().lock() {
        *rotation = Some(effective_at);
    }
    feed_changed();
}

fn pending_rotation() -> Option<i64> {
    ahead(key_rotation().lock().ok().and_then(|rotation| *rotation), chrono::Utc::now().timestamp())
}

/// A rotation's instant while it is still ahead of `now`.
fn ahead(rotation: Option<i64>, now: i64) -> Option<i64> {
    rotation.filter(|at| *at > now)
}

// ── Liveness and the safety net (member side) ────────────────────────────────

fn last_frames() -> &'static Mutex<HashMap<String, Instant>> {
    static FRAMES: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    FRAMES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn note_frame(network_id: &str) {
    if let Ok(mut frames) = last_frames().lock() {
        frames.insert(network_id.to_string(), Instant::now());
    }
}

fn note_down(network_id: &str) {
    if let Ok(mut frames) = last_frames().lock() {
        frames.remove(network_id);
    }
}

/// Whether the feed of `network_id` delivered a line within `FEED_SILENCE`.
pub(crate) fn feed_is_live(network_id: &str) -> bool {
    last_frames()
        .lock()
        .ok()
        .and_then(|frames| frames.get(network_id).copied())
        .is_some_and(|at| at.elapsed() < FEED_SILENCE)
}

fn safety_runs() -> &'static Mutex<HashMap<(&'static str, String), Instant>> {
    static RUNS: OnceLock<Mutex<HashMap<(&'static str, String), Instant>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether the exchange `slot` of `network_id` should run now: always while
/// that network's feed is down, and once every `SAFETY_NET` while it is
/// live. A `true` counts as the run.
pub(crate) fn safety_net_due(slot: &'static str, network_id: &str) -> bool {
    let live = feed_is_live(network_id);
    let Ok(mut runs) = safety_runs().lock() else {
        return true;
    };
    let key = (slot, network_id.to_string());
    if live && runs.get(&key).is_some_and(|at| at.elapsed() < SAFETY_NET) {
        return false;
    }
    runs.insert(key, Instant::now());
    true
}

// ── Frames ───────────────────────────────────────────────────────────────────

/// What the member says it already holds when it subscribes.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct FeedRequest {
    /// The roster `seq` it holds: the roster is sent only when it differs.
    #[serde(default)]
    pub have_roster: u64,
    /// The card `seq` it holds: the card is sent only when it differs.
    #[serde(default)]
    pub have_card: u64,
}

/// One line of the feed.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum FeedFrame {
    /// The first line: who answers, and whether it is the principal.
    Hello { admin: String, principal: bool },
    /// The network's admin roster, signed by the network key.
    Admins { roster: crate::network_authority::AdminRoster },
    /// The network's public card, signed by the network key.
    Card { card: crate::network_authority::NetworkCard },
    /// This member's own standing: its role and whether it may consume.
    You { status: crate::network::MemberStatus },
    /// The last frame to a member the admins removed: `banned`, `expired` or
    /// `removed`.
    Removed { reason: String },
    /// A machine this member asked about is no longer a member.
    MemberDropped { node_id: String },
    Relays { relays: Vec<crate::network::AnonymousRelay> },
    /// From the principal only, as the settings push.
    Settings { envelope: super::network::NetworkSettingsEnvelope },
    /// Whether the member sees every deployment (`network_view::sees_all`).
    Access { full: bool },
    /// The members this member may know of (`Network::peer_list_for`, need
    /// to know): the whole list in the first frame, then only the entries
    /// that changed and the ones that left (`gone`).
    Directory {
        #[serde(default)]
        entries: Vec<crate::network::PeerInfo>,
        #[serde(default)]
        gone: Vec<String>,
    },
    /// The models this member may call, as the admin sees them (need to know:
    /// a member never builds this from peers it may not know). Empty for a
    /// member that may not consume. Sent when it changes.
    Models { models: Vec<OfferedModel> },
    /// The pkarr relays this admin runs as a directory host, for a member to
    /// fall back on when the DHT does not answer it (network privacy spec,
    /// 4.2). The member pins each to the admin it subscribed to.
    PkarrRelays { urls: Vec<String> },
    Ping,
}

/// One model of a `models` frame: the id a client asks for and the context
/// window the admin reads from the serving peers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct OfferedModel {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_length: Option<u32>,
}

/// What a feed already sent its subscriber, to send only what changed.
#[derive(Default)]
struct Sent {
    models: Option<Vec<OfferedModel>>,
    roster: u64,
    card: u64,
    you: Option<crate::network::MemberStatus>,
    relays: Option<(Vec<String>, i64)>,
    settings: String,
    access: Option<bool>,
    pkarr_relays: Option<Vec<String>>,
    /// Each listed member's digest (`entry_digest`); `None` before the first
    /// directory frame.
    directory: Option<HashMap<String, u64>>,
}

/// What a directory entry says, without what changes on every announce.
fn entry_digest(peer: &crate::network::PeerInfo) -> u64 {
    use sha2::{Digest, Sha256};
    let mut peer = peer.clone();
    peer.last_seen = chrono::DateTime::<chrono::Utc>::UNIX_EPOCH;
    peer.memory_mb = 0.0;
    let bytes = serde_json::to_vec(&peer).unwrap_or_default();
    let digest = Sha256::digest(&bytes);
    u64::from_be_bytes(digest[..8].try_into().expect("8 bytes"))
}

/// The directory frame `member` is owed, if anything it may see changed.
async fn directory_frame(state: &GatewayState, member: &str, sent: &mut Sent) -> Option<FeedFrame> {
    let listed = state.network.peer_list_for(member).await;
    let now: HashMap<String, u64> = listed
        .iter()
        .map(|peer| (peer.node_id.clone(), entry_digest(peer)))
        .collect();
    let first = sent.directory.is_none();
    let before = sent.directory.take().unwrap_or_default();
    let entries: Vec<_> = listed
        .into_iter()
        .filter(|peer| before.get(&peer.node_id) != now.get(&peer.node_id))
        .collect();
    let mut gone: Vec<String> = before.keys().filter(|id| !now.contains_key(*id)).cloned().collect();
    gone.sort();
    sent.directory = Some(now);
    (first || !entries.is_empty() || !gone.is_empty()).then_some(FeedFrame::Directory { entries, gone })
}

/// The frames that bring `member` up to date with this admin, and whether
/// the stream should end after them (the member is no longer admitted).
async fn frames_for(
    state: &GatewayState,
    member: &crate::network_authority::AuthorityPrincipal,
    sent: &mut Sent,
) -> (Vec<FeedFrame>, bool) {
    let mut frames = Vec::new();
    let document = state.admin_trust.document();
    if document.roster.seq != sent.roster {
        sent.roster = document.roster.seq;
        frames.push(FeedFrame::Admins { roster: document.roster.clone() });
    }
    if let Some(card) = document.card.clone().filter(|card| card.seq != sent.card) {
        sent.card = card.seq;
        frames.push(FeedFrame::Card { card });
    }
    // Promoted: an admin holds the network through the shared database, not
    // a feed. The roster above tells it; the stream ends without a removal.
    if crate::network_authority::is_admin_key(&document, &member.node_id, &member.pubkey) {
        return (frames, true);
    }
    // Banned, expired or forgotten: told why, and nothing else is handed
    // over.
    let status = state
        .network
        .member_status_here(&member.node_id, &member.pubkey)
        .await
        .unwrap_or(crate::network::MemberStatus::NOT_A_MEMBER);
    let Some(role) = status.member.then_some(status.role).flatten() else {
        let reason = match state.network_chat.admission_of(&member.node_id).map(|record| record.status) {
            Some(AdmissionStatus::Banned) => crate::membership::REASON_BANNED,
            Some(AdmissionStatus::Expired) => crate::membership::REASON_EXPIRED,
            _ => "removed",
        };
        frames.push(FeedFrame::Removed { reason: reason.to_string() });
        return (frames, true);
    };
    if sent.you != Some(status) {
        sent.you = Some(status);
        frames.push(FeedFrame::You { status });
    }
    for node_id in take_dropped(&crate::network_journal::network_of(state), &member.node_id) {
        frames.push(FeedFrame::MemberDropped { node_id });
    }
    let relays = super::membership::relay_passes(state, &member.node_id).await;
    let mut urls: Vec<String> = relays.iter().map(|relay| relay.url.clone()).collect();
    urls.sort();
    let now = chrono::Utc::now().timestamp();
    let resend = match &sent.relays {
        None => true,
        Some((sent_urls, at)) => *sent_urls != urls || (!urls.is_empty() && now - at >= PASSES_RESEND_SECS),
    };
    if resend {
        sent.relays = Some((urls, now));
        frames.push(FeedFrame::Relays { relays });
    }
    if super::membership::is_principal(state) {
        let envelope = settings_envelope(state).await;
        let text = serde_json::to_string(&envelope).unwrap_or_default();
        if text != sent.settings {
            sent.settings = text;
            frames.push(FeedFrame::Settings { envelope });
        }
    }
    let full = {
        let settings = &state.auth.read().await.network;
        crate::network_view::sees_all(settings, crate::network_view::Viewer::Member(role))
    };
    if sent.access != Some(full) {
        sent.access = Some(full);
        frames.push(FeedFrame::Access { full });
    }
    let models = if status.consume { offered_models(state).await } else { Vec::new() };
    if sent.models.as_ref() != Some(&models) {
        sent.models = Some(models.clone());
        frames.push(FeedFrame::Models { models });
    }
    let pkarr_relays = crate::directory_hosts::own_pkarr_relays(state).await;
    // Nothing to say until the admin serves a relay; afterwards each change,
    // an emptied list included.
    let changed = match &sent.pkarr_relays {
        None => !pkarr_relays.is_empty(),
        Some(previous) => *previous != pkarr_relays,
    };
    if changed {
        sent.pkarr_relays = Some(pkarr_relays.clone());
        frames.push(FeedFrame::PkarrRelays { urls: pkarr_relays });
    }
    if let Some(frame) = directory_frame(state, &member.node_id, sent).await {
        frames.push(frame);
    }
    (frames, false)
}

/// The models of this network a member may call: every ready deployment
/// this admin sees, with its context window.
async fn offered_models(state: &GatewayState) -> Vec<OfferedModel> {
    let peers = state.all_peers().await;
    crate::openai::model_ids_from_peers(&peers)
        .into_iter()
        .map(|id| OfferedModel {
            context_length: crate::gateway::context_length_from_peers(&peers, &crate::openai::lookup_id(&peers, &id)),
            id,
        })
        .collect()
}

/// The last `models` frame of each network this node is a member of.
fn offered() -> &'static Mutex<HashMap<String, Vec<OfferedModel>>> {
    static OFFERED: OnceLock<Mutex<HashMap<String, Vec<OfferedModel>>>> = OnceLock::new();
    OFFERED.get_or_init(Default::default)
}

/// What the admins last offered this member in `network_id`, and whether its
/// feed is live (the list is current) or down (the last one known).
pub(crate) fn offered_models_of(network_id: &str) -> Option<(Vec<OfferedModel>, bool)> {
    let models = offered().lock().ok()?.get(network_id).cloned()?;
    Some((models, feed_is_live(network_id)))
}

/// Test hook: an offer as a `models` frame leaves it, on a feed live or down.
#[cfg(test)]
pub(crate) fn set_offered_for_test(network_id: &str, models: Vec<OfferedModel>, live: bool) {
    offered().lock().unwrap().insert(network_id.to_string(), models);
    if live {
        note_frame(network_id);
    } else {
        note_down(network_id);
    }
}

/// The settings as the principal pushes them: the saved document with this
/// node's demonstration flag, and the key unless the network admits without
/// one.
pub(crate) async fn settings_envelope(state: &GatewayState) -> super::network::NetworkSettingsEnvelope {
    let (configured, key) = {
        let config = state.auth.read().await;
        (config.network.clone(), config.connection_key.clone())
    };
    let mut network = state
        .database
        .network_settings()
        .ok()
        .flatten()
        .unwrap_or(configured);
    network.demo_mode_active = crate::user_session::demo_mode_active_env();
    super::network::NetworkSettingsEnvelope {
        network,
        connection_key: key,
        key_effective_at: pending_rotation(),
    }
}

fn line(frame: &FeedFrame) -> Option<bytes::Bytes> {
    let mut text = serde_json::to_vec(frame).ok()?;
    text.push(b'\n');
    Some(bytes::Bytes::from(text))
}

/// `POST /api/internal/membership/feed` - on an admin: the stream described
/// in the module's header, for the member that signed the call. An admin
/// caller is refused (`admins_keep_their_own`): admins keep each other in
/// step through the exchanges.
pub(crate) async fn internal_feed(
    auth: InternalNodeAuth,
    State(state): State<GatewayState>,
    body: Option<Json<FeedRequest>>,
) -> Response {
    let Some(caller) = auth.principal().cloned() else {
        return feed_refused("signature_required");
    };
    if !super::membership::is_admin(&state) {
        return feed_refused("not_an_admin");
    }
    if crate::network_authority::control_issuer_is_admin(&state.admin_trust.document(), &caller) {
        return feed_refused("admins_keep_their_own");
    }
    if super::membership::member_role(&state, &caller).await.is_none() {
        return feed_refused("not_admitted");
    }
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let (tx, rx) = tokio::sync::mpsc::channel::<bytes::Bytes>(32);
    tokio::spawn(serve_feed(state, caller, request, tx));
    let body = futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (Ok::<_, std::io::Error>(chunk), rx))
    });
    (
        [(axum::http::header::CONTENT_TYPE, "application/x-ndjson")],
        axum::body::Body::from_stream(body),
    )
        .into_response()
}

/// `POST /api/internal/membership/entry` - on an admin: the calling member's
/// own signed announce, taken as if it arrived over UDP
/// (`Network::accept_entry`), and pushed to the feeds that may see it.
pub(crate) async fn internal_entry(
    auth: InternalNodeAuth,
    State(state): State<GatewayState>,
    Json(announce): Json<crate::network::P2PMessage>,
) -> Response {
    let Some(caller) = auth.principal().cloned() else {
        return feed_refused("signature_required");
    };
    if !super::membership::is_admin(&state) {
        return feed_refused("not_an_admin");
    }
    if super::membership::member_role(&state, &caller).await.is_none()
        && !crate::network_authority::control_issuer_is_admin(&state.admin_trust.document(), &caller)
    {
        return feed_refused("not_admitted");
    }
    let names_caller = matches!(
        &announce,
        crate::network::P2PMessage::Announce { node_id, pubkey, .. }
            if *node_id == caller.node_id && *pubkey == caller.pubkey
    );
    if !names_caller {
        return feed_refused("not_its_own_entry");
    }
    if let Err(reason) = state.network.accept_entry(announce, &state.local_assignment).await {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": reason, "reason": "entry_invalid" })),
        )
            .into_response();
    }
    feed_changed();
    StatusCode::NO_CONTENT.into_response()
}

fn feed_refused(reason: &'static str) -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "error": reason, "reason": reason })),
    )
        .into_response()
}

async fn serve_feed(
    state: GatewayState,
    member: crate::network_authority::AuthorityPrincipal,
    request: FeedRequest,
    tx: tokio::sync::mpsc::Sender<bytes::Bytes>,
) {
    let mut changed = changes().subscribe();
    let mut sent = Sent { roster: request.have_roster, card: request.have_card, ..Default::default() };
    let hello = FeedFrame::Hello {
        admin: state.network.node_id.clone(),
        principal: super::membership::is_principal(&state),
    };
    if let Some(chunk) = line(&hello) {
        if tx.send(chunk).await.is_err() {
            return;
        }
    }
    let ends = tokio::time::Instant::now() + FEED_LIFETIME;
    let mut directory_tick = tokio::time::interval(DIRECTORY_TICK);
    directory_tick.tick().await;
    loop {
        // A demoted admin no longer speaks for the network: the member goes
        // to another admin.
        if !super::membership::is_admin(&state) {
            debug!("membership feed of {} ended: this node is no longer an admin", member.node_id);
            return;
        }
        // An open feed is a live member (directory spec 2026-12-13, 3.6).
        state.network.refresh_seen(std::slice::from_ref(&member.node_id)).await;
        let (frames, done) = frames_for(&state, &member, &mut sent).await;
        let quiet = frames.is_empty();
        for frame in frames.iter().chain(quiet.then_some(&FeedFrame::Ping)) {
            let Some(chunk) = line(frame) else { continue };
            if tx.send(chunk).await.is_err() {
                return;
            }
        }
        if done {
            debug!("membership feed of {} ended: no longer admitted", member.node_id);
            return;
        }
        let quiet_until = tokio::time::Instant::now() + FEED_TICK;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(ends) => return,
                _ = tokio::time::sleep_until(quiet_until) => break,
                _ = directory_tick.tick() => {
                    state.network.refresh_seen(std::slice::from_ref(&member.node_id)).await;
                    if let Some(frame) = directory_frame(&state, &member.node_id, &mut sent).await {
                        let Some(chunk) = line(&frame) else { continue };
                        if tx.send(chunk).await.is_err() {
                            return;
                        }
                    }
                }
                changed_now = changed.changed() => {
                    if changed_now.is_err() {
                        return;
                    }
                    // Changes come in bursts (a ban, its rotation, its
                    // settings push): one look after the burst.
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    changed.borrow_and_update();
                    break;
                }
            }
        }
    }
}

// ── Member side ──────────────────────────────────────────────────────────────

/// The members each network's live feed lists, and the admin that answers
/// it: refreshed as seen on every frame, so a member the admin admitted
/// does not time out between its own announces.
fn held() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static HELD: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    HELD.get_or_init(Default::default)
}

pub(crate) fn held_of(network_id: &str) -> Vec<String> {
    held().lock().expect("held lock").get(network_id).cloned().unwrap_or_default()
}

/// Keeps one feed open per network this node is a member of without being
/// one of its admins: the own network while not an admin, and every remote
/// membership.
pub(crate) fn spawn_membership_feeds(state: GatewayState) {
    tokio::spawn(async move {
        let mut running: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
        let mut ticker = tokio::time::interval(Duration::from_secs(5));
        loop {
            ticker.tick().await;
            let mut wanted: Vec<(String, Option<crate::memberships::NetworkId>)> = Vec::new();
            if !state.network.is_detached() && !super::membership::is_admin(&state) {
                wanted.push((crate::network_journal::network_of(&state), None));
            }
            if let Some(registry) = crate::registry::get() {
                for id in registry.remote_ids() {
                    wanted.push((id.as_str().to_string(), Some(id)));
                }
            }
            running.retain(|key, task| {
                let keep = !task.is_finished() && wanted.iter().any(|(id, _)| id == key);
                if !keep {
                    task.abort();
                    note_down(key);
                }
                keep
            });
            for (key, remote) in wanted {
                if running.contains_key(&key) {
                    continue;
                }
                let task = tokio::spawn(run_feed(state.clone(), key.clone(), remote));
                running.insert(key, task);
            }
        }
    });
}

/// The context a feed belongs to.
struct Target {
    network_id: String,
    remote: Option<crate::memberships::NetworkId>,
    context: Arc<crate::network::Network>,
    trust: Arc<crate::network_authority::NetworkAuthority>,
}

fn target_of(
    state: &GatewayState,
    network_id: &str,
    remote: &Option<crate::memberships::NetworkId>,
) -> Option<Target> {
    match remote {
        None => Some(Target {
            network_id: network_id.to_string(),
            remote: None,
            context: state.network.clone(),
            trust: state.admin_trust.clone(),
        }),
        Some(id) => {
            let context = crate::registry::get()?.get(id)?;
            let (_, trust) = context.admission_parts()?;
            Some(Target {
                network_id: network_id.to_string(),
                remote: Some(id.clone()),
                context,
                trust,
            })
        }
    }
}

/// One network's feed, kept open for as long as the membership lasts.
async fn run_feed(state: GatewayState, network_id: String, remote: Option<crate::memberships::NetworkId>) {
    // Each admin that refused the feed, and until when it is left alone.
    let mut refused: HashMap<String, Instant> = HashMap::new();
    // Until when the principal's refusal stands: a secondary's feed is not
    // left for it in the meantime.
    let mut principal_refused = Instant::now();
    let mut wait = Duration::from_secs(1);
    loop {
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(FEED_TICK);
        let Some(target) = target_of(&state, &network_id, &remote) else {
            note_down(&network_id);
            continue;
        };
        if target.context.is_detached() {
            note_down(&network_id);
            continue;
        }
        if remote.is_none() && super::membership::is_admin(&state) {
            note_down(&network_id);
            return;
        }
        // An admin of a remote network keeps it through the shared database;
        // it asks no other admin for a feed (they would refuse it).
        if remote.is_some()
            && crate::network_authority::is_admin_key(
                &target.trust.document(),
                &state.authority_principal.node_id,
                &state.authority_principal.pubkey,
            )
        {
            note_down(&network_id);
            continue;
        }
        refused.retain(|_, until| *until > Instant::now());
        let document = target.trust.document();
        let mut admins: Vec<_> = target
            .context
            .alive_peers()
            .await
            .into_iter()
            .filter(|peer| {
                peer.node_id != target.context.node_id
                    && peer.gateway_port.is_some()
                    && crate::network_authority::is_admin_key(&document, &peer.node_id, &peer.pubkey)
                    && !refused.contains_key(&peer.node_id)
            })
            .collect();
        // The principal first: it alone hands over the settings.
        admins.sort_by_key(|peer| peer.pubkey != document.key.0);
        let Some(admin) = admins.into_iter().next() else {
            note_down(&network_id);
            continue;
        };
        let holding = target.trust.document();
        let request = FeedRequest {
            have_roster: holding.roster.seq,
            have_card: holding.card.as_ref().map_or(0, |card| card.seq),
        };
        let timeout = FEED_LIFETIME + Duration::from_secs(5 * 60);
        let sent = match &target.remote {
            None => crate::admin::post_internal_json(&state, &admin, FEED_PATH, &request, timeout).await,
            Some(id) => {
                crate::admin::post_internal_json_in(&state, &target.context, id, &admin, FEED_PATH, &request, timeout)
                    .await
            }
        };
        let response = match sent {
            Ok(response) if response.status().is_success() => response,
            Ok(response) => {
                // An earlier build (no such route, or not on its tunnel's
                // list) or a refusal: leave this admin to the exchanges.
                let status = response.status();
                let reason = response.text().await.unwrap_or_default();
                debug!(
                    "{} answered {status} to the membership feed: {}",
                    admin.node_id,
                    reason.chars().take(200).collect::<String>()
                );
                let wait = if matches!(
                    status,
                    reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::METHOD_NOT_ALLOWED
                ) {
                    REFUSED_WAIT
                } else {
                    DENIED_WAIT
                };
                refused.insert(admin.node_id.clone(), Instant::now() + wait);
                if admin.pubkey == document.key.0 && status == reqwest::StatusCode::FORBIDDEN {
                    principal_refused = Instant::now() + wait;
                    // The principal no longer lets this node in: its key may
                    // have been rotated while the feed sat on a secondary
                    // (which hands no settings), or it was removed. Its lobby
                    // says which.
                    if let Some(id) = &target.remote {
                        super::membership::claim_from_principal(&state, id, &target.context, &target.trust).await;
                    }
                }
                note_down(&network_id);
                continue;
            }
            Err(error) => {
                debug!("membership feed to {} failed: {error:#}", admin.node_id);
                note_down(&network_id);
                continue;
            }
        };
        let principal = admin.pubkey == document.key.0;
        held().lock().expect("held lock").insert(network_id.clone(), vec![admin.node_id.clone()]);
        let entries = tokio::spawn(send_entries(state.clone(), network_id.clone(), remote.clone(), admin.clone()));
        let delivered = read_feed(&state, &target, &admin.node_id, response, principal, principal_refused).await;
        entries.abort();
        held().lock().expect("held lock").remove(&network_id);
        if delivered {
            wait = Duration::from_secs(1);
        }
        note_down(&network_id);
    }
}

/// This node's slice in the network the feed is for: the own runtime's, or
/// the membership runtime's.
async fn assignment_of(
    state: &GatewayState,
    remote: &Option<crate::memberships::NetworkId>,
) -> Option<crate::model::LayerAssignment> {
    match remote {
        None => state.local_assignment.read().await.clone(),
        Some(id) => match crate::registry::get().and_then(|registry| registry.runtime(id)) {
            Some(runtime) => runtime.assignment().read().await.clone(),
            None => None,
        },
    }
}

/// Hands `admin` this node's own entry while the feed is open: at once, on
/// every change of the announce, and every `ENTRY_RESEND`.
async fn send_entries(
    state: GatewayState,
    network_id: String,
    remote: Option<crate::memberships::NetworkId>,
    admin: crate::network::PeerInfo,
) {
    let mut last: Option<(u64, Instant)> = None;
    let mut ticker = tokio::time::interval(DIRECTORY_TICK);
    loop {
        ticker.tick().await;
        let Some(target) = target_of(&state, &network_id, &remote) else {
            return;
        };
        let assignment = assignment_of(&state, &remote).await;
        let key = target.context.announce_key(assignment.as_ref());
        let due = match last {
            None => true,
            Some((previous, at)) => previous != key || at.elapsed() >= ENTRY_RESEND,
        };
        if !due {
            continue;
        }
        let announce = target.context.self_announce(assignment.as_ref());
        let sent = match &target.remote {
            None => {
                crate::admin::post_internal_json(&state, &admin, ENTRY_PATH, &announce, Duration::from_secs(10))
                    .await
            }
            Some(id) => {
                crate::admin::post_internal_json_in(
                    &state,
                    &target.context,
                    id,
                    &admin,
                    ENTRY_PATH,
                    &announce,
                    Duration::from_secs(10),
                )
                .await
            }
        };
        match sent {
            Ok(response) if response.status().is_success() => last = Some((key, Instant::now())),
            Ok(response) => {
                // An earlier admin: its announces still reach it.
                debug!("{} answered {} to this node's entry", admin.node_id, response.status());
                return;
            }
            Err(error) => debug!("entry to {} not delivered: {error:#}", admin.node_id),
        }
    }
}

/// Reads one stream to its end. `true` when it delivered anything.
async fn read_feed(
    state: &GatewayState,
    target: &Target,
    admin_node_id: &str,
    response: reqwest::Response,
    from_principal: bool,
    principal_refused: Instant,
) -> bool {
    use futures::StreamExt;
    let mut body = response.bytes_stream();
    let mut buffer: Vec<u8> = Vec::new();
    let mut delivered = false;
    let mut looked = Instant::now();
    loop {
        // A secondary's feed carries no settings, and a secondary demoted
        // while serving it goes quiet: once the principal is in sight again
        // the member moves to it (it lists the principal first).
        if !from_principal && looked.elapsed() >= FEED_TICK && Instant::now() >= principal_refused {
            looked = Instant::now();
            if principal_in_sight(target).await {
                debug!("membership feed: the principal is back, leaving {admin_node_id}'s feed");
                return delivered;
            }
        }
        let chunk = match tokio::time::timeout(FEED_SILENCE, body.next()).await {
            Ok(Some(Ok(chunk))) => chunk,
            Ok(Some(Err(error))) => {
                debug!("membership feed broke off: {error}");
                return delivered;
            }
            Ok(None) => return delivered,
            Err(_) => {
                debug!("membership feed silent for {FEED_SILENCE:?}");
                return delivered;
            }
        };
        buffer.extend_from_slice(&chunk);
        while let Some(end) = buffer.iter().position(|byte| *byte == b'\n') {
            let text: Vec<u8> = buffer.drain(..=end).collect();
            match serde_json::from_slice::<FeedFrame>(&text[..text.len() - 1]) {
                Ok(FeedFrame::PkarrRelays { urls }) => {
                    delivered = true;
                    note_frame(&target.network_id);
                    target.context.note_feed_frame();
                    crate::pkarr_relays::note_admin_relays(&target.network_id, admin_node_id, urls);
                }
                Ok(frame) => {
                    delivered = true;
                    note_frame(&target.network_id);
                    target.context.note_feed_frame();
                    apply_frame(state, target, frame, from_principal).await;
                    target.context.refresh_seen(&held_of(&target.network_id)).await;
                }
                Err(error) => debug!("unreadable membership feed line: {error}"),
            }
        }
    }
}

/// Whether the network's principal is among the live peers of the context.
async fn principal_in_sight(target: &Target) -> bool {
    let principal = target.trust.document().key.0;
    target
        .context
        .alive_peers()
        .await
        .iter()
        .any(|peer| peer.node_id != target.context.node_id && peer.pubkey == principal)
}

/// A roster or card from the feed: the own network's through
/// `admin::adopt_trust_chain` (the profile follows it), a membership's into
/// its authority.
async fn adopt_from_feed(
    state: &GatewayState,
    target: &Target,
    document: crate::network_authority::AuthorityDocument,
) {
    let refused = match &target.remote {
        None => crate::admin::adopt_trust_chain(state, document).await.err().map(|(_, error)| error),
        Some(_) => target.trust.reconcile(document).err().map(|error| format!("{error:#}")),
    };
    if let Some(error) = refused {
        debug!("membership feed: roster or card refused: {error}");
    }
}

fn view_revisions() -> &'static std::sync::atomic::AtomicU64 {
    static REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    &REVISION
}

/// How many frames that change what this member may see or call it has
/// applied: `NodeInfo.view_revision`, which the panel watches to reload its
/// models and deployments as soon as an admin's change lands.
pub(crate) fn view_revision() -> u64 {
    view_revisions().load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether applying `frame` may change what the panel shows of the network.
/// The admin sends these only when they changed; the relay passes, which it
/// resends on a timer, and the directory, which is not a view, do not count.
fn changes_the_view(frame: &FeedFrame) -> bool {
    matches!(
        frame,
        FeedFrame::Admins { .. }
            | FeedFrame::Card { .. }
            | FeedFrame::You { .. }
            | FeedFrame::Removed { .. }
            | FeedFrame::Settings { .. }
            | FeedFrame::Access { .. }
            | FeedFrame::Models { .. }
    )
}

async fn apply_frame(state: &GatewayState, target: &Target, frame: FeedFrame, from_principal: bool) {
    let moves = changes_the_view(&frame);
    apply_frame_inner(state, target, frame, from_principal).await;
    if moves {
        view_revisions().fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

async fn apply_frame_inner(state: &GatewayState, target: &Target, frame: FeedFrame, from_principal: bool) {
    match frame {
        FeedFrame::Hello { .. } | FeedFrame::Ping | FeedFrame::PkarrRelays { .. } => {}
        FeedFrame::Admins { roster } => {
            let mut document = target.trust.document();
            document.roster = roster;
            adopt_from_feed(state, target, document).await;
        }
        FeedFrame::Card { card } => {
            let mut document = target.trust.document();
            document.card = Some(card);
            adopt_from_feed(state, target, document).await;
        }
        FeedFrame::You { status } => target.context.set_own_status(Some(status)),
        FeedFrame::Removed { reason } => {
            target.context.set_own_status(Some(crate::network::MemberStatus::NOT_A_MEMBER));
            warn!("an admin of network {} removed this machine ({reason})", target.network_id);
            crate::network_journal::note_in(
                state,
                &target.network_id,
                crate::network_journal::Level::Error,
                "revocation.self",
                &format!("This machine was removed from the network ({reason})"),
                json!({ "reason": reason }),
            );
            if let Some(id) = &target.remote {
                super::membership::end_removed_membership(state, id, &reason).await;
            }
        }
        FeedFrame::MemberDropped { node_id } => target.context.forget_member(&node_id).await,
        FeedFrame::Relays { relays } => target.context.set_anonymous_relays(relays),
        FeedFrame::Settings { envelope } => {
            // The settings come from the principal alone, as the push does.
            if !from_principal {
                return;
            }
            match &target.remote {
                None => super::network::apply_settings_from_feed(state, envelope).await,
                Some(id) => super::network::apply_remote_settings(state, id, &target.context, envelope).await,
            }
        }
        FeedFrame::Access { full } => crate::network_view::note_access(state, &target.network_id, full),
        FeedFrame::Models { models } => {
            if let Ok(mut offered) = offered().lock() {
                offered.insert(target.network_id.clone(), models);
            }
        }
        FeedFrame::Directory { entries, gone } => {
            let listed: Vec<String> = entries.iter().map(|peer| peer.node_id.clone()).collect();
            target.context.apply_peer_list(entries).await;
            for node_id in &gone {
                target.context.drop_departed(node_id).await;
            }
            let mut held = held().lock().expect("held lock");
            let ids = held.entry(target.network_id.clone()).or_default();
            ids.retain(|id| !gone.contains(id));
            for id in listed {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An admin's pkarr relays travel as their own frame, which a member on
    /// an earlier build skips as an unreadable line.
    #[test]
    fn pkarr_relays_are_a_frame_of_their_own() {
        let text = line(&FeedFrame::PkarrRelays { urls: vec!["https://a.example/api/public/pkarr".into()] }).unwrap();
        assert_eq!(
            &text[..],
            b"{\"kind\":\"pkarr_relays\",\"urls\":[\"https://a.example/api/public/pkarr\"]}\n"
        );
    }

    /// The frames that change what the panel shows move the revision the
    /// panel watches; the timed relay passes, the directory and the pings do
    /// not, so the views are not reloaded every few seconds for nothing.
    #[test]
    fn only_a_frame_that_changes_the_view_moves_the_revision() {
        assert!(changes_the_view(&FeedFrame::Models { models: Vec::new() }));
        assert!(changes_the_view(&FeedFrame::Access { full: false }));
        assert!(!changes_the_view(&FeedFrame::Ping));
        assert!(!changes_the_view(&FeedFrame::Relays { relays: Vec::new() }));
        assert!(!changes_the_view(&FeedFrame::Directory { entries: Vec::new(), gone: Vec::new() }));
    }

    #[test]
    fn frames_are_one_tagged_json_object_per_line() {
        let text = line(&FeedFrame::Access { full: true }).unwrap();
        assert_eq!(&text[..], b"{\"kind\":\"access\",\"full\":true}\n");
        let frame: FeedFrame = serde_json::from_slice(b"{\"kind\":\"ping\"}").unwrap();
        assert!(matches!(frame, FeedFrame::Ping));
    }

    #[test]
    fn the_exchanges_run_every_time_while_the_feed_is_down_and_rarely_while_it_is_live() {
        let net = "feed-test-safety-net";
        assert!(safety_net_due("test", net));
        assert!(safety_net_due("test", net));
        note_frame(net);
        assert!(feed_is_live(net));
        // The run just before counts: nothing more for `SAFETY_NET`.
        assert!(!safety_net_due("test", net));
        assert!(safety_net_due("other", net));
        assert!(!safety_net_due("other", net));
        note_down(net);
        assert!(safety_net_due("test", net));
    }

    mod route {
        use super::super::*;
        use crate::gateway::testkit;
        use futures::StreamExt;

        fn key(seed: u8) -> ed25519_dalek::SigningKey {
            ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
        }

        fn id_of(k: &ed25519_dalek::SigningKey) -> String {
            metering_core::node_id_of_pubkey_hex(&hex::encode(k.verifying_key().as_bytes())).unwrap()
        }

        fn signed(k: &ed25519_dalek::SigningKey) -> InternalNodeAuth {
            InternalNodeAuth {
                principal: Some(crate::network_authority::AuthorityPrincipal {
                    node_id: id_of(k),
                    peer_id: String::new(),
                    pubkey: hex::encode(k.verifying_key().as_bytes()),
                }),
            }
        }

        /// An admin (the test kit's principal) with `worker` approved.
        async fn admin_with_worker(worker: &ed25519_dalek::SigningKey) -> GatewayState {
            let mut peer = testkit::peer(&id_of(worker), "worker", 9);
            peer.profile = crate::profile::NodeProfile::Worker;
            let state = testkit::state_with("admin", vec![peer]).await;
            state
                .network_chat
                .request_admission(&id_of(worker), Default::default(), crate::config::EnrollmentRole::Worker)
                .unwrap();
            assert!(state
                .network_chat
                .decide_admission(&id_of(worker), Some(crate::network_lobby::AdmissionStatus::Approved)));
            state
                .database
                .save_network_settings(&crate::config::NetworkSettings::default())
                .unwrap();
            state
        }

        /// The frames of a feed, as they arrive.
        struct Lines {
            body: axum::body::BodyDataStream,
            buffer: Vec<u8>,
        }

        impl Lines {
            fn of(response: Response) -> Self {
                Self { body: response.into_body().into_data_stream(), buffer: Vec::new() }
            }

            /// The next frame, `None` when the stream ended.
            async fn next(&mut self) -> Option<serde_json::Value> {
                loop {
                    if let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = self.buffer.drain(..=end).collect();
                        return Some(serde_json::from_slice(&line).unwrap());
                    }
                    let chunk = tokio::time::timeout(Duration::from_secs(5), self.body.next())
                        .await
                        .expect("a frame in time")?;
                    self.buffer.extend_from_slice(&chunk.unwrap());
                }
            }

            /// The frames up to the first of `kind`, that one included.
            async fn until(&mut self, kind: &str) -> Vec<serde_json::Value> {
                let mut seen = Vec::new();
                while let Some(frame) = self.next().await {
                    let done = frame["kind"] == kind;
                    seen.push(frame);
                    if done {
                        return seen;
                    }
                }
                panic!("the feed ended before a {kind} frame: {seen:?}");
            }
        }

        /// A worker's signed feed request passes the whole router, the
        /// envelope check included: the envelope proves who signed, and a
        /// member is not an admin. Refusing every issuer the roster does not
        /// name left every member without a feed.
        #[tokio::test]
        async fn a_member_signed_feed_passes_the_router() {
            use tower::ServiceExt;
            let worker = key(68);
            let mut peer = testkit::peer(&id_of(&worker), "worker", 9);
            peer.pubkey = hex::encode(worker.verifying_key().as_bytes());
            let state = testkit::state_with("admin", vec![peer]).await;
            state
                .network_chat
                .request_admission(&id_of(&worker), Default::default(), crate::config::EnrollmentRole::Worker)
                .unwrap();
            assert!(state
                .network_chat
                .decide_admission(&id_of(&worker), Some(crate::network_lobby::AdmissionStatus::Approved)));
            let issuer = crate::network_authority::AuthorityPrincipal::from_signing_key(
                id_of(&worker),
                crate::identity::trust_peer_id(worker.verifying_key().as_bytes()),
                &worker,
            );
            let headers = GatewayState::signed_control_headers_for(&worker, issuer, &state.admin_trust, "POST", FEED_PATH, b"")
                .unwrap();
            let mut request = axum::http::Request::post(FEED_PATH).body(axum::body::Body::empty()).unwrap();
            for (name, value) in headers.iter() {
                request.headers_mut().insert(name.as_str().parse::<axum::http::HeaderName>().unwrap(), value.to_str().unwrap().parse().unwrap());
            }
            request
                .extensions_mut()
                .insert(crate::serve::PeerAddr("127.0.0.1:40000".parse().unwrap()));
            let response = crate::gateway::build_app(state.clone()).oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let mut lines = Lines::of(response);
            assert_eq!(lines.next().await.unwrap()["kind"], "hello");
        }

        /// The admin builds a member's model list and pushes it: empty for a
        /// worker while the network keeps workers from its models, every ready
        /// model once `workers_consume` is on, and nothing again until it
        /// changes.
        #[tokio::test]
        async fn the_admin_pushes_the_models_a_member_may_call() {
            let worker = key(71);
            let state = admin_with_worker(&worker).await;
            let mut head = testkit::peer("serving-elsewhere", "serving-elsewhere", 9);
            head.profile = crate::profile::NodeProfile::Worker;
            head.model = "m".into();
            head.deploy_id = "d1".into();
            head.start_layer = 0;
            head.end_layer = 19;
            head.total_layers = 20;
            head.idle = true;
            state.network.insert_peer(head).await;
            let member = signed(&worker).principal.unwrap();
            let models_of = |frames: &[FeedFrame]| {
                frames.iter().find_map(|frame| match frame {
                    FeedFrame::Models { models } => Some(models.iter().map(|m| m.id.clone()).collect::<Vec<_>>()),
                    _ => None,
                })
            };

            let mut sent = Sent::default();
            let (frames, _) = frames_for(&state, &member, &mut sent).await;
            assert_eq!(models_of(&frames), Some(vec![]), "a worker that may not consume");

            state.auth.write().await.network.workers_consume = true;
            let (frames, _) = frames_for(&state, &member, &mut sent).await;
            let models = models_of(&frames).expect("a new list");
            assert!(models.contains(&"m".to_string()), "{models:?}");
            let (frames, _) = frames_for(&state, &member, &mut sent).await;
            assert_eq!(models_of(&frames), None, "unchanged, not sent again");
        }

        /// A member promoted to admin gets the new roster and the end of the
        /// stream, never `removed`: taken as a removal it ended its own
        /// membership the moment it was promoted.
        #[tokio::test]
        async fn a_promoted_member_is_not_told_it_was_removed() {
            let worker = key(69);
            let state = admin_with_worker(&worker).await;
            let response = internal_feed(signed(&worker), State(state.clone()), None).await;
            assert_eq!(response.status(), StatusCode::OK);
            let mut lines = Lines::of(response);
            lines.until("directory").await;

            state
                .admin_trust
                .add_admin(
                    &state.authority_signing_key,
                    crate::network_authority::AuthorityPrincipal::from_signing_key(id_of(&worker), "peer", &worker),
                )
                .unwrap();
            feed_changed();
            let mut kinds = Vec::new();
            while let Some(frame) = lines.next().await {
                kinds.push(frame["kind"].as_str().unwrap().to_string());
            }
            assert!(kinds.contains(&"admins".to_string()), "{kinds:?}");
            assert!(!kinds.contains(&"removed".to_string()), "{kinds:?}");
        }

        /// A secondary admin that is demoted while serving a feed ends it, so
        /// the member goes to an admin that still speaks for the network
        /// instead of hearing pings from one that no longer does.
        #[tokio::test]
        async fn a_demoted_admin_ends_the_feeds_it_serves() {
            let worker = key(67);
            let mut peer = testkit::peer(&id_of(&worker), "worker", 9);
            peer.profile = crate::profile::NodeProfile::Worker;
            let state = testkit::state_with_secondary_admin("second", vec![peer]).await;
            state
                .network_chat
                .request_admission(&id_of(&worker), Default::default(), crate::config::EnrollmentRole::Worker)
                .unwrap();
            assert!(state
                .network_chat
                .decide_admission(&id_of(&worker), Some(crate::network_lobby::AdmissionStatus::Approved)));
            let response = internal_feed(signed(&worker), State(state.clone()), None).await;
            assert_eq!(response.status(), StatusCode::OK);
            let mut lines = Lines::of(response);
            let hello = lines.next().await.unwrap();
            assert_eq!(hello["kind"], "hello");
            assert_eq!(hello["principal"], false);

            let primary = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
            state.admin_trust.remove_admin(&primary, &state.authority_principal).unwrap();
            feed_changed();
            while let Some(frame) = lines.next().await {
                assert_ne!(frame["kind"], "ping", "a demoted admin keeps no feed alive");
            }
        }

        /// A member applies what the feed hands over: settings only from the
        /// principal, its standing, a dropped member, and the deployment view.
        #[tokio::test]
        async fn a_member_applies_the_frames_of_its_own_network() {
            let state = testkit::state_with("member", vec![]).await;
            let network_id = crate::network_journal::network_of(&state);
            let target = target_of(&state, &network_id, &None).unwrap();
            let open = crate::config::NetworkSettings { privacy: false, ..Default::default() };
            let envelope = || super::super::network::NetworkSettingsEnvelope {
                network: open.clone(),
                connection_key: String::new(),
                key_effective_at: None,
            };
            apply_frame(&state, &target, FeedFrame::Settings { envelope: envelope() }, false).await;
            assert!(state.auth.read().await.network.privacy, "a secondary's settings are ignored");
            apply_frame(&state, &target, FeedFrame::Settings { envelope: envelope() }, true).await;
            assert!(!state.auth.read().await.network.privacy);

            let status = crate::network::MemberStatus {
                member: true,
                role: Some(crate::config::EnrollmentRole::Worker),
                consume: false,
            };
            apply_frame(&state, &target, FeedFrame::You { status }, true).await;
            assert_eq!(state.network.own_status(), Some(status));
            state.network.note_member_status("gone", "gone-key", status);
            apply_frame(&state, &target, FeedFrame::MemberDropped { node_id: "gone".into() }, true).await;
            assert_eq!(state.network.known_role("gone"), None, "a dropped member is forgotten");

            apply_frame(&state, &target, FeedFrame::Access { full: false }, true).await;
            apply_frame(&state, &target, FeedFrame::Access { full: true }, true).await;
            let entries =
                crate::network_journal::read(&state.database, &network_id, &Default::default()).unwrap();
            assert!(entries.iter().any(|e| e["kind"] == "access.deployments"));
        }

        #[tokio::test]
        async fn only_an_admitted_member_subscribes() {
            let worker = key(61);
            let state = admin_with_worker(&worker).await;
            let unsigned = internal_feed(InternalNodeAuth { principal: None }, State(state.clone()), None).await;
            assert_eq!(unsigned.status(), StatusCode::FORBIDDEN);
            let stranger = internal_feed(signed(&key(62)), State(state.clone()), None).await;
            assert_eq!(testkit::body_of(stranger).await["reason"], "not_admitted");
            let own = InternalNodeAuth { principal: Some(state.authority_principal.clone()) };
            let admin = internal_feed(own, State(state.clone()), None).await;
            assert_eq!(testkit::body_of(admin).await["reason"], "admins_keep_their_own");
        }

        /// The snapshot, a privacy change pushed the moment it is saved, and
        /// the end of the stream on a ban.
        #[tokio::test]
        async fn a_member_gets_the_snapshot_then_each_change_then_its_ban() {
            let worker = key(63);
            let state = admin_with_worker(&worker).await;
            let response = internal_feed(signed(&worker), State(state.clone()), None).await;
            assert_eq!(response.status(), StatusCode::OK);
            let mut lines = Lines::of(response);
            let snapshot = lines.until("directory").await;
            let kinds: Vec<_> = snapshot.iter().map(|f| f["kind"].as_str().unwrap().to_string()).collect();
            assert_eq!(
                kinds,
                ["hello", "card", "you", "relays", "settings", "access", "models", "directory"]
            );
            assert_eq!(snapshot[0]["principal"], true);
            assert_eq!(snapshot[2]["status"]["role"], "worker");
            assert_eq!(snapshot[2]["status"]["consume"], false);
            assert_eq!(snapshot[5]["full"], false);

            // The principal opens every deployment to workers.
            let settings = crate::config::NetworkSettings {
                privacy: false,
                deployments_visible_to: vec![crate::config::EnrollmentRole::Worker],
                ..Default::default()
            };
            state.database.save_network_settings(&settings).unwrap();
            state.auth.write().await.network = settings;
            feed_changed();
            let change = lines.until("access").await;
            let kinds: Vec<_> = change.iter().map(|f| f["kind"].as_str().unwrap()).collect();
            assert_eq!(kinds, ["settings", "access"], "only what changed");
            assert_eq!(change[0]["envelope"]["network"]["privacy"], false);
            assert_eq!(change[1]["full"], true);

            // A promotion: the new roster goes out, and nothing else.
            let promoted = key(64);
            state
                .admin_trust
                .add_admin(
                    &state.authority_signing_key,
                    crate::network_authority::AuthorityPrincipal::from_signing_key(id_of(&promoted), "peer", &promoted),
                )
                .unwrap();
            feed_changed();
            let change = lines.until("admins").await;
            assert_eq!(change.len(), 1, "only the roster changed: {change:?}");
            assert_eq!(change[0]["roster"]["seq"], 1);

            // A ban: the member is told why and the stream ends.
            assert!(state
                .network_chat
                .decide_admission(&id_of(&worker), Some(crate::network_lobby::AdmissionStatus::Banned)));
            feed_changed();
            let last = lines.until("removed").await;
            assert_eq!(last.last().unwrap()["reason"], "banned");
            assert!(lines.next().await.is_none(), "the stream ends after the ban");
        }
    }

    mod directory {
        use super::super::*;
        use crate::gateway::testkit;
        use futures::StreamExt;

        fn key(seed: u8) -> ed25519_dalek::SigningKey {
            ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
        }

        fn id_of(k: &ed25519_dalek::SigningKey) -> String {
            metering_core::node_id_of_pubkey_hex(&hex::encode(k.verifying_key().as_bytes())).unwrap()
        }

        fn signed(k: &ed25519_dalek::SigningKey) -> InternalNodeAuth {
            InternalNodeAuth {
                principal: Some(crate::network_authority::AuthorityPrincipal {
                    node_id: id_of(k),
                    peer_id: String::new(),
                    pubkey: hex::encode(k.verifying_key().as_bytes()),
                }),
            }
        }

        fn serving(node_id: &str, start: u32, end: u32) -> crate::network::PeerInfo {
            let mut peer = testkit::peer(node_id, node_id, 9);
            peer.profile = crate::profile::NodeProfile::Worker;
            peer.deploy_id = "d1".into();
            peer.start_layer = start;
            peer.end_layer = end;
            peer.total_layers = 20;
            peer
        }

        async fn next_directory(body: &mut axum::body::BodyDataStream, buffer: &mut Vec<u8>) -> serde_json::Value {
            loop {
                while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buffer.drain(..=end).collect();
                    let frame: serde_json::Value = serde_json::from_slice(&line).unwrap();
                    if frame["kind"] == "directory" {
                        return frame;
                    }
                }
                let chunk = tokio::time::timeout(Duration::from_secs(10), body.next())
                    .await
                    .expect("a directory frame in time")
                    .expect("the stream is open");
                buffer.extend_from_slice(&chunk.unwrap());
            }
        }

        /// A worker gets the members it needs (its successor), then only what
        /// changed, then who left.
        #[tokio::test]
        async fn a_member_gets_its_directory_then_changes_then_who_left() {
            let worker = key(71);
            let mut me = serving(&id_of(&worker), 0, 9);
            me.pubkey = hex::encode(worker.verifying_key().as_bytes());
            let next = serving("next-worker", 10, 19);
            let stranger = {
                let mut peer = serving("unrelated", 0, 9);
                peer.deploy_id = "d2".into();
                peer
            };
            let state = testkit::state_with("admin", vec![me, next, stranger]).await;
            state
                .network_chat
                .request_admission(&id_of(&worker), Default::default(), crate::config::EnrollmentRole::Worker)
                .unwrap();
            assert!(state
                .network_chat
                .decide_admission(&id_of(&worker), Some(crate::network_lobby::AdmissionStatus::Approved)));
            // The test kit's network has no chain: its profile says admin.
            state.network.set_profile(crate::profile::NodeProfile::Admin);
            let response = internal_feed(signed(&worker), State(state.clone()), None).await;
            assert_eq!(response.status(), StatusCode::OK);
            let mut body = response.into_body().into_data_stream();
            let mut buffer = Vec::new();

            let first = next_directory(&mut body, &mut buffer).await;
            let ids: Vec<_> = first["entries"].as_array().unwrap().iter().map(|e| e["node_id"].clone()).collect();
            assert_eq!(ids, vec![serde_json::json!("next-worker")], "need to know: the successor only");

            // The successor's range changes: that entry alone.
            let mut moved = serving("next-worker", 10, 18);
            moved.last_seen = chrono::Utc::now();
            state.network.insert_peer(moved).await;
            let change = next_directory(&mut body, &mut buffer).await;
            assert_eq!(change["entries"][0]["end_layer"], 18);
            assert_eq!(change["gone"].as_array().unwrap().len(), 0);

            // It leaves.
            state.network.drop_departed("next-worker").await;
            let left = next_directory(&mut body, &mut buffer).await;
            assert_eq!(left["entries"].as_array().unwrap().len(), 0);
            assert_eq!(left["gone"], serde_json::json!(["next-worker"]));
        }

        /// The member puts what the admin lists in its peers table and keeps
        /// it seen while the feed lasts; `gone` takes it out.
        #[tokio::test]
        async fn a_member_applies_the_directory_and_who_left() {
            let state = testkit::state_with("member", vec![]).await;
            let network_id = crate::network_journal::network_of(&state);
            let target = target_of(&state, &network_id, &None).unwrap();
            let mut listed = serving("successor", 10, 19);
            listed.last_seen = chrono::Utc::now() - chrono::Duration::seconds(50);
            apply_frame(
                &state,
                &target,
                FeedFrame::Directory { entries: vec![listed], gone: vec![] },
                true,
            )
            .await;
            assert!(state.network.alive_peers().await.iter().any(|p| p.node_id == "successor"));
            assert_eq!(held_of(&network_id), vec!["successor".to_string()]);
            target.context.refresh_seen(&held_of(&network_id)).await;
            let seen = state
                .network
                .alive_peers()
                .await
                .into_iter()
                .find(|p| p.node_id == "successor")
                .unwrap()
                .last_seen;
            assert!(chrono::Utc::now() - seen < chrono::Duration::seconds(5), "refreshed by the feed");

            apply_frame(
                &state,
                &target,
                FeedFrame::Directory { entries: vec![], gone: vec!["successor".into()] },
                true,
            )
            .await;
            assert!(state.network.alive_peers().await.iter().all(|p| p.node_id != "successor"));
            assert!(held_of(&network_id).is_empty());
            held().lock().unwrap().remove(&network_id);
        }

        /// A member's own signed announce lands in the admin's peers table;
        /// someone else's is refused.
        #[tokio::test]
        async fn an_entry_is_taken_only_from_the_member_it_names() {
            let worker = key(72);
            let state = testkit::state_with("admin", vec![]).await;
            state
                .network_chat
                .request_admission(&id_of(&worker), Default::default(), crate::config::EnrollmentRole::Worker)
                .unwrap();
            assert!(state
                .network_chat
                .decide_admission(&id_of(&worker), Some(crate::network_lobby::AdmissionStatus::Approved)));
            let member = crate::network::Network::testkit(
                id_of(&worker),
                hex::encode(worker.verifying_key().as_bytes()),
                vec![],
                None,
                Some(9),
            )
            .await
            .unwrap();
            member.set_announce_key(std::sync::Arc::new(worker.clone()));
            let announce = member.self_announce(None);

            let other = internal_entry(signed(&key(73)), State(state.clone()), Json(announce.clone())).await;
            assert_eq!(other.status(), StatusCode::FORBIDDEN);

            let taken = internal_entry(signed(&worker), State(state.clone()), Json(announce)).await;
            assert_eq!(taken.status(), StatusCode::NO_CONTENT);
        }
    }

    #[test]
    fn a_key_rotation_is_handed_over_only_while_it_is_ahead() {
        assert_eq!(ahead(Some(100), 40), Some(100));
        assert_eq!(ahead(Some(100), 100), None);
        assert_eq!(ahead(None, 0), None);
    }
}
