//! The network on the LAN (network settings remodel spec, 3.2 and 3.5).
//!
//! Two kinds of mDNS service run on the endpoint:
//!
//! - **The network's own name** ([`service_name`], a hash of the principal's
//!   node id): its admins advertise there and its members and joiners
//!   listen, so a member finds its admins on a LAN without internet. Only a
//!   machine that holds the network's key can compute it.
//! - **The listing name** ([`listing_service_name`]), shared by every POM
//!   machine: the admins of a Public network, or of a Private one while
//!   its principal keeps a pairing window open, advertise there with a tag naming the
//!   network ([`listing_tag`]); a machine whose Networks screen is open
//!   browses it ([`note_browse`], [`lan_networks`]).
//!
//! iroh can add an address lookup to an endpoint but cannot remove one, so
//! the endpoint holds one [`LanLookup`] for its whole life and the mDNS
//! services live inside it, built and dropped as [`reconcile`] decides.
//! Dropping one stops its sockets.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use futures::StreamExt;
use iroh::address_lookup::{AddressLookup, EndpointData, UserData};
use iroh::EndpointId;
use sha2::{Digest, Sha256};

use crate::config::NetworkListing;

/// How far a member's clock may drift from the principal's: a window stays
/// open this much longer on every machine.
pub(crate) const LAN_SKEW: i64 = 120;
/// The longest pairing window. A deadline further ahead than this (plus the
/// skew) is read as closed, so a window cannot list a network for good.
pub(crate) const MAX_WINDOW_SECS: i64 = 3600;
/// How long a machine listens for a network after it opened its lobby.
pub(crate) const JOIN_LISTEN_SECS: i64 = 600;
/// How long the listing is browsed after the Networks screen last asked.
pub(crate) const BROWSE_SECS: i64 = 60;
/// RFC 6335 caps a DNS-SD service name at 15 characters.
const SERVICE_NAME_LEN: usize = 15;
/// The version word that opens a listing tag.
const TAG_PREFIX: &str = "pom4";
/// The longest network name a listing tag carries.
const TAG_NAME_LEN: usize = 32;
/// A record not heard again for this long is forgotten.
const HEARD_TTL: Duration = Duration::from_secs(600);

fn brand_prefix() -> String {
    let prefix: String = crate::brand::slug()
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .take(3)
        .collect::<String>()
        .to_ascii_lowercase();
    if prefix.is_empty() {
        "lan".to_string()
    } else {
        prefix
    }
}

/// Whether a pairing window ending at `until` is open at `now`.
pub(crate) fn window_open(until: Option<i64>, now: i64) -> bool {
    until.is_some_and(|until| now < until + LAN_SKEW && until - now <= MAX_WINDOW_SECS + LAN_SKEW)
}

/// The DNS-SD service name of the network whose principal is
/// `principal_node_id`: the brand's first letters and a hash, 15 characters.
/// Every member reads the principal from its chain, and a machine asking to
/// join knows the principal's key, so both compute the same name. It scopes,
/// it does not authenticate: mutual TLS and the roster still decide who is a
/// member.
pub(crate) fn service_name(principal_node_id: &str) -> String {
    let prefix = brand_prefix();
    let mut hasher = Sha256::new();
    hasher.update(b"lan-discovery/v1");
    hasher.update(principal_node_id.as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("{prefix}{}", &digest[..SERVICE_NAME_LEN - prefix.len()])
}

/// The `node_id` behind a `pk:` key (`SHA256(pubkey)`, as `identity.rs`).
pub(crate) fn node_id_of_key(key: &str) -> Option<String> {
    let id = crate::pkarr_node::endpoint_id_from_uri(key)?;
    Some(node_id_of_endpoint(&id))
}

fn node_id_of_endpoint(id: &EndpointId) -> String {
    hex::encode(Sha256::digest(id.as_bytes()))
}

/// The listing service every POM machine browses: the brand's letters and
/// `-lan`.
pub(crate) fn listing_service_name() -> String {
    format!("{}-lan", brand_prefix())
}

/// The `pk:` key of the endpoint `id`.
fn key_of_endpoint(id: &EndpointId) -> String {
    crate::pkarr_node::PkarrNode::public_key_uri_from_hex(&hex::encode(id.as_bytes()))
        .unwrap_or_default()
}

/// What one network context asks of mDNS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LanContext {
    /// The node id of that network's principal.
    pub principal: String,
    /// The principal's `pk:` key, which names the network in a listing.
    pub principal_key: String,
    /// The network's name, as a listing shows it.
    pub name: String,
    pub listing: NetworkListing,
    pub until: Option<i64>,
    /// This machine is an admin of that network.
    pub admin: bool,
    /// Only a lobby open on it: the settings are not known yet.
    pub join: bool,
}

