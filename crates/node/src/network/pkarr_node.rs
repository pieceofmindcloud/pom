//! Pkarr: identity-to-address resolver.
//!
//! Each node publishes under its own key (the same as the `node_id`, the
//! endpoint id and the authority - see `identity.rs`) a signed `_pom` TXT in
//! the Mainline DHT with the **public** direct addresses of its endpoint and
//! the URLs of the relays it is reachable through. Whoever only knows the key
//! (a trust document, a public directory record, `--pkarr-peers`) resolves
//! here where to dial. The record is never an identity: it is a pointer the
//! publisher renews when its addresses change.
//!
//! iroh's own pkarr publisher is deliberately not used: it would sign a
//! record under the same key, and one key holds one record in the DHT - the
//! two would overwrite each other.
//!
//! **The DHT first, relays only when it cannot be reached** (network privacy
//! spec, 4.1). The pkarr client is built for the DHT alone: pkarr's own HTTP
//! relays (run by a third party) are never contacted. When the DHT does not
//! answer - a startup bootstrap that finds no node, or several failed
//! publishes in a row: no IPv4, or outbound UDP blocked - publishes and
//! lookups go to the pkarr relays this machine learned (`set_relays`: its
//! admins', the directory hosts', the operator's), over the HTTP client the
//! gateway installs (`set_relay_http`), and a probe every
//! `DHT_PROBE_INTERVAL` brings it back to the DHT as soon as the DHT answers.

use crate::p2p::{EndpointAddr, EndpointId};
use anyhow::Result;
use pkarr::{Client, Keypair, SignedPacket};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// Consecutive failed DHT publishes after which this machine takes the DHT
/// for unreachable and turns to its pkarr relays.
pub const DHT_FAILURES_BEFORE_RELAYS: u32 = 3;
/// How often a machine on its relays checks whether the DHT answers again.
pub const DHT_PROBE_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// How long one relay request may take.
const RELAY_TIMEOUT: Duration = Duration::from_secs(10);
/// How many relays this machine keeps in its list.
pub const MAX_RELAYS: usize = 16;

/// The process's one Mainline DHT client beside pkarr's own, started on
/// first use and kept for the life of the process: the reachability probe
/// (`PkarrNode::dht_bootstraps`) and the directory rendezvous
/// (`backend/directory_hosts.rs`) share it. A throwaway client per probe
/// opened a socket on a new port every 10 minutes, and each one learned its
/// public address, took the id that address calls for and emptied its
/// routing table, which the library logs as "Could not bootstrap the routing
/// table" while the DHT answered. Never in tests: a test must not talk to the
/// real DHT.
pub(crate) fn shared_dht() -> Option<mainline::async_dht::AsyncDht> {
    static DHT: std::sync::OnceLock<Option<mainline::async_dht::AsyncDht>> =
        std::sync::OnceLock::new();
    if cfg!(test) {
        return None;
    }
    DHT.get_or_init(|| match mainline::Dht::client() {
        Ok(dht) => Some(dht.as_async()),
        Err(error) => {
            warn!("the Mainline DHT client did not start: {error}");
            None
        }
    })
    .clone()
}

/// One pkarr relay this machine may use when the DHT cannot be reached: the
/// base URL the key is appended to (`<base>/<z-base-32 key>`), and, for a
/// relay a POM machine runs, that machine's node id, which its TLS
/// certificate must prove (`SHA256(pubkey) == node_id`, as between peers).
/// A relay without a node id (one the operator listed) is checked by the web
/// PKI.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PkarrRelay {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
}

/// The HTTP client a relay is reached with, by the node id its certificate
/// must prove (`None`: the web PKI). Installed by the gateway, which owns the
/// pinned clients (`PeerClients`).
pub type RelayHttp = Arc<dyn Fn(Option<&str>) -> Option<reqwest::Client> + Send + Sync>;

/// Where publishes and lookups go, and what makes this machine switch.
#[derive(Default)]
struct RelayFallback {
    /// The DHT is taken for unreachable: publishes and lookups go to `relays`.
    via_relays: AtomicBool,
    dht_failures: AtomicU32,
    relays: RwLock<Vec<PkarrRelay>>,
    http: RwLock<Option<RelayHttp>>,
    last_probe: Mutex<Option<Instant>>,
}

/// Cap on direct addresses in the record. The whole DNS packet has to fit
/// in ~1000 bytes.
pub const MAX_RECORD_ADDRS: usize = 4;
/// Cap on relays in the record.
pub const MAX_RECORD_RELAYS: usize = 3;
/// Budget for the TXT JSON, below the packet limit.
const MAX_PAYLOAD_BYTES: usize = 900;

