//! LAN discovery on demand (spec `2026-12-20-lan-discovery-design.md`).
//!
//! mDNS is off unless a network's principal turns it on
//! (`NetworkSettings::lan_discovery`): for a pairing window or for good. While
//! it is on, the network's admins advertise and the other members only
//! listen, under a DNS-SD service name of that network's own
//! ([`service_name`]). A machine asking to join a network listens under that
//! network's name for a while ([`note_join`]).
//!
//! iroh can add an address lookup to an endpoint but cannot remove one, so
//! the endpoint holds one [`LanLookup`] for its whole life and the mDNS
//! lookups live inside it, built and dropped as [`reconcile`] decides.
//! Dropping one stops its sockets.

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use futures::StreamExt;
use iroh::address_lookup::{AddressLookup, EndpointData};
use iroh::EndpointId;
use sha2::{Digest, Sha256};

use crate::config::LanDiscovery;

/// How far a member's clock may drift from the principal's: a window stays
/// open this much longer on every machine.
pub(crate) const LAN_SKEW: i64 = 120;
/// The longest pairing window. A deadline further ahead than this (plus the
/// skew) is read as off, so a window cannot act as a silent `always`.
pub(crate) const MAX_WINDOW_SECS: i64 = 3600;
/// How long a machine listens for a network after it asked to join it.
pub(crate) const JOIN_LISTEN_SECS: i64 = 600;
/// RFC 6335 caps a DNS-SD service name at 15 characters.
const SERVICE_NAME_LEN: usize = 15;

/// Whether a network's mode is on at `now` (unix seconds).
pub(crate) fn lan_active(mode: LanDiscovery, until: Option<i64>, now: i64) -> bool {
    match mode {
        LanDiscovery::Off => false,
        LanDiscovery::Always => true,
        LanDiscovery::Window => until.is_some_and(|until| {
            now < until + LAN_SKEW && until - now <= MAX_WINDOW_SECS + LAN_SKEW
        }),
    }
}

/// The DNS-SD service name of the network whose principal is
/// `principal_node_id`: the brand's first letters and a hash, 15 characters.
/// Every member reads the principal from its chain, and a machine asking to
/// join knows the principal's key, so both compute the same name. It scopes,
/// it does not authenticate: mutual TLS and the roster still decide who is a
/// member.
pub(crate) fn service_name(principal_node_id: &str) -> String {
    let prefix: String = crate::brand::slug()
        .chars()
        .filter(|c| c.is_ascii_alphabetic())
        .take(3)
        .collect::<String>()
        .to_ascii_lowercase();
    let prefix = if prefix.is_empty() { "lan".to_string() } else { prefix };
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

/// What one network context asks of mDNS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LanContext {
    /// The node id of that network's principal.
    pub principal: String,
    pub mode: LanDiscovery,
    pub until: Option<i64>,
    /// This machine is an admin of that network.
    pub admin: bool,
    /// Only a request to join: the settings are not known yet.
    pub join: bool,
}

/// The mDNS services wanted at `now`: service name -> advertise. An admin of
/// an active network listens and advertises, any other member of one only
/// listens, and a request to join listens whatever the mode.
pub(crate) fn wanted(contexts: &[LanContext], now: i64) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    for context in contexts {
        let on = context.join || lan_active(context.mode, context.until, now);
        if !on {
            continue;
        }
        let advertise = context.admin && !context.join;
        let entry = out.entry(service_name(&context.principal)).or_insert(false);
        *entry |= advertise;
    }
    out
}

/// Builds the mDNS lookup of one service; `None` when the LAN refuses it.
pub(crate) type LanFactory =
    dyn Fn(&str, bool) -> Option<Arc<dyn AddressLookup>> + Send + Sync + 'static;

/// The endpoint's one mDNS address lookup, switched on and off per network.
pub(crate) struct LanLookup {
    services: RwLock<HashMap<String, (bool, Arc<dyn AddressLookup>)>>,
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
    /// never names this machine on the LAN.
    pub(crate) fn for_endpoint(endpoint_id: EndpointId) -> Arc<Self> {
        Self::new(Box::new(move |service: &str, advertise: bool| {
            let id = if advertise {
                endpoint_id
            } else {
                iroh::SecretKey::generate().public()
            };
            match iroh_mdns_address_lookup::MdnsAddressLookup::builder()
                .advertise(advertise)
                .service_name(service)
                .build(id)
            {
                Ok(mdns) => Some(Arc::new(mdns) as Arc<dyn AddressLookup>),
                Err(error) => {
                    tracing::warn!("mDNS {service} not started: {error}");
                    None
                }
            }
        }))
    }