impl LanContext {
    /// Whether the network is listed on the LAN at `now`.
    fn listed(&self, now: i64) -> bool {
        !self.join
            && match self.listing {
                NetworkListing::Public => true,
                NetworkListing::Private => window_open(self.until, now),
            }
    }
}

/// One mDNS service as [`wanted`] asks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Service {
    pub advertise: bool,
    /// The user data an advertising service publishes (the listing tag).
    pub tag: Option<String>,
}

/// The listing tag of the networks `listed` (key, name): `pom4` and one
/// `<key>=<name>` per network, `;`-separated, cut to what an mDNS record
/// holds. The key is the `pk:` key without its prefix.
pub(crate) fn listing_tag(listed: &[(String, String)]) -> String {
    let mut tag = TAG_PREFIX.to_string();
    for (key, name) in listed {
        let key = key.trim_start_matches("pk:");
        let name: String = name
            .chars()
            .filter(|c| !matches!(c, ';' | '=') && !c.is_control())
            .take(TAG_NAME_LEN)
            .collect();
        let entry = format!(" {key}={}", name.trim());
        if tag.len() + entry.len() > UserData::MAX_LENGTH {
            let bare = format!(" {key}=");
            if tag.len() + bare.len() <= UserData::MAX_LENGTH {
                tag.push_str(&bare);
            }
            continue;
        }
        tag.push_str(&entry);
    }
    tag
}

/// The networks a listing tag names: (`pk:` key, name). A tag that does not
/// start with this build's version word names none.
pub(crate) fn parse_listing_tag(tag: &str) -> Vec<(String, String)> {
    let mut words = tag.splitn(2, ' ');
    if words.next() != Some(TAG_PREFIX) {
        return Vec::new();
    }
    let Some(rest) = words.next() else {
        return Vec::new();
    };
    // Names may hold spaces, keys never do: split on " <key>=".
    let mut out = Vec::new();
    for part in rest.split(' ') {
        match part.split_once('=') {
            Some((key, name)) if crate::pkarr_node::endpoint_id_from_uri(&format!("pk:{key}")).is_some() => {
                out.push((format!("pk:{key}"), name.to_string()));
            }
            _ => {
                if let Some((_, name)) = out.last_mut() {
                    name.push(' ');
                    name.push_str(part);
                }
            }
        }
    }
    out
}

/// The mDNS services wanted at `now`: service name -> what it does. Every
/// context runs its own name - advertising on an admin, listening otherwise
/// (a lobby open on a network listens) - and the listing name runs while an
/// admin lists a network (advertising, with the tag) or this machine browses
/// (listening).
pub(crate) fn wanted(contexts: &[LanContext], now: i64, browsing: bool) -> BTreeMap<String, Service> {
    let mut out: BTreeMap<String, Service> = BTreeMap::new();
    let mut listed = Vec::new();
    for context in contexts {
        let advertise = context.admin && !context.join;
        out.entry(service_name(&context.principal))
            .and_modify(|service| service.advertise |= advertise)
            .or_insert(Service { advertise, tag: None });
        if context.admin && context.listed(now) {
            listed.push((context.principal_key.clone(), context.name.clone()));
        }
    }
    if !listed.is_empty() {
        out.insert(
            listing_service_name(),
            Service {
                advertise: true,
                tag: Some(listing_tag(&listed)),
            },
        );
    } else if browsing {
        out.insert(
            listing_service_name(),
            Service {
                advertise: false,
                tag: None,
            },
        );
    }
    out
}

/// One running mDNS service.
pub(crate) struct LanService {
    pub lookup: Arc<dyn AddressLookup>,
}

/// Builds the mDNS service `name`; `None` when the LAN refuses it.
pub(crate) type LanFactory = dyn Fn(&str, &Service) -> Option<LanService> + Send + Sync + 'static;

