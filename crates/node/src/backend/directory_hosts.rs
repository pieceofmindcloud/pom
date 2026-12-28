//! Public directory hosts (spec `2026-12-13-directory-without-gossip-design.md`,
//! part B, phase 3).
//!
//! A directory host keeps the signed public network records it learns and
//! answers `GET /api/public/directory/records` for anyone - the replica role,
//! taken on by a machine instead of being a URL someone configured. Hosts
//! find each other through a rendezvous on the Mainline DHT (`announce_peer`
//! / `get_peers` under `SHA1("<slug>-directory/1")`, IPv4 only, see the
//! spec's "IPv4 only"), through the hosts they list
//! (`GET /api/public/directory/hosts`, each named by its pkarr key) and
//! through the seeds, and keep in step by digest every 10 min
//! (`GET /api/public/directory/digest`, then only the newer records). No
//! record is trusted for coming from a host: every one is validated as the
//! replicas' are.
//!
//! Whether this machine hosts is its operator's choice
//! (`Config.directory_host`, `--directory-host`): `on` (the default) hosts
//! whenever this machine is an admin of a public network the internet
//! reaches, and stops by itself while that does not hold. What a host serves
//! is a second choice, each part on its own (`Config.directory_services`,
//! `Service`): the records, the host list and the pkarr relay. A machine
//! that does not host - `off`, `on` while its condition does not hold, or
//! every part switched off - answers only its own network's record and takes none, and a host
//! serves none of the parts switched off. Only a host serving the records or
//! the host list, reached from the internet over IPv4, announces on the
//! rendezvous.

use crate::config::{DirectoryHostMode, DirectoryServices};
use crate::gateway::GatewayState;
use crate::public_directory::SignedPublicDirectoryRecord;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tracing::{debug, info};

/// How often a host compares digests with other hosts.
pub(crate) const SYNC_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// How often a reachable host announces itself on the rendezvous: DHT nodes
/// keep an announce for about this long.
const ANNOUNCE_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// The least time between two lookups a listing triggers on a machine that
/// does not host.
const LOOKUP_INTERVAL: Duration = Duration::from_secs(60);
/// How many hosts a principal pushes its record to.
pub(crate) const PUSH_HOSTS: usize = 3;
/// How many hosts one lookup asks.
const LOOKUP_HOSTS: usize = 2;
/// How many hosts this machine remembers, and how many one answer may name.
const HOSTS_MAX: usize = 64;
const HOSTS_PER_ANSWER: usize = 32;
const ADDRS_PER_HOST: usize = 8;
/// A host not heard from for this long is no longer listed.
const HOST_FRESH_SECS: i64 = 60 * 60;
/// A host that failed or answered garbage is left alone this long.
const HOST_SKIP_SECS: i64 = 30 * 60;
/// How many records one digest comparison fetches at most.
const FETCH_MAX: usize = 256;
/// How many publishers this machine never saw one digest comparison takes
/// from a host; the updates of the ones it holds are not counted.
const NEW_PUBLISHERS_PER_SYNC: usize = 32;
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

// ── The operator's choice ────────────────────────────────────────────────────

fn cli_override() -> &'static OnceLock<DirectoryHostMode> {
    static CLI: OnceLock<DirectoryHostMode> = OnceLock::new();
    &CLI
}

/// `--directory-host` for this run: the screen shows the choice locked.
pub(crate) fn set_cli_override(mode: DirectoryHostMode) {
    let _ = cli_override().set(mode);
}

/// The mode in force, the one saved, and whether the command line fixed it.
pub(crate) async fn mode_of(state: &GatewayState) -> (DirectoryHostMode, DirectoryHostMode, bool) {
    let saved = state.auth.read().await.directory_host;
    match cli_override().get() {
        Some(fixed) => (*fixed, saved, true),
        None => (saved, saved, false),
    }
}

fn reachable(state: &GatewayState) -> bool {
    state.network.relay_gate().status().reachable
}

/// Whether this machine is an admin of a public network
/// (`registry::is_public_admin`): the public roles count only then - or on
/// a machine started with `--public-roles` (`RelayGate::public_roles`).
pub(crate) async fn public_admin(state: &GatewayState) -> bool {
    state.network.relay_gate().public_roles()
        || (state.network.self_is_admin()
        && state.auth.read().await.network.listing == crate::config::NetworkListing::Public)
        || crate::registry::is_public_admin(&state.network).await
}

/// Whether the mode's condition holds: `on` on an admin of a public
/// network the internet reaches. Unreachable, a host would announce nothing
/// and only answer who already knows its address.
async fn mode_allows(state: &GatewayState) -> bool {
    match mode_of(state).await.0 {
        DirectoryHostMode::Off => false,
        DirectoryHostMode::On => reachable(state) && public_admin(state).await,
    }
}

/// The parts the operator left on (`Config.directory_services`).
pub(crate) async fn services_of(state: &GatewayState) -> DirectoryServices {
    state.auth.read().await.directory_services
}

/// Whether this machine is a host: the mode's condition holds and at least
/// one part is on. A machine that does not host serves nothing for other
/// networks: its own record only, no digest, no host list, no pkarr relay.
pub(crate) async fn hosting(state: &GatewayState) -> bool {
    services_of(state).await.any() && mode_allows(state).await
}

/// One part of hosting, switched on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Service {
    /// Other networks' records: `GET` beyond the own one, `POST`, the
    /// digest, and the sync that keeps them.
    Records,
    /// `GET /api/public/directory/hosts`.
    Hosts,
    /// `GET`/`PUT /api/public/pkarr/:key` and the relay URLs it lists.
    PkarrRelay,
}

/// Whether this machine serves `service` now: it hosts and that part is on.
pub(crate) async fn serves(state: &GatewayState, service: Service) -> bool {
    let services = services_of(state).await;
    let on = match service {
        Service::Records => services.records,
        Service::Hosts => services.hosts,
        Service::PkarrRelay => services.pkarr_relay,
    };
    on && mode_allows(state).await
}

/// Whether this host announces itself on the rendezvous: only one serving
/// the records or the host list - the two a machine the rendezvous names is
/// asked for - and only one the internet reaches over IPv4 - the DHT records
/// the IPv4 the announce came from, which behind NAT nobody can dial even
/// when an IPv6 reaches the machine - and never one with iroh off (it
/// publishes no key).
async fn announces(state: &GatewayState) -> bool {
    let services = services_of(state).await;
    (services.records || services.hosts)
        && mode_allows(state).await
        && state.network.relay_gate().reachable_v4()
        && !state.network.is_direct_only()
}

// ── Known hosts ──────────────────────────────────────────────────────────────

/// One directory host, as `GET /api/public/directory/hosts` lists it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct HostEntry {
    /// The host's pkarr key (`pk:...`): resolved, it gives every address the
    /// host publishes, and the host must prove it on the connection. Empty
    /// for a host only the rendezvous named.
    #[serde(default)]
    pub pkarr_key: String,
    /// IP addresses, a hint for a client that cannot resolve the key.
    #[serde(default)]
    pub addrs: Vec<String>,
    pub gateway_port: u16,
    /// Unix seconds this machine last synced with it.
    #[serde(default)]
    pub seen_at: i64,
    /// The pkarr relay URLs the host serves (network privacy spec, 6.4), for
    /// a machine the DHT does not answer. Empty on a host that offers none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pkarr_relays: Vec<String>,
    /// Whether the host serves other networks' records, so a principal
    /// pushes to it and a sync asks it for a digest. A host only the
    /// rendezvous or a seed named is assumed to.
    #[serde(default = "serves_records_unless_told")]
    pub records: bool,
}

fn serves_records_unless_told() -> bool {
    true
}