    /// Builds the services `wanted` names that are missing, drops the ones
    /// it no longer names and rebuilds one whose advertising changed (the
    /// crate fixes it at build time). Whether anything changed.
    pub(crate) fn reconcile(&self, wanted: &BTreeMap<String, bool>) -> bool {
        let mut services = self.services.write().expect("lan services lock");
        let before = services.len();
        services.retain(|name, (advertise, _)| wanted.get(name) == Some(advertise));
        let mut changed = services.len() != before;
        let last = self.last.read().expect("lan data lock").clone();
        for (name, advertise) in wanted {
            if services.contains_key(name) {
                continue;
            }
            let Some(service) = (self.factory)(name, *advertise) else {
                continue;
            };
            if *advertise {
                if let Some(data) = &last {
                    service.publish(data);
                }
            }
            tracing::info!(
                service = %name,
                advertise,
                "mDNS: {} on the LAN",
                if *advertise { "advertising" } else { "listening" }
            );
            services.insert(name.clone(), (*advertise, service));
            changed = true;
        }
        changed
    }

    /// The running services: name -> advertising.
    pub(crate) fn state(&self) -> BTreeMap<String, bool> {
        self.services
            .read()
            .expect("lan services lock")
            .iter()
            .map(|(name, (advertise, _))| (name.clone(), *advertise))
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
/// relay URL, no public address and no user data.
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
        for (advertise, service) in self.services.read().expect("lan services lock").values() {
            if *advertise {
                service.publish(&data);
            }
        }
        *self.last.write().expect("lan data lock") = Some(data);
    }

    fn resolve(
        &self,
        endpoint_id: EndpointId,
    ) -> Option<LookupStream> {
        let streams: Vec<_> = self
            .services
            .read()
            .expect("lan services lock")
            .values()
            .filter_map(|(_, service)| service.resolve(endpoint_id))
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

/// Networks this machine asked to join: principal node id -> listen until.
fn joins() -> &'static Mutex<HashMap<String, i64>> {
    static JOINS: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    JOINS.get_or_init(Default::default)
}

/// This machine asks the network whose principal has key `key` (`pk:...`)
/// to admit it, or polls a request: listen for that network on the LAN for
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
            mode: LanDiscovery::Off,
            until: None,
            admin: false,
            join: true,
        })
        .collect()
}

/// What one network context asks of mDNS, read from its chain and settings.
/// A detached own network is left out: nobody can be looking for it.
pub(crate) async fn context_of(network: &crate::network::Network, own: bool) -> Option<LanContext> {
    if own && network.is_detached() {
        return None;
    }
    let (auth, trust) = network.admission_parts()?;
    let settings = auth.read().await.network.clone();
    Some(LanContext {
        principal: trust.document().primary.node_id,
        mode: settings.lan_discovery,
        until: settings.lan_window_until,
        admin: network.self_is_admin(),
        join: false,
    })
}

/// Every context of this machine: the own network, each membership and each
/// request to join.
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
/// policy round and when a join starts.
pub(crate) async fn reconcile(own: &crate::network::Network) {
    let Some(lookup) = lookup() else {
        return;
    };
    // The registry's own network when there is one: the caller may hold a
    // membership's context.
    let registered = crate::registry::get().map(|registry| registry.own().clone());
    let own = registered.as_deref().unwrap_or(own);
    let wanted = wanted(&contexts(own).await, chrono::Utc::now().timestamp());
    lookup.reconcile(&wanted);
}

/// Reconciles against the registry's own network, for a caller that has
/// none at hand (the lobby).
pub(crate) async fn reconcile_now() {
    if let Some(registry) = crate::registry::get() {
        let own = registry.own().clone();
        reconcile(&own).await;
    }
}