// ── Public structs ────────────────────────────────────────────────────────────

/// A pkarr node that can publish and resolve peer information on the DHT.
pub struct PkarrNode {
    /// The DHT client: no relay of pkarr's own.
    client: Client,
    keypair: Keypair,
    fallback: RelayFallback,
}

/// What a node publishes about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PkarrRecord {
    /// Direct public endpoint addresses (`ip:port`).
    pub addrs: Vec<String>,
    /// URLs of the relays this endpoint is reachable through.
    pub relays: Vec<String>,
    pub gateway_port: Option<u16>,
    pub inference_port: Option<u16>,
    pub is_relay: bool,
    /// Canonical geo discovery label. Record metadata, never the key.
    pub geo_label: Option<String>,
}

/// A record resolved from the DHT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPeer {
    pub endpoint_id: EndpointId,
    pub record: PkarrRecord,
}

// ── Private helper ────────────────────────────────────────────────────────────

/// Compact JSON payload stored in the `_pom` TXT record.
/// Field names are kept short to stay within the 1000-byte DNS packet limit.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct TxtPayload {
    /// Direct endpoint addresses, `ip:port`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    a: Vec<String>,
    /// Relay URLs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    x: Vec<String>,
    /// HTTP gateway port for the public metadata endpoint.
    #[serde(skip_serializing_if = "Option::is_none")]
    h: Option<u16>,
    /// Optional inference server port
    #[serde(skip_serializing_if = "Option::is_none")]
    i: Option<u16>,
    /// Relay capability (true when this node is a public relay)
    #[serde(skip_serializing_if = "Option::is_none")]
    r: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    g: Option<String>,
}

impl TxtPayload {
    fn from_record(record: &PkarrRecord) -> Self {
        Self {
            a: record
                .addrs
                .iter()
                .take(MAX_RECORD_ADDRS)
                .cloned()
                .collect(),
            x: record
                .relays
                .iter()
                .filter(|url| crate::p2p::relay_url(url).is_some())
                .take(MAX_RECORD_RELAYS)
                .cloned()
                .collect(),
            h: record.gateway_port,
            i: record.inference_port,
            r: record.is_relay.then_some(true),
            g: record
                .geo_label
                .as_deref()
                .filter(|label| !label.trim().is_empty())
                .map(str::to_owned),
        }
    }

    fn into_record(self) -> PkarrRecord {
        PkarrRecord {
            addrs: self.a,
            relays: self
                .x
                .into_iter()
                .filter(|url| crate::p2p::relay_url(url).is_some())
                .collect(),
            gateway_port: self.h,
            inference_port: self.i,
            is_relay: self.r.unwrap_or(false),
            geo_label: self.g,
        }
    }

    /// Serializes, trimming addresses and relays from the end until it fits
    /// the budget.
    fn to_bounded_json(mut self) -> Result<String> {
        loop {
            let json = serde_json::to_string(&self)?;
            if json.len() <= MAX_PAYLOAD_BYTES {
                return Ok(json);
            }
            if self.a.len() > 1 {
                self.a.pop();
            } else if !self.x.is_empty() {
                self.x.pop();
            } else if self.g.take().is_none() {
                anyhow::bail!("pkarr record does not fit in the DNS packet");
            }
        }
    }
}

// ── Identity: endpoint id <-> pkarr key ──────────────────────────────────────

/// The pkarr key (`pk:...`) of an endpoint id. Every node uses the same key
/// for both.
#[cfg(test)]
pub fn uri_from_endpoint_id(id: &EndpointId) -> String {
    format!("pk:{}", id.to_z32())
}

/// The endpoint id of a pkarr key (`pk:...` or bare z-base-32).
pub fn endpoint_id_from_uri(uri: &str) -> Option<EndpointId> {
    let key = pkarr::PublicKey::try_from(uri).ok()?;
    EndpointId::from_bytes(key.as_bytes()).ok()
}

/// Where to dial a resolved peer: its direct addresses and its relays, in one
/// endpoint address. iroh tries them together and keeps what answers.
pub fn dial_addr(peer: &ResolvedPeer) -> EndpointAddr {
    let texts: Vec<String> = peer
        .record
        .addrs
        .iter()
        .chain(peer.record.relays.iter())
        .cloned()
        .collect();
    crate::p2p::endpoint_addr(peer.endpoint_id, &texts)
}