impl Default for HostEntry {
    fn default() -> Self {
        Self {
            pkarr_key: String::new(),
            addrs: Vec::new(),
            gateway_port: 0,
            seen_at: 0,
            pkarr_relays: Vec::new(),
            records: true,
        }
    }
}

impl HostEntry {
    /// Where the host answers, for the screen: its first public address.
    fn address(&self) -> Option<String> {
        self.addrs.first().map(|addr| {
            if addr.contains(':') {
                format!("[{addr}]:{}", self.gateway_port)
            } else {
                format!("{addr}:{}", self.gateway_port)
            }
        })
    }

    fn id(&self) -> String {
        if !self.pkarr_key.is_empty() {
            return self.pkarr_key.clone();
        }
        format!("{}:{}", self.addrs.first().map(String::as_str).unwrap_or(""), self.gateway_port)
    }

    /// The entry with what does not parse taken out, or `None` when nothing
    /// usable is left.
    fn sanitized(mut self) -> Option<Self> {
        if !self.pkarr_key.is_empty() && pubkey_hex_of(&self.pkarr_key).is_none() {
            return None;
        }
        // Only addresses the internet reaches: an entry comes from the DHT or
        // from another host's list, and anyone may write either, so a
        // loopback, LAN or metadata address would have this machine probe
        // and post into its own network on a stranger's word.
        self.addrs.retain(|addr| is_dialable(addr));
        self.addrs.truncate(ADDRS_PER_HOST);
        self.pkarr_relays.retain(|url| crate::pkarr_node::relay_base(url).is_some());
        self.pkarr_relays.truncate(ADDRS_PER_HOST);
        if self.gateway_port == 0 || (self.pkarr_key.is_empty() && self.addrs.is_empty()) {
            return None;
        }
        Some(self)
    }
}

/// Whether `addr` is an IP address the internet reaches
/// (`crate::public_ip::is_public`).
fn is_dialable(addr: &str) -> bool {
    addr.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok_and(crate::public_ip::is_public)
}

#[derive(Debug, Clone)]
struct Known {
    entry: HostEntry,
    skip_until: i64,
}

fn known() -> &'static Mutex<HashMap<String, Known>> {
    static KNOWN: OnceLock<Mutex<HashMap<String, Known>>> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Remembers `entry`, keeping the newer of two copies; a keyed entry