/// The LAN addresses of the endpoint whose key is `key`, when this machine
/// listens on the LAN for its network: what a joining machine dials when
/// pkarr does not answer.
pub(crate) async fn resolve_key(key: &str, wait: Duration) -> Vec<SocketAddr> {
    let (Some(lookup), Some(id)) = (lookup(), crate::pkarr_node::endpoint_id_from_uri(key)) else {
        return Vec::new();
    };
    lookup.resolve_addrs(id, wait).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn ctx(principal: &str, mode: LanDiscovery, until: Option<i64>, admin: bool) -> LanContext {
        LanContext {
            principal: principal.into(),
            mode,
            until,
            admin,
            join: false,
        }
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
        assert!(!lan_active(LanDiscovery::Off, Some(now + 60), now));
        assert!(lan_active(LanDiscovery::Always, None, now));
        assert!(!lan_active(LanDiscovery::Window, None, now));
        assert!(lan_active(LanDiscovery::Window, Some(now + 600), now));
        assert!(lan_active(LanDiscovery::Window, Some(now - LAN_SKEW + 1), now));
        assert!(!lan_active(LanDiscovery::Window, Some(now - LAN_SKEW), now));
        // A deadline beyond the longest window is no window at all.
        assert!(lan_active(LanDiscovery::Window, Some(now + MAX_WINDOW_SECS), now));
        assert!(!lan_active(
            LanDiscovery::Window,
            Some(now + MAX_WINDOW_SECS + LAN_SKEW + 1),
            now
        ));
    }

    #[test]
    fn only_admins_advertise_and_joins_listen() {
        let now = 1_000;
        let contexts = vec![
            ctx("own", LanDiscovery::Always, None, true),
            ctx("worker", LanDiscovery::Window, Some(now + 60), false),
            ctx("off", LanDiscovery::Off, None, true),
            ctx("closed", LanDiscovery::Window, Some(now - 600), false),
            LanContext {
                principal: "joining".into(),
                mode: LanDiscovery::Off,
                until: None,
                admin: true,
                join: true,
            },
        ];
        let wanted = wanted(&contexts, now);
        assert_eq!(wanted.len(), 3);
        assert_eq!(wanted[&service_name("own")], true);
        assert_eq!(wanted[&service_name("worker")], false);
        assert_eq!(wanted[&service_name("joining")], false);
        assert!(!wanted.contains_key(&service_name("off")));
    }

    #[test]
    fn advertising_wins_when_a_join_names_a_network_already_held() {
        let mut join = ctx("n", LanDiscovery::Off, None, false);
        join.join = true;
        let wanted = wanted(&[join, ctx("n", LanDiscovery::Always, None, true)], 0);
        assert_eq!(wanted[&service_name("n")], true);
    }

    #[test]
    fn settings_without_the_field_read_off() {
        let settings: crate::config::NetworkSettings =
            serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(settings.lan_discovery, LanDiscovery::Off);
        assert_eq!(settings.lan_window_until, None);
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
        published: Arc<AtomicUsize>,
    }

    impl AddressLookup for Fake {
        fn publish(&self, _data: &EndpointData) {
            self.published.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn reconcile_builds_drops_and_rebuilds_on_a_change_of_role() {
        let built = Arc::new(AtomicUsize::new(0));
        let published = Arc::new(AtomicUsize::new(0));
        let lookup = {
            let built = built.clone();
            let published = published.clone();
            LanLookup::new(Box::new(move |_: &str, _: bool| {
                built.fetch_add(1, Ordering::SeqCst);
                Some(Arc::new(Fake {
                    published: published.clone(),
                }) as Arc<dyn AddressLookup>)
            }))
        };
        let mut wanted = BTreeMap::from([("a".to_string(), false), ("b".to_string(), true)]);
        assert!(lookup.reconcile(&wanted));
        assert_eq!(built.load(Ordering::SeqCst), 2);
        assert!(!lookup.reconcile(&wanted), "nothing to change");
        // Publishing reaches the advertising service only.
        lookup.publish(&EndpointData::new(Vec::new()));
        assert_eq!(published.load(Ordering::SeqCst), 1);
        wanted.insert("a".into(), true);
        wanted.remove("b");
        assert!(lookup.reconcile(&wanted));
        assert_eq!(built.load(Ordering::SeqCst), 3);
        assert_eq!(lookup.state(), BTreeMap::from([("a".to_string(), true)]));
        // A service built after a publish gets the last data at once.
        assert_eq!(published.load(Ordering::SeqCst), 2);
        assert!(lookup.reconcile(&BTreeMap::new()));
        assert!(lookup.state().is_empty());
        assert!(lookup.resolve(iroh::SecretKey::generate().public()).is_none());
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