/// A relay base URL that can take a key: `http(s)`, a host, no query or
/// fragment, no credentials.
pub fn relay_base(text: &str) -> Option<url::Url> {
    let url = url::Url::parse(text.trim()).ok()?;
    let ok = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && !url.cannot_be_a_base();
    ok.then_some(url)
}

/// `<base>/<key>`, as pkarr's relay protocol names a record.
fn relay_key_url(base: &str, z32: &str) -> Option<url::Url> {
    let mut url = relay_base(base)?;
    url.path_segments_mut().ok()?.pop_if_empty().push(z32);
    Some(url)
}

// ── PkarrNode impl ────────────────────────────────────────────────────────────

impl PkarrNode {
    /// pkarr client over the node identity. There is no separate key file:
    /// the key is the one in `.pom-node.key`.
    pub fn from_signing_key(signing_key: &ed25519_dalek::SigningKey) -> Result<Self> {
        let keypair = Keypair::from_secret_key(&signing_key.to_bytes());
        // The crate is built with the `dht` feature alone, so this client
        // has no HTTP relay; `no_relays` keeps it so if a feature returns.
        let client = Client::builder().no_relays().build()?;
        Ok(Self::with_client(client, keypair))
    }

    pub(crate) fn with_client(client: Client, keypair: Keypair) -> Self {
        Self {
            client,
            keypair,
            fallback: RelayFallback::default(),
        }
    }

    // ── Relay fallback ───────────────────────────────────────────────────────

    /// Installs the HTTP client relays are reached with.
    pub fn set_relay_http(&self, http: RelayHttp) {
        *self.fallback.http.write().expect("pkarr relay http") = Some(http);
    }

    /// Replaces the relays this machine may use, in the order to try them,
    /// without repeats, capped at `MAX_RELAYS`.
    pub fn set_relays(&self, relays: Vec<PkarrRelay>) {
        let mut unique: Vec<PkarrRelay> = Vec::new();
        for relay in relays {
            if relay_base(&relay.url).is_none() || unique.iter().any(|r| r.url == relay.url) {
                continue;
            }
            unique.push(relay);
            if unique.len() == MAX_RELAYS {
                break;
            }
        }
        *self.fallback.relays.write().expect("pkarr relays") = unique;
    }

    pub fn relays(&self) -> Vec<PkarrRelay> {
        self.fallback.relays.read().expect("pkarr relays").clone()
    }

    /// Whether publishes and lookups go to the relays now, because the DHT
    /// was taken for unreachable.
    pub fn via_relays(&self) -> bool {
        self.fallback.via_relays.load(Ordering::Relaxed)
    }

    /// The DHT answers (or does not): switches the path, logging the change
    /// once. Turning to relays needs at least one relay to turn to.
    pub fn note_dht_reachable(&self, reachable: bool) {
        if reachable {
            self.fallback.dht_failures.store(0, Ordering::Relaxed);
            if self.fallback.via_relays.swap(false, Ordering::Relaxed) {
                info!("pkarr: the DHT answers again, back to the DHT");
            }
            crate::discovery_log::pkarr_dht(true);
            return;
        }
        if self.relays().is_empty() {
            return;
        }
        crate::discovery_log::pkarr_dht(false);
        if !self.fallback.via_relays.swap(true, Ordering::Relaxed) {
            warn!(
                "pkarr: the DHT does not answer (no IPv4, or UDP blocked); publishing and resolving through {} pkarr relay(s)",
                self.relays().len()
            );
        }
    }

    /// A DHT publish failed: after `DHT_FAILURES_BEFORE_RELAYS` in a row the
    /// DHT is taken for unreachable.
    fn note_dht_failure(&self) {
        let failures = self.fallback.dht_failures.fetch_add(1, Ordering::Relaxed) + 1;
        if failures >= DHT_FAILURES_BEFORE_RELAYS {
            self.note_dht_reachable(false);
        }
    }

    /// While on the relays, whether it is time to try the DHT again.
    fn probe_due(&self) -> bool {
        let mut last = self.fallback.last_probe.lock().expect("pkarr probe");
        let due = last.is_none_or(|at| at.elapsed() >= DHT_PROBE_INTERVAL);
        if due {
            *last = Some(Instant::now());
        }
        due
    }

    /// Asks the Mainline DHT whether it answers this machine: a lookup of
    /// the shared client's own id that finds at least one node. Never in
    /// tests: a test must not talk to the real DHT.
    pub async fn dht_bootstraps() -> bool {
        if cfg!(test) {
            return true;
        }
        let Some(dht) = shared_dht() else {
            return false;
        };
        tokio::time::timeout(Duration::from_secs(30), dht.bootstrapped())
            .await
            .unwrap_or(false)
    }