/// The endpoint's one mDNS address lookup, switched per network.
pub(crate) struct LanLookup {
    services: RwLock<HashMap<String, (Service, Arc<dyn AddressLookup>)>>,
    /// What the endpoint last published, already reduced to the LAN, for an
    /// advertising service built later.
    last: RwLock<Option<EndpointData>>,
    factory: Box<LanFactory>,
}

impl std::fmt::Debug for LanLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LanLookup")
            .field("services", &self.state())
            .finish()
    }
}

/// `data` as one service publishes it: with its tag, or none.
fn with_tag(data: &EndpointData, tag: Option<&String>) -> EndpointData {
    let mut out = data.clone();
    out.set_user_data(tag.and_then(|tag| UserData::try_from(tag.clone()).ok()));
    out
}

impl LanLookup {
    pub(crate) fn new(factory: Box<LanFactory>) -> Arc<Self> {
        Arc::new(Self {
            services: RwLock::new(HashMap::new()),
            last: RwLock::new(None),
            factory,
        })
    }

    /// The lookup a real endpoint uses: an advertising service runs under the
    /// endpoint's id, a listening one under a throwaway id, so a listener
    /// never names this machine on the LAN. The listing service also feeds
    /// what it hears to [`lan_networks`].
    pub(crate) fn for_endpoint(endpoint_id: EndpointId) -> Arc<Self> {
        Self::new(Box::new(move |name: &str, service: &Service| {
            let id = if service.advertise {
                endpoint_id
            } else {
                iroh::SecretKey::generate().public()
            };
            match iroh_mdns_address_lookup::MdnsAddressLookup::builder()
                .advertise(service.advertise)
                .service_name(name)
                .build(id)
            {
                Ok(mdns) => {
                    let mdns = Arc::new(mdns);
                    if name == listing_service_name() {
                        spawn_listener(mdns.clone(), endpoint_id);
                    }
                    Some(LanService {
                        lookup: mdns as Arc<dyn AddressLookup>,
                    })
                }
                Err(error) => {
                    tracing::warn!("mDNS {name} not started: {error}");
                    None
                }
            }
        }))
    }

    /// Builds the services `wanted` names that are missing, drops the ones
    /// it no longer names and rebuilds one whose advertising or tag changed
    /// (the crate fixes both at build time). Whether anything changed.
    pub(crate) fn reconcile(&self, wanted: &BTreeMap<String, Service>) -> bool {
        let mut services = self.services.write().expect("lan services lock");
        let before = services.len();
        services.retain(|name, (service, _)| wanted.get(name) == Some(service));
        let mut changed = services.len() != before;
        let last = self.last.read().expect("lan data lock").clone();
        for (name, service) in wanted {
            if services.contains_key(name) {
                continue;
            }
            let Some(built) = (self.factory)(name, service) else {
                continue;
            };
            if service.advertise {
                if let Some(data) = &last {
                    built.lookup.publish(&with_tag(data, service.tag.as_ref()));
                }
            }
            tracing::info!(
                service = %name,
                advertise = service.advertise,
                "mDNS: {} on the LAN",
                if service.advertise { "advertising" } else { "listening" }
            );
            if service.advertise
                && last
                    .as_ref()
                    .is_some_and(|data| data.ip_addrs().next().is_none())
            {
                tracing::warn!(
                    service = %name,
                    "mDNS: the endpoint has no address on the LAN, so no machine on it can list or reach this one"
                );
            }
            services.insert(name.clone(), (service.clone(), built.lookup));
            changed = true;
        }
        changed
    }

    /// Whether the endpoint has an address on the LAN to advertise: `None`
    /// before it published anything. `false` is a machine whose endpoint is
    /// bound off the LAN (held to an overlay or public pin with no LAN
    /// address beside it, `discovery::lan_bind_addrs`): what it advertises
    /// carries no address and every listener drops it.
    pub(crate) fn lan_address(&self) -> Option<bool> {
        self.last
            .read()
            .expect("lan data lock")
            .as_ref()
            .map(|data| data.ip_addrs().next().is_some())
    }

    /// The running services: name -> advertising.
    pub(crate) fn state(&self) -> BTreeMap<String, bool> {
        self.services
            .read()
            .expect("lan services lock")
            .iter()
            .map(|(name, (service, _))| (name.clone(), service.advertise))
            .collect()
    }

