//! The pkarr relays this machine falls back on when the Mainline DHT cannot
//! be reached (network privacy spec, 4.2): no IPv4, or outbound UDP blocked.
//!
//! The list, in the order the relays are tried:
//!
//! 1. **the admins of every network this machine is in** - each admin that
//!    hosts the public directory sends its relay URLs over the membership
//!    feed (`FeedFrame::PkarrRelays`), so a member finds its principal again
//!    after the principal's addresses changed;
//! 2. **the directory hosts this machine knows**, with the relay URLs their
//!    host list gives (`directory_hosts::known_pkarr_relays`);
//! 3. **the operator's** (`--pkarr-relays`, `POM_PKARR_RELAYS`): any pkarr
//!    relay, a third party's included. Empty by default: no relay is built in.
//!
//! What 1 and 2 learned is saved in `pom.db` (`LEARNED_KEY`), so a machine
//! that restarts where the DHT does not answer still has somewhere to go.
//! The relays are reached over the gateway's clients: a POM machine's relay
//! with the client pinned to its node id, an operator's with the web PKI.

use crate::gateway::GatewayState;
use crate::pkarr_node::{PkarrRelay, MAX_RELAYS};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The `local_settings` key of the relays learned from admins and hosts.
pub(crate) const LEARNED_KEY: &str = "pkarr_relays_learned";
/// How often the list is rebuilt.
const REFRESH: Duration = Duration::from_secs(60);

/// Each network's admins' relays, as their feeds last said, by network id.
fn admin_relays() -> &'static Mutex<HashMap<String, Vec<PkarrRelay>>> {
    static ADMINS: OnceLock<Mutex<HashMap<String, Vec<PkarrRelay>>>> = OnceLock::new();
    ADMINS.get_or_init(Default::default)
}

/// An admin of `network_id` sent its relays over the feed. Each relay is
/// pinned to the admin that sent it, whatever node id the frame names.
pub(crate) fn note_admin_relays(network_id: &str, admin_node_id: &str, urls: Vec<String>) {
    let relays = urls
        .into_iter()
        .filter(|url| crate::pkarr_node::relay_base(url).is_some())
        .map(|url| PkarrRelay { url, node_id: Some(admin_node_id.to_string()) });
    let mut map = admin_relays().lock().expect("admin relays");
    let entry = map.entry(network_id.to_string()).or_default();
    entry.retain(|relay| relay.node_id.as_deref() != Some(admin_node_id));
    entry.extend(relays);
}

/// The operator's relays, from a comma separated list.
pub(crate) fn operator_relays(list: &[String]) -> Vec<PkarrRelay> {
    list.iter()
        .map(|url| url.trim())
        .filter(|url| crate::pkarr_node::relay_base(url).is_some())
        .map(|url| PkarrRelay { url: url.to_string(), node_id: None })
        .collect()
}

/// The list in its order: admins, hosts, what was learned before, the
/// operator's; without repeats, capped.
pub(crate) fn compose(
    admins: Vec<PkarrRelay>,
    hosts: Vec<PkarrRelay>,
    saved: Vec<PkarrRelay>,
    operator: Vec<PkarrRelay>,
) -> (Vec<PkarrRelay>, Vec<PkarrRelay>) {
    let mut learned: Vec<PkarrRelay> = Vec::new();
    for relay in admins.into_iter().chain(hosts).chain(saved) {
        if !learned.iter().any(|known| known.url == relay.url) {
            learned.push(relay);
        }
    }
    learned.truncate(MAX_RELAYS);
    let mut all = learned.clone();
    for relay in operator {
        if !all.iter().any(|known| known.url == relay.url) {
            all.push(relay);
        }
    }
    all.truncate(MAX_RELAYS);
    (all, learned)
}