/// replaces the address-only one the rendezvous gave for the same host.
fn learn(entry: HostEntry) {
    let Some(entry) = entry.sanitized() else {
        return;
    };
    let mut known = known().lock().expect("hosts lock");
    if !entry.pkarr_key.is_empty() {
        let bare: Vec<String> = known
            .iter()
            .filter(|(_, k)| {
                k.entry.pkarr_key.is_empty()
                    && k.entry.gateway_port == entry.gateway_port
                    && k.entry.addrs.iter().any(|a| entry.addrs.contains(a))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in bare {
            known.remove(&id);
        }
    }
    let id = entry.id();
    match known.get_mut(&id) {
        Some(existing) => {
            if entry.seen_at >= existing.entry.seen_at {
                existing.entry = entry;
            }
        }
        None => {
            if known.len() >= HOSTS_MAX {
                let oldest = known
                    .iter()
                    .min_by_key(|(_, k)| k.entry.seen_at)
                    .map(|(id, _)| id.clone());
                if let Some(oldest) = oldest {
                    known.remove(&oldest);
                }
            }
            known.insert(id, Known { entry, skip_until: 0 });
        }
    }
}

fn mark(id: &str, ok: bool) {
    if let Some(entry) = known().lock().expect("hosts lock").get_mut(id) {
        if ok {
            entry.entry.seen_at = now_secs();
            entry.skip_until = 0;
        } else {
            entry.skip_until = now_secs() + HOST_SKIP_SECS;
        }
    }
}

/// Hosts worth asking now, the ones heard from most recently first and the
/// keyed ones before the address-only ones.
fn candidates(limit: usize) -> Vec<HostEntry> {
    let now = now_secs();
    let mut hosts: Vec<HostEntry> = known()
        .lock()
        .expect("hosts lock")
        .values()
        .filter(|k| k.skip_until <= now)
        .map(|k| k.entry.clone())
        .collect();
    hosts.sort_by_key(|h| (h.pkarr_key.is_empty(), std::cmp::Reverse(h.seen_at)));
    hosts.truncate(limit);
    hosts
}

/// How many hosts this machine knows.
pub(crate) fn known_count() -> usize {
    known().lock().expect("hosts lock").len()
}

/// The hex public key a `pk:` key names.
fn pubkey_hex_of(key: &str) -> Option<String> {
    let key: pkarr::PublicKey = key.try_into().ok()?;
    Some(hex::encode(key.as_bytes()))
}

// ── Proven publishers ────────────────────────────────────────────────────────

/// How long a publisher whose lobby answered counts as proven.
const PROOF_TTL_SECS: i64 = 24 * 60 * 60;
/// How many held records a host asks about per sync round.
const PROBES_PER_ROUND: usize = 8;
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// The `local_settings` key the proofs are kept under, so a restart does
/// not drop every live network back to unproven for a day of probing.
const PROOFS_KEY: &str = "directory_publisher_proofs";

/// When each publisher's lobby last answered this machine, by hex key.
fn proofs() -> &'static Mutex<HashMap<String, i64>> {
    static PROOFS: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    PROOFS.get_or_init(Default::default)
}

/// A proof was taken since the last save.
static PROOFS_DIRTY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn record_proof(publisher: &str) {
    let now = now_secs();
    let mut proofs = proofs().lock().expect("proofs lock");
    if proofs.len() >= crate::public_directory::PUBLIC_DIRECTORY_MAX_RECORDS * 2 {
        proofs.retain(|_, at| now.saturating_sub(*at) < PROOF_TTL_SECS);
    }
    proofs.insert(publisher.to_string(), now);
    PROOFS_DIRTY.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Takes back the proofs saved before a restart that are still fresh,
/// keeping the newer time where this run already has one.
fn restore_proofs(state: &GatewayState) {
    let saved: HashMap<String, i64> = state
        .database
        .local_setting_json(PROOFS_KEY)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let now = now_secs();
    let mut proofs = proofs().lock().expect("proofs lock");
    for (publisher, at) in saved {
        if now.saturating_sub(at) < PROOF_TTL_SECS && at <= now {
            let held = proofs.entry(publisher).or_insert(at);
            *held = (*held).max(at);
        }
    }
}

/// Saves the fresh proofs when one was taken since the last save.
fn save_proofs(state: &GatewayState) {
    if PROOFS_DIRTY.swap(false, std::sync::atomic::Ordering::Relaxed) && !save_proofs_now(state) {
        PROOFS_DIRTY.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn save_proofs_now(state: &GatewayState) -> bool {
    let now = now_secs();
    let fresh: HashMap<String, i64> = proofs()
        .lock()
        .expect("proofs lock")
        .iter()
        .filter(|(_, at)| now.saturating_sub(**at) < PROOF_TTL_SECS)
        .map(|(publisher, at)| (publisher.clone(), *at))
        .collect();
    match state.database.save_local_setting(PROOFS_KEY, &fresh) {
        Ok(()) => true,
        Err(error) => {
            debug!("publisher proofs not saved: {error:#}");
            false
        }
    }
}

/// What this machine knows of a record's publisher (`public_directory::Trust`):
/// its own network, a lobby that answered within `PROOF_TTL_SECS`, or nothing.
pub(crate) fn trust_of(own_publisher: &str, publisher: &str) -> crate::public_directory::Trust {
    use crate::public_directory::Trust;
    if publisher == own_publisher {
        return Trust::Own;
    }
    let proven = proofs()
        .lock()
        .expect("proofs lock")
        .get(publisher)
        .is_some_and(|at| now_secs().saturating_sub(*at) < PROOF_TTL_SECS);
    if proven {
        Trust::Proven
    } else {
        Trust::Unproven
    }
}

/// Asks the publisher's lobby to describe its network. Any answer proves the
/// key belongs to a running node, since the lobby is reached by that key's
/// endpoint id: a key someone made up only to sign records never answers.
pub(crate) async fn probe_publisher(publisher: &str) -> bool {
    if cfg!(test) {
        return false;
    }
    let Some(key) = crate::pkarr_node::PkarrNode::public_key_uri_from_hex(publisher) else {
        return false;
    };
    let Ok(client) = crate::network_lobby::client().await else {
        return false;
    };
    let answered = matches!(
        tokio::time::timeout(
            PROBE_TIMEOUT,
            client.request(&key, crate::network_lobby::LobbyRequest::Describe)
        )
        .await,
        Ok(Ok(_))
    );
    if answered {
        record_proof(publisher);
    }
    answered
}

/// Probes up to `PROBES_PER_ROUND` held publishers with no fresh proof, the
/// ones never proven first, so the records of live networks outrank made-up
/// ones by the time the cache fills.
async fn probe_held_publishers(state: &GatewayState) {
    let own = crate::gateway::own_publisher(state);
    let now = now_secs();
    let held = crate::gateway::held_directory_records(state).await;
    let mut due: Vec<(i64, String)> = {
        let proofs = proofs().lock().expect("proofs lock");
        held.into_iter()
            .map(|record| record.publisher_pubkey)
            .filter(|publisher| *publisher != own)
            .filter_map(|publisher| {
                let at = proofs.get(&publisher).copied().unwrap_or(0);
                (now.saturating_sub(at) >= PROOF_TTL_SECS).then_some((at, publisher))
            })
            .collect()
    };
    due.sort();
    due.dedup();
    for (_, publisher) in due.into_iter().take(PROBES_PER_ROUND) {
        probe_publisher(&publisher).await;
    }
}

// ── The record ingress budget ────────────────────────────────────────────────

/// What one source may post to `POST /api/public/directory/records`: a
/// principal pushes its record on change and re-signs it every couple of
/// days, so a handful a minute is far above an honest caller.
const INGRESS_BURST: f64 = 10.0;
const INGRESS_PER_MINUTE: f64 = 6.0;
/// What one IPv4 /24 or IPv6 /48 may post together, so a flood cannot
/// multiply its budget by walking the addresses of one block.
const INGRESS_BLOCK_BURST: f64 = 30.0;
const INGRESS_BLOCK_PER_MINUTE: f64 = 20.0;
const INGRESS_SOURCES_CAP: usize = 10_000;

struct Ingress {
    by_source: crate::rate_budget::RateBudget<std::net::IpAddr>,
    by_block: crate::rate_budget::RateBudget<std::net::IpAddr>,
}

impl Ingress {
    fn new() -> Self {
        Self {
            by_source: crate::rate_budget::RateBudget::new(
                INGRESS_BURST,
                INGRESS_PER_MINUTE,
                INGRESS_SOURCES_CAP,
            ),
            by_block: crate::rate_budget::RateBudget::new(
                INGRESS_BLOCK_BURST,
                INGRESS_BLOCK_PER_MINUTE,
                INGRESS_SOURCES_CAP,
            ),
        }
    }

    /// Takes a token from the source and one from its block, only when
    /// both have one.
    fn admit(&mut self, ip: std::net::IpAddr, now: Instant) -> bool {
        let block = crate::rate_budget::source_block(ip);
        if !self.by_source.has_token(&ip, now) || !self.by_block.has_token(&block, now) {
            return false;
        }
        self.by_source.admit(ip, now) && self.by_block.admit(block, now)
    }
}

/// Whether a record posted from `ip` is within the ingress budget. Behind
/// a reverse proxy every caller is the proxy's address and shares one
/// budget.
pub(crate) fn admit_record_post(ip: std::net::IpAddr) -> bool {
    // The route tests post from one address in one process; `Ingress` has
    // its own tests.
    if cfg!(test) {
        return true;
    }
    static INGRESS: OnceLock<Mutex<Ingress>> = OnceLock::new();
    INGRESS
        .get_or_init(|| Mutex::new(Ingress::new()))
        .lock()
        .expect("ingress lock")
        .admit(ip, Instant::now())
}

// ── The rendezvous ───────────────────────────────────────────────────────────

/// The rendezvous info hash: `SHA1("<slug>-directory/1")`.
pub(crate) fn rendezvous_hash() -> [u8; 20] {
    let label = format!("{}-directory/1", crate::brand::slug());
    sha1_smol::Sha1::from(label.as_bytes()).digest().bytes()
}

/// The DHT client of the rendezvous: the process's shared one.
fn dht() -> Option<mainline::async_dht::AsyncDht> {
    crate::pkarr_node::shared_dht()
}

async fn announce_on_rendezvous(port: u16) {
    let Some(dht) = dht() else {
        return;
    };
    match tokio::time::timeout(
        Duration::from_secs(60),
        dht.announce_peer(mainline::Id::from(rendezvous_hash()), Some(port)),
    )
    .await
    {
        Ok(Ok(_)) => {
            info!("directory: announced on the rendezvous (port {port})");
            crate::discovery_log::directory_announced(None);
        }
        Ok(Err(error)) => {
            debug!("directory: rendezvous announce failed: {error}");
            crate::discovery_log::directory_announced(Some(&error.to_string()));
        }
        Err(_) => {
            debug!("directory: rendezvous announce timed out");
            crate::discovery_log::directory_announced(Some("timed out"));
        }
    }
}

/// Hosts the rendezvous names now, remembered as address-only entries.
async fn discover_on_rendezvous(own_port: u16, own_addrs: &[String]) {
    use futures::StreamExt;
    let Some(dht) = dht() else {
        return;
    };
    let mut stream = dht.get_peers(mainline::Id::from(rendezvous_hash()));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut found = 0usize;
    while found < HOSTS_PER_ANSWER {
        let Ok(Some(batch)) = tokio::time::timeout_at(deadline, stream.next()).await else {
            break;
        };
        for addr in batch {
            let ip = addr.ip().to_string();
            if addr.port() == own_port && own_addrs.contains(&ip) {
                continue;
            }
            learn(HostEntry {
                pkarr_key: String::new(),
                addrs: vec![ip],
                gateway_port: addr.port(),
                seen_at: 0,
                pkarr_relays: Vec::new(),
                records: true,
            });
            found += 1;
        }
    }
    debug!("directory: the rendezvous named {found} host(s)");
}

/// This machine's own pkarr key, when it publishes one.
fn own_key(state: &GatewayState) -> Option<String> {
    state
        .pkarr_publisher
        .as_ref()
        .map(|publisher| publisher.node().public_key_uri())
}

/// Drops this machine from the hosts it knows. A built-in seed is itself
/// one of the project's hosts, and every host lists itself: without this a
/// seed would sync with itself and list itself twice.
fn forget_self(state: &GatewayState) {
    if let Some(own) = own_key(state) {
        known().lock().expect("hosts lock").retain(|_, k| k.entry.pkarr_key != own);
    }
}

/// The built-in and configured seeds, by pkarr key: the floor when the DHT
/// is blocked or empty, and the only way in without IPv4. Never `own`.
fn learn_seeds(own: Option<&str>) {
    for key in crate::network_lobby::default_directory_relays() {
        if own == Some(key.as_str()) {
            continue;
        }
        let already = known().lock().expect("hosts lock").contains_key(&key);
        if already {
            continue;
        }
        // The port comes from the key's record at dial time; any non-zero
        // placeholder keeps the entry.
        learn(HostEntry {
            pkarr_key: key,
            addrs: Vec::new(),
            gateway_port: 1,
            seen_at: 0,
            pkarr_relays: Vec::new(),
            records: true,
        });
    }
}

/// The pkarr relays of the keyed hosts this machine knows, each pinned to
/// its host's node id, newest seen first.
pub(crate) fn known_pkarr_relays() -> Vec<crate::pkarr_node::PkarrRelay> {
    let mut hosts: Vec<HostEntry> = known()
        .lock()
        .expect("hosts lock")
        .values()
        .map(|known| known.entry.clone())
        .filter(|entry| !entry.pkarr_key.is_empty() && !entry.pkarr_relays.is_empty())
        .collect();
    hosts.sort_by_key(|entry| std::cmp::Reverse(entry.seen_at));
    hosts
        .into_iter()
        .filter_map(|entry| {
            let pubkey = pubkey_hex_of(&entry.pkarr_key)?;
            let node_id = metering_core::node_id_of_pubkey_hex(&pubkey)?;
            Some(
                entry
                    .pkarr_relays
                    .into_iter()
                    .map(move |url| crate::pkarr_node::PkarrRelay { url, node_id: Some(node_id.clone()) }),
            )
        })
        .flatten()
        .collect()
}

/// The pkarr relay URLs this machine serves (`backend/pkarr_relays.rs`),
/// for its members' feeds and its own host entry: one per public address,
/// while it serves the pkarr relay and the DHT answers it, and only when it has a public IPv6
/// address - the machines a pkarr relay exists for are mostly IPv6-only
/// (network privacy spec, 6.4). Without one it hosts the directory and lists
/// no relay.
pub(crate) async fn own_pkarr_relays(state: &GatewayState) -> Vec<String> {
    let Some(publisher) = state.pkarr_publisher.as_ref() else {
        return Vec::new();
    };
    if !serves(state, Service::PkarrRelay).await || publisher.node().via_relays() {
        return Vec::new();
    }
    let mut ips: Vec<std::net::IpAddr> = state
        .network
        .self_addr_candidates()
        .iter()
        .filter_map(|a| a.parse::<std::net::SocketAddr>().ok())
        .map(|a| a.ip())
        .filter(looks_public)
        .collect();
    ips.sort_by_key(|ip| !ip.is_ipv6());
    ips.dedup();
    pkarr_relay_urls(&ips, state.gateway_port, state.peer_http.tls_enabled())
}

/// The relay URL of each address, IPv6 first; none without an IPv6 one.
fn pkarr_relay_urls(ips: &[std::net::IpAddr], port: u16, tls: bool) -> Vec<String> {
    if !ips.iter().any(|ip| ip.is_ipv6()) {
        return Vec::new();
    }
    ips.iter()
        .take(ADDRS_PER_HOST)
        .map(|ip| {
            format!(
                "{}{}",
                crate::peer_client::peer_base_url(&ip.to_string(), port, tls),
                crate::pkarr_relays::RELAY_PATH
            )
        })
        .collect()
}

// ── Talking to a host ────────────────────────────────────────────────────────

/// Where to reach `host` and the client to use: a keyed host through its
/// resolved record and a client pinned to its key, an address-only one
/// through its addresses and a client that checks no key (what it answers is
/// validated anyway).
async fn dial(state: &GatewayState, host: &HostEntry) -> Option<(reqwest::Client, Vec<String>)> {
    let tls = state.peer_http.tls_enabled();
    let mut hosts: Vec<String> = Vec::new();
    let mut port = host.gateway_port;
    let client = if host.pkarr_key.is_empty() {
        state.peer_http.probe().ok()?
    } else {
        let pubkey = pubkey_hex_of(&host.pkarr_key)?;
        if let Some(publisher) = state.pkarr_publisher.as_ref() {
            if let Some(resolved) = publisher.node().resolve(&host.pkarr_key).await {
                if let Some(gateway) = resolved.record.gateway_port {
                    port = gateway;
                }
                hosts.extend(
                    resolved
                        .record
                        .addrs
                        .iter()
                        .filter_map(|a| crate::gateway::endpoint_addr_host(a))
                        .filter(|host| is_dialable(host)),
                );
            }
        }
        let node_id = metering_core::node_id_of_pubkey_hex(&pubkey)?;
        state.peer_http.for_peer(&node_id).ok()?
    };
    for addr in &host.addrs {
        if !hosts.contains(addr) {
            hosts.push(addr.clone());
        }
    }
    if port <= 1 || hosts.is_empty() {
        return None;
    }
    let bases = hosts
        .iter()
        .map(|h| crate::peer_client::peer_base_url(h, port, tls))
        .collect();
    Some((client, bases))
}

/// `GET <path>` on the first base that answers, as `T`.
async fn get_json<T: serde::de::DeserializeOwned>(
    client: &reqwest::Client,
    bases: &[String],
    path: &str,
) -> Option<(String, T)> {
    for base in bases {
        let Ok(response) = client.get(format!("{base}{path}")).timeout(CALL_TIMEOUT).send().await else {
            continue;
        };
        if !response.status().is_success() {
            continue;
        }
        if let Ok(value) = response.json::<T>().await {
            return Some((base.clone(), value));
        }
    }
    None
}

/// One record in a digest: who published it, for which network, and its
/// sequence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct DigestEntry {
    pub publisher: String,
    pub fingerprint: String,
    pub sequence: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct DigestResponse {
    pub version: u32,
    pub entries: Vec<DigestEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct HostsResponse {
    pub hosts: Vec<HostEntry>,
}

#[derive(Debug, Deserialize)]
struct RecordsResponse {
    version: u32,
    records: Vec<SignedPublicDirectoryRecord>,
}

/// The publishers whose record `theirs` holds newer than `ours`.
pub(crate) fn newer_on_their_side(ours: &[SignedPublicDirectoryRecord], theirs: &[DigestEntry]) -> Vec<String> {
    use rand::seq::SliceRandom;
    let held: HashMap<&str, u64> = ours
        .iter()
        .map(|record| (record.publisher_pubkey.as_str(), record.sequence))
        .collect();
    let mut updates: Vec<String> = Vec::new();
    let mut strangers: Vec<String> = Vec::new();
    for entry in theirs {
        match held.get(entry.publisher.as_str()) {
            Some(seq) if entry.sequence > *seq => updates.push(entry.publisher.clone()),
            Some(_) => {}
            None => strangers.push(entry.publisher.clone()),
        }
    }
    updates.sort();
    updates.dedup();
    strangers.sort();
    strangers.dedup();
    // A host may name any number of publishers this machine never saw: take
    // a few of them each round, picked at random so a host cannot choose
    // which, and let the rest come in later rounds or from other hosts.
    strangers.shuffle(&mut rand::thread_rng());
    strangers.truncate(NEW_PUBLISHERS_PER_SYNC);
    updates.extend(strangers);
    updates.truncate(FETCH_MAX);
    updates
}

/// Compares digests with `host`, takes what it holds newer, and learns the
/// hosts it lists. `true` when it answered either: a host may serve the
/// records or the host list alone.
async fn sync_with(state: &GatewayState, host: &HostEntry) -> (bool, usize) {
    let Some((client, bases)) = dial(state, host).await else {
        return (false, 0);
    };
    let mut answered = false;
    let mut taken = 0usize;
    let mut bases = bases;
    if host.records {
        if let Some((base, digest)) =
            get_json::<DigestResponse>(&client, &bases, "/api/public/directory/digest").await
        {
            if digest.version == crate::public_directory::PUBLIC_DIRECTORY_VERSION {
                answered = true;
                let ours = crate::gateway::held_directory_records(state).await;
                let wanted = newer_on_their_side(&ours, &digest.entries);
                if !wanted.is_empty() {
                    let path = format!("/api/public/directory/records?publishers={}", wanted.join(","));
                    if let Some((_, answer)) = get_json::<RecordsResponse>(&client, &[base.clone()], &path).await {
                        if answer.version == crate::public_directory::PUBLIC_DIRECTORY_VERSION {
                            let (_, learned) =
                                crate::gateway::merge_into_directory_cache(
                                    &state.database,
                                    &crate::gateway::own_publisher(state),
                                    answer.records,
                                );
                            if !learned.is_empty() {
                                debug!("directory: {} record(s) from a host", learned.len());
                            }
                            taken = learned.len();
                        }
                    }
                }
                bases = vec![base];
            }
        }
    }
    if let Some((_, listed)) = get_json::<HostsResponse>(&client, &bases, "/api/public/directory/hosts").await {
        answered = true;
        for entry in listed.hosts.into_iter().take(HOSTS_PER_ANSWER) {
            learn(HostEntry { seen_at: 0, ..entry });
        }
    }
    (answered, taken)
}

/// Syncs with up to `count` hosts. Asks the rendezvous first when fewer than
/// that are known.
pub(crate) async fn sync_round(state: &GatewayState, count: usize) {
    forget_self(state);
    learn_seeds(own_key(state).as_deref());
    if candidates(count).len() < count {
        let own = own_entry(state).await;
        discover_on_rendezvous(state.gateway_port, own.as_ref().map(|e| e.addrs.as_slice()).unwrap_or(&[])).await;
    }
    let mut round = Reach::default();
    for host in candidates(count) {
        let (ok, taken) = sync_with(state, &host).await;
        mark(&host.id(), ok);
        crate::discovery_log::directory_synced(&host.id(), host.address(), ok, taken);
        round.asked += 1;
        round.answered += usize::from(ok);
    }
    round.at = now_secs();
    *host_round().lock().expect("reach lock") = Some(round);
}

// ── Whether a listing reached a directory ────────────────────────────────────

/// How many directory sources one round asked and how many answered.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub(crate) struct Reach {
    pub asked: usize,
    pub answered: usize,
    /// Unix seconds.
    pub at: i64,
}

/// What the last listing of public networks reached
/// (`GET /api/ui/networks/directory-reach`): the directory hosts' last round
/// (`sync_round`, at most once a minute on a machine that is not a host)
/// and the directory relays the listing asked over the lobby. `reached` is
/// false when nothing answered and this machine is no host itself: the list
/// then holds only what it already knew, and a fresh machine's is empty.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub(crate) struct ListingReach {
    pub checked_at: i64,
    pub reached: bool,
    pub hosting: bool,
    /// `None` before the first round of the hosts.
    pub hosts: Option<Reach>,
    pub relays: Reach,
}

fn host_round() -> &'static Mutex<Option<Reach>> {
    static ROUND: Mutex<Option<Reach>> = Mutex::new(None);
    &ROUND
}

fn listing_reach() -> &'static Mutex<Option<ListingReach>> {
    static LAST: Mutex<Option<ListingReach>> = Mutex::new(None);
    &LAST
}

/// Records what a listing reached, given the directory relays it asked.
pub(crate) async fn note_listing(state: &GatewayState, relays: Reach) -> ListingReach {
    let hosting = hosting(state).await;
    let hosts = *host_round().lock().expect("reach lock");
    let reach = ListingReach {
        checked_at: now_secs(),
        reached: hosting
            || relays.answered > 0
            || hosts.is_some_and(|round| round.answered > 0),
        hosting,
        hosts,
        relays,
    };
    *listing_reach().lock().expect("reach lock") = Some(reach);
    reach
}

/// What the last listing reached, `None` before the first.
pub(crate) fn last_reach() -> Option<ListingReach> {
    *listing_reach().lock().expect("reach lock")
}

/// `GET /api/ui/networks/directory-reach` - `{reach}`, `null` before the
/// first listing.
pub(crate) async fn directory_reach(_auth: crate::auth::ConnectionAuth) -> Response {
    let reach = *listing_reach().lock().expect("reach lock");
    Json(json!({ "reach": reach })).into_response()
}

/// What a listing asks of the hosts on a machine that is not one: one round
/// with a couple of hosts, at most once a minute.
pub(crate) async fn lookup(state: &GatewayState) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().expect("lookup lock");
        if last.is_some_and(|at| at.elapsed() < LOOKUP_INTERVAL) {
            return;
        }
        *last = Some(Instant::now());
    }
    if cfg!(test) {
        return;
    }
    let _ = tokio::time::timeout(Duration::from_secs(15), sync_round(state, LOOKUP_HOSTS)).await;
}