    /// The LAN addresses mDNS heard for `id`, waiting at most `wait`.
    pub(crate) async fn resolve_addrs(&self, id: EndpointId, wait: Duration) -> Vec<SocketAddr> {
        let Some(mut stream) = self.resolve(id) else {
            return Vec::new();
        };
        let first = tokio::time::timeout(wait, stream.next()).await;
        match first {
            Ok(Some(Ok(item))) => item.ip_addrs().copied().collect(),
            _ => Vec::new(),
        }
    }
}

/// What an admin tells the LAN: its private and link-local addresses, no
/// relay URL, no public address and no user data (a listing service adds
/// its tag, [`with_tag`]).
fn lan_only(data: &EndpointData) -> EndpointData {
    let mut out = EndpointData::new(Vec::new());
    out.add_ip_addrs(data.ip_addrs().copied().filter(|a| is_lan(a.ip())).collect());
    out
}

fn is_lan(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local(),
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        }
    }
}

impl AddressLookup for LanLookup {
    fn publish(&self, data: &EndpointData) {
        let data = lan_only(data);
        for (service, lookup) in self.services.read().expect("lan services lock").values() {
            if service.advertise {
                lookup.publish(&with_tag(&data, service.tag.as_ref()));
            }
        }
        *self.last.write().expect("lan data lock") = Some(data);
    }

    fn resolve(&self, endpoint_id: EndpointId) -> Option<LookupStream> {
        let streams: Vec<_> = self
            .services
            .read()
            .expect("lan services lock")
            .values()
            .filter_map(|(_, lookup)| lookup.resolve(endpoint_id))
            .collect();
        if streams.is_empty() {
            return None;
        }
        Some(Box::pin(futures::stream::select_all(streams)))
    }
}

/// The stream type of `AddressLookup::resolve` (n0-future's `BoxStream`).
type LookupStream = std::pin::Pin<
    Box<
        dyn futures::Stream<
                Item = Result<iroh::address_lookup::Item, iroh::address_lookup::Error>,
            > + Send
            + 'static,
    >,
>;

static LOOKUP: OnceLock<Arc<LanLookup>> = OnceLock::new();

/// Called once, by the discovery loop that registered the lookup.
pub(crate) fn install(lookup: Arc<LanLookup>) {
    let _ = LOOKUP.set(lookup);
}

pub(crate) fn lookup() -> Option<&'static Arc<LanLookup>> {
    LOOKUP.get()
}

/// An admin heard on the listing service.
#[derive(Debug, Clone)]
struct Heard {
    addrs: Vec<SocketAddr>,
    networks: Vec<(String, String)>,
    at: std::time::Instant,
}

fn heard() -> &'static Mutex<HashMap<EndpointId, Heard>> {
    static HEARD: OnceLock<Mutex<HashMap<EndpointId, Heard>>> = OnceLock::new();
    HEARD.get_or_init(Default::default)
}

/// Records one listing record, or forgets an expired one. This machine's own
/// record is left out.
fn hear(event: iroh_mdns_address_lookup::DiscoveryEvent, own: EndpointId) {
    use iroh_mdns_address_lookup::DiscoveryEvent;
    let mut heard = heard().lock().expect("lan heard lock");
    match event {
        DiscoveryEvent::Discovered { endpoint_info, .. } => {
            if endpoint_info.endpoint_id == own {
                return;
            }
            let networks = endpoint_info
                .data
                .user_data()
                .map(|tag| parse_listing_tag(tag.as_ref()))
                .unwrap_or_default();
            let addrs: Vec<SocketAddr> = endpoint_info
                .data
                .ip_addrs()
                .copied()
                .filter(|addr| is_lan(addr.ip()))
                .collect();
            if networks.is_empty() || addrs.is_empty() {
                heard.remove(&endpoint_info.endpoint_id);
                return;
            }
            heard.insert(
                endpoint_info.endpoint_id,
                Heard {
                    addrs,
                    networks,
                    at: std::time::Instant::now(),
                },
            );
        }
        DiscoveryEvent::Expired { endpoint_id } => {
            heard.remove(&endpoint_id);
        }
        _ => {}
    }
}