fn saved(state: &GatewayState) -> Vec<PkarrRelay> {
    state
        .database
        .local_setting_json(LEARNED_KEY)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// One round: rebuild the list, hand it to the pkarr node, save what was
/// learned.
pub(crate) async fn refresh(state: &GatewayState, operator: &[PkarrRelay]) {
    let Some(publisher) = state.pkarr_publisher.as_ref() else {
        return;
    };
    let admins: Vec<PkarrRelay> = admin_relays()
        .lock()
        .expect("admin relays")
        .values()
        .flatten()
        .cloned()
        .collect();
    let hosts = crate::directory_hosts::known_pkarr_relays();
    let saved_list = saved(state);
    let labels = source_labels(&admins, &hosts, &saved_list);
    let (all, learned) = compose(admins, hosts, saved_list, operator.to_vec());
    crate::discovery_log::set_pkarr_relays(
        all.iter()
            .map(|relay| {
                let (source, node_id) = labels
                    .iter()
                    .find(|(url, _, _)| *url == relay.url)
                    .map(|(_, source, node_id)| (*source, node_id.clone()))
                    .unwrap_or(("operator", None));
                (relay.url.clone(), source, node_id)
            })
            .collect(),
    );
    if learned != saved(state) {
        if let Err(error) = state.database.save_local_setting(LEARNED_KEY, &learned) {
            tracing::debug!("pkarr relays not saved: {error:#}");
        }
    }
    publisher.node().set_relays(all);
}

/// Where each relay came from, first source winning as in [`compose`]:
/// `(url, "admin" | "host" | "saved", the admin's node id)`. An URL in none
/// of them is the operator's.
fn source_labels(
    admins: &[PkarrRelay],
    hosts: &[PkarrRelay],
    saved: &[PkarrRelay],
) -> Vec<(String, &'static str, Option<String>)> {
    let mut labels: Vec<(String, &'static str, Option<String>)> = Vec::new();
    let sources = admins
        .iter()
        .map(|relay| (relay, "admin"))
        .chain(hosts.iter().map(|relay| (relay, "host")))
        .chain(saved.iter().map(|relay| (relay, "saved")));
    for (relay, source) in sources {
        if !labels.iter().any(|(url, _, _)| *url == relay.url) {
            let node_id = (source == "admin").then(|| relay.node_id.clone()).flatten();
            labels.push((relay.url.clone(), source, node_id));
        }
    }
    labels
}

/// The operator's list from the command line (`--pkarr-relays`), set once
/// at startup.
static OPERATOR: OnceLock<Vec<String>> = OnceLock::new();

pub(crate) fn set_operator_list(list: Vec<String>) {
    let _ = OPERATOR.set(list);
}

/// Installs the relay clients on the pkarr node, then keeps the list fresh
/// for the life of the process.
pub(crate) fn spawn_pkarr_relay_keeper(state: GatewayState) {
    let operator = OPERATOR.get().cloned().unwrap_or_default();
    let Some(publisher) = state.pkarr_publisher.clone() else {
        return;
    };
    let peer_http = state.peer_http.clone();
    let web = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .ok();
    publisher.node().set_relay_http(std::sync::Arc::new(move |node_id: Option<&str>| {
        match node_id {
            Some(node_id) => peer_http.for_peer(node_id).ok(),
            None => web.clone(),
        }
    }));
    let operator = operator_relays(&operator);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(REFRESH);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            refresh(&state, &operator).await;
        }
    });
}

// ── The relay a directory host serves ────────────────────────────────────────

/// Where a directory host serves its pkarr relay:
/// `PUT`/`GET <RELAY_PATH>/<z-base-32 key>`, pkarr's relay protocol.
pub(crate) const RELAY_PATH: &str = "/api/public/pkarr";
/// The relay payload: a 64 byte signature, an 8 byte timestamp and a DNS
/// packet of at most 1000 bytes.
const MAX_PAYLOAD: usize = 64 + 8 + 1000;
/// Records held at once; the oldest goes first.
const CACHE_CAP: usize = 4096;
/// A record is not kept beyond what the DHT itself keeps.
const CACHE_TTL: Duration = Duration::from_secs(2 * 60 * 60);
/// Each source IP's budget: a burst of `BURST`, refilled at `PER_MINUTE`.
const BURST: f64 = 20.0;
const PER_MINUTE: f64 = 30.0;
/// Source IPs tracked before the bucket table is cleared.
const BUCKETS_CAP: usize = 10_000;