/// Pushes `record` to up to `PUSH_HOSTS` hosts: on change, never on a timer.
pub(crate) async fn push(state: &GatewayState, record: &SignedPublicDirectoryRecord) {
    forget_self(state);
    learn_seeds(own_key(state).as_deref());
    let mut sent = 0usize;
    let mut took = Vec::new();
    for host in candidates(HOSTS_MAX) {
        if sent >= PUSH_HOSTS {
            break;
        }
        if !host.records {
            continue;
        }
        let Some((client, bases)) = dial(state, &host).await else {
            crate::discovery_log::directory_pushed(&host.id(), host.address(), false);
            continue;
        };
        let mut delivered = false;
        for base in &bases {
            let url = format!("{base}/api/public/directory/records");
            if let Ok(response) = client.post(url).json(record).timeout(CALL_TIMEOUT).send().await {
                if response.status().is_success() {
                    delivered = true;
                    break;
                }
            }
        }
        mark(&host.id(), delivered);
        crate::discovery_log::directory_pushed(&host.id(), host.address(), delivered);
        if delivered {
            sent += 1;
            took.push(host.id());
        }
    }
    crate::discovery_log::directory_push_done(took);
    debug!("directory: the record went to {sent} host(s)");
}

/// This machine as a host entry: its pkarr key and public addresses. `None`
/// with iroh off, which publishes no key.
async fn own_entry(state: &GatewayState) -> Option<HostEntry> {
    let publisher = state.pkarr_publisher.as_ref()?;
    if state.network.is_direct_only() {
        return None;
    }
    let mut addrs: Vec<String> = state
        .network
        .self_addr_candidates()
        .iter()
        .filter_map(|a| a.parse::<std::net::SocketAddr>().ok())
        .map(|a| a.ip())
        .filter(looks_public)
        .map(|ip| ip.to_string())
        .collect();
    addrs.dedup();
    addrs.truncate(ADDRS_PER_HOST);
    Some(HostEntry {
        pkarr_key: publisher.node().public_key_uri(),
        addrs,
        gateway_port: state.gateway_port,
        seen_at: now_secs(),
        pkarr_relays: own_pkarr_relays(state).await,
        records: serves(state, Service::Records).await,
    })
}