/// Feeds what the listing service hears to [`heard`] until the service is
/// dropped (its stream then ends).
fn spawn_listener(mdns: Arc<iroh_mdns_address_lookup::MdnsAddressLookup>, own: EndpointId) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let mdns = Arc::downgrade(&mdns);
    runtime.spawn(async move {
        let Some(mut events) = (match mdns.upgrade() {
            Some(mdns) => Some(mdns.subscribe().await),
            None => None,
        }) else {
            return;
        };
        while let Some(event) = events.next().await {
            hear(event, own);
        }
    });
}

/// One network heard on the LAN listing.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct LanNetwork {
    /// The principal's `pk:` key: what the lobby dials.
    pub key: String,
    pub name: String,
    /// The admins heard for it: `pk:` key -> LAN addresses.
    pub admins: BTreeMap<String, Vec<String>>,
}

/// The networks heard on the LAN listing, by key.
pub(crate) fn lan_networks() -> Vec<LanNetwork> {
    let mut heard = heard().lock().expect("lan heard lock");
    heard.retain(|_, entry| entry.at.elapsed() < HEARD_TTL);
    let mut out: BTreeMap<String, LanNetwork> = BTreeMap::new();
    for (endpoint, entry) in heard.iter() {
        for (key, name) in &entry.networks {
            let network = out.entry(key.clone()).or_insert_with(|| LanNetwork {
                key: key.clone(),
                name: name.clone(),
                admins: BTreeMap::new(),
            });
            if network.name.is_empty() {
                network.name = name.clone();
            }
            network.admins.insert(
                key_of_endpoint(endpoint),
                entry.addrs.iter().map(ToString::to_string).collect(),
            );
        }
    }
    out.into_values().collect()
}

/// The LAN addresses the listing heard for the endpoint whose key is `key`.
pub(crate) fn heard_addrs(key: &str) -> Vec<SocketAddr> {
    let Some(id) = crate::pkarr_node::endpoint_id_from_uri(key) else {
        return Vec::new();
    };
    heard()
        .lock()
        .expect("lan heard lock")
        .get(&id)
        .filter(|entry| entry.at.elapsed() < HEARD_TTL)
        .map(|entry| entry.addrs.clone())
        .unwrap_or_default()
}

fn browse_until() -> &'static AtomicI64 {
    static UNTIL: AtomicI64 = AtomicI64::new(0);
    &UNTIL
}

/// The Networks screen asked for the LAN listing: browse it for
/// [`BROWSE_SECS`]. Whether browsing started now.
pub(crate) fn note_browse() -> bool {
    let now = chrono::Utc::now().timestamp();
    browse_until().swap(now + BROWSE_SECS, Ordering::Relaxed) <= now
}

fn browsing(now: i64) -> bool {
    browse_until().load(Ordering::Relaxed) > now
}

/// Networks this machine asked to join: principal node id -> listen until.
fn joins() -> &'static Mutex<HashMap<String, i64>> {
    static JOINS: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    JOINS.get_or_init(Default::default)
}

/// This machine opened the lobby of the network whose principal has key
/// `key` (`pk:...`), or polls a request: listen for that network on the LAN for
/// [`JOIN_LISTEN_SECS`]. Whether listening started now.
pub(crate) fn note_join(key: &str) -> bool {
    let Some(principal) = node_id_of_key(key) else {
        return false;
    };
    let now = chrono::Utc::now().timestamp();
    let mut joins = joins().lock().expect("lan joins lock");
    joins.retain(|_, until| *until > now);
    joins.insert(principal, now + JOIN_LISTEN_SECS).is_none()
}

fn join_contexts(now: i64) -> Vec<LanContext> {
    let mut joins = joins().lock().expect("lan joins lock");
    joins.retain(|_, until| *until > now);
    joins
        .keys()
        .map(|principal| LanContext {
            principal: principal.clone(),
            principal_key: String::new(),
            name: String::new(),
            listing: NetworkListing::Private,
            until: None,
            admin: false,
            join: true,
        })
        .collect()
}

/// What one network context asks of mDNS, read from its chain and settings.
/// An own network that stands alone is left out: nobody can be looking for
/// it.
pub(crate) async fn context_of(network: &crate::network::Network, own: bool) -> Option<LanContext> {
    if own && network.is_detached() {
        return None;
    }
    let (auth, trust) = network.admission_parts()?;
    let settings = auth.read().await.network.clone();
    let primary = trust.document().principal();
    Some(LanContext {
        principal_key: crate::pkarr_node::PkarrNode::public_key_uri_from_hex(&primary.pubkey)
            .unwrap_or_default(),
        principal: primary.node_id,
        name: settings.public_name,
        listing: settings.listing,
        until: settings.lan_window_until,
        admin: network.self_is_admin(),
        join: false,
    })
}