    /// Probes the DHT at startup and every `DHT_PROBE_INTERVAL`, for the life
    /// of the process.
    pub fn spawn_dht_probe(self: &Arc<Self>) {
        let node = self.clone();
        tokio::spawn(async move {
            loop {
                let reachable = Self::dht_bootstraps().await;
                debug!("pkarr: DHT probe, reachable={reachable}");
                node.note_dht_reachable(reachable);
                tokio::time::sleep(DHT_PROBE_INTERVAL).await;
            }
        });
    }

    fn relay_client(&self, relay: &PkarrRelay) -> Option<reqwest::Client> {
        let http = self.fallback.http.read().expect("pkarr relay http").clone()?;
        http(relay.node_id.as_deref())
    }

    /// Publishes `packet` to the first relay that takes it, and names it.
    async fn publish_through_relays(&self, packet: &SignedPacket) -> Result<String> {
        let key = packet.public_key().to_z32();
        let mut last_error = anyhow::anyhow!("no pkarr relay to publish to");
        for relay in self.relays() {
            let Some(client) = self.relay_client(&relay) else {
                continue;
            };
            let Some(url) = relay_key_url(&relay.url, &key) else {
                continue;
            };
            match client
                .put(url)
                .timeout(RELAY_TIMEOUT)
                .body(packet.to_relay_payload().to_vec())
                .send()
                .await
            {
                Ok(response) if response.status().is_success() => {
                    crate::discovery_log::pkarr_relay_outcome(&relay.url, None);
                    return Ok(relay.url.clone());
                }
                Ok(response) => {
                    let status = response.status();
                    let error = format!("answered {status}");
                    crate::discovery_log::pkarr_relay_outcome(&relay.url, Some(&error));
                    last_error = anyhow::anyhow!("relay {} answered {status}", relay.url)
                }
                Err(error) => {
                    crate::discovery_log::pkarr_relay_outcome(&relay.url, Some(&error.to_string()));
                    last_error = anyhow::anyhow!("relay {}: {error}", relay.url)
                }
            }
        }
        Err(last_error)
    }

    /// The newest valid record any relay holds for `key`, with the relay
    /// that held it.
    async fn resolve_through_relays(&self, key: &pkarr::PublicKey) -> Option<(SignedPacket, String)> {
        let z32 = key.to_z32();
        let mut newest: Option<(SignedPacket, String)> = None;
        for relay in self.relays() {
            let Some(client) = self.relay_client(&relay) else {
                continue;
            };
            let Some(url) = relay_key_url(&relay.url, &z32) else {
                continue;
            };
            let response = match client.get(url).timeout(RELAY_TIMEOUT).send().await {
                Ok(response) => response,
                Err(error) => {
                    crate::discovery_log::pkarr_relay_outcome(&relay.url, Some(&error.to_string()));
                    continue;
                }
            };
            // A relay that holds nothing for the key answered all the same.
            if response.status() == reqwest::StatusCode::NOT_FOUND {
                crate::discovery_log::pkarr_relay_outcome(&relay.url, None);
                continue;
            }
            if !response.status().is_success() {
                let error = format!("answered {}", response.status());
                crate::discovery_log::pkarr_relay_outcome(&relay.url, Some(&error));
                continue;
            }
            crate::discovery_log::pkarr_relay_outcome(&relay.url, None);
            let Ok(bytes) = response.bytes().await else {
                continue;
            };
            let Ok(packet) = SignedPacket::from_relay_payload(key, &bytes) else {
                continue;
            };
            if newest.as_ref().is_none_or(|(old, _)| packet.more_recent_than(old)) {
                newest = Some((packet, relay.url.clone()));
            }
        }
        newest
    }

    /// Publishes over the DHT, or the relays while the DHT is unreachable
    /// (trying the DHT again once per `DHT_PROBE_INTERVAL`). Answers the
    /// relay it went through, `None` for the DHT.
    async fn publish_packet(&self, packet: &SignedPacket) -> Result<Option<String>> {
        if self.via_relays() && !self.probe_due() {
            return self.publish_through_relays(packet).await.map(Some);
        }
        match self.client.publish(packet).await {
            Ok(_) => {
                self.note_dht_reachable(true);
                Ok(None)
            }
            Err(error) => {
                self.note_dht_failure();
                if self.via_relays() {
                    return self.publish_through_relays(packet).await.map(Some);
                }
                Err(error.into())
            }
        }
    }