/// An address another machine on the internet could dial.
fn looks_public(ip: &std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            !(v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified()
                || v4.is_broadcast() || v4.is_documentation()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64))
        }
        std::net::IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            !(v6.is_loopback() || v6.is_unspecified() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80)
        }
    }
}

// ── The loop ─────────────────────────────────────────────────────────────────

/// Runs the host side: announce on the rendezvous every 30 min while
/// `announces`, and sync with other hosts every 10 min while serving the
/// records or the host list. Nothing while the machine serves neither.
pub(crate) fn spawn_directory_hosts(state: GatewayState) {
    tokio::spawn(async move {
        restore_proofs(&state);
        let mut last_announce: Option<Instant> = None;
        let mut last_sync: Option<Instant> = None;
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        ticker.tick().await;
        loop {
            ticker.tick().await;
            if state.network.is_detached() {
                continue;
            }
            if announces(&state).await {
                if last_announce.is_none_or(|at| at.elapsed() >= ANNOUNCE_INTERVAL) {
                    last_announce = Some(Instant::now());
                    announce_on_rendezvous(state.gateway_port).await;
                }
            } else {
                // Its DHT entry ages out in about 30 min.
                last_announce = None;
            }
            if serves(&state, Service::Records).await || serves(&state, Service::Hosts).await {
                if last_sync.is_none_or(|at| at.elapsed() >= SYNC_INTERVAL) {
                    last_sync = Some(Instant::now());
                    sync_round(&state, PUSH_HOSTS).await;
                    if serves(&state, Service::Records).await {
                        probe_held_publishers(&state).await;
                    }
                }
            } else {
                last_sync = None;
            }
            // A round's probes and a POST's probe alike are kept within a minute.
            save_proofs(&state);
        }
    });
}