/// Every context of this machine: the own network, each membership and each
/// open lobby.
pub(crate) async fn contexts(own: &crate::network::Network) -> Vec<LanContext> {
    let mut out = Vec::new();
    if let Some(context) = context_of(own, true).await {
        out.push(context);
    }
    if let Some(registry) = crate::registry::get() {
        for id in registry.remote_ids() {
            if let Some(remote) = registry.get(&id) {
                if let Some(context) = context_of(&remote, false).await {
                    out.push(context);
                }
            }
        }
    }
    out.extend(join_contexts(chrono::Utc::now().timestamp()));
    out
}

/// Puts the endpoint's mDNS in line with every context, now. Called on each
/// policy round, when a lobby opens and when browsing starts.
pub(crate) async fn reconcile(own: &crate::network::Network) {
    let Some(lookup) = lookup() else {
        return;
    };
    // The registry's own network when there is one: the caller may hold a
    // membership's context.
    let registered = crate::registry::get().map(|registry| registry.own().clone());
    let own = registered.as_deref().unwrap_or(own);
    let now = chrono::Utc::now().timestamp();
    let wanted = wanted(&contexts(own).await, now, browsing(now));
    lookup.reconcile(&wanted);
}

/// Reconciles against the registry's own network, for a caller that has
/// none at hand (the lobby, the listing route).
pub(crate) async fn reconcile_now() {
    if let Some(registry) = crate::registry::get() {
        let own = registry.own().clone();
        reconcile(&own).await;
    }
}