    /// Resolves over the DHT, or the relays while the DHT is unreachable.
    /// Answers the packet and the relay that held it (`None`: the DHT), or
    /// `Err` with the relay asked (`None`: the DHT) when nothing was found.
    async fn resolve_packet(&self, key: &pkarr::PublicKey) -> Result<(SignedPacket, Option<String>), Option<String>> {
        if self.via_relays() {
            return match self.resolve_through_relays(key).await {
                Some((packet, relay)) => Ok((packet, Some(relay))),
                None => Err(Some(format!("{} pkarr relay(s)", self.relays().len()))),
            };
        }
        self.client
            .resolve(key, pkarr::ResolvePolicy::CacheFirst)
            .await
            .map(|packet| (packet, None))
            .map_err(|_| None)
    }

    /// Writes another machine's signed packet to the DHT, as a pkarr relay
    /// (`backend/pkarr_relays.rs`). DHT only: a host the DHT does not answer
    /// relays nothing, so no record is passed from relay to relay.
    pub async fn relay_publish(&self, packet: &SignedPacket) -> Result<()> {
        if self.via_relays() {
            anyhow::bail!("this host does not reach the DHT");
        }
        self.client.publish(packet).await?;
        Ok(())
    }

    /// Looks another machine's packet up on the DHT, as a pkarr relay.
    pub async fn relay_resolve(&self, key: &pkarr::PublicKey) -> Option<SignedPacket> {
        if self.via_relays() {
            return None;
        }
        self.client
            .resolve(key, pkarr::ResolvePolicy::CacheFirst)
            .await
            .ok()
    }

    /// Returns the `pk:` URI string for this node's public key.
    pub fn public_key_uri(&self) -> String {
        self.keypair.to_uri_string()
    }

    /// Derive the pkarr URI from the hex public key carried by an announce or
    /// a trust principal.
    pub fn public_key_uri_from_hex(public_key_hex: &str) -> Option<String> {
        let bytes: [u8; 32] = hex::decode(public_key_hex).ok()?.try_into().ok()?;
        let public_key = pkarr::PublicKey::try_from(&bytes).ok()?;
        Some(public_key.to_uri_string())
    }

    /// Publishes this node's record to the DHT.
    pub async fn publish(&self, record: &PkarrRecord) -> Result<()> {
        let json = TxtPayload::from_record(record).to_bounded_json()?;
        let sp = SignedPacket::builder()
            .txt(
                crate::brand::dns_record().as_str().try_into()?,
                json.as_str().try_into()?,
                300,
            )
            .sign(&self.keypair)?;
        let via = match self.publish_packet(&sp).await {
            Ok(via) => via,
            Err(error) => {
                crate::discovery_log::pkarr_publish_failed(&format!("{error:#}"));
                return Err(error);
            }
        };
        info!(
            "pkarr: record published{}: {json}",
            match &via {
                Some(relay) => format!(" through {relay}"),
                None => String::new(),
            }
        );
        crate::discovery_log::pkarr_published(&json, via.as_deref());
        Ok(())
    }

    /// Empties this node's record: the signed packet carries an unparseable
    /// value, so every resolver - older builds included - reads `None` and
    /// stops dialing the addresses the previous record held. A node turning
    /// direct-only must not leave its machine dialable by key
    /// (spec 2026-11-15).
    pub async fn retire_record(&self) -> Result<()> {
        let sp = SignedPacket::builder()
            .txt(
                crate::brand::dns_record().as_str().try_into()?,
                "-".try_into()?,
                300,
            )
            .sign(&self.keypair)?;
        self.publish_packet(&sp).await?;
        crate::discovery_log::pkarr_retired();
        Ok(())
    }

    /// Resolves a key (`pk:...` or z-base-32). Any failure becomes `None`.
    pub async fn resolve(&self, key: &str) -> Option<ResolvedPeer> {
        let pk: pkarr::PublicKey = match key.try_into() {
            Ok(pk) => pk,
            Err(error) => {
                debug!("pkarr: invalid key '{key}': {error}");
                return None;
            }
        };
        let endpoint_id = endpoint_id_from_uri(key)?;
        let started = Instant::now();
        let elapsed = || started.elapsed().as_millis() as u64;
        let shown = pk.to_uri_string();
        let (packet, via) = match self.resolve_packet(&pk).await {
            Ok(found) => found,
            Err(via) => {
                crate::discovery_log::pkarr_lookup(&shown, false, via.as_deref(), elapsed());
                return None;
            }
        };
        let record = parse_signed_packet(&packet);
        crate::discovery_log::pkarr_lookup(&shown, record.is_some(), via.as_deref(), elapsed());
        let record = record?;
        debug!("pkarr: {key} resolved: {record:?}");
        Some(ResolvedPeer {
            endpoint_id,
            record,
        })
    }