// ── Routes ───────────────────────────────────────────────────────────────────

fn not_hosting() -> Response {
    (
        StatusCode::FORBIDDEN,
        Json(json!({ "error": "this machine does not host the public directory", "reason": "not_hosting" })),
    )
        .into_response()
}

/// `GET /api/public/directory/digest` - `{version, entries: [{publisher,
/// fingerprint, sequence}]}` for every record held, so another host fetches
/// only what it lacks.
pub(crate) async fn directory_digest(State(state): State<GatewayState>) -> Response {
    if !serves(&state, Service::Records).await {
        return not_hosting();
    }
    let entries = crate::gateway::held_directory_records(&state)
        .await
        .into_iter()
        .map(|record| DigestEntry {
            publisher: record.publisher_pubkey,
            fingerprint: record.network.fingerprint,
            sequence: record.sequence,
        })
        .collect();
    Json(DigestResponse {
        version: crate::public_directory::PUBLIC_DIRECTORY_VERSION,
        entries,
    })
    .into_response()
}

/// `GET /api/public/directory/hosts` - itself first, then the hosts this
/// machine synced with in the last hour, keyed ones only.
pub(crate) async fn directory_hosts(State(state): State<GatewayState>) -> Response {
    if !serves(&state, Service::Hosts).await {
        return not_hosting();
    }
    let mut hosts = Vec::new();
    if let Some(own) = own_entry(&state).await {
        hosts.push(own);
    }
    let now = now_secs();
    let own = own_key(&state);
    let mut listed: Vec<HostEntry> = known()
        .lock()
        .expect("hosts lock")
        .values()
        .map(|k| k.entry.clone())
        .filter(|e| !e.pkarr_key.is_empty() && now - e.seen_at <= HOST_FRESH_SECS)
        .filter(|e| own.as_deref() != Some(e.pkarr_key.as_str()))
        .collect();
    listed.sort_by_key(|e| std::cmp::Reverse(e.seen_at));
    hosts.extend(listed);
    hosts.truncate(HOSTS_PER_ANSWER);
    Json(HostsResponse { hosts }).into_response()
}

/// The body of `POST /api/ui/network/directory-host`: either or both.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct SaveDirectoryHost {
    #[serde(default)]
    pub mode: Option<DirectoryHostMode>,
    #[serde(default)]
    pub services: Option<DirectoryServices>,
}

async fn status_view(state: &GatewayState) -> serde_json::Value {
    let (effective, saved, fixed) = mode_of(state).await;
    let hosting = hosting(state).await;
    let services = services_of(state).await;
    let public_role = public_admin(state).await;
    let on = effective == DirectoryHostMode::On;
    let words = if hosting {
        "hosting"
    } else if on && !services.any() {
        "nothing_served"
    } else if on && !public_role {
        "needs_public_admin"
    } else if on && !reachable(state) {
        "unreachable"
    } else {
        "not_hosting"
    };
    json!({
        "mode": saved,
        "effective": effective,
        "services": services,
        "fixed": fixed,
        "state": words,
        "announces": announces(state).await,
        "hosts_known": known_count(),
        "public_role": public_role,
    })
}

/// `GET /api/ui/network/directory-host` - this machine's choice and what it
/// does with it.
pub(crate) async fn get_directory_host(
    _auth: crate::auth::ConnectionAuth,
    State(state): State<GatewayState>,
) -> Response {
    Json(status_view(&state).await).into_response()
}