/// The LAN addresses of the endpoint whose key is `key`: what the listing
/// heard, else what this machine's own-name services resolve. What a
/// joining machine dials when pkarr does not answer.
pub(crate) async fn resolve_key(key: &str, wait: Duration) -> Vec<SocketAddr> {
    let heard = heard_addrs(key);
    if !heard.is_empty() {
        return heard;
    }
    let (Some(lookup), Some(id)) = (lookup(), crate::pkarr_node::endpoint_id_from_uri(key)) else {
        return Vec::new();
    };
    lookup.resolve_addrs(id, wait).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn ctx(principal: &str, listing: NetworkListing, until: Option<i64>, admin: bool) -> LanContext {
        LanContext {
            principal: principal.into(),
            principal_key: key(principal.bytes().fold(7u8, |a, b| a.wrapping_add(b))),
            name: format!("Network {principal}"),
            listing,
            until,
            admin,
            join: false,
        }
    }

    fn key(seed: u8) -> String {
        let signing = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        crate::pkarr_node::uri_from_endpoint_id(&crate::p2p::secret_key(&signing).public())
    }

    #[test]
    fn the_service_name_is_stable_short_and_per_network() {
        let a = service_name("aa");
        assert_eq!(a, service_name("aa"));
        assert_eq!(a.len(), 15);
        assert!(a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
        assert!(a.chars().next().unwrap().is_ascii_alphabetic());
        assert_ne!(a, service_name("bb"));
    }

    #[test]
    fn a_window_holds_until_its_deadline_plus_the_skew() {
        let now = 1_000_000;
        assert!(!window_open(None, now));
        assert!(window_open(Some(now + 600), now));
        assert!(window_open(Some(now - LAN_SKEW + 1), now));
        assert!(!window_open(Some(now - LAN_SKEW), now));
        // A deadline beyond the longest window is no window at all.
        assert!(window_open(Some(now + MAX_WINDOW_SECS), now));
        assert!(!window_open(Some(now + MAX_WINDOW_SECS + LAN_SKEW + 1), now));
    }

    #[test]
    fn every_network_runs_its_own_name_and_only_admins_advertise() {
        let contexts = vec![
            ctx("own", NetworkListing::Private, None, true),
            ctx("worker", NetworkListing::Public, None, false),
        ];
        let wanted = wanted(&contexts, 1_000, false);
        assert_eq!(wanted.len(), 2, "no listing for a private network: {wanted:?}");
        assert!(wanted[&service_name("own")].advertise);
        assert!(!wanted[&service_name("worker")].advertise);
        assert!(!wanted.contains_key(&listing_service_name()));
    }

    #[test]
    fn the_listing_runs_for_a_listed_network_an_open_window_or_a_browse() {
        let now = 1_000;
        for (context, listed) in [
            (ctx("a", NetworkListing::Public, None, true), true),
            (ctx("a", NetworkListing::Private, None, true), false),
            (ctx("a", NetworkListing::Private, Some(now + 60), true), true),
            (ctx("a", NetworkListing::Private, Some(now - 600), true), false),
            (ctx("a", NetworkListing::Public, None, false), false),
        ] {
            let wanted = wanted(&[context.clone()], now, false);
            let listing = wanted.get(&listing_service_name());
            assert_eq!(listing.is_some(), listed, "{context:?}");
            if let Some(listing) = listing {
                assert!(listing.advertise);
                assert_eq!(
                    parse_listing_tag(listing.tag.as_deref().unwrap_or_default()),
                    vec![(context.principal_key.clone(), context.name.clone())]
                );
            }
        }
        let browse = wanted(&[], now, true);
        assert_eq!(
            browse[&listing_service_name()],
            Service {
                advertise: false,
                tag: None
            }
        );
    }

    #[test]
    fn a_lobby_listens_and_advertising_wins_on_a_shared_name() {
        let mut join = ctx("n", NetworkListing::Private, None, false);
        join.join = true;
        let alone = wanted(&[join.clone()], 0, false);
        assert!(!alone[&service_name("n")].advertise);
        let both = wanted(&[join, ctx("n", NetworkListing::Private, None, true)], 0, false);
        assert!(both[&service_name("n")].advertise);
    }

    #[test]
    fn a_listing_tag_names_its_networks_and_fits_a_record() {
        let (a, b) = (key(1), key(2));
        let tag = listing_tag(&[(a.clone(), "Lab; 3=rd floor".into()), (b.clone(), "Office".into())]);
        assert!(tag.starts_with("pom4 "));
        assert_eq!(
            parse_listing_tag(&tag),
            vec![(a.clone(), "Lab 3rd floor".into()), (b, "Office".into())]
        );
        let many: Vec<(String, String)> =
            (10..20).map(|seed| (key(seed), "x".repeat(40))).collect();
        assert!(listing_tag(&many).len() <= UserData::MAX_LENGTH);
        assert!(parse_listing_tag("pom3 something").is_empty());
        assert!(parse_listing_tag("pom4").is_empty());
    }

    #[test]
    fn a_join_key_names_its_principal() {
        let signing = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let expected = crate::identity::NodeId::from_pubkey(&signing.verifying_key()).0;
        let id = crate::p2p::secret_key(&signing).public();
        let key = crate::pkarr_node::uri_from_endpoint_id(&id);
        assert_eq!(node_id_of_key(&key), Some(expected));
    }

    #[derive(Debug)]
    struct Fake {
        published: Arc<Mutex<Vec<Option<String>>>>,
    }

    impl AddressLookup for Fake {
        fn publish(&self, data: &EndpointData) {
            self.published
                .lock()
                .unwrap()
                .push(data.user_data().map(|tag| tag.to_string()));
        }
    }

    #[test]
    fn reconcile_builds_drops_and_rebuilds_on_a_change_of_role_or_tag() {
        let built = Arc::new(AtomicUsize::new(0));
        let published = Arc::new(Mutex::new(Vec::new()));
        let lookup = {
            let built = built.clone();
            let published = published.clone();
            LanLookup::new(Box::new(move |_: &str, _: &Service| {
                built.fetch_add(1, Ordering::SeqCst);
                Some(LanService {
                    lookup: Arc::new(Fake {
                        published: published.clone(),
                    }) as Arc<dyn AddressLookup>,
                })
            }))
        };
        let listen = Service { advertise: false, tag: None };
        let tagged = |tag: &str| Service { advertise: true, tag: Some(tag.into()) };
        let mut wanted = BTreeMap::from([("a".to_string(), listen.clone()), ("b".to_string(), tagged("pom4"))]);
        assert!(lookup.reconcile(&wanted));
        assert_eq!(built.load(Ordering::SeqCst), 2);
        assert!(!lookup.reconcile(&wanted), "nothing to change");
        // Publishing reaches the advertising service only, with its tag.
        lookup.publish(&EndpointData::new(Vec::new()));
        assert_eq!(*published.lock().unwrap(), vec![Some("pom4".to_string())]);
        wanted.insert("b".into(), tagged("pom4 x="));
        assert!(lookup.reconcile(&wanted), "a new tag rebuilds");
        assert_eq!(built.load(Ordering::SeqCst), 3);
        assert_eq!(published.lock().unwrap().last().cloned(), Some(Some("pom4 x=".to_string())));
        wanted.remove("b");
        assert!(lookup.reconcile(&wanted));
        assert_eq!(lookup.state(), BTreeMap::from([("a".to_string(), false)]));
        assert!(lookup.reconcile(&BTreeMap::new()));
        assert!(lookup.state().is_empty());
        assert!(lookup.resolve(iroh::SecretKey::generate().public()).is_none());
    }

    /// An endpoint held off the LAN publishes only public or overlay
    /// addresses, which `lan_only` drops: the lookup says it has no LAN
    /// address, the reason nothing it advertises is listed anywhere.
    #[test]
    fn the_lookup_says_whether_it_has_a_lan_address() {
        let lookup = LanLookup::new(Box::new(|_: &str, _: &Service| None));
        assert_eq!(lookup.lan_address(), None, "nothing published yet");
        let data = |addrs: &[&str]| {
            let mut data = EndpointData::new(Vec::new());
            data.add_ip_addrs(addrs.iter().map(|text| text.parse().unwrap()).collect());
            data
        };
        lookup.publish(&data(&["100.85.81.27:42778", "[2804:f30::1]:36554"]));
        assert_eq!(lookup.lan_address(), Some(false));
        lookup.publish(&data(&["100.85.81.27:42778", "192.168.0.37:42778"]));
        assert_eq!(lookup.lan_address(), Some(true));
    }

    #[test]
    fn the_listing_remembers_what_it_hears_by_network() {
        let admin = crate::p2p::secret_key(&ed25519_dalek::SigningKey::from_bytes(&[3u8; 32])).public();
        let own = iroh::SecretKey::generate().public();
        let network = key(3);
        let mut data = EndpointData::new(Vec::new());
        data.add_ip_addrs(vec!["192.168.1.9:52777".parse().unwrap(), "8.8.8.8:1".parse().unwrap()]);
        data.set_user_data(Some(UserData::try_from(listing_tag(&[(network.clone(), "Lab".into())])).unwrap()));
        hear(
            iroh_mdns_address_lookup::DiscoveryEvent::Discovered {
                endpoint_info: iroh::address_lookup::EndpointInfo::from_parts(admin, data),
                last_updated: None,
            },
            own,
        );
        let found = lan_networks();
        let lab = found.iter().find(|n| n.key == network).expect("the network is heard");
        assert_eq!(lab.name, "Lab");
        assert_eq!(lab.admins[&key_of_endpoint(&admin)], vec!["192.168.1.9:52777".to_string()]);
        assert_eq!(heard_addrs(&network), vec!["192.168.1.9:52777".parse::<SocketAddr>().unwrap()]);
        hear(iroh_mdns_address_lookup::DiscoveryEvent::Expired { endpoint_id: admin }, own);
        assert!(!lan_networks().iter().any(|n| n.key == network));
    }

    #[test]
    fn the_lan_hears_only_private_addresses() {
        let mut data = EndpointData::new(Vec::new());
        data.add_ip_addrs(vec![
            "192.168.1.5:1".parse().unwrap(),
            "8.8.8.8:1".parse().unwrap(),
            "[fd00::1]:1".parse().unwrap(),
            "[fe80::1]:1".parse().unwrap(),
            "[2001:db8::1]:1".parse().unwrap(),
            "127.0.0.1:1".parse().unwrap(),
        ]);
        data.add_relay_url("https://relay.example.com".parse().unwrap());
        let lan = lan_only(&data);
        let addrs: Vec<String> = lan.ip_addrs().map(|a| a.to_string()).collect();
        assert_eq!(addrs.len(), 3, "{addrs:?}");
        assert!(addrs.contains(&"192.168.1.5:1".to_string()));
        assert_eq!(lan.relay_urls().count(), 0);
    }
}