struct Relay {
    /// Packets by key, with when they were stored.
    cache: HashMap<String, (std::time::Instant, pkarr::SignedPacket)>,
    /// Each source IP's budget.
    budget: crate::rate_budget::RateBudget<std::net::IpAddr>,
}

impl Default for Relay {
    fn default() -> Self {
        Self {
            cache: HashMap::new(),
            budget: crate::rate_budget::RateBudget::new(BURST, PER_MINUTE, BUCKETS_CAP),
        }
    }
}

fn relay() -> &'static Mutex<Relay> {
    static RELAY: OnceLock<Mutex<Relay>> = OnceLock::new();
    RELAY.get_or_init(Default::default)
}

impl Relay {
    /// Takes one token from `ip`'s bucket; false once it is empty.
    fn admit(&mut self, ip: std::net::IpAddr, now: std::time::Instant) -> bool {
        self.budget.admit(ip, now)
    }

    fn cached(&mut self, key: &str, now: std::time::Instant) -> Option<pkarr::SignedPacket> {
        match self.cache.get(key) {
            Some((at, packet)) if now.duration_since(*at) < CACHE_TTL => Some(packet.clone()),
            Some(_) => {
                self.cache.remove(key);
                None
            }
            None => None,
        }
    }

    fn store(&mut self, key: String, packet: pkarr::SignedPacket, now: std::time::Instant) {
        if self.cache.len() >= CACHE_CAP && !self.cache.contains_key(&key) {
            if let Some(oldest) = self.cache.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) {
                self.cache.remove(&oldest);
            }
        }
        self.cache.insert(key, (now, packet));
    }
}

/// Checks a PUT: the payload verifies under `key` and is newer than the
/// packet held. The packet to store, or the status to answer.
fn check_put(
    key: &pkarr::PublicKey,
    body: &[u8],
    held: Option<&pkarr::SignedPacket>,
) -> Result<pkarr::SignedPacket, (axum::http::StatusCode, &'static str)> {
    use axum::http::StatusCode;
    if body.len() > MAX_PAYLOAD {
        return Err((StatusCode::PAYLOAD_TOO_LARGE, "packet_too_large"));
    }
    let packet = pkarr::SignedPacket::from_relay_payload(key, &bytes::Bytes::copy_from_slice(body))
        .map_err(|_| (StatusCode::BAD_REQUEST, "invalid_signed_packet"))?;
    if held.is_some_and(|held| !packet.more_recent_than(held)) {
        return Err((StatusCode::CONFLICT, "not_newer"));
    }
    Ok(packet)
}

/// Whether to serve: this machine hosts the directory with the pkarr relay on.
async fn relay_open(state: &GatewayState) -> bool {
    state.pkarr_publisher.is_some()
        && crate::directory_hosts::serves(state, crate::directory_hosts::Service::PkarrRelay).await
}

pub(crate) fn source_ip(peer: Option<&axum::Extension<crate::serve::PeerAddr>>) -> std::net::IpAddr {
    peer.map(|peer| peer.0 .0.ip())
        .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
}

fn answer(status: axum::http::StatusCode, reason: &'static str) -> axum::response::Response {
    use axum::response::IntoResponse;
    (status, axum::Json(serde_json::json!({ "error": reason }))).into_response()
}