/// `POST /api/ui/network/directory-host` `{mode?, services?}` - saved and
/// applied at the next round. A mode the command line fixed is saved but
/// stays fixed; the services are never fixed.
pub(crate) async fn save_directory_host(
    _auth: crate::auth::ConnectionAuth,
    State(state): State<GatewayState>,
    Json(req): Json<SaveDirectoryHost>,
) -> Response {
    {
        let mut cfg = state.auth.write().await;
        let previous = (cfg.directory_host, cfg.directory_services);
        cfg.directory_host = req.mode.unwrap_or(previous.0);
        cfg.directory_services = req.services.unwrap_or(previous.1);
        if let Err(error) = cfg.save() {
            (cfg.directory_host, cfg.directory_services) = previous;
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("could not write the config: {error}") })),
            )
                .into_response();
        }
    }
    info!("directory host choice saved from the interface: {:?} {:?}", req.mode, req.services);
    Json(status_view(&state).await).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record_entry(publisher: &str, sequence: u64) -> DigestEntry {
        DigestEntry { publisher: publisher.into(), fingerprint: String::new(), sequence }
    }

    #[test]
    fn the_rendezvous_hash_is_the_sha1_of_the_label() {
        let label = format!("{}-directory/1", crate::brand::slug());
        assert_eq!(
            hex::encode(rendezvous_hash()),
            sha1_smol::Sha1::from(label.as_bytes()).digest().to_string()
        );
    }

    #[test]
    fn a_digest_asks_only_for_what_the_other_side_holds_newer() {
        let signer = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let publisher = hex::encode(signer.verifying_key().as_bytes());
        let network = crate::public_directory::PublicDirectoryNetwork::test_fixture_for_hosts();
        let held = SignedPublicDirectoryRecord::sign(&signer, 5, now_secs(), network).unwrap();
        let theirs = vec![
            record_entry(&publisher, 5),
            record_entry("other", 1),
        ];
        assert_eq!(newer_on_their_side(&[held.clone()], &theirs), vec!["other".to_string()]);
        let theirs = vec![record_entry(&publisher, 6)];
        assert_eq!(newer_on_their_side(&[held.clone()], &theirs), vec![publisher.clone()]);

        // A host naming a crowd of unknown publishers gets only a few of
        // them taken per round; an update of a held one always goes first.
        let mut crowd: Vec<DigestEntry> =
            (0..500).map(|n| record_entry(&format!("stranger-{n:03}"), 1)).collect();
        crowd.push(record_entry(&publisher, 7));
        let wanted = newer_on_their_side(&[held], &crowd);
        assert_eq!(wanted.len(), 1 + NEW_PUBLISHERS_PER_SYNC);
        assert_eq!(wanted[0], publisher);
    }

    #[test]
    fn host_entries_are_cleaned_and_a_keyed_one_replaces_its_bare_address() {
        let key = "pk:kyqrhnypyqfu7ic43ej1i7a5kjmyh8nxxrpumzmxjqk6dty4xq6o".to_string();
        assert!(HostEntry { pkarr_key: "pk:nope".into(), gateway_port: 8080, ..Default::default() }
            .sanitized()
            .is_none());
        let cleaned = HostEntry {
            pkarr_key: String::new(),
            addrs: vec!["9.9.9.9".into(), "not-an-ip".into()],
            gateway_port: 8080,
            ..Default::default()
        }
        .sanitized()
        .unwrap();
        assert_eq!(cleaned.addrs, vec!["9.9.9.9".to_string()]);

        learn(cleaned.clone());
        assert!(known().lock().unwrap().contains_key(&cleaned.id()));
        learn(HostEntry {
            pkarr_key: key.clone(),
            addrs: vec!["9.9.9.9".into()],
            gateway_port: 8080,
            seen_at: 1,
            ..Default::default()
        });
        let known = known().lock().unwrap();
        assert!(!known.contains_key(&cleaned.id()), "the bare entry gave way to the keyed one");
        assert!(known.contains_key(&key));
    }

    #[test]
    fn the_ingress_budget_holds_per_source_and_per_block() {
        let mut ingress = Ingress::new();
        let now = Instant::now();
        let one: std::net::IpAddr = "198.51.100.7".parse().unwrap();
        for _ in 0..INGRESS_BURST as usize {
            assert!(ingress.admit(one, now));
        }
        assert!(!ingress.admit(one, now), "the source's burst is spent");
        // The rest of its /24 shares the block's burst.
        let mut admitted = INGRESS_BURST as usize;
        for last in 8..=255u8 {
            if ingress.admit(std::net::IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, last)), now) {
                admitted += 1;
            }
        }
        assert_eq!(admitted, INGRESS_BLOCK_BURST as usize, "the block caps the walk");
        assert!(ingress.admit("198.51.101.7".parse().unwrap(), now), "another block has its own");
        assert!(ingress.admit(one, now + Duration::from_secs(10)), "it refills");
    }

    /// An entry from the DHT or another host's list cannot point this
    /// machine at its own network: loopback, LAN, link-local (the cloud
    /// metadata address), CGNAT and documentation addresses are dropped,
    /// and an entry left with nothing to dial is no entry.
    #[test]
    fn host_entries_keep_only_addresses_the_internet_reaches() {
        let cleaned = HostEntry {
            pkarr_key: String::new(),
            addrs: vec![
                "127.0.0.1".into(),
                "10.0.0.5".into(),
                "192.168.1.20".into(),
                "169.254.169.254".into(),
                "100.64.0.1".into(),
                "203.0.113.9".into(),
                "[::1]".into(),
                "fd00::1".into(),
                "9.9.9.9".into(),
                "[2606:4700:4700::1111]".into(),
            ],
            gateway_port: 8080,
            ..Default::default()
        }
        .sanitized()
        .unwrap();
        assert_eq!(cleaned.addrs, vec!["9.9.9.9".to_string(), "[2606:4700:4700::1111]".to_string()]);
        assert!(HostEntry {
            pkarr_key: String::new(),
            addrs: vec!["127.0.0.1".into(), "169.254.169.254".into()],
            gateway_port: 8080,
            ..Default::default()
        }
        .sanitized()
        .is_none());
    }

    mod route {
        use super::super::*;
        use crate::gateway::testkit;

        /// A host offers the pkarr relay only with a public IPv6 address.
        #[test]
        fn a_host_without_ipv6_lists_no_relay() {
            let v4: std::net::IpAddr = "203.0.113.9".parse().unwrap();
            let v6: std::net::IpAddr = "2001:db8::9".parse().unwrap();
            assert!(pkarr_relay_urls(&[v4], 8080, true).is_empty());
            let urls = pkarr_relay_urls(&[v6, v4], 8080, true);
            assert_eq!(urls.len(), 2);
            assert!(urls[0].contains("[2001:db8::9]:8080") && urls[0].ends_with("/api/public/pkarr"), "{urls:?}");
        }

        /// A machine that does not host serves nothing for other networks,
        /// whatever its mode: no digest and no host list. Only a host does.
        #[tokio::test]
        async fn only_a_host_answers_the_digest_and_the_host_list() {
            let state = testkit::state_with("host", vec![]).await;
            for mode in [DirectoryHostMode::On, DirectoryHostMode::Off] {
                state.auth.write().await.directory_host = mode;
                let closed = directory_digest(State(state.clone())).await;
                assert_eq!(testkit::body_of(closed).await["reason"], "not_hosting", "{mode:?}");
                let hosts = directory_hosts(State(state.clone())).await;
                assert_eq!(hosts.status(), StatusCode::FORBIDDEN, "{mode:?}");
            }
            state.network.set_profile(crate::profile::NodeProfile::Admin);
            state.auth.write().await.network.listing = crate::config::NetworkListing::Public;
            state.network.relay_gate().set_reachable(true);
            state.auth.write().await.directory_host = DirectoryHostMode::On;
            assert_eq!(directory_digest(State(state.clone())).await.status(), StatusCode::OK);
            assert_eq!(directory_hosts(State(state.clone())).await.status(), StatusCode::OK);
        }

        /// Each part of hosting is switched on its own: a host with the
        /// records off refuses the digest and lists itself as not serving
        /// them, one with the host list off refuses the list, and with every
        /// part off it does not host at all.
        #[tokio::test]
        async fn each_part_of_hosting_is_switched_on_its_own() {
            let state = testkit::state_with("host", vec![]).await;
            state.network.set_profile(crate::profile::NodeProfile::Admin);
            state.auth.write().await.network.listing = crate::config::NetworkListing::Public;
            state.network.relay_gate().set_reachable(true);
            let only = |records, hosts, pkarr_relay| DirectoryServices { records, hosts, pkarr_relay };

            state.auth.write().await.directory_services = only(false, true, true);
            assert!(hosting(&state).await);
            assert!(!serves(&state, Service::Records).await);
            assert!(serves(&state, Service::PkarrRelay).await);
            assert_eq!(directory_digest(State(state.clone())).await.status(), StatusCode::FORBIDDEN);
            let listed = testkit::body_of(directory_hosts(State(state.clone())).await).await;
            if let Some(own) = listed["hosts"].as_array().and_then(|hosts| hosts.first()) {
                assert_eq!(own["records"], false, "{listed}");
            }

            state.auth.write().await.directory_services = only(true, false, true);
            assert_eq!(directory_digest(State(state.clone())).await.status(), StatusCode::OK);
            assert_eq!(directory_hosts(State(state.clone())).await.status(), StatusCode::FORBIDDEN);

            state.auth.write().await.directory_services = only(false, false, false);
            assert!(!hosting(&state).await);
            assert_eq!(status_view(&state).await["state"], "nothing_served");
        }

        /// The interface saves the parts without touching the mode, and an
        /// entry from a released host, which names no parts, serves records.
        #[tokio::test]
        async fn the_parts_are_saved_apart_from_the_mode() {
            let state = testkit::state_with("host", vec![]).await;
            state.auth.write().await.directory_host = DirectoryHostMode::Off;
            let services = DirectoryServices { records: true, hosts: false, pkarr_relay: false };
            let saved = save_directory_host(
                crate::auth::ConnectionAuth,
                State(state.clone()),
                Json(SaveDirectoryHost { mode: None, services: Some(services) }),
            )
            .await;
            let body = testkit::body_of(saved).await;
            assert_eq!(body["mode"], "off");
            assert_eq!(body["services"]["hosts"], false);
            assert_eq!(state.auth.read().await.directory_services, services);
            let old: HostEntry = serde_json::from_value(json!({ "gateway_port": 8080 })).unwrap();
            assert!(old.records);
        }

        /// Hosting is a public role: `on` off an admin of a public network
        /// is saved but does not host, and says why (network privacy spec,
        /// 6.2); it hosts by itself once the network goes public.
        #[tokio::test]
        async fn on_hosts_only_on_an_admin_of_a_public_network() {
            let state = testkit::state_with("host", vec![]).await;
            state.network.set_profile(crate::profile::NodeProfile::Admin);
            state.network.relay_gate().set_reachable(true);
            state.auth.write().await.network.listing = crate::config::NetworkListing::Private;
            let saved = save_directory_host(
                crate::auth::ConnectionAuth,
                State(state.clone()),
                Json(SaveDirectoryHost { mode: Some(DirectoryHostMode::On), services: None }),
            )
            .await;
            assert_eq!(saved.status(), StatusCode::OK);
            assert!(!hosting(&state).await);
            let view = testkit::body_of(get_directory_host(crate::auth::ConnectionAuth, State(state.clone())).await).await;
            assert_eq!(view["state"], "needs_public_admin");
            assert_eq!(view["public_role"], false);
            state.auth.write().await.network.listing = crate::config::NetworkListing::Public;
            assert!(hosting(&state).await);
        }

        /// A listing that reached no directory says so, so the screen can
        /// warn that its list holds only what this machine already knew; a
        /// directory relay that answered, or being a host, is reaching one.
        #[tokio::test]
        async fn a_listing_says_whether_it_reached_a_directory() {
            let state = testkit::state_with("lonely", vec![]).await;
            state.auth.write().await.directory_host = DirectoryHostMode::Off;
            let nobody = Reach { asked: 2, answered: 0, at: now_secs() };
            let host_round_answered = (*host_round().lock().unwrap()).is_some_and(|r| r.answered > 0);
            let reach = note_listing(&state, nobody).await;
            assert!(!reach.hosting);
            assert_eq!(reach.reached, host_round_answered, "{reach:?}");
            assert_eq!(reach.relays, nobody);

            let answered = note_listing(&state, Reach { answered: 1, ..nobody }).await;
            assert!(answered.reached);

            state.auth.write().await.directory_host = DirectoryHostMode::On;
            state.network.relay_gate().set_public_roles(true);
            state.network.relay_gate().set_reachable(true);
            let host = note_listing(&state, nobody).await;
            assert!(host.hosting && host.reached, "a host is a directory itself");

            let view = testkit::body_of(directory_reach(crate::auth::ConnectionAuth).await).await;
            assert!(view["reach"].is_object(), "{view}");
        }

        /// A built-in seed is one of the project's own hosts: on that host
        /// its own key, learned from another host's list, is listed once
        /// (its own entry first) and dropped before the next round.
        #[tokio::test]
        async fn a_host_never_lists_or_keeps_itself_as_another_host() {
            let mut state = testkit::state_with("seed", vec![]).await;
            let node = std::sync::Arc::new(crate::pkarr_node::PkarrNode::with_client(
                {
                    let mut builder = pkarr::Client::builder();
                    builder
                        .no_default_network()
                        .bootstrap(&["127.0.0.1:9"])
                        .dht(|dht| {
                            dht.bind_address = Some(std::net::Ipv4Addr::LOCALHOST);
                            dht
                        })
                        .dht_request_timeout(Duration::from_millis(100));
                    builder.build().unwrap()
                },
                pkarr::Keypair::random(),
            ));
            state.pkarr_publisher = Some(std::sync::Arc::new(crate::gateway::PkarrPublishHandle::new(
                node,
                Some(8080),
                None,
                state.network.clone(),
                String::new(),
            )));
            state.network.relay_gate().set_public_roles(true);
            state.network.relay_gate().set_reachable(true);
            let own = own_key(&state).unwrap();
            learn(HostEntry {
                pkarr_key: own.clone(),
                addrs: vec!["9.9.9.10".into()],
                gateway_port: 8080,
                seen_at: now_secs(),
                ..HostEntry::default()
            });
            let listed = testkit::body_of(directory_hosts(State(state.clone())).await).await;
            let mine = listed["hosts"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|host| host["pkarr_key"] == own.as_str())
                .count();
            assert_eq!(mine, 1, "{listed}");
            forget_self(&state);
            assert!(!known().lock().unwrap().contains_key(&own));
        }

        /// `--public-roles`: a project's infrastructure machine hosts with no
        /// public network, its own private one standing alone; still not
        /// while the internet cannot reach it, nor with the switch off.
        #[tokio::test]
        async fn public_roles_host_without_a_public_network() {
            let state = testkit::state_with("infra", vec![]).await;
            state.auth.write().await.network.listing = crate::config::NetworkListing::Private;
            state.auth.write().await.directory_host = DirectoryHostMode::On;
            state.network.relay_gate().set_public_roles(true);
            assert!(!hosting(&state).await, "unreachable");
            state.network.relay_gate().set_reachable(true);
            assert!(hosting(&state).await);
            assert!(serves(&state, Service::PkarrRelay).await);
            let view = testkit::body_of(get_directory_host(crate::auth::ConnectionAuth, State(state.clone())).await).await;
            assert_eq!(view["state"], "hosting");
            assert_eq!(view["public_role"], true);
            state.auth.write().await.directory_host = DirectoryHostMode::Off;
            assert!(!hosting(&state).await);
        }

        /// The `auto` an earlier release saved, and the flag's, read as `on`.
        #[test]
        fn an_earlier_auto_reads_as_on() {
            let mode: DirectoryHostMode = serde_json::from_value(json!("auto")).unwrap();
            assert_eq!(mode, DirectoryHostMode::On);
            assert_eq!(DirectoryHostMode::parse("auto"), Some(DirectoryHostMode::On));
            assert_eq!(serde_json::to_value(DirectoryHostMode::On).unwrap(), "on");
        }

        /// A proof outlives a restart: saved in `pom.db`, taken back while
        /// fresh, and an expired one stays out.
        #[tokio::test]
        async fn publisher_proofs_survive_a_restart() {
            let state = testkit::state_with("host", vec![]).await;
            let live = "5a".repeat(32);
            let stale = "5b".repeat(32);
            record_proof(&live);
            proofs().lock().unwrap().insert(stale.clone(), now_secs() - PROOF_TTL_SECS - 1);
            assert!(save_proofs_now(&state));
            proofs().lock().unwrap().retain(|publisher, _| *publisher != live && *publisher != stale);
            assert_eq!(trust_of("", &live), crate::public_directory::Trust::Unproven);
            restore_proofs(&state);
            assert_eq!(trust_of("", &live), crate::public_directory::Trust::Proven);
            assert!(!proofs().lock().unwrap().contains_key(&stale));
        }

        #[tokio::test]
        async fn the_screen_reads_and_saves_the_choice() {
            let state = testkit::state_with("host", vec![]).await;
            state.network.set_profile(crate::profile::NodeProfile::Admin);
            state.auth.write().await.network.listing = crate::config::NetworkListing::Public;
            let auth = crate::auth::ConnectionAuth;
            let view = testkit::body_of(get_directory_host(auth, State(state.clone())).await).await;
            assert_eq!(view["mode"], "on");
            assert_eq!(view["state"], "unreachable", "the internet does not reach the test kit");
            let saved = save_directory_host(
                crate::auth::ConnectionAuth,
                State(state.clone()),
                Json(SaveDirectoryHost { mode: Some(DirectoryHostMode::Off), services: None }),
            )
            .await;
            let saved = testkit::body_of(saved).await;
            assert_eq!(saved["mode"], "off");
            assert_eq!(saved["state"], "not_hosting");
            assert_eq!(saved["announces"], false);
        }

        /// A principal the internet reaches only over IPv6 hosts the
        /// directory but stays off the IPv4-only DHT rendezvous, which would
        /// list the IPv4 its NAT translates.
        #[tokio::test]
        async fn a_host_reached_only_over_ipv6_hosts_but_stays_off_the_rendezvous() {
            let state = testkit::state_with("host", vec![]).await;
            state.network.set_profile(crate::profile::NodeProfile::Admin);
            state.auth.write().await.network.listing = crate::config::NetworkListing::Public;
            let gate = state.network.relay_gate();
            gate.set_reachable(true);
            gate.set_reachable_v4(false);
            let auth = crate::auth::ConnectionAuth;
            let view = testkit::body_of(get_directory_host(auth, State(state.clone())).await).await;
            assert_eq!(view["state"], "hosting");
            assert_eq!(view["announces"], false);
            gate.set_reachable_v4(true);
            let auth = crate::auth::ConnectionAuth;
            let view = testkit::body_of(get_directory_host(auth, State(state.clone())).await).await;
            assert_eq!(view["announces"], true);
        }
    }
}