    /// Resolve a public candidate from its announced hex public key.
    #[cfg(test)]
    pub async fn resolve_public_peer(&self, pubkey_hex: &str) -> Option<ResolvedPeer> {
        let uri = Self::public_key_uri_from_hex(pubkey_hex)?;
        self.resolve(&uri).await
    }

    /// Resolves the peer and returns where to dial it, when its record has
    /// anywhere to dial.
    pub async fn resolve_dial_addr(&self, key: &str) -> Option<EndpointAddr> {
        let peer = self.resolve(key).await?;
        let addr = dial_addr(&peer);
        (!addr.is_empty()).then_some(addr)
    }
}

// ── Free functions ────────────────────────────────────────────────────────────

/// Parse a [SignedPacket] by reading the first valid `_pom` TXT record.
fn parse_signed_packet(sp: &SignedPacket) -> Option<PkarrRecord> {
    for rr in sp.resource_records(&crate::brand::dns_record()) {
        if let pkarr::dns::rdata::RData::TXT(txt) = &rr.rdata {
            let raw: Result<String, _> = txt.clone().try_into();
            if let Ok(json) = raw {
                if let Ok(payload) = serde_json::from_str::<TxtPayload>(&json) {
                    return Some(payload.into_record());
                }
            }
        }
    }
    None
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// A pkarr relay on loopback that keeps what it is given and counts the
    /// requests it answers.
    async fn loopback_relay() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use axum::{body::Bytes, extract::Path, http::StatusCode, routing::get, Router};
        let held: Arc<Mutex<std::collections::HashMap<String, Vec<u8>>>> = Default::default();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (put_held, get_held) = (held.clone(), held.clone());
        let (put_hits, get_hits) = (hits.clone(), hits.clone());
        let app = Router::new().route(
            "/relay/:key",
            get(move |Path(key): Path<String>| {
                let held = get_held.clone();
                get_hits.fetch_add(1, Ordering::Relaxed);
                async move {
                    match held.lock().unwrap().get(&key) {
                        Some(bytes) => (StatusCode::OK, bytes.clone()),
                        None => (StatusCode::NOT_FOUND, Vec::new()),
                    }
                }
            })
            .put(move |Path(key): Path<String>, body: Bytes| {
                let held = put_held.clone();
                put_hits.fetch_add(1, Ordering::Relaxed);
                async move {
                    held.lock().unwrap().insert(key, body.to_vec());
                    StatusCode::NO_CONTENT
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/relay", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (url, hits)
    }

    /// A DHT client whose only bootstrap node never answers: every publish
    /// fails, as on a machine without IPv4 or with UDP blocked.
    fn unreachable_dht_client() -> Client {
        let mut builder = Client::builder();
        builder
            .no_default_network()
            .bootstrap(&["127.0.0.1:9"])
            .dht(|dht| {
                dht.bind_address = Some(std::net::Ipv4Addr::LOCALHOST);
                dht
            })
            .dht_request_timeout(std::time::Duration::from_millis(100));
        builder.build().unwrap()
    }

    fn plain_http(node: &PkarrNode) {
        node.set_relay_http(Arc::new(|_| Some(reqwest::Client::new())));
    }

    /// Where the DHT does not answer, the record goes to the relays after
    /// `DHT_FAILURES_BEFORE_RELAYS` failed publishes, and another machine on
    /// the same relays resolves it (network privacy spec, 4.1).
    #[tokio::test]
    async fn a_machine_the_dht_does_not_answer_publishes_and_resolves_through_its_relays() {
        let (url, hits) = loopback_relay().await;
        let keypair = Keypair::random();
        let publisher = PkarrNode::with_client(unreachable_dht_client(), keypair.clone());
        plain_http(&publisher);
        publisher.set_relays(vec![PkarrRelay { url: url.clone(), node_id: None }]);
        let record = PkarrRecord { addrs: vec!["[2001:db8::7]:52777".into()], ..Default::default() };
        for _ in 0..DHT_FAILURES_BEFORE_RELAYS - 1 {
            assert!(publisher.publish(&record).await.is_err());
            assert!(!publisher.via_relays());
        }
        assert_eq!(hits.load(Ordering::Relaxed), 0, "no relay while the DHT is still tried");
        publisher.publish(&record).await.unwrap();
        assert!(publisher.via_relays());

        let resolver = PkarrNode::with_client(unreachable_dht_client(), Keypair::random());
        plain_http(&resolver);
        resolver.set_relays(vec![PkarrRelay { url, node_id: None }]);
        resolver.note_dht_reachable(false);
        let resolved = resolver.resolve(&keypair.to_uri_string()).await.unwrap();
        assert_eq!(resolved.record.addrs, vec!["[2001:db8::7]:52777"]);

        // The DHT answers again: back to it.
        resolver.note_dht_reachable(true);
        assert!(!resolver.via_relays());
    }

    /// A machine the DHT answers never contacts a relay, and without a relay
    /// a failing DHT stays the DHT: there is nothing built in to turn to.
    #[tokio::test]
    async fn the_dht_is_used_alone_while_it_answers_or_while_no_relay_is_known() {
        let testnet = mainline::Testnet::builder(5).build().unwrap();
        let client = || {
            let mut builder = Client::builder();
            builder
                .no_default_network()
                .bootstrap(&testnet.bootstrap)
                .dht(|dht| {
                    dht.bind_address = Some(std::net::Ipv4Addr::LOCALHOST);
                    dht
                })
                .dht_request_timeout(std::time::Duration::from_millis(500));
            builder.build().unwrap()
        };
        let (url, hits) = loopback_relay().await;
        let node = PkarrNode::with_client(client(), Keypair::random());
        plain_http(&node);
        node.set_relays(vec![PkarrRelay { url, node_id: None }]);
        node.publish(&PkarrRecord::default()).await.unwrap();
        assert!(!node.via_relays());
        assert_eq!(hits.load(Ordering::Relaxed), 0);

        let alone = PkarrNode::with_client(unreachable_dht_client(), Keypair::random());
        for _ in 0..DHT_FAILURES_BEFORE_RELAYS + 1 {
            assert!(alone.publish(&PkarrRecord::default()).await.is_err());
        }
        assert!(!alone.via_relays());
    }

    #[test]
    fn a_relay_list_keeps_only_usable_urls_once() {
        let node = PkarrNode::with_client(unreachable_dht_client(), Keypair::random());
        node.set_relays(vec![
            PkarrRelay { url: "https://a.example/api/public/pkarr".into(), node_id: None },
            PkarrRelay { url: "https://a.example/api/public/pkarr".into(), node_id: None },
            PkarrRelay { url: "ftp://b.example/".into(), node_id: None },
            PkarrRelay { url: "https://c.example/?q=1".into(), node_id: None },
        ]);
        assert_eq!(node.relays().len(), 1);
        assert_eq!(
            relay_key_url("https://a.example/api/public/pkarr/", "abc").unwrap().as_str(),
            "https://a.example/api/public/pkarr/abc"
        );
    }

    #[test]
    fn the_payload_carries_addresses_and_relay_urls() {
        let record = PkarrRecord {
            addrs: vec!["203.0.113.7:52777".into()],
            relays: vec!["https://relay.example.org/".into(), "pk:not-a-url".into()],
            gateway_port: Some(8080),
            inference_port: None,
            is_relay: false,
            geo_label: None,
        };
        let json = TxtPayload::from_record(&record).to_bounded_json().unwrap();
        let decoded: TxtPayload = serde_json::from_str(&json).unwrap();
        let back = decoded.into_record();
        assert_eq!(back.addrs, vec!["203.0.113.7:52777"]);
        assert_eq!(back.relays, vec!["https://relay.example.org/"]);
        assert_eq!(back.gateway_port, Some(8080));
    }

    #[test]
    fn an_oversized_record_is_trimmed_to_fit_the_packet() {
        let long = "[2001:db8:ffff:ffff:ffff:ffff:ffff:ffff]:52777".to_string();
        let record = PkarrRecord {
            addrs: vec![long; 20],
            relays: (0..10)
                .map(|i| format!("https://relay-{i}-{}.example.org/", "x".repeat(60)))
                .collect(),
            geo_label: Some("x".repeat(200)),
            ..Default::default()
        };
        let json = TxtPayload::from_record(&record).to_bounded_json().unwrap();
        assert!(json.len() <= MAX_PAYLOAD_BYTES);
        let decoded: TxtPayload = serde_json::from_str(&json).unwrap();
        assert!(!decoded.a.is_empty());
    }

    #[test]
    fn endpoint_id_and_pkarr_uri_name_the_same_key() {
        let keypair = Keypair::random();
        let id = endpoint_id_from_uri(&keypair.to_uri_string()).unwrap();
        assert_eq!(uri_from_endpoint_id(&id), keypair.to_uri_string());
        assert_eq!(id.as_bytes(), keypair.public_key().as_bytes());
    }

    #[test]
    fn the_dial_address_holds_direct_routes_and_relays() {
        let key = Keypair::random();
        let peer = ResolvedPeer {
            endpoint_id: endpoint_id_from_uri(&key.to_uri_string()).unwrap(),
            record: PkarrRecord {
                addrs: vec!["203.0.113.7:52777".into()],
                relays: vec!["https://relay.example.org/".into()],
                ..Default::default()
            },
        };
        let addr = dial_addr(&peer);
        assert_eq!(addr.id, peer.endpoint_id);
        assert_eq!(addr.ip_addrs().count(), 1);
        assert_eq!(addr.relay_urls().count(), 1);
    }

    #[test]
    fn authority_public_key_derives_the_pkarr_uri() {
        let keypair = Keypair::random();
        let authority = hex::encode(keypair.public_key().as_bytes());
        let derived = PkarrNode::public_key_uri_from_hex(&authority).unwrap();

        assert_eq!(derived, keypair.to_uri_string());
    }

    #[tokio::test]
    async fn a_public_record_published_by_one_client_is_resolved_by_another() {
        let testnet = mainline::Testnet::builder(5).build().unwrap();
        let client = || {
            let mut builder = Client::builder();
            builder
                .no_default_network()
                .bootstrap(&testnet.bootstrap)
                .dht(|dht| {
                    dht.bind_address = Some(std::net::Ipv4Addr::LOCALHOST);
                    dht
                })
                .dht_request_timeout(std::time::Duration::from_millis(500));
            builder.build().unwrap()
        };
        let keypair = Keypair::random();
        let publisher = PkarrNode::with_client(client(), keypair.clone());
        let resolver = PkarrNode::with_client(client(), Keypair::random());

        publisher
            .publish(&PkarrRecord {
                addrs: vec!["[2001:db8::1]:52777".into()],
                relays: vec!["https://relay.example.org/".into()],
                gateway_port: Some(8080),
                geo_label: Some("com.br.curitiba.public-network".into()),
                ..Default::default()
            })
            .await
            .unwrap();

        let authority = hex::encode(keypair.public_key().as_bytes());
        let resolved = resolver.resolve_public_peer(&authority).await.unwrap();
        assert_eq!(resolved.record.addrs, vec!["[2001:db8::1]:52777"]);
        assert_eq!(resolved.record.gateway_port, Some(8080));
        assert_eq!(
            resolved.record.geo_label.as_deref(),
            Some("com.br.curitiba.public-network")
        );

        let dial = resolver
            .resolve_dial_addr(&keypair.to_uri_string())
            .await
            .unwrap();
        assert_eq!(dial.ip_addrs().count(), 1);
        assert_eq!(dial.relay_urls().count(), 1);
    }

    /// A node turning direct-only empties its record: a resolver that never
    /// saw the old one finds nothing, so the machine the record used to point
    /// at stops being dialable by key (spec 2026-11-15).
    #[tokio::test]
    async fn a_retired_record_leaves_nothing_to_resolve() {
        let testnet = mainline::Testnet::builder(5).build().unwrap();
        let client = || {
            let mut builder = Client::builder();
            builder
                .no_default_network()
                .bootstrap(&testnet.bootstrap)
                .dht(|dht| {
                    dht.bind_address = Some(std::net::Ipv4Addr::LOCALHOST);
                    dht
                })
                .dht_request_timeout(std::time::Duration::from_millis(500));
            builder.build().unwrap()
        };
        let keypair = Keypair::random();
        let publisher = PkarrNode::with_client(client(), keypair.clone());
        publisher
            .publish(&PkarrRecord {
                addrs: vec!["[2001:db8::1]:52777".into()],
                gateway_port: Some(8080),
                ..Default::default()
            })
            .await
            .unwrap();
        publisher.retire_record().await.unwrap();

        // A resolver that never saw the first record: the retired packet is
        // the only one its cache can hold.
        let resolver = PkarrNode::with_client(client(), Keypair::random());
        let authority = hex::encode(keypair.public_key().as_bytes());
        for _ in 0..20 {
            if resolver.resolve_public_peer(&authority).await.is_none() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        panic!("the retired record stayed resolvable");
    }
}