/// `PUT /api/public/pkarr/<key>`: takes a machine's signed packet and writes
/// it to the DHT. Served only while this machine hosts the directory with
/// the pkarr relay on (404 otherwise). Nothing about the caller is kept beyond its rate budget: no
/// log names who published which key (network privacy spec, 6.4).
pub(crate) async fn relay_put(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    axum::extract::Path(key): axum::extract::Path<String>,
    peer: Option<axum::Extension<crate::serve::PeerAddr>>,
    body: axum::body::Bytes,
) -> axum::response::Response {
    use axum::http::StatusCode;
    if !relay_open(&state).await {
        return answer(StatusCode::NOT_FOUND, "not_hosting");
    }
    let now = std::time::Instant::now();
    use crate::discovery_log::{served_pkarr, RelayAnswer};
    if !relay().lock().expect("pkarr relay").admit(source_ip(peer.as_ref()), now) {
        served_pkarr(RelayAnswer::RateLimited);
        return answer(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    }
    let Ok(public_key) = pkarr::PublicKey::try_from(key.as_str()) else {
        served_pkarr(RelayAnswer::Refused);
        return answer(StatusCode::BAD_REQUEST, "invalid_key");
    };
    let held = relay().lock().expect("pkarr relay").cached(&key, now);
    let packet = match check_put(&public_key, &body, held.as_ref()) {
        Ok(packet) => packet,
        Err((status, reason)) => {
            served_pkarr(RelayAnswer::Refused);
            return answer(status, reason);
        }
    };
    let Some(publisher) = state.pkarr_publisher.as_ref() else {
        return answer(StatusCode::NOT_FOUND, "not_hosting");
    };
    if publisher.node().relay_publish(&packet).await.is_err() {
        served_pkarr(RelayAnswer::Refused);
        return answer(StatusCode::BAD_GATEWAY, "dht_unreachable");
    }
    served_pkarr(RelayAnswer::Put);
    relay().lock().expect("pkarr relay").store(key, packet, now);
    axum::response::IntoResponse::into_response(StatusCode::NO_CONTENT)
}

/// `GET /api/public/pkarr/<key>`: the packet held, else the DHT's.
pub(crate) async fn relay_get(
    axum::extract::State(state): axum::extract::State<GatewayState>,
    axum::extract::Path(key): axum::extract::Path<String>,
    peer: Option<axum::Extension<crate::serve::PeerAddr>>,
) -> axum::response::Response {
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    if !relay_open(&state).await {
        return answer(StatusCode::NOT_FOUND, "not_hosting");
    }
    let now = std::time::Instant::now();
    use crate::discovery_log::{served_pkarr, RelayAnswer};
    if !relay().lock().expect("pkarr relay").admit(source_ip(peer.as_ref()), now) {
        served_pkarr(RelayAnswer::RateLimited);
        return answer(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    }
    let Ok(public_key) = pkarr::PublicKey::try_from(key.as_str()) else {
        served_pkarr(RelayAnswer::Refused);
        return answer(StatusCode::BAD_REQUEST, "invalid_key");
    };
    let held = relay().lock().expect("pkarr relay").cached(&key, now);
    let packet = match held {
        Some(packet) => packet,
        None => {
            let Some(publisher) = state.pkarr_publisher.as_ref() else {
                return answer(StatusCode::NOT_FOUND, "not_hosting");
            };
            match publisher.node().relay_resolve(&public_key).await {
                Some(packet) => {
                    relay().lock().expect("pkarr relay").store(key, packet.clone(), now);
                    packet
                }
                None => {
                    served_pkarr(RelayAnswer::NotFound);
                    return answer(StatusCode::NOT_FOUND, "not_found");
                }
            }
        }
    };
    served_pkarr(RelayAnswer::Get);
    (
        [(axum::http::header::CONTENT_TYPE, "application/pkarr.org/relays#payload")],
        packet.to_relay_payload().to_vec(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(keypair: &pkarr::Keypair, txt: &str) -> pkarr::SignedPacket {
        pkarr::SignedPacket::builder()
            .txt("_pom".try_into().unwrap(), txt.try_into().unwrap(), 300)
            .sign(keypair)
            .unwrap()
    }

    /// A PUT must verify under the key it names and be newer than the
    /// packet held (network privacy spec, 6.5).
    #[test]
    fn a_put_is_checked_for_its_signature_and_its_age() {
        let keypair = pkarr::Keypair::random();
        let key = keypair.public_key();
        let first = signed(&keypair, "a");
        std::thread::sleep(Duration::from_millis(2));
        let second = signed(&keypair, "b");
        assert!(check_put(&key, &second.to_relay_payload(), None).is_ok());
        assert_eq!(
            check_put(&key, &first.to_relay_payload(), Some(&second)).unwrap_err().1,
            "not_newer"
        );
        let stranger = pkarr::Keypair::random().public_key();
        assert_eq!(
            check_put(&stranger, &second.to_relay_payload(), None).unwrap_err().1,
            "invalid_signed_packet"
        );
        assert_eq!(check_put(&key, &[0u8; MAX_PAYLOAD + 1], None).unwrap_err().1, "packet_too_large");
    }

    #[test]
    fn each_source_has_a_budget() {
        let mut relay = Relay::default();
        let now = std::time::Instant::now();
        let ip: std::net::IpAddr = "203.0.113.5".parse().unwrap();
        let other: std::net::IpAddr = "203.0.113.6".parse().unwrap();
        for _ in 0..BURST as usize {
            assert!(relay.admit(ip, now));
        }
        assert!(!relay.admit(ip, now), "the burst is spent");
        assert!(relay.admit(other, now), "another source has its own budget");
        assert!(relay.admit(ip, now + Duration::from_secs(2)), "it refills");
    }

    #[test]
    fn the_cache_is_capped_and_ages_out() {
        let mut relay = Relay::default();
        let now = std::time::Instant::now();
        let keypair = pkarr::Keypair::random();
        for i in 0..CACHE_CAP + 1 {
            relay.store(format!("k{i}"), signed(&keypair, "a"), now + Duration::from_millis(i as u64));
        }
        assert_eq!(relay.cache.len(), CACHE_CAP);
        assert!(relay.cached("k0", now).is_none(), "the oldest went first");
        assert!(relay.cached("k1", now + CACHE_TTL + Duration::from_secs(1)).is_none());
    }

    mod route {
        use super::super::*;
        use crate::gateway::testkit;

        /// The routes answer only while this machine hosts the directory.
        #[tokio::test]
        async fn the_relay_is_closed_off_a_directory_host() {
            let state = testkit::state_with("host", vec![]).await;
            state.auth.write().await.directory_host = crate::config::DirectoryHostMode::Off;
            let key = pkarr::Keypair::random().public_key().to_z32();
            let response = relay_get(
                axum::extract::State(state.clone()),
                axum::extract::Path(key.clone()),
                None,
            )
            .await;
            assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
            let response = relay_put(
                axum::extract::State(state),
                axum::extract::Path(key),
                None,
                axum::body::Bytes::new(),
            )
            .await;
            assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
        }
    }

    fn relay(url: &str, node: Option<&str>) -> PkarrRelay {
        PkarrRelay { url: url.into(), node_id: node.map(str::to_string) }
    }

    #[test]
    fn admins_come_first_then_hosts_then_saved_then_the_operator() {
        let (all, learned) = compose(
            vec![relay("https://a.example/api/public/pkarr", Some("admin"))],
            vec![
                relay("https://h.example/api/public/pkarr", Some("host")),
                relay("https://a.example/api/public/pkarr", Some("host")),
            ],
            vec![relay("https://old.example/api/public/pkarr", Some("old"))],
            vec![relay("https://op.example/", None)],
        );
        let urls: Vec<_> = all.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://a.example/api/public/pkarr",
                "https://h.example/api/public/pkarr",
                "https://old.example/api/public/pkarr",
                "https://op.example/",
            ]
        );
        // The operator's list is configuration, not something learned.
        assert_eq!(learned.len(), 3);
        assert_eq!(all[0].node_id.as_deref(), Some("admin"));
    }

    #[test]
    fn an_admin_relay_is_pinned_to_the_admin_that_sent_it() {
        note_admin_relays(
            "net-test-pin",
            "admin-1",
            vec!["https://a.example/api/public/pkarr".into(), "not a url".into()],
        );
        note_admin_relays("net-test-pin", "admin-1", vec!["https://b.example/api/public/pkarr".into()]);
        let map = admin_relays().lock().unwrap();
        let relays = map.get("net-test-pin").unwrap();
        assert_eq!(relays.len(), 1);
        assert_eq!(relays[0].url, "https://b.example/api/public/pkarr");
        assert_eq!(relays[0].node_id.as_deref(), Some("admin-1"));
    }

    #[test]
    fn no_relay_is_built_in() {
        assert!(operator_relays(&[]).is_empty());
        assert_eq!(
            operator_relays(&["https://op.example/x".into(), "ftp://no".into()]).len(),
            1
        );
    }
}
