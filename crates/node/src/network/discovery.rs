//! The internet path of discovery: the node's iroh endpoint and everything
//! that rides on it.
//!
//! - **The direct announce** (`AnnounceCodec`) carries every `Announce`: an
//!   admin's to every member it knows, any other member's to its admins
//!   only. There is no shared gossip topic since network protocol 3
//!   (directory spec 2026-12-13, phase 4); admission decides who enters the
//!   table, and the admins push the rest over the membership feed.
//! - **mDNS** resolves keys on the LAN, as one of the endpoint's address
//!   lookups, only for a network whose principal turned it on
//!   (`lan_discovery.rs`). An endpoint it finds is never an announce target.
//! - **Relays**: n0's public relays (unless `--no-default-relays`), the
//!   dedicated ones the operator configured (`relay_peers`), and the member
//!   relays other nodes of the cluster announce. iroh holds the connection to
//!   a home relay and punches the NAT on its own, coordinated over the relay.
//! - **An embedded relay server** on TCP `p2p_port + 10000`, which serves
//!   whom `RelayGate` admits: everyone on a public relay (`serve_relay`), the
//!   admitted members on a node the internet reaches.
//! - **Request/response protocols** (tunnel, cluster logs, chat, lobby,
//!   audit, direct announce), one ALPN each; see `p2p.rs`.

use crate::anon_tunnel::{self, AnonTunnels};
use crate::cluster_logs::{self, ClusterLogs, ClusterLogsCodec, LogOutbound};
use crate::infer_tunnel::{self, InferTunnelCodec, TunnelOutbound};
use crate::network::{Network, P2PMessage, P2pLink, PeerInfo};
use crate::network_chat::{
    self, ChatOutbound, ChatRequest, ChatResponse, NetworkChat, NetworkChatCodec,
};
use crate::p2p::{self, Codec, EndpointAddr, EndpointId, LinkPath, P2p, RelayUrl, SecretKey};
use crate::reqlog::{self, AuditCodec, AuditEvent, AuditLog, AuditOutbound};
use anyhow::{Context, Result};
use futures::StreamExt;
use iroh::endpoint::Connection;
use iroh::Watcher;
use std::{
    collections::HashSet,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

/// Bound of one direct announce. An announce is about 1.3 KB; the room left
/// is for a node with many capabilities.
const ANNOUNCE_MAX_BYTES: usize = 64 * 1024;

/// Domain of the announce signature, so the bytes signed here can never be
/// replayed as a signature of anything else the node key signs.
const ANNOUNCE_SIGNATURE_DOMAIN: &[u8] = b"pom/announce-signature/1:";

/// How often the relay policy and the published addresses are
/// re-evaluated.
const POLICY_INTERVAL: Duration = Duration::from_secs(5);

/// How many member relays this node adds to its relay map at once.
const MEMBER_RELAYS: usize = 2;

/// One sealed `Announce` delivered to one endpoint, the way a visitor
/// announces itself (`Discovery::run`). The answer is an empty
/// acknowledgement.
#[derive(Debug, Clone, Default)]
pub(crate) struct AnnounceCodec;

#[async_trait::async_trait]
impl Codec for AnnounceCodec {
    const PROTOCOL: &'static str = "pom/announce-direct/1";
    type Request = Vec<u8>;
    type Response = ();

    async fn read_request<T>(&mut self, io: &mut T) -> std::io::Result<Vec<u8>>
    where
        T: futures::AsyncRead + Unpin + Send,
    {
        use futures::AsyncReadExt;
        let mut len = [0_u8; 4];
        io.read_exact(&mut len).await?;
        let len = u32::from_be_bytes(len) as usize;
        if len > ANNOUNCE_MAX_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "announce exceeds the size bound",
            ));
        }
        let mut sealed = vec![0_u8; len];
        io.read_exact(&mut sealed).await?;
        Ok(sealed)
    }

    async fn read_response<T>(&mut self, _io: &mut T) -> std::io::Result<()>
    where
        T: futures::AsyncRead + Unpin + Send,
    {
        Ok(())
    }

    async fn write_request<T>(&mut self, io: &mut T, sealed: Vec<u8>) -> std::io::Result<()>
    where
        T: futures::AsyncWrite + Unpin + Send,
    {
        use futures::AsyncWriteExt;
        io.write_all(&(sealed.len() as u32).to_be_bytes()).await?;
        io.write_all(&sealed).await
    }

    async fn write_response<T>(&mut self, _io: &mut T, _res: ()) -> std::io::Result<()>
    where
        T: futures::AsyncWrite + Unpin + Send,
    {
        Ok(())
    }
}

/// Where this node's announce for `network` goes: that network's chain
/// admins (principal and latest secondary, by key, so iroh resolves them
/// through mDNS or pkarr when no address is known yet), and the alive peers
/// of that network context - all of them on an admin, its admins alone on
/// any other member (need-to-know workers spec, 12.1).
///
/// `hints` are addresses learned for keys (pkarr dials): they only help
/// reach a key that is already a target here, and never add one. Another
/// network's admin, or an endpoint mDNS found on the LAN, is never a target
/// (network privacy spec, 3.1).
pub(crate) async fn announce_targets(
    network: &Network,
    own: EndpointId,
    hints: &std::collections::HashMap<EndpointId, Vec<String>>,
) -> Vec<(EndpointId, Vec<String>)> {
    let mut targets: std::collections::HashMap<EndpointId, Vec<String>> =
        std::collections::HashMap::new();
    if let Some((_, trust)) = network.admission_parts() {
        if trust.is_anchored() {
            for admin in trust.document().admins() {
                let id = crate::pkarr_node::PkarrNode::public_key_uri_from_hex(&admin.pubkey)
                    .and_then(|uri| crate::pkarr_node::endpoint_id_from_uri(&uri));
                if let Some(id) = id {
                    targets.insert(id, hints.get(&id).cloned().unwrap_or_default());
                }
            }
        }
    }
    let admin = network.self_is_admin();
    for peer in network.alive_peers().await {
        if !admin && !network.peer_is_admin(&peer) {
            continue;
        }
        if let Some(id) = peer.endpoint_id.as_deref().and_then(p2p::parse_endpoint_id) {
            targets.insert(id, peer.endpoint_dialable_addrs());
        }
    }
    targets.remove(&own);
    targets.into_iter().collect()
}

/// The remote membership an announce built here belongs to: the context the
/// registry routes its claimed cluster to, when that is not the own network.
async fn membership_of_announce(own: &Arc<Network>, data: &[u8]) -> Option<Arc<Network>> {
    let registry = crate::registry::get()?;
    if !Arc::ptr_eq(registry.own(), own) || registry.remote_ids().is_empty() {
        return None;
    }
    let message = serde_json::from_slice::<P2PMessage>(data).ok()?;
    let unspecified = std::net::SocketAddr::from(([0, 0, 0, 0], 0));
    let context = registry
        .context_for_message(&message, unspecified, None)
        .await;
    (!Arc::ptr_eq(&context.network, own)).then_some(context.network)
}

fn announce_signed_bytes(payload: &[u8]) -> Vec<u8> {
    let mut message = ANNOUNCE_SIGNATURE_DOMAIN.to_vec();
    message.extend_from_slice(payload);
    message
}

/// A sealed announce: the node key's signature over the announce, then the
/// announce itself. The signature is what binds the announce to the endpoint
/// it declares (`endpoint_id`), whoever delivered it.
pub(crate) fn seal_announce(secret: &SecretKey, payload: &[u8]) -> Vec<u8> {
    let signature = secret.sign(&announce_signed_bytes(payload));
    let mut sealed = signature.to_bytes().to_vec();
    sealed.extend_from_slice(payload);
    sealed
}

/// The announce inside a sealed one, when `author` signed it.
pub(crate) fn open_announce<'a>(sealed: &'a [u8], author: &EndpointId) -> Option<&'a [u8]> {
    const SIGNATURE_LEN: usize = 64;
    if sealed.len() < SIGNATURE_LEN {
        return None;
    }
    let (signature, payload) = sealed.split_at(SIGNATURE_LEN);
    let signature: [u8; SIGNATURE_LEN] = signature.try_into().ok()?;
    let signature = iroh::Signature::from_bytes(&signature);
    author
        .verify(&announce_signed_bytes(payload), &signature)
        .ok()
        .map(|_| payload)
}

/// The relay map entry of a relay URL. QUIC address discovery is only asked
/// of HTTPS relays: a node's embedded relay (`http://`) does not serve it.
pub(crate) fn relay_config(url: &RelayUrl) -> Arc<iroh::RelayConfig> {
    let quic = if url.scheme() == "https" {
        Some(Default::default())
    } else {
        None
    };
    Arc::new(iroh::RelayConfig::new(url.clone(), quic))
}

/// The textual addresses worth publishing about this endpoint: relay URLs
/// always, direct addresses only when public. A private address goes out in
/// `addr_candidates` already, and mDNS covers the LAN.
/// The IP the endpoint binds to alone: the advertised address, when the
/// operator held the announce to it (`Config.advertise_only`) and it belongs to
/// one of this machine's interfaces. Inside a container the advertised address
/// is usually the host's, not an interface here; the bind stays wide then.
pub(crate) fn held_bind_ip(network: &crate::network::Network) -> Option<std::net::IpAddr> {
    if !network.advertise_only() {
        return None;
    }
    let host = network.advertised_host()?;
    let ip: std::net::IpAddr = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .ok()?;
    is_local_interface(ip, &crate::addrs::local_addrs()).then_some(ip)
}

fn is_local_interface(ip: std::net::IpAddr, locals: &[crate::addrs::LocalAddr]) -> bool {
    locals
        .iter()
        .any(|local| local.ip.parse::<std::net::IpAddr>().ok() == Some(ip))
}

/// The LAN addresses a held endpoint binds beside the pinned one, each with
/// the prefix of its private range: the machine's RFC 1918 IPv4 addresses on
/// a physical interface (`addrs::lan_ipv4`). `advertise_only` keeps the
/// announces, pkarr and the HTTP/QUIC candidates to the pin; the bind still
/// needs the LAN so mDNS has an address to advertise and a LAN peer one to
/// reach. The pin itself is not repeated. Only for an IPv4 pin: an IPv6 pin
/// leaves iroh's own IPv4 socket on every interface, the LAN included.
/// The sockets of an endpoint held to its advertised address `ip`: one on
/// it, the default route, so iroh offers no Docker bridge or overlay
/// interface as a NAT traversal candidate; and one on each LAN address,
/// routed only to its private range and optional, so mDNS has an address to
/// advertise and a LAN peer one to reach. iroh refuses any socket of a
/// family added after that family's default, so the LAN ones go first.
fn held_bind(
    builder: iroh::endpoint::Builder,
    ip: std::net::IpAddr,
    port: u16,
    lan: &[(Ipv4Addr, u8)],
) -> Result<iroh::endpoint::Builder, iroh::endpoint::InvalidSocketAddr> {
    let mut held = builder;
    for (lan_ip, prefix) in lan {
        held = held.bind_addr_with_opts(
            SocketAddr::new(std::net::IpAddr::V4(*lan_ip), port),
            iroh::endpoint::BindOpts::default()
                .set_prefix_len(*prefix)
                .set_is_default_route(false)
                .set_is_required(false),
        )?;
    }
    held.bind_addr(SocketAddr::new(ip, port))
}

pub(crate) fn lan_bind_addrs(
    pinned: std::net::IpAddr,
    locals: &[crate::addrs::LocalAddr],
) -> Vec<(Ipv4Addr, u8)> {
    if pinned.is_ipv6() {
        return Vec::new();
    }
    crate::addrs::lan_ipv4(locals)
        .into_iter()
        .filter(|(ip, _)| std::net::IpAddr::V4(*ip) != pinned)
        .collect()
}

fn publishable_addrs(addr: &EndpointAddr) -> Vec<String> {
    p2p::addr_texts(addr)
        .into_iter()
        .filter(|text| match text.parse::<SocketAddr>() {
            Ok(socket) => !crate::addrs::is_private_or_local(&socket.ip().to_string()),
            Err(_) => true,
        })
        .collect()
}

/// Access control of the embedded relay server: `RelayGate` decides, per
/// connecting endpoint.
#[derive(Debug)]
struct GateAccess(Arc<crate::network::RelayGate>);

impl iroh_relay::server::AccessControl for GateAccess {
    async fn on_connect(
        &self,
        request: &iroh_relay::server::ClientRequest,
    ) -> iroh_relay::server::Access {
        let pass = request.auth_token();
        let connection = request.connection_id().to_string();
        if self.0.allows(
            &request.endpoint_id().to_string(),
            pass.as_deref(),
            &connection,
        ) {
            iroh_relay::server::Access::Allow
        } else {
            iroh_relay::server::Access::Deny {
                reason: Some("this relay serves the members of its own cluster".into()),
            }
        }
    }

    fn on_disconnect(
        &self,
        _endpoint_id: iroh::EndpointId,
        connection_id: iroh_relay::server::ConnectionId,
    ) {
        self.0.released(&connection_id.to_string());
    }
}

/// Starts the embedded relay server on `port` (TCP, plain HTTP). The payload
/// it carries is end-to-end encrypted QUIC between the two endpoints; TLS on
/// the relay would protect only the relay protocol, and a node on a bare IP
/// has no certificate to offer.
async fn start_relay_server(
    port: u16,
    gate: Arc<crate::network::RelayGate>,
) -> Result<iroh_relay::server::Server> {
    let mut relay =
        iroh_relay::server::RelayConfig::new(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)));
    relay.access = Arc::new(GateAccess(gate.clone()));
    let mut config = iroh_relay::server::ServerConfig::default();
    config.relay = Some(relay);
    match iroh_relay::server::Server::spawn(config).await {
        Ok(server) => Ok(server),
        Err(_) => {
            // A host without IPv6: the same server on IPv4 only.
            let mut relay = iroh_relay::server::RelayConfig::new(SocketAddr::from((
                Ipv4Addr::UNSPECIFIED,
                port,
            )));
            relay.access = Arc::new(GateAccess(gate));
            let mut config = iroh_relay::server::ServerConfig::default();
            config.relay = Some(relay);
            iroh_relay::server::Server::spawn(config)
                .await
                .map_err(|error| anyhow::anyhow!("relay server on port {port}: {error}"))
        }
    }
}

/// What every protocol handler and outbound call needs.
#[derive(Clone)]
struct Ctx {
    network: Arc<Network>,
    p2p: Arc<P2p>,
    chat: Arc<NetworkChat>,
    logs: Arc<ClusterLogs>,
    audit_log: Arc<AuditLog>,
    remote_audit_tx: mpsc::Sender<Vec<AuditEvent>>,
    /// Used only to forward an inbound tunnel request to this node's own
    /// servers on loopback - see `infer_tunnel::serve_loopback`.
    http: reqwest::Client,
}

/// Follows the paths of one connection for the screens and the traversal
/// counters, until it closes. A connection that starts on a relay and moves
/// to a direct path is a hole punch.
///
/// The task holds no `Connection`, only its path events and a weak handle. A
/// connection closes itself when its last handle is dropped; a clone held
/// here until the close would keep every connection open for good, and
/// iroh's keep-alive never lets one go idle. That is how dials that lost a
/// race, and connections gossip let go, piled up by the dozen per peer, each
/// still probing its paths.
fn link_tracker(network: Arc<Network>) -> Arc<dyn Fn(&Connection) + Send + Sync> {
    Arc::new(move |connection: &Connection| {
        let network = network.clone();
        let peer = connection.remote_id();
        let id = connection.stable_id();
        let weak = connection.weak_handle();
        let mut events = connection.path_events();
        let initial = p2p::selected_path(connection);
        tokio::spawn(async move {
            let peer_text = peer.to_string();
            let mut relayed_before = false;
            let mut hole_punched = false;
            let mut selected = initial;
            loop {
                match &selected {
                    Some(LinkPath::Relay(_)) => relayed_before = true,
                    Some(LinkPath::Direct(address)) if relayed_before && !hole_punched => {
                        hole_punched = true;
                        info!(
                            "Direct path to {} at {address} (hole punch succeeded)",
                            peer.fmt_short()
                        );
                        network.remember_hole_punch(Ok(()));
                        crate::discovery_log::event(
                            crate::discovery_log::Part::Relay,
                            crate::discovery_log::Level::Info,
                            "hole punch succeeded: a direct path replaced the relay",
                            Some(&peer.fmt_short().to_string()),
                        );
                    }
                    _ => {}
                }
                if let Some(path) = selected.clone() {
                    network.note_link(&peer_text, id, P2pLink::new(path, hole_punched));
                }
                selected = loop {
                    match events.next().await {
                        Some(iroh::endpoint::PathEvent::Selected { remote_addr, .. }) => {
                            // One line per switch: a count that keeps
                            // growing is the path flapping `advertise_only`
                            // exists to stop (p2p-network.md, "endpoint_addrs").
                            debug!(
                                "p2p: path to {} selected: {remote_addr:?}",
                                peer.fmt_short()
                            );
                            break p2p::link_path(&remote_addr);
                        }
                        // Events were lost: read the selection from the
                        // connection itself, holding it only for that read.
                        Some(iroh::endpoint::PathEvent::Lagged { .. }) => match weak.upgrade() {
                            Some(connection) => break p2p::selected_path(&connection),
                            None => {
                                network.drop_link(&peer_text, id);
                                return;
                            }
                        },
                        Some(_) => {}
                        None => {
                            network.drop_link(&peer_text, id);
                            return;
                        }
                    }
                };
            }
        });
    })
}

pub struct Discovery {
    pub announce_tx: mpsc::Sender<Vec<u8>>,
    pub dial_tx: mpsc::Sender<EndpointAddr>,
    ctx: Ctx,
    secret: SecretKey,
    udp_port: u16,
    relay_port: u16,
    /// Kept alive for the life of the loop: dropping the router closes the
    /// endpoint, and dropping the server stops relaying.
    router: iroh::protocol::Router,
    _relay_server: Option<iroh_relay::server::Server>,
    mdns: Arc<crate::lan_discovery::LanLookup>,
    dedicated_relays: Vec<RelayUrl>,
    /// n0's public relays this run may use (`--no-default-relays` empties it),
    /// added or removed by the network's relay policy.
    public_relays: Vec<(RelayUrl, Arc<iroh::RelayConfig>)>,
    announce_rx: mpsc::Receiver<Vec<u8>>,
    dial_rx: mpsc::Receiver<EndpointAddr>,
    tunnel_rx: mpsc::Receiver<TunnelOutbound>,
    log_rx: mpsc::Receiver<LogOutbound>,
    chat_rx: mpsc::Receiver<ChatOutbound>,
    audit_rx: mpsc::Receiver<AuditOutbound>,
    /// The ephemeral endpoint for tunnels through visitors' anonymous relays.
    anon: Arc<AnonTunnels>,
}

impl Discovery {
    /// Binds the endpoint under the node key (`secret`), so its `EndpointId`
    /// is the node's public key and stays the same across restarts.
    ///
    /// `relay_urls` are the dedicated relays (`relay_peers`, which includes the
    /// trust document's `relay_hints`); `use_default_relays` adds n0's public
    /// relays. `tunnel_rx` is created by the caller (`main.rs`): the gateway's
    /// HTTP server holds the matching sender before this function runs.
    #[allow(clippy::too_many_arguments)]
    pub async fn new(
        udp_port: u16,
        relay_urls: &[String],
        use_default_relays: bool,
        direct_only: bool,
        network: Arc<Network>,
        secret: SecretKey,
        tunnel_rx: mpsc::Receiver<TunnelOutbound>,
        log_rx: mpsc::Receiver<LogOutbound>,
        logs: Arc<ClusterLogs>,
        chat_rx: mpsc::Receiver<ChatOutbound>,
        chat: Arc<NetworkChat>,
        audit_rx: mpsc::Receiver<AuditOutbound>,
        audit_log: Arc<AuditLog>,
        plugins: Arc<crate::plugins::PluginManager>,
    ) -> Result<Self> {
        let port = udp_port.saturating_add(p2p::P2P_PORT_OFFSET);

        let mut dedicated_relays = Vec::new();
        for text in relay_urls {
            match p2p::relay_url(text) {
                Some(url) => dedicated_relays.push(url),
                None => warn!("relay_peers: {text} is not a relay URL (https://... or http://...)"),
            }
        }
        let public_relays: Vec<(RelayUrl, Arc<iroh::RelayConfig>)> =
            if use_default_relays && !direct_only {
                // n0's relays and the project's own (`p2p::PROJECT_RELAYS`).
                let defaults = iroh::RelayMode::Default.relay_map();
                let mut relays: Vec<(RelayUrl, Arc<iroh::RelayConfig>)> = defaults
                    .urls::<Vec<RelayUrl>>()
                    .into_iter()
                    .filter_map(|url| Some((url.clone(), defaults.get(&url)?)))
                    .collect();
                for url in p2p::project_relays() {
                    if !relays.iter().any(|(known, _)| *known == url) {
                        let config = relay_config(&url);
                        relays.push((url, config));
                    }
                }
                relays
            } else {
                Vec::new()
            };
        // The network's relay policy decides the first map too; the policy
        // round keeps the map in line with it afterwards (`apply_connections`).
        // A direct-only node keeps no relay client at all (`--no-iroh`): the
        // map stays empty whatever the policy asks for.
        let connections = network.relay_gate().policy();
        let relay_map = iroh::RelayMap::empty();
        if !direct_only {
            if connections.allows_public() {
                for (url, config) in &public_relays {
                    relay_map.insert(url.clone(), config.clone());
                }
            }
            if connections.allows_any() {
                for url in &dedicated_relays {
                    relay_map.insert(url.clone(), relay_config(url));
                }
            }
        }
        network.set_dedicated_relays(dedicated_relays.iter().map(|url| url.to_string()));

        let book = iroh::address_lookup::MemoryLookup::new();
        let only_ip = held_bind_ip(&network);
        network.set_bind_held(only_ip.is_some());
        let lan = only_ip
            .map(|ip| lan_bind_addrs(ip, &crate::addrs::local_addrs()))
            .unwrap_or_default();
        if let Some(ip) = only_ip {
            if lan.is_empty() {
                info!("p2p: binding the endpoint to the advertised address {ip} only");
            } else {
                let lan_text: Vec<String> =
                    lan.iter().map(|(ip, len)| format!("{ip}/{len}")).collect();
                info!(
                    "p2p: binding the endpoint to the advertised address {ip}, and on the LAN to {}",
                    lan_text.join(", ")
                );
            }
        }
        let endpoint = Self::bind(port, only_ip, &lan, &secret, &relay_map, &book).await?;
        if let Some(pinned) = network.advertised_host() {
            let host = pinned.trim_start_matches('[').trim_end_matches(']');
            if let Ok(ip) = host.parse::<std::net::IpAddr>() {
                endpoint.add_external_addr(SocketAddr::new(ip, port)).await;
            }
        }

        // mDNS is off until a network's principal asks for it (LAN discovery
        // spec, 2026-12-20): one switchable lookup for the endpoint's life,
        // whose services the policy round builds and drops
        // (`lan_discovery::reconcile`). An endpoint it finds is never an
        // announce target (network privacy spec, 3.2).
        let mdns = crate::lan_discovery::LanLookup::for_endpoint(endpoint.id());
        if let Ok(services) = endpoint.address_lookup() {
            services.add(mdns.clone());
        }
        crate::lan_discovery::install(mdns.clone());
        crate::lan_discovery::reconcile(&network).await;

        let p2p = P2p::new(endpoint.clone(), book);
        let tracker = link_tracker(network.clone());
        p2p.set_on_connection(tracker.clone());
        infer_tunnel::set_stream_transport(p2p.clone());

        let (remote_audit_tx, mut remote_audit_rx) =
            mpsc::channel::<Vec<AuditEvent>>(reqlog::AUDIT_TRANSPORT_QUEUE_CAPACITY);
        let remote_audit_log = audit_log.clone();
        tokio::spawn(async move {
            while let Some(events) = remote_audit_rx.recv().await {
                for event in events {
                    if !plugins
                        .ingest_audit_event(crate::plugins::LOGS_PLUGIN_CODE, event.clone())
                        .await
                        && !remote_audit_log.try_ingest_remote_ordered(event)
                    {
                        warn!("received audit entered neither the plugin nor the local fallback");
                    }
                }
            }
        });

        let ctx = Ctx {
            network: network.clone(),
            p2p: p2p.clone(),
            chat,
            logs,
            audit_log,
            remote_audit_tx,
            http: reqwest::Client::new(),
        };

        let router = Self::router(&endpoint, &ctx, tracker);
        let relay_server = if direct_only {
            None
        } else {
            match start_relay_server(port, network.relay_gate()).await {
                Ok(server) => {
                    info!("p2p: relay server on TCP {port}");
                    Some(server)
                }
                Err(error) => {
                    warn!(
                        "p2p: no relay server, this node will not relay for its cluster: {error:#}"
                    );
                    None
                }
            }
        };
        network.relay_gate().set_available(relay_server.is_some());

        info!(
            "p2p: endpoint {} on UDP {port}, {} relay(s) configured",
            endpoint.id(),
            relay_map.len()
        );

        let anon = {
            let handler_ctx = ctx.clone();
            let handler: anon_tunnel::AnonHandler = Arc::new(move |caller, request| {
                let ctx = handler_ctx.clone();
                Box::pin(async move { answer_anon_request(&ctx, caller, request).await })
            });
            let members = network.clone();
            let is_member: anon_tunnel::MemberCheck = Arc::new(move |node_id, pubkey| {
                let network = members.clone();
                Box::pin(async move { network.is_member_key(&node_id, &pubkey).await })
            });
            Arc::new(if direct_only {
                // `--no-iroh`: no ephemeral endpoint, homed nowhere, ever.
                AnonTunnels::disabled(secret.clone(), network.node_id.clone(), handler, is_member)
            } else {
                AnonTunnels::new(secret.clone(), network.node_id.clone(), handler, is_member)
            })
        };

        let (announce_tx, announce_rx) = mpsc::channel(64);
        let (dial_tx, dial_rx) = mpsc::channel(64);
        Ok(Discovery {
            anon,
            announce_tx,
            dial_tx,
            ctx,
            secret,
            udp_port,
            relay_port: port,
            router,
            _relay_server: relay_server,
            mdns,
            dedicated_relays,
            public_relays,
            announce_rx,
            dial_rx,
            tunnel_rx,
            log_rx,
            chat_rx,
            audit_rx,
        })
    }

    /// Binds on both stacks, falling back to IPv4 alone on a host without
    /// IPv6.
    async fn bind(
        port: u16,
        only_ip: Option<std::net::IpAddr>,
        lan: &[(Ipv4Addr, u8)],
        secret: &SecretKey,
        relay_map: &iroh::RelayMap,
        book: &iroh::address_lookup::MemoryLookup,
    ) -> Result<iroh::Endpoint> {
        let builder = || {
            iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
                .secret_key(secret.clone())
                .relay_mode(iroh::RelayMode::Custom(relay_map.clone()))
                .address_lookup(book.clone())
        };
        if let Some(ip) = only_ip {
            return held_bind(builder(), ip, port, lan)?
                .bind()
                .await
                .with_context(|| format!("binding the endpoint on {ip} UDP {port}"));
        }
        let dual = builder()
            .bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?
            .bind_addr(SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)))?
            .bind()
            .await;
        match dual {
            Ok(endpoint) => Ok(endpoint),
            Err(error) => {
                debug!("p2p: dual-stack bind failed ({error}), trying IPv4 only");
                Ok(builder()
                    .bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?
                    .bind()
                    .await
                    .with_context(|| format!("binding the endpoint on UDP {port}"))?)
            }
        }
    }

    fn router(
        endpoint: &iroh::Endpoint,
        ctx: &Ctx,
        tracker: Arc<dyn Fn(&Connection) + Send + Sync>,
    ) -> iroh::protocol::Router {
        let stream_tunnel = StreamTunnel {
            ctx: ctx.clone(),
            tracker: tracker.clone(),
        };
        let tunnel = {
            let ctx = ctx.clone();
            p2p::Serve::new(InferTunnelCodec, move |connection: Connection, request| {
                let ctx = ctx.clone();
                async move { answer_tunnel_request(&ctx, &connection, request).await }
            })
            .on_connection(tracker.clone())
        };
        let lobby = {
            let ctx = ctx.clone();
            p2p::Serve::new(
                crate::network_lobby::LobbyCodec,
                move |connection: Connection, request| {
                    let ctx = ctx.clone();
                    async move {
                        answer_lobby_request(
                            &ctx,
                            &ctx.network,
                            &ctx.chat,
                            connection.remote_id(),
                            request,
                        )
                        .await
                    }
                },
            )
            .on_connection(tracker.clone())
        };
        let chat = {
            let ctx = ctx.clone();
            p2p::Serve::new(NetworkChatCodec, move |connection: Connection, request| {
                let ctx = ctx.clone();
                async move { answer_chat_request(&ctx, connection.remote_id(), request).await }
            })
            .on_connection(tracker.clone())
        };
        let direct_announce = {
            let ctx = ctx.clone();
            p2p::Serve::new(
                AnnounceCodec,
                move |connection: Connection, sealed: Vec<u8>| {
                    let ctx = ctx.clone();
                    async move { handle_announce(&ctx, connection.remote_id(), &sealed).await }
                },
            )
            .on_connection(tracker.clone())
        };
        let logs = {
            let ctx = ctx.clone();
            p2p::Serve::new(ClusterLogsCodec, move |connection: Connection, request| {
                let ctx = ctx.clone();
                async move {
                    let accepted = match ctx.network.live_node_of(&connection.remote_id()).await {
                        Some(sender) => ctx.logs.try_ingest_remote(&sender, request),
                        None => false,
                    };
                    if !accepted {
                        debug!(
                            "cluster-logs: batch refused from {}",
                            connection.remote_id().fmt_short()
                        );
                    }
                    cluster_logs::LogResponse { accepted }
                }
            })
            .on_connection(tracker.clone())
        };
        let audit = {
            let ctx = ctx.clone();
            p2p::Serve::new(AuditCodec, move |connection: Connection, request| {
                let ctx = ctx.clone();
                async move {
                    let ordered = match ctx.network.live_node_of(&connection.remote_id()).await {
                        Some(sender) => ctx.audit_log.order_remote_events(&sender, request),
                        None => None,
                    };
                    let accepted = match ordered {
                        Some(events) if events.is_empty() => true,
                        Some(events) => match ctx.remote_audit_tx.try_send(events) {
                            Ok(()) => true,
                            Err(error) => error
                                .into_inner()
                                .into_iter()
                                .all(|event| ctx.audit_log.try_ingest_remote_ordered(event)),
                        },
                        None => false,
                    };
                    if !accepted {
                        debug!(
                            "request-audit: event refused from {}",
                            connection.remote_id().fmt_short()
                        );
                    }
                    reqlog::AuditResponse { accepted }
                }
            })
            .on_connection(tracker)
        };
        iroh::protocol::Router::builder(endpoint.clone())
            .accept(InferTunnelCodec::PROTOCOL.as_bytes(), tunnel)
            .accept(
                infer_tunnel::INFER_TUNNEL_STREAM_PROTOCOL.as_bytes(),
                stream_tunnel,
            )
            .accept(crate::network_lobby::LobbyCodec::PROTOCOL.as_bytes(), lobby)
            .accept(NetworkChatCodec::PROTOCOL.as_bytes(), chat)
            .accept(ClusterLogsCodec::PROTOCOL.as_bytes(), logs)
            .accept(AnnounceCodec::PROTOCOL.as_bytes(), direct_announce)
            .accept(AuditCodec::PROTOCOL.as_bytes(), audit)
            .spawn()
    }

    pub async fn run(self) {
        let Discovery {
            announce_tx: _,
            dial_tx: _,
            ctx,
            secret,
            udp_port,
            relay_port,
            router,
            _relay_server,
            mdns,
            dedicated_relays,
            public_relays,
            mut announce_rx,
            mut dial_rx,
            mut tunnel_rx,
            mut log_rx,
            mut chat_rx,
            mut audit_rx,
            anon,
        } = self;
        let endpoint = router.endpoint().clone();
        // The LAN lookup the policy round switches: held for the life of the
        // loop (the endpoint holds it too).
        let _mdns = mdns;
        let mut policy = PolicyState::default();
        // The first map already follows the policy (`new`).
        let first = ctx.network.relay_gate().policy();
        policy.public_off = !first.allows_public();
        policy.dedicated_off = !first.allows_any();
        let mut policy_tick = tokio::time::interval(POLICY_INTERVAL);
        policy_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let network = ctx.network.clone();
        // The remote memberships' Chats (spec 2026-11-28, plan task 4.5):
        // each queued action goes to that network's principal.
        let (remote_chat_tx, mut remote_chat_rx) = tokio::sync::mpsc::channel(32);
        network_chat::install_remote_outbound(remote_chat_tx);
        loop {
            tokio::select! {
                msg = announce_rx.recv() => {
                    let Some(data) = msg else { break };
                    let sealed = seal_announce(&secret, &data);
                    // The announce belongs to one network context, the one
                    // whose cluster it claims: a remote membership's, or the
                    // own network's. It goes to that network's targets and to
                    // no other network's (network privacy spec, 3.1).
                    let context = membership_of_announce(&network, &data)
                        .await
                        .unwrap_or_else(|| network.clone());
                    let targets = announce_targets(&context, endpoint.id(), &policy.hints).await;
                    debug!(
                        "announce for {}: {} target(s)",
                        context.net_id().unwrap_or_default(),
                        targets.len()
                    );
                    for (peer_id, addrs) in targets {
                        if ctx.p2p.backing_off(&peer_id) && !ctx.p2p.is_connected(&peer_id) {
                            debug!("announce to {}: backing off", peer_id.fmt_short());
                            continue;
                        }
                        let transport = ctx.p2p.clone();
                        let sealed = sealed.clone();
                        tokio::spawn(async move {
                            if let Err(error) =
                                transport.call(AnnounceCodec, peer_id, &addrs, sealed).await
                            {
                                debug!("announce to {}: {error}", peer_id.fmt_short());
                            }
                        });
                    }
                }
                addr = dial_rx.recv() => {
                    let Some(addr) = addr else { break };
                    // Already connected or backing off: no new dial.
                    if ctx.p2p.is_connected(&addr.id) || ctx.p2p.backing_off(&addr.id) {
                        continue;
                    }
                    info!("pkarr: dialling {}", addr.id.fmt_short());
                    ctx.p2p.learn(addr.id, &p2p::addr_texts(&addr));
                    policy.hints.insert(addr.id, p2p::addr_texts(&addr));
                }
                _ = policy_tick.tick() => {
                    ctx.chat.purge_stale_threads();
                    crate::lan_discovery::reconcile(&network).await;
                    if network.is_principal() {
                        for room_id in ctx.chat.take_closed_threads() {
                            let closed = network_chat::ChatAction::LobbyClosed {
                                message_id: uuid::Uuid::new_v4().simple().to_string(),
                                room_id,
                                sender_node_id: network.node_id.clone(),
                                recipient_node_id: None,
                                sent_at: chrono::Utc::now(),
                            };
                            relay_chat(&ctx, &network, &ctx.chat, closed, None).await;
                        }
                    }
                    // With no relay allowed, no tunnel through a visitor's
                    // anonymous relay either. A direct-only node has neither
                    // (`--no-iroh`).
                    if network.is_detached()
                        || network.is_direct_only()
                        || !network.relay_gate().policy().allows_any()
                    {
                        anon.sync(&[]).await;
                        network.set_anon_tunnel(None);
                    } else {
                        anon.sync(&network.anonymous_relays()).await;
                        network.set_anon_tunnel(anon.address().await);
                    }
                    apply_policy(
                        &ctx,
                        &endpoint,
                        &dedicated_relays,
                        &public_relays,
                        udp_port,
                        relay_port,
                        &mut policy,
                    ).await;
                }
                out = tunnel_rx.recv() => {
                    let Some(TunnelOutbound { peer_id, addr_candidates, request, reply }) = out else { break };
                    let transport = ctx.p2p.clone();
                    let network = network.clone();
                    let anon = anon.clone();
                    tokio::spawn(async move {
                        // Through a visitor's anonymous relay first when the
                        // main connection would cross a public one; back to
                        // the main endpoint only when the request never left.
                        let target = if network.prefers_anon_tunnel(&peer_id).await {
                            network.anon_tunnel_of(&peer_id).await
                        } else {
                            None
                        };
                        let anon_result = match &target {
                            Some(target) => Some(anon.call(target, request.clone()).await),
                            None => None,
                        };
                        let result = match anon_result {
                            Some(Ok(response)) => Ok(response),
                            Some(Err(p2p::CallError::AfterDispatch(error))) => {
                                Err(p2p::CallError::AfterDispatch(error))
                            }
                            Some(Err(p2p::CallError::BeforeRequest(error))) => {
                                debug!(
                                    "anon-tunnel: no call to {} ({error}), using the main endpoint",
                                    peer_id.fmt_short()
                                );
                                transport
                                    .call(InferTunnelCodec, peer_id, &addr_candidates, request)
                                    .await
                            }
                            None => {
                                transport
                                    .call(InferTunnelCodec, peer_id, &addr_candidates, request)
                                    .await
                            }
                        }
                        .map_err(infer_tunnel::TunnelDeliveryError::from);
                        if let Err(error) = &result {
                            debug!("infer-tunnel: outbound call to {} failed: {error}", peer_id.fmt_short());
                        }
                        let _ = reply.send(result);
                    });
                }
                out = log_rx.recv() => {
                    let Some(LogOutbound { peer_id, addr_candidates, request }) = out else { break };
                    // A batch of logs never dials a peer that is backing off:
                    // that is what closed the loop of dials every 100 ms.
                    if ctx.p2p.backing_off(&peer_id) && !ctx.p2p.is_connected(&peer_id) {
                        ctx.logs.try_send_dropped(request.entries.len() as u64 + request.dropped);
                        continue;
                    }
                    let transport = ctx.p2p.clone();
                    tokio::spawn(async move {
                        if let Err(error) = transport
                            .call(ClusterLogsCodec, peer_id, &addr_candidates, request)
                            .await
                        {
                            debug!("cluster-logs: send to {} failed: {error}", peer_id.fmt_short());
                        }
                    });
                }
                out = chat_rx.recv() => {
                    let Some(ChatOutbound { request, reply }) = out else { break };
                    if !ctx.chat.enabled() {
                        let _ = reply.send(ChatResponse::rejected("network_chat_disabled"));
                        continue;
                    }
                    // The Chat names its members to each other, and visitors
                    // never learn of each other unless the network opens it.
                    if network.is_visitor() && !ctx.chat.visitors_allowed().await {
                        let _ = reply.send(ChatResponse::rejected("visitor_has_no_chat"));
                        continue;
                    }
                    if network.is_principal() {
                        let result =
                            accept_original_chat(&ctx, &network, &ctx.chat, request, None).await;
                        let _ = reply.send(result);
                        continue;
                    }
                    let Some((peer_id, addr_candidates)) = network.principal_peer().await else {
                        let _ = reply.send(ChatResponse::rejected("principal_unavailable"));
                        continue;
                    };
                    let transport = ctx.p2p.clone();
                    let chat = ctx.chat.clone();
                    tokio::spawn(async move {
                        let action = request.action.clone();
                        let response = match transport
                            .call(NetworkChatCodec, peer_id, &addr_candidates, request)
                            .await
                        {
                            Ok(response) => response,
                            Err(error) => ChatResponse::rejected(error.to_string()),
                        };
                        // The principal relays to everyone but the sender
                        // (`relay_chat`), so the sender keeps its own copy
                        // once the principal accepted it. Without this a
                        // member's message reached the others and never
                        // its own screen.
                        if response.accepted {
                            if let Err(error) = chat.accept(action) {
                                debug!("network-chat: could not keep the sent action: {error}");
                            }
                        }
                        let _ = reply.send(response);
                    });
                }
                out = remote_chat_rx.recv() => {
                    let Some((network_id, ChatOutbound { request, reply })) = out else { continue };
                    let Some(context) = crate::registry::get().and_then(|registry| registry.get(&network_id)) else {
                        let _ = reply.send(ChatResponse::rejected("network_unreachable"));
                        continue;
                    };
                    let Some((peer_id, addr_candidates)) = context.principal_peer().await else {
                        let _ = reply.send(ChatResponse::rejected("principal_unavailable"));
                        continue;
                    };
                    let transport = ctx.p2p.clone();
                    tokio::spawn(async move {
                        let action = request.action.clone();
                        let response = match transport
                            .call(NetworkChatCodec, peer_id, &addr_candidates, request)
                            .await
                        {
                            Ok(response) => response,
                            Err(error) => ChatResponse::rejected(error.to_string()),
                        };
                        // As for the own network: the principal relays to
                        // everyone but the sender, which keeps its own copy.
                        if response.accepted {
                            if let Some(chat) = network_chat::remote_chat(&network_id) {
                                if let Err(error) = chat.accept(action) {
                                    debug!("network-chat: could not keep the sent action: {error}");
                                }
                            }
                        }
                        let _ = reply.send(response);
                    });
                }
                out = audit_rx.recv() => {
                    let Some(AuditOutbound { peer_id, addr_candidates, event }) = out else { break };
                    let transport = ctx.p2p.clone();
                    tokio::spawn(async move {
                        if let Err(error) = transport
                            .call(AuditCodec, peer_id, &addr_candidates, event)
                            .await
                        {
                            debug!("request-audit: send to {} failed: {error}", peer_id.fmt_short());
                        }
                    });
                }
            }
        }
        let _ = router.shutdown().await;
    }
}

/// What the periodic policy round remembers between rounds.
#[derive(Default)]
struct PolicyState {
    /// Addresses pkarr resolved for keys this node dialed: hints for
    /// reaching a key `announce_targets` already names, never a target by
    /// themselves.
    hints: std::collections::HashMap<EndpointId, Vec<String>>,
    /// Member relays this node added to its relay map.
    member_relays: HashSet<RelayUrl>,
    /// n0's public relays were taken out of the map by the relay policy.
    public_off: bool,
    /// The dedicated relays were taken out of the map by the relay policy.
    dedicated_off: bool,
}

/// Keeps n0's public relays and the dedicated ones in the endpoint's relay
/// map only while the network's `Connections` allow them. Member relays
/// follow the same policy in `apply_policy`. A relay that leaves the map is
/// one this endpoint stops connecting to, so no path through it remains on
/// this side, whatever the other side would like.
async fn apply_connections(
    endpoint: &iroh::Endpoint,
    connections: crate::config::Connections,
    dedicated: &[RelayUrl],
    public: &[(RelayUrl, Arc<iroh::RelayConfig>)],
    policy: &mut PolicyState,
) {
    let public_off = !connections.allows_public();
    if public_off != policy.public_off {
        for (url, config) in public {
            if public_off {
                endpoint.remove_relay(url).await;
            } else {
                endpoint.insert_relay(url.clone(), config.clone()).await;
            }
        }
        info!(connections = ?connections, "p2p: n0's public relays {}", if public_off { "off" } else { "on" });
        policy.public_off = public_off;
    }
    let dedicated_off = !connections.allows_any();
    if dedicated_off != policy.dedicated_off {
        for url in dedicated {
            if dedicated_off {
                endpoint.remove_relay(url).await;
            } else {
                endpoint.insert_relay(url.clone(), relay_config(url)).await;
            }
        }
        info!(connections = ?connections, "p2p: dedicated relays {}", if dedicated_off { "off" } else { "on" });
        policy.dedicated_off = dedicated_off;
    }
}

/// Whether the relays saw this machine at one of its own addresses, so no NAT
/// stands between it and the internet: the IPv4 the report names, or its IPv6
/// when that is a global address of an interface here (a temporary one too:
/// outgoing IPv6 usually leaves from it, and it sits behind the same firewall
/// as the stable one). Answers `(ipv4, ipv6)`, `None` while the report names
/// neither family.
fn untranslated(
    seen_v4: Option<std::net::Ipv4Addr>,
    seen_v6: Option<std::net::Ipv6Addr>,
    locals: &[crate::addrs::LocalAddr],
) -> Option<(bool, bool)> {
    if seen_v4.is_none() && seen_v6.is_none() {
        return None;
    }
    let own = |ip: std::net::IpAddr| {
        locals.iter().any(|local| {
            !local.deprecated
                && local
                    .ip
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|parsed| parsed == ip)
        })
    };
    let v4 = seen_v4.is_some_and(|ip| own(ip.into()));
    let v6 = seen_v6
        .is_some_and(|ip| !crate::addrs::is_private_or_local(&ip.to_string()) && own(ip.into()));
    Some((v4, v6))
}

/// One policy round: whom the relay server admits and under which URL this
/// node offers it, which member relays this node uses, which dial addresses
/// it learns, what the `Announce` publishes as this endpoint's
/// addresses, and what the NAT report says about reachability.
#[allow(clippy::too_many_arguments)]
async fn apply_policy(
    ctx: &Ctx,
    endpoint: &iroh::Endpoint,
    dedicated: &[RelayUrl],
    public: &[(RelayUrl, Arc<iroh::RelayConfig>)],
    udp_port: u16,
    relay_port: u16,
    policy: &mut PolicyState,
) {
    let network = &ctx.network;
    let peers = network.alive_peers().await;
    let gate = network.relay_gate();
    // A direct-only node keeps no relay client: the policy round finds no
    // dedicated and no public relays to put on its endpoint, whatever the
    // network allows (`--no-iroh`).
    let direct_only = network.is_direct_only();
    let dedicated: &[RelayUrl] = if direct_only { &[] } else { dedicated };
    let public: &[(RelayUrl, Arc<iroh::RelayConfig>)] = if direct_only { &[] } else { public };
    // The endpoint serves the own network and every remote membership: its
    // map holds what the most permissive of them allows, and each connection
    // is checked against its own network's policy (`tunnel_destination_for`).
    let mut connections = gate.policy();
    if let Some(registry) = crate::registry::get() {
        if Arc::ptr_eq(registry.own(), network) {
            for id in registry.remote_ids() {
                if let Some(remote) = registry.get(&id) {
                    connections = connections.most_permissive(remote.relay_gate().policy());
                }
            }
        }
    }
    apply_connections(endpoint, connections, dedicated, public, policy).await;
    gate.set_members(peers.iter().filter_map(|peer| peer.endpoint_id.clone()));
    gate.set_admin(network.self_is_admin());
    let public_admin = gate.public_roles() || crate::registry::is_public_admin(network).await;
    if gate.set_public_admin(public_admin) && gate.everyone_requested() {
        if gate.public_roles() {
            info!("relay: relaying for everyone (--public-roles)");
        } else if public_admin {
            info!("relay: relaying for everyone, as an admin of a public network");
        } else {
            warn!("relay: relaying for everyone is asked for but ignored - only an admin of a public network serves a public relay");
        }
    }

    // Reachability, from the NAT report: the public address the relays saw,
    // in either family, is one of this machine's own addresses, so nothing
    // translates it.
    if let Some(report) = endpoint.net_report().get() {
        if let Some(global) = report.global_v4 {
            network.set_observed_addr(&format!("{}:{udp_port}", global.ip()));
        }
        let seen_v4 = report.global_v4.map(|addr| *addr.ip());
        let seen_v6 = report.global_v6.map(|addr| *addr.ip());
        let locals = crate::addrs::local_addrs();
        if let Some((v4, v6)) = untranslated(seen_v4, seen_v6, &locals) {
            let public = v4 || v6;
            network.set_nat_status(if public { "public" } else { "private" });
            gate.set_reachable(public);
            gate.set_reachable_v4(v4);
        }
    }
    let offer_url = network
        .effective_host()
        .filter(|host| {
            !crate::addrs::is_private_or_local(host.trim_start_matches('[').trim_end_matches(']'))
        })
        .map(|host| format!("http://{host}:{relay_port}"));
    gate.set_url(offer_url);

    // Member relays: the ones the table announces, beside the dedicated
    // ones, up to a cap. A dedicated relay is a public one and carries no
    // file transfer, so a node behind NAT needs a member relay as well.
    // A direct-only node (`--no-iroh`) is never a relay client: no punch,
    // no relay path, whatever the network policy allows (spec 2026-11-15).
    let wanted: Vec<RelayUrl> = peers
        .iter()
        .filter(|_| connections.allows_any() && !network.is_direct_only())
        .filter(|peer| peer.node_id != network.node_id)
        .filter_map(|peer| peer.relay.as_ref()?.url.as_deref().and_then(p2p::relay_url))
        .filter(|url| !dedicated.contains(url))
        .take(MEMBER_RELAYS)
        .collect();
    for url in &wanted {
        if policy.member_relays.insert(url.clone()) {
            info!("p2p: using member relay {url}");
            endpoint.insert_relay(url.clone(), relay_config(url)).await;
        }
    }
    let stale: Vec<RelayUrl> = policy
        .member_relays
        .iter()
        .filter(|url| !wanted.contains(url))
        .cloned()
        .collect();
    for url in stale {
        endpoint.remove_relay(&url).await;
        policy.member_relays.remove(&url);
    }
    let connected: Vec<String> = endpoint
        .home_relay_status()
        .get()
        .iter()
        .filter(|status| status.is_connected())
        .map(|status| status.url().to_string())
        .collect();
    // The endpoint should hold a relay when one is configured for it: a
    // dedicated one, a member's, or the public ones the network allows.
    let relay_expected = !direct_only
        && !network.is_detached()
        && (!dedicated.is_empty()
            || !wanted.is_empty()
            || (connections.allows_public() && !public.is_empty()));
    crate::discovery_log::set_relays(connected.clone(), relay_expected);
    network.set_relays_in_use(connected);

    // Every admitted peer's dial addresses, which is how this node's own
    // calls and announces reach it.
    if !network.is_detached() {
        for peer in &peers {
            let Some(id) = peer.endpoint_id.as_deref().and_then(p2p::parse_endpoint_id) else {
                continue;
            };
            if id != endpoint.id() {
                ctx.p2p.learn(id, &peer.endpoint_dialable_addrs());
            }
        }
    }

    let addrs = publishable_addrs(&endpoint.addr());
    if network.set_endpoint_addrs(addrs.clone()) {
        info!("p2p: announcing {} address(es): {:?}", addrs.len(), addrs);
    }
}

/// An `Announce` that came over the direct announce.
/// `caller` is the endpoint the announce arrived from: an announce is
/// believed only from its own author (network privacy spec, 3.3).
async fn handle_announce(ctx: &Ctx, caller: EndpointId, sealed: &[u8]) {
    // The author is the endpoint the announce declares; its signature has to
    // verify before anything in it is believed.
    const SIGNATURE_LEN: usize = 64;
    let Some(payload) = sealed.get(SIGNATURE_LEN..) else {
        return;
    };
    let Ok(message) = serde_json::from_slice::<P2PMessage>(payload) else {
        return;
    };
    // The announce belongs to the own network or to a remote membership
    // sharing this endpoint, by the cluster it claims (`registry`).
    let routed = match crate::registry::get() {
        Some(registry) if Arc::ptr_eq(registry.own(), &ctx.network) => {
            let unspecified = std::net::SocketAddr::from(([0, 0, 0, 0], 0));
            registry
                .context_for_message(&message, unspecified, None)
                .await
                .network
        }
        _ => ctx.network.clone(),
    };
    let network = &routed;
    // Off the network (discovery off, or taken off by its operator): nothing
    // a peer says is heard, and nobody is dialed because of it.
    if network.is_detached() {
        return;
    }
    let (cluster_logs_enabled, quic, network_chat_enabled, timestamp, claimed_cluster) =
        match &message {
            P2PMessage::Announce {
                cluster_logs_enabled,
                quic,
                network_chat_enabled,
                timestamp,
                net_id,
                ..
            } => (
                *cluster_logs_enabled,
                *quic,
                *network_chat_enabled,
                *timestamp,
                net_id.clone(),
            ),
            _ => return,
        };

    let Some(peer) = peer_from_announce(message) else {
        return;
    };
    let node_id = peer.node_id.clone();
    let (pubkey, tls) = (peer.pubkey.clone(), peer.tls);
    let Some(author) = peer.endpoint_id.as_deref().and_then(p2p::parse_endpoint_id) else {
        warn!("p2p: dropped an Announce without an endpoint id");
        return;
    };
    if open_announce(sealed, &author).is_none() {
        warn!(
            "p2p: dropped an Announce from {} whose signature does not verify",
            author.fmt_short()
        );
        return;
    }
    if author == ctx.p2p.id() {
        return;
    }
    if let Some(reason) = refuse_announce(
        network,
        caller,
        author,
        timestamp,
        claimed_cluster.as_deref(),
        &peer,
        chrono::Utc::now(),
    ) {
        debug!(
            "p2p: dropped an Announce from {} delivered by {}: {reason}",
            author.fmt_short(),
            caller.fmt_short()
        );
        return;
    }

    // Never `admit_peer` here: the probe may need the tunnel, and a probe per
    // announce would stall the announce handler. Without a verdict in the cache,
    // the probe runs on another task and the peer's next announce finds the
    // answer. See `admit_in_background`.
    match network.admission_without_probe(&peer).await {
        Some(true) => {}
        Some(false) => {
            debug!(
                "p2p: dropped an Announce from {} without proof of membership",
                crate::network::short(&node_id)
            );
            return;
        }
        None => {
            debug!(
                "p2p: Announce from {} waits for the admission probe",
                crate::network::short(&node_id)
            );
            network.admit_in_background(peer);
            return;
        }
    }
    let tunnel_capable = peer
        .inference_frame_capabilities
        .iter()
        .any(|c| c == p2p::TUNNEL_CAPABILITY);
    let dial_addrs = peer.endpoint_dialable_addrs();
    network.insert_announced_peer(peer).await;

    network.trigger_cluster_logs_probe(&node_id, &pubkey, cluster_logs_enabled, tls);
    network.trigger_quic_probe(&node_id, &pubkey, quic, tls);
    network.trigger_network_chat_probe(&node_id, &pubkey, network_chat_enabled, tls);
    network.trigger_network_settings_probe(&node_id, &pubkey, tls);

    ctx.p2p.learn(author, &dial_addrs);
    // Warm the tunnel connection ahead of ever needing it: the relay path and
    // the hole punch have time to settle in the background now, instead of
    // adding that latency cold onto the very first real inference request.
    if tunnel_capable && !ctx.p2p.is_connected(&author) && !ctx.p2p.backing_off(&author) {
        let transport = ctx.p2p.clone();
        tokio::spawn(async move {
            if let Err(error) = transport
                .connect(author, &dial_addrs, InferTunnelCodec::PROTOCOL)
                .await
            {
                debug!(
                    "p2p: could not warm tunnel peer {}: {error}",
                    author.fmt_short()
                );
            }
        });
    }
}

/// Why an announce whose signature verified is still refused, or `None` to
/// go on to admission (network privacy spec, 3.3):
///
/// - it claims a network this machine has no context for;
/// - it was delivered by an endpoint that is not its author (a copy someone
///   else received and passes on);
/// - its timestamp is further from now than the UDP path allows;
/// - this node is not an admin of the network and the author is not one
///   either: a member hears its admins alone, and learns the rest from them
///   over the membership feed.
pub(crate) fn refuse_announce(
    network: &Network,
    caller: EndpointId,
    author: EndpointId,
    timestamp: chrono::DateTime<chrono::Utc>,
    claimed_cluster: Option<&str>,
    peer: &PeerInfo,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<&'static str> {
    if let (Some(claimed), Some(ours)) = (claimed_cluster, network.net_id()) {
        if claimed != ours {
            return Some("a network this node is not in");
        }
    }
    if author != caller {
        return Some("not delivered by its author");
    }
    if (now - timestamp).num_seconds().abs() > crate::network::ANNOUNCE_FRESHNESS_SECS {
        return Some("stale");
    }
    if !network.self_is_admin() && !network.peer_is_admin(peer) {
        return Some("not an admin of this network");
    }
    None
}

/// The `PeerInfo` an announce describes, before its signature or membership
/// is checked. `None` for any other message.
fn peer_from_announce(message: P2PMessage) -> Option<PeerInfo> {
    let P2PMessage::Announce {
        node_id,
        deploy_id,
        deployment_name,
        pubkey,
        addr,
        addr_candidates,
        model,
        start_layer,
        end_layer,
        total_layers,
        memory_mb,
        timestamp,
        inference_port,
        inference_quic_port,
        inference_frame_capabilities,
        gateway_port,
        gateway_quic_port,
        profile,
        tls,
        hostname,
        capabilities,
        disk_total_mb,
        disk_free_mb,
        endpoint_id,
        endpoint_addrs,
        tp,
        runtime_capacity,
        idle,
        lent,
        direct_only,
        instance,
        net_id,
        trust_version,
        pom_version,
        pom_build,
        protocol,
        relay,
        anon_tunnel,
        ..
    } = message
    else {
        return None;
    };
    let mut peer = PeerInfo {
        deploy_id,
        deployment_name,
        node_id: node_id.clone(),
        pubkey: pubkey.clone(),
        net_id,
        trust_version,
        pom_version,
        pom_build,
        protocol,
        relay,
        anon_tunnel,
        // The announce path has no source address to rewrite, and the announced
        // one is usually the literal `0.0.0.0`. With candidates there is
        // something to use: the first of them is a real address, and
        // `0.0.0.0` only survives when the peer announced none.
        addr: addr_candidates.first().cloned().unwrap_or(addr),
        addr_candidates,
        model,
        start_layer,
        end_layer,
        total_layers,
        memory_mb,
        last_seen: timestamp,
        inference_port,
        inference_quic_port,
        inference_frame_capabilities,
        gateway_port,
        gateway_quic_port,
        profile,
        tls,
        hostname,
        capabilities,
        connection_verified: false,
        disk_total_mb,
        disk_free_mb,
        api_keys_active: 0,
        endpoint_id: endpoint_id.clone(),
        endpoint_addrs,
        tp,
        runtime_capacity,
        idle,
        lent,
        direct_only,
        instance,
    };
    peer.infer_tunnel_capability();
    Some(peer)
}

/// One request that arrived through the tunnel, answered by one of this node's
/// own servers on loopback.
async fn answer_tunnel_request(
    ctx: &Ctx,
    connection: &Connection,
    request: infer_tunnel::TunnelRequest,
) -> infer_tunnel::TunnelResponse {
    match tunnel_destination(ctx, connection, &request).await {
        Ok(port) => {
            let request = stamp_tunnel_peer(request, connection.remote_id());
            infer_tunnel::serve_loopback(&ctx.http, port, request).await
        }
        // Nothing to forward to: this node has no such server running (no
        // layer assignment yet, a pure-relay node), or the route is not one
        // the tunnel carries. Answer rather than dropping the stream, so the
        // caller's fallback logic gets a definite failure instead of a timeout.
        Err((status, message)) => infer_tunnel::TunnelResponse {
            status,
            body: message.into_bytes(),
        },
    }
}

/// A tunnel request that arrived through a visitor's anonymous relay, from
/// the node its binding proved (`crate::anon_tunnel`): the same destinations
/// and checks as `answer_tunnel_request`, and never a file chunk.
async fn answer_anon_request(
    ctx: &Ctx,
    caller: EndpointId,
    request: infer_tunnel::TunnelRequest,
) -> infer_tunnel::TunnelResponse {
    match tunnel_destination_for(ctx, caller, None, &request).await {
        Ok(port) => {
            let request = stamp_tunnel_peer(request, caller);
            infer_tunnel::serve_loopback(&ctx.http, port, request).await
        }
        Err((status, message)) => infer_tunnel::TunnelResponse {
            status,
            body: message.into_bytes(),
        },
    }
}

/// The loopback port an inbound tunnel request goes to, or the status and
/// message that refuse it. Both tunnels, block and streamed, decide here.
async fn tunnel_destination(
    ctx: &Ctx,
    connection: &Connection,
    request: &infer_tunnel::TunnelRequest,
) -> Result<u16, (u16, String)> {
    tunnel_destination_for(ctx, connection.remote_id(), Some(connection), request).await
}

/// `tunnel_destination` for the node `peer`; without a `connection` (an
/// anonymous tunnel, `crate::anon_tunnel`) file chunks are refused outright.
async fn tunnel_destination_for(
    ctx: &Ctx,
    peer: EndpointId,
    connection: Option<&Connection>,
    request: &infer_tunnel::TunnelRequest,
) -> Result<u16, (u16, String)> {
    let network = &ctx.network;
    // A call for a remote membership is held to that network's relay policy:
    // the endpoint's map may carry relays only another network allows.
    if let (Some(registry), Some(connection)) = (crate::registry::get(), connection) {
        let header = crate::registry::network_header();
        if let Some((_, id)) = request
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(header))
        {
            let named =
                crate::registry::CallNetwork(crate::memberships::NetworkId::new(id.clone()));
            let allowed = match registry.for_call(Some(&named)) {
                Some(context) => {
                    context
                        .path_allowed_by_connections(p2p::selected_path(connection).as_ref())
                        .await
                }
                None => false,
            };
            if !allowed {
                debug!(
                    "infer-tunnel: refused a call for network {id} from {}: its relay policy forbids this path",
                    peer.fmt_short()
                );
                return Err((
                    403u16,
                    "this network's relay policy forbids this connection".to_string(),
                ));
            }
        }
    }
    // The destination is chosen by the sender and **resolved here**: the
    // remote peer names one of this node's two servers, never a port. On the
    // gateway, the closed list of routes is checked before forwarding - see
    // `gateway_path_is_allowed`, which explains why a tunnel open to the
    // gateway would be a privilege escalation.
    let target = match request.target {
        infer_tunnel::TunnelTarget::Inference => network
            .inference_port
            .ok_or((503u16, "no inference server on this node".to_string())),
        infer_tunnel::TunnelTarget::Gateway => {
            if infer_tunnel::is_transfer_data_path(&request.path)
                && match connection {
                    Some(connection) => {
                        !network
                            .path_carries_transfers(p2p::selected_path(connection).as_ref())
                            .await
                    }
                    None => true,
                }
            {
                // File bytes never cross a public relay. The relay only sees
                // an encrypted stream, so the two ends are the ones that hold
                // the rule.
                debug!(
                    "infer-tunnel: refused a file chunk from {}: the connection crosses a relay that carries no transfers",
                    peer.fmt_short()
                );
                Err((
                    infer_tunnel::TRANSFER_ROUTE_REFUSED_STATUS,
                    "this connection carries no file transfers".to_string(),
                ))
            } else if infer_tunnel::is_transfer_data_path(&request.path)
                && !infer_tunnel::transfer_chunk_is_bounded(&request.headers)
            {
                Err((
                    416u16,
                    "a file chunk over the tunnel needs a bounded range".to_string(),
                ))
            } else if infer_tunnel::gateway_path_is_allowed(&request.path) {
                network
                    .gateway_port
                    .ok_or((503u16, "no gateway on this node".to_string()))
            } else {
                warn!(
                    "infer-tunnel: {} asked for route {} through the gateway; not on the list",
                    peer.fmt_short(),
                    request.path
                );
                Err((403u16, "route not carried by the tunnel".to_string()))
            }
        }
    };
    if let Ok(port) = target {
        debug!(
            "infer-tunnel: {} → loopback :{} {}",
            peer.fmt_short(),
            port,
            request.path
        );
    }
    target
}

/// Who is calling, as the endpoint's handshake proved it; the gateway and the
/// inference server authorize by it, never by a header the caller wrote.
fn stamp_tunnel_peer(
    mut request: infer_tunnel::TunnelRequest,
    peer: EndpointId,
) -> infer_tunnel::TunnelRequest {
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case(infer_tunnel::TUNNEL_PEER_HEADER));
    request.headers.push((
        infer_tunnel::TUNNEL_PEER_HEADER.to_string(),
        peer.to_string(),
    ));
    request
}

/// The streamed tunnel (`infer_tunnel::INFER_TUNNEL_STREAM_PROTOCOL`): the
/// same destinations and checks as `answer_tunnel_request`, with the answer's
/// body forwarded as the loopback server writes it.
struct StreamTunnel {
    ctx: Ctx,
    tracker: Arc<dyn Fn(&Connection) + Send + Sync>,
}

impl std::fmt::Debug for StreamTunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamTunnel").finish_non_exhaustive()
    }
}

impl iroh::protocol::ProtocolHandler for StreamTunnel {
    async fn accept(&self, connection: Connection) -> Result<(), iroh::protocol::AcceptError> {
        (self.tracker)(&connection);
        while let Ok((send, recv)) = connection.accept_bi().await {
            let ctx = self.ctx.clone();
            let connection = connection.clone();
            tokio::spawn(async move {
                answer_tunnel_stream(&ctx, &connection, send, recv).await;
            });
        }
        Ok(())
    }
}

async fn answer_tunnel_stream(
    ctx: &Ctx,
    connection: &Connection,
    mut send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
) {
    use tokio_util::compat::TokioAsyncReadCompatExt;
    let peer = connection.remote_id();
    let request = match InferTunnelCodec.read_request(&mut recv.compat()).await {
        Ok(request) => request,
        Err(error) => {
            debug!(
                "infer-tunnel-stream: unreadable request from {}: {error}",
                peer.fmt_short()
            );
            return;
        }
    };
    let response = match tunnel_destination(ctx, connection, &request).await {
        Ok(port) => {
            infer_tunnel::forward_loopback(&ctx.http, port, stamp_tunnel_peer(request, peer))
                .await
                .map_err(|error| (infer_tunnel::NOTHING_LISTENING_STATUS, error.to_string()))
        }
        Err(refusal) => Err(refusal),
    };
    let response = match response {
        Ok(response) => response,
        Err((status, message)) => {
            let _ = send.write_all(&status.to_be_bytes()).await;
            let _ = send.write_all(message.as_bytes()).await;
            let _ = send.finish();
            return;
        }
    };
    if send
        .write_all(&response.status().as_u16().to_be_bytes())
        .await
        .is_err()
    {
        return;
    }
    let mut body = response.bytes_stream();
    while let Some(chunk) = body.next().await {
        let written = match chunk {
            Ok(chunk) => send.write_all(&chunk).await.is_ok(),
            Err(error) => {
                debug!("infer-tunnel-stream: the loopback answer broke off: {error}");
                false
            }
        };
        if !written {
            // A reset, not a finish: the caller must not take a cut answer
            // for a whole one. A failed write means the caller left, and
            // dropping the loopback response stops the work behind it.
            let _ = send.reset(0u32.into());
            return;
        }
    }
    let _ = send.finish();
}

/// Network Chat: the principal validates an original message and relays it;
/// a member accepts what the principal relays.
async fn answer_chat_request(ctx: &Ctx, peer: EndpointId, request: ChatRequest) -> ChatResponse {
    let network = &ctx.network;
    let chat = &ctx.chat;
    let peer_text = peer.to_string();
    let sender = network
        .alive_peers()
        .await
        .into_iter()
        .find(|candidate| candidate.endpoint_id.as_deref() == Some(peer_text.as_str()));
    let visitors_allowed = chat.visitors_allowed().await;
    if network.is_visitor() && !visitors_allowed {
        return ChatResponse::rejected("visitor_has_no_chat");
    }
    if request.relayed {
        let source_is_principal = sender
            .as_ref()
            .is_some_and(|candidate| network.peer_is_principal(candidate));
        if !source_is_principal {
            if let Some(response) = accept_membership_relay(&peer_text, &request).await {
                return response;
            }
        }
        if !source_is_principal || !chat.enabled() {
            return ChatResponse::rejected("relay_not_authorized");
        }
        return match chat.accept(request.action.clone()) {
            Ok(true) => {
                relay_chat(ctx, network, chat, request.action, Some(peer)).await;
                ChatResponse::accepted()
            }
            Ok(false) => ChatResponse::rejected("network_chat_disabled"),
            Err(error) => ChatResponse::rejected(error.to_string()),
        };
    }
    match sender {
        // The transport names the sender; membership is what lets it speak.
        // No credential travels in the request.
        Some(sender) if !visitors_allowed && network.peer_is_visitor(&sender) => {
            ChatResponse::rejected("visitor_has_no_chat")
        }
        Some(sender)
            if crate::network_lobby::is_lobby_room(request.action.room_id())
                && !network.peer_is_admin(&sender) =>
        {
            ChatResponse::rejected("lobby_admins_only")
        }
        Some(sender) if network.is_member_key(&sender.node_id, &sender.pubkey).await => {
            accept_original_chat(ctx, network, chat, request, Some((peer, sender.node_id))).await
        }
        Some(_) => ChatResponse::rejected("sender_not_member"),
        None => ChatResponse::rejected("sender_unknown"),
    }
}

/// A message a remote membership's principal relays to its members (plan
/// task 4.5): kept in that membership's Chat, never the own one, and never
/// relayed on - this node is no principal there. `None` when no membership
/// knows the sender as its principal.
async fn accept_membership_relay(peer: &str, request: &ChatRequest) -> Option<ChatResponse> {
    let registry = crate::registry::get()?;
    for (id, chat) in network_chat::remote_chats() {
        let Some(context) = registry.get(&id) else {
            continue;
        };
        let from_principal = context.alive_peers().await.into_iter().any(|candidate| {
            candidate.endpoint_id.as_deref() == Some(peer) && context.peer_is_principal(&candidate)
        });
        if !from_principal {
            continue;
        }
        return Some(match chat.accept(request.action.clone()) {
            Ok(true) => ChatResponse::accepted(),
            Ok(false) => ChatResponse::rejected("network_chat_disabled"),
            Err(error) => ChatResponse::rejected(error.to_string()),
        });
    }
    None
}

async fn accept_original_chat(
    ctx: &Ctx,
    network: &Network,
    chat: &Arc<NetworkChat>,
    request: ChatRequest,
    source: Option<(EndpointId, String)>,
) -> ChatResponse {
    if !chat.enabled() {
        return ChatResponse::rejected("network_chat_disabled");
    }
    if source.is_some() && !network.is_principal() {
        return ChatResponse::rejected("principal_unavailable");
    }
    let transport_node_id = source
        .as_ref()
        .map(|(_, node_id)| node_id.as_str())
        .unwrap_or(network.node_id.as_str());
    if let Err(error) = chat
        .validate_original(&request.action, transport_node_id)
        .await
    {
        return ChatResponse::rejected(error.to_string());
    }
    let action = request.action;
    match chat.accept(action.clone()) {
        Ok(true) => {
            if network.is_principal() {
                relay_chat(
                    ctx,
                    network,
                    chat,
                    action,
                    source.map(|(peer_id, _)| peer_id),
                )
                .await;
            }
            ChatResponse::accepted()
        }
        Ok(false) => ChatResponse::rejected("network_chat_disabled"),
        Err(error) => ChatResponse::rejected(error.to_string()),
    }
}

/// A node's admission record as it is answered to that node, with the grant
/// when it is approved.
/// Why `node_id` is no longer a member of the principal's network, for
/// the answer to a `ClaimKey`: a member removed while it was away hears of
/// it nowhere else.
pub(crate) fn removal_of(chat: &NetworkChat, node_id: &str) -> Option<String> {
    match chat.admission_of(node_id)?.status {
        crate::network_lobby::AdmissionStatus::Banned => Some(crate::membership::REASON_BANNED.to_string()),
        crate::network_lobby::AdmissionStatus::Expired => Some(crate::membership::REASON_EXPIRED.to_string()),
        _ => None,
    }
}

async fn lobby_admission_view(
    network: &Network,
    chat: &Arc<NetworkChat>,
    node_id: &str,
) -> Option<crate::network_lobby::AdmissionView> {
    // The caller's own request, and the grant once an admin approved it. The
    // grant leaves only here: to the node whose signature was just verified,
    // on the connection it was verified on.
    match chat.admission_of(node_id) {
        Some(record) => {
            let grant = if record.status == crate::network_lobby::AdmissionStatus::Approved {
                let (connection_key, relay_peers, settings) = chat.grant_secrets().await;
                network.signed_card_and_roster().map(|(card, roster)| {
                    crate::network_lobby::AdmissionGrant {
                        card,
                        roster,
                        connection_key,
                        relay_peers,
                        network: settings,
                        validator: record.validator,
                    }
                })
            } else {
                None
            };
            Some(crate::network_lobby::AdmissionView {
                status: record.status,
                role: record.role,
                grant,
                retry_after_secs: crate::network_lobby::admission_retry_after(
                    &record,
                    chrono::Utc::now(),
                ),
            })
        }
        None => None,
    }
}

/// Answers one lobby request from a machine that is not a member.
///
/// Nothing in the frame identifies the sender: `node_id` comes from the
/// `EndpointId` the QUIC handshake proved. A text becomes an ordinary `lobby`
/// room message and is relayed to the members through the star; the answer is
/// the recent history of that room, which is public by definition.
async fn answer_lobby_request(
    ctx: &Ctx,
    network: &Network,
    chat: &Arc<NetworkChat>,
    peer: EndpointId,
    request: crate::network_lobby::LobbyRequest,
) -> crate::network_lobby::LobbyResponse {
    use crate::network_lobby::{
        GuestSeen, LobbyLimits, LobbyMessage, LobbyRequest, LobbyResponse, LOBBY_ROOM,
    };
    // A chat request names its sender with the node key's signature over this
    // transport. The public reads carry no identity: they are rate limited by
    // the transport peer and say nothing about who asked.
    let caller = peer.to_string();
    // What a node tells about public networks is public data and has nothing
    // to do with the lobby or with being the principal: any node answers,
    // from the board the gateway keeps.
    // A principal telling a relay about its own network. The relay keeps it
    // only when the node key that signed for this transport is the primary
    // of the trust document being published.
    if let LobbyRequest::Publish {
        identity,
        network: listed,
    } = &request
    {
        if !chat.directory_board().allow(&caller) {
            return LobbyResponse::rejected("rate_limited");
        }
        if identity.verified_node_id(&peer).is_none() {
            return LobbyResponse::rejected("identity_invalid");
        }
        let Some(listed) = crate::gateway::validated_publication(listed.clone(), &identity.pubkey)
        else {
            return LobbyResponse::rejected("publication_invalid");
        };
        return if chat.directory_board().accept_publication(listed) {
            LobbyResponse {
                accepted: true,
                ..LobbyResponse::default()
            }
        } else {
            LobbyResponse::rejected("directory_disabled")
        };
    }
    // A node saying it is leaving, over the lobby connection. Acted on only
    // for the node whose signature over this transport verifies, and only
    // when the principal knows it: on the member list, or currently admitted.
    if let LobbyRequest::Leave { identity } = &request {
        if !chat.directory_board().allow(&caller) {
            return LobbyResponse::rejected("rate_limited");
        }
        if !network.is_principal() {
            return LobbyResponse::rejected("not_principal");
        }
        let Some(node_id) = identity.verified_node_id(&peer) else {
            return LobbyResponse::rejected("identity_invalid");
        };
        let known = chat.admission_of(&node_id).is_some()
            || network
                .alive_peers()
                .await
                .iter()
                .any(|member| member.node_id == node_id);
        if !known {
            return LobbyResponse::rejected("not_a_member");
        }
        chat.member_departed(&node_id);
        chat.request_rotation(&node_id);
        // Out of the peers at once: the table would have kept it until its
        // last announce aged out, and the lobby refused it meanwhile as
        // `already_member` when it asked to join again.
        network.drop_departed(&node_id).await;
        return LobbyResponse {
            accepted: true,
            node_id,
            ..LobbyResponse::default()
        };
    }
    // A member that missed a key rotation asks for the current key. The
    // answer is the same grant an approval carries, and it goes only to a
    // node on the member list whose signature over this transport verifies.
    if let LobbyRequest::HomeStatement { identity } = &request {
        if !chat.directory_board().allow(&caller) {
            return LobbyResponse::rejected("rate_limited");
        }
        let Some(node_id) = identity.verified_node_id(&peer) else {
            return LobbyResponse::rejected("identity_invalid");
        };
        return match crate::home_statement::issue_for_lobby(chat, &node_id, &identity.pubkey) {
            Ok(statement) => LobbyResponse {
                accepted: true,
                node_id,
                statement: Some(statement),
                ..LobbyResponse::default()
            },
            Err(reason) => LobbyResponse::rejected(reason),
        };
    }
    if let LobbyRequest::ClaimKey { identity } = &request {
        if !chat.directory_board().allow(&caller) {
            return LobbyResponse::rejected("rate_limited");
        }
        if !network.is_principal() {
            return LobbyResponse::rejected("not_principal");
        }
        let Some(node_id) = identity.verified_node_id(&peer) else {
            return LobbyResponse::rejected("identity_invalid");
        };
        if chat.node_is_blocked(&node_id).await {
            return LobbyResponse::rejected("node_blocked");
        }
        let admission = lobby_admission_view(network, chat, &node_id).await;
        let removed = removal_of(chat, &node_id);
        return LobbyResponse {
            accepted: true,
            node_id,
            admission,
            removed,
            ..LobbyResponse::default()
        };
    }
    if matches!(request, LobbyRequest::Describe | LobbyRequest::Directory) {
        use crate::network_lobby::BoardAnswer;
        if !chat.directory_board().allow(&caller) {
            return LobbyResponse::rejected("rate_limited");
        }
        let answer = if matches!(request, LobbyRequest::Describe) {
            chat.directory_board().own()
        } else {
            chat.directory_board().known()
        };
        return match answer {
            BoardAnswer::Ready(networks) => LobbyResponse {
                accepted: true,
                networks,
                ..LobbyResponse::default()
            },
            BoardAnswer::Pending => LobbyResponse {
                accepted: true,
                pending: true,
                ..LobbyResponse::default()
            },
            BoardAnswer::Disabled => LobbyResponse::rejected("directory_disabled"),
        };
    }
    // The published stats answer under their own switch and leave no
    // presence: asking what a network runs is not entering its lobby.
    if matches!(request, LobbyRequest::Info) {
        if !network.is_principal() || !chat.public_stats_enabled().await {
            return LobbyResponse::rejected("stats_disabled");
        }
        if !chat.public_stats().allow(&caller) {
            return LobbyResponse::rejected("rate_limited");
        }
        return LobbyResponse {
            accepted: true,
            error: None,
            info: chat.public_stats().current(),
            ..LobbyResponse::default()
        };
    }
    if !network.is_principal() || !chat.lobby_enabled().await {
        return LobbyResponse::rejected("lobby_disabled");
    }
    let proof = match &request {
        LobbyRequest::Post { identity, .. }
        | LobbyRequest::Fetch { identity, .. }
        | LobbyRequest::Admission { identity, .. } => identity,
        LobbyRequest::Info
        | LobbyRequest::Describe
        | LobbyRequest::Directory
        | LobbyRequest::ClaimKey { .. }
        | LobbyRequest::HomeStatement { .. }
        | LobbyRequest::Leave { .. }
        | LobbyRequest::Publish { .. } => {
            unreachable!("answered above")
        }
    };
    let Some(node_id) = proof.verified_node_id(&peer) else {
        return LobbyResponse::rejected("identity_invalid");
    };
    if chat.node_is_blocked(&node_id).await {
        return LobbyResponse::rejected("node_blocked");
    }
    let peers = network.alive_peers().await;
    // A member has the authenticated room; the lobby path is for outsiders.
    // A node that just left, and was not approved again since, is an
    // outsider even while an announce of it is still in the table.
    let still_a_member = |member: &crate::network::PeerInfo| {
        member.node_id == node_id && !chat.left_and_not_readmitted(&node_id)
    };
    if node_id == network.node_id || peers.iter().any(still_a_member) {
        return LobbyResponse::rejected("already_member");
    }
    let mut card = match &request {
        LobbyRequest::Post { card, .. }
        | LobbyRequest::Fetch { card, .. }
        | LobbyRequest::Admission { card, .. } => card.clone().sanitized(),
        LobbyRequest::Info
        | LobbyRequest::Describe
        | LobbyRequest::Directory
        | LobbyRequest::ClaimKey { .. }
        | LobbyRequest::HomeStatement { .. }
        | LobbyRequest::Leave { .. }
        | LobbyRequest::Publish { .. } => {
            unreachable!("answered above")
        }
    };
    // How the candidate reaches this node is what this node sees, never what
    // the candidate says: an admin weighs it when deciding on admission.
    let links = network.p2p_links(&peer.to_string());
    card.relayed = (!links.is_empty()).then(|| links.iter().all(|link| link.relayed));
    let is_post = matches!(
        request,
        LobbyRequest::Post { .. } | LobbyRequest::Admission { .. }
    );
    let seen = match chat.lobby_guests().admit(&node_id, &card, is_post) {
        Ok(seen) => seen,
        Err(error) => return LobbyResponse::rejected(error),
    };
    // The conversation runs on the network Chat; without it the lobby only
    // takes admission requests.
    let messages_closed = !chat.enabled();
    if seen == GuestSeen::Announce && !messages_closed {
        let presence = network_chat::ChatAction::LobbyPresence {
            message_id: uuid::Uuid::new_v4().simple().to_string(),
            room_id: LOBBY_ROOM.to_string(),
            sender_node_id: node_id.clone(),
            recipient_node_id: None,
            card: card.clone(),
            sent_at: chrono::Utc::now(),
        };
        relay_chat(ctx, network, chat, presence, None).await;
    }
    if let LobbyRequest::Admission {
        role,
        home,
        validator,
        admin_delegated,
        ..
    } = &request
    {
        if !chat.accepts_role(*role).await {
            return LobbyResponse::rejected("role_not_accepted");
        }
        // A build on another protocol could join but never work with this
        // network: refuse before any admin spends a decision on it.
        if let Some(refusal) = protocol_refusal(&card) {
            return LobbyResponse::rejected(refusal);
        }
        let status = chat.request_admission(&node_id, card.clone(), *role);
        crate::home_statement::note_admission(chat, &node_id, home.as_deref());
        chat.set_admission_validator(
            &node_id,
            *validator && *role == crate::config::EnrollmentRole::Worker,
        );
        chat.set_admission_admin_delegated(
            &node_id,
            *admin_delegated && *role == crate::config::EnrollmentRole::Worker,
        );
        match status {
            Ok(crate::network_lobby::AdmissionStatus::Pending) if chat.auto_approves().await => {
                chat.decide_admission(
                    &node_id,
                    Some(crate::network_lobby::AdmissionStatus::Approved),
                );
            }
            Ok(_) => {}
            Err(error) => return LobbyResponse::rejected(error),
        }
    }
    let admission = lobby_admission_view(network, chat, &node_id).await;
    if let LobbyRequest::Post {
        message_id, text, ..
    } = request
    {
        if messages_closed {
            return LobbyResponse::rejected("lobby_messages_closed");
        }
        let text = text.trim().to_string();
        if text.is_empty() || text.len() > LobbyLimits::TEXT_BYTES {
            return LobbyResponse::rejected("text_invalid");
        }
        if message_id.is_empty()
            || message_id.len() > LobbyLimits::MESSAGE_ID_BYTES
            || !message_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return LobbyResponse::rejected("message_id_invalid");
        }
        // Namespaced by the sender so a candidate cannot shadow (the insert
        // ignores a repeated id) a message someone else is about to send.
        let action = network_chat::ChatAction::Text {
            message_id: format!("lobby-{}-{message_id}", &node_id[..node_id.len().min(16)]),
            room_id: crate::network_lobby::thread_room(&node_id),
            sender_node_id: node_id.clone(),
            recipient_node_id: None,
            text,
            // The principal's clock: a candidate does not order the room.
            sent_at: chrono::Utc::now(),
        };
        match chat.accept(action.clone()) {
            Ok(true) => relay_chat(ctx, network, chat, action, None).await,
            Ok(false) => return LobbyResponse::rejected("lobby_disabled"),
            Err(error) => return LobbyResponse::rejected(error.to_string()),
        }
    }
    // The candidate reads its own thread and nothing else.
    let history = match chat.history(
        &crate::network_lobby::thread_room(&node_id),
        LobbyLimits::HISTORY,
    ) {
        Ok(history) => history,
        Err(error) => return LobbyResponse::rejected(error.to_string()),
    };
    let messages = history
        .into_iter()
        .filter(|event| event.kind == "text")
        .map(|event| {
            let member = if event.sender_node_id == network.node_id {
                Some(network.hostname())
            } else {
                peers
                    .iter()
                    .find(|member| member.node_id == event.sender_node_id)
                    .map(|member| member.hostname.clone())
            };
            let sender_name = member
                .clone()
                .or_else(|| chat.lobby_guests().hostname(&event.sender_node_id))
                .unwrap_or_default();
            LobbyMessage {
                message_id: event.message_id,
                sender_node_id: event.sender_node_id,
                sender_name,
                member: member.is_some(),
                text: event.text.unwrap_or_default(),
                sent_at: event.sent_at,
            }
        })
        .collect();
    LobbyResponse {
        accepted: true,
        error: None,
        node_id,
        messages,
        admission,
        messages_closed,
        ..LobbyResponse::default()
    }
}

/// Sends `action` to every live member except `excluded_peer`, each call on
/// its own task: a member that is slow or unreachable holds up nobody.
async fn relay_chat(
    ctx: &Ctx,
    network: &Network,
    chat: &Arc<NetworkChat>,
    action: network_chat::ChatAction,
    excluded_peer: Option<EndpointId>,
) {
    let peers = network.alive_peers().await;
    let excluded_peer_id = excluded_peer.map(|id| id.to_string());
    let visitors_allowed = chat.visitors_allowed().await;
    let lobby = crate::network_lobby::is_lobby_room(action.room_id());
    for peer in peers {
        if peer.node_id == network.node_id
            || peer.endpoint_id.as_deref() == excluded_peer_id.as_deref()
            || action
                .recipient_node_id()
                .is_some_and(|recipient| recipient != peer.node_id)
            || (!visitors_allowed && network.peer_is_visitor(&peer))
            // The lobby is the admins' only: a candidate's words reach no
            // worker or visitor.
            || (lobby && !network.peer_is_admin(&peer))
            || chat.node_is_blocked(&peer.node_id).await
        {
            continue;
        }
        let Some(peer_id) = peer.endpoint_id.as_deref().and_then(p2p::parse_endpoint_id) else {
            continue;
        };
        let addresses = peer.endpoint_dialable_addrs();
        let request = ChatRequest {
            action: action.clone(),
            api_key: String::new(),
            relayed: true,
        };
        let transport = ctx.p2p.clone();
        let node_id = peer.node_id.clone();
        tokio::spawn(async move {
            if let Err(error) = transport
                .call(NetworkChatCodec, peer_id, &addresses, request)
                .await
            {
                debug!("network-chat: peer {node_id} unavailable: {error}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    fn local(ip: &str, temporary: bool, deprecated: bool) -> crate::addrs::LocalAddr {
        crate::addrs::LocalAddr {
            ip: ip.into(),
            interface: Some("eth0".into()),
            deprecated,
            temporary,
        }
    }

    fn v4(ip: &str) -> Option<std::net::Ipv4Addr> {
        Some(ip.parse().unwrap())
    }

    fn v6(ip: &str) -> Option<std::net::Ipv6Addr> {
        Some(ip.parse().unwrap())
    }

    /// A machine behind IPv4 NAT with a global IPv6 of its own is reachable:
    /// the IPv6 the relays saw is not translated.
    #[test]
    fn an_own_global_ipv6_makes_a_machine_behind_ipv4_nat_reachable() {
        let locals = [
            local("192.168.1.20", false, false),
            local("2001:db8::20", true, false),
        ];
        let seen = v4("203.0.113.7");
        assert_eq!(
            super::untranslated(seen, v6("2001:db8::20"), &locals),
            Some((false, true))
        );
        assert_eq!(super::untranslated(seen, None, &locals), Some((false, false)));
    }

    /// An IPv6-only machine is judged on its IPv6 alone.
    #[test]
    fn an_ipv6_only_machine_is_judged_on_its_ipv6() {
        let locals = [local("2001:db8::20", false, false)];
        assert_eq!(
            super::untranslated(None, v6("2001:db8::20"), &locals),
            Some((false, true))
        );
        assert_eq!(
            super::untranslated(None, v6("2001:db8::99"), &locals),
            Some((false, false))
        );
        assert_eq!(super::untranslated(None, None, &locals), None);
    }

    /// A deprecated address, or one that is not global, proves nothing.
    #[test]
    fn a_deprecated_or_local_ipv6_proves_nothing() {
        let deprecated = [local("2001:db8::20", false, true)];
        assert_eq!(
            super::untranslated(None, v6("2001:db8::20"), &deprecated),
            Some((false, false))
        );
        let unique_local = [local("fd00::20", false, false)];
        assert_eq!(
            super::untranslated(None, v6("fd00::20"), &unique_local),
            Some((false, false))
        );
    }

    /// The IPv4 rule is unchanged: the public IPv4 is one of the machine's own.
    #[test]
    fn an_own_public_ipv4_is_still_reachable() {
        let locals = [local("203.0.113.7", false, false)];
        assert_eq!(
            super::untranslated(v4("203.0.113.7"), None, &locals),
            Some((true, false))
        );
    }

    /// A tunneled call keeps the network it names (spec 2026-11-28): the
    /// header reaches the loopback server, which checks membership in that
    /// network (`registry::take_call_network`).
    #[test]
    fn a_tunneled_call_keeps_its_network_header() {
        let header = crate::registry::network_header().to_string();
        let request = infer_tunnel::TunnelRequest {
            method: "POST".into(),
            target: infer_tunnel::TunnelTarget::Inference,
            path: "/v1/step".into(),
            body: vec![],
            headers: vec![(header.clone(), "b".into())],
        };
        let peer =
            crate::p2p::secret_key(&ed25519_dalek::SigningKey::from_bytes(&[5; 32])).public();
        let stamped = stamp_tunnel_peer(request, peer);
        assert!(stamped
            .headers
            .iter()
            .any(|(name, value)| name == &header && value == "b"));
    }

    use super::*;

    /// What a 1.0.5 member behind NAT sends to the network it joined: an
    /// endpoint with addresses and no tunnel capability. The receiver tries
    /// the tunnel anyway, and only when there is an endpoint to dial.
    #[tokio::test]
    async fn an_announce_without_the_tunnel_capability_is_still_reached_by_tunnel() {
        let net = crate::network::Network::testkit("me".into(), "pk".into(), vec![], None, None)
            .await
            .expect("UDP socket on an ephemeral port");
        let announce = |id: Option<String>, addrs: Vec<String>, direct: bool| {
            let mut value = serde_json::to_value(net.self_announce(None)).unwrap();
            // The enum is tagged either inside or around its fields.
            let fields = if value.get("node_id").is_some() {
                &mut value
            } else {
                value.as_object_mut().unwrap().values_mut().next().unwrap()
            };
            fields["endpoint_id"] = serde_json::json!(id);
            fields["endpoint_addrs"] = serde_json::json!(addrs);
            fields["direct_only"] = serde_json::json!(direct);
            peer_from_announce(serde_json::from_value(value).unwrap()).expect("an announce")
        };
        let id = Some(key(7).public().to_string());
        let addrs = vec!["203.0.113.7:52777".to_string()];
        let reachable =
            |peer: &PeerInfo| crate::peer_client::TunnelPeer::from_peer(peer).is_some();

        assert!(reachable(&announce(id.clone(), addrs.clone(), false)));
        assert!(!reachable(&announce(id.clone(), vec![], false)));
        assert!(!reachable(&announce(id, addrs.clone(), true)));
        assert!(!reachable(&announce(None, addrs, false)));
    }

    fn privacy_trust(_name: &str, seed: u8) -> Arc<crate::network_authority::NetworkAuthority> {
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let principal = crate::network_authority::AuthorityPrincipal::from_signing_key(
            format!("p{seed}"),
            format!("e{seed}"),
            &key,
        );
        Arc::new(
            crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(principal, &key)
                .unwrap(),
        )
    }

    fn privacy_auth() -> crate::auth::AuthState {
        Arc::new(tokio::sync::RwLock::new(
            serde_json::from_value(serde_json::json!({"profile": "worker"})).unwrap(),
        ))
    }

    fn privacy_endpoint(seed: u8) -> EndpointId {
        crate::p2p::SecretKey::from_bytes(&[seed; 32]).public()
    }

    /// The endpoint id a trust document's principal is dialed by.
    fn principal_endpoint(trust: &crate::network_authority::NetworkAuthority) -> EndpointId {
        crate::pkarr_node::PkarrNode::public_key_uri_from_hex(&trust.principal().pubkey)
            .and_then(|uri| crate::pkarr_node::endpoint_id_from_uri(&uri))
            .unwrap()
    }

    /// The peer a node with this identity describes in its announce,
    /// reachable at `endpoint`.
    async fn privacy_peer(node_id: &str, pubkey: &str, endpoint: EndpointId) -> PeerInfo {
        let sender = Network::testkit(node_id.into(), pubkey.into(), vec![], None, None)
            .await
            .unwrap();
        let mut peer = peer_from_announce(sender.self_announce(None)).unwrap();
        peer.endpoint_id = Some(endpoint.to_string());
        peer
    }

    /// What mDNS asks of a context comes from its settings and its chain
    /// (network settings remodel spec, 3.5).
    #[tokio::test]
    async fn lan_discovery_reads_each_context_from_its_settings() {
        let auth: crate::auth::AuthState = Arc::new(tokio::sync::RwLock::new(
            serde_json::from_value(serde_json::json!({ "profile": "admin" })).unwrap(),
        ));
        let trust = privacy_trust("n", 1);
        let principal = trust.document().principal().node_id;
        let net = Network::testkit("n".into(), "n-pk".into(), vec![], None, None)
            .await
            .unwrap()
            .with_admission(auth.clone(), trust);
        let context = crate::lan_discovery::context_of(&net, true).await.unwrap();
        assert_eq!(context.principal, principal);
        assert_eq!(context.listing, crate::config::NetworkListing::Private);
        assert!(!context.admin, "this node is not the chain's principal");
        auth.write().await.network.listing = crate::config::NetworkListing::Public;
        auth.write().await.network.public_name = "Lab".into();
        let context = crate::lan_discovery::context_of(&net, true).await.unwrap();
        assert_eq!(context.listing, crate::config::NetworkListing::Public);
        assert_eq!(context.name, "Lab");
        assert!(context.principal_key.starts_with("pk:"));
        // A detached own network has nobody looking for it.
        net.detach().await;
        assert!(crate::lan_discovery::context_of(&net, true).await.is_none());
        assert!(crate::lan_discovery::context_of(&net, false).await.is_some());
    }

    /// A worker announces to its network's admins alone: not to a worker it
    /// knows, not to an endpoint it only has an address hint for (an mDNS
    /// find, another network's principal) - network privacy spec, 3.1.
    #[tokio::test]
    async fn a_worker_announces_to_its_admins_alone() {
        let own_trust = privacy_trust("own-net", 1);
        let other_trust = privacy_trust("other-net", 2);
        let worker = Network::testkit("w".into(), "w-pk".into(), vec![], None, None)
            .await
            .unwrap()
            .with_admission(privacy_auth(), own_trust.clone());
        assert!(!worker.self_is_admin());
        let fellow = privacy_peer("w2", "w2-pk", privacy_endpoint(7)).await;
        worker
            .peers
            .write()
            .await
            .insert(fellow.node_id.clone(), fellow);
        let mut hints = std::collections::HashMap::new();
        hints.insert(principal_endpoint(&other_trust), vec!["198.51.100.2:4000".into()]);
        hints.insert(privacy_endpoint(8), vec!["192.168.1.8:4000".into()]);

        let targets: Vec<_> = announce_targets(&worker, privacy_endpoint(9), &hints)
            .await
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(targets, vec![principal_endpoint(&own_trust)]);
    }

    /// An admin announces to its chain admins and every member it knows,
    /// and still never to an endpoint it only has a hint for.
    #[tokio::test]
    async fn an_admin_announces_to_its_members_and_no_stranger() {
        let trust = privacy_trust("own-net", 1);
        let principal = trust.principal();
        let admin = Network::testkit(
            principal.node_id.clone(),
            principal.pubkey.clone(),
            vec![],
            None,
            None,
        )
        .await
        .unwrap()
        .with_admission(privacy_auth(), trust.clone());
        assert!(admin.self_is_admin());
        let member = privacy_peer("w2", "w2-pk", privacy_endpoint(7)).await;
        admin
            .peers
            .write()
            .await
            .insert(member.node_id.clone(), member);
        let mut hints = std::collections::HashMap::new();
        hints.insert(privacy_endpoint(8), vec!["192.168.1.8:4000".into()]);

        let targets: Vec<_> = announce_targets(&admin, principal_endpoint(&trust), &hints)
            .await
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(targets, vec![privacy_endpoint(7)]);
    }

    /// The receive checks of network privacy spec 3.3.
    #[tokio::test]
    async fn an_announce_is_believed_only_from_its_author_and_in_its_network() {
        let trust = privacy_trust("own-net", 1);
        let principal = trust.principal();
        let worker = Network::testkit("w".into(), "w-pk".into(), vec![], None, None)
            .await
            .unwrap()
            .with_admission(privacy_auth(), trust.clone());
        let cluster = worker.net_id();
        let admin_peer =
            privacy_peer(&principal.node_id, &principal.pubkey, privacy_endpoint(3)).await;
        let fellow = privacy_peer("w2", "w2-pk", privacy_endpoint(7)).await;
        let now = chrono::Utc::now();
        let author = privacy_endpoint(3);
        let refuse = |caller, timestamp, claimed: Option<&str>, peer: &PeerInfo| {
            refuse_announce(&worker, caller, author, timestamp, claimed, peer, now)
        };

        assert_eq!(refuse(author, now, cluster.as_deref(), &admin_peer), None);
        assert_eq!(
            refuse(privacy_endpoint(4), now, cluster.as_deref(), &admin_peer),
            Some("not delivered by its author")
        );
        assert_eq!(
            refuse(
                author,
                now - chrono::Duration::seconds(crate::network::ANNOUNCE_FRESHNESS_SECS + 5),
                cluster.as_deref(),
                &admin_peer
            ),
            Some("stale")
        );
        assert_eq!(
            refuse(author, now, Some("another-net"), &admin_peer),
            Some("a network this node is not in")
        );
        assert_eq!(
            refuse(author, now, cluster.as_deref(), &fellow),
            Some("not an admin of this network")
        );

        // An admin hears its members.
        let admin = Network::testkit(
            principal.node_id.clone(),
            principal.pubkey.clone(),
            vec![],
            None,
            None,
        )
        .await
        .unwrap()
        .with_admission(privacy_auth(), trust);
        assert_eq!(
            refuse_announce(&admin, author, author, now, cluster.as_deref(), &fellow, now),
            None
        );
    }

    /// A signed announce carrying `lent` keeps it on the announce path, and
    /// leaves it out of the wire while false (older nodes verify the same bytes).
    #[tokio::test]
    async fn a_lent_announce_reaches_the_peer_info() {
        let net =
            crate::network::Network::testkit("lender".into(), "pk".into(), vec![], None, None)
                .await
                .expect("UDP socket on an ephemeral port");
        let quiet = serde_json::to_value(net.self_announce(None)).unwrap();
        assert!(quiet.get("lent").is_none(), "{quiet}");
        net.set_idle(true);
        net.set_lent(true);
        let bytes = net.gossip_announce_bytes(None).unwrap();
        let message: P2PMessage = serde_json::from_slice(&bytes).unwrap();
        let peer = peer_from_announce(message).expect("an announce");
        assert!(peer.idle);
        assert!(peer.lent);
    }

    fn key(seed: u8) -> SecretKey {
        SecretKey::from_bytes(&[seed; 32])
    }

    /// Two members call each other through a visitor's anonymous relay on
    /// loopback: the call arrives as the calling node, and the relay only
    /// ever sees ephemeral endpoints, never a node key.
    #[tokio::test]
    async fn an_anonymous_tunnel_names_no_node_to_the_relay() {
        let admin_key = ed25519_dalek::SigningKey::from_bytes(&[61; 32]);
        let admin = crate::network_authority::AuthorityPrincipal::from_signing_key(
            "principal",
            "peer-principal",
            &admin_key,
        );
        let trust = Arc::new(
            crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(admin.clone(),
                &admin_key,
            )
            .unwrap(),
        );
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("http://127.0.0.1:{port}/");
        let gate = Arc::new(
            crate::network::RelayGate::new(false, false, false).with_anonymous(true, trust.clone()),
        );
        gate.set_url(Some(url.clone()));
        gate.set_reachable(true);
        let _relay = start_relay_server(port, gate.clone()).await.unwrap();

        let relays = || {
            let now = chrono::Utc::now().timestamp();
            vec![crate::network::AnonymousRelay {
                url: url.clone(),
                pass: crate::relay_pass::issue(&admin_key, &admin, &trust.document(), &url, now)
                    .unwrap(),
            }]
        };
        let member = |seed: u8| {
            let secret = key(seed);
            let node_key =
                ed25519_dalek::VerifyingKey::from_bytes(secret.public().as_bytes()).unwrap();
            let node_id = crate::identity::NodeId::from_pubkey(&node_key).0;
            // The answer names whom the binding proved.
            let handler: anon_tunnel::AnonHandler = Arc::new(|caller, _request| {
                Box::pin(async move {
                    infer_tunnel::TunnelResponse {
                        status: 200,
                        body: caller.to_string().into_bytes(),
                    }
                })
            });
            let is_member: anon_tunnel::MemberCheck =
                Arc::new(|_node_id, _pubkey| Box::pin(async { true }));
            (
                secret,
                AnonTunnels::new(key(seed), node_id, handler, is_member),
            )
        };
        let (caller_secret, caller) = member(71);
        let (callee_secret, callee) = member(72);
        caller.sync(&relays()).await;
        callee.sync(&relays()).await;

        // The callee is reachable once it is homed on the relay.
        let mut target = None;
        for _ in 0..100 {
            target = callee.address().await;
            if target.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let target = target.expect("the callee homes on the visitor relay");
        assert_eq!(target.relay_url, url);

        let response = caller
            .call(&target, infer_tunnel::TunnelRequest::get("/health"))
            .await
            .unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(
            String::from_utf8(response.body).unwrap(),
            caller_secret.public().to_string()
        );

        let asked = gate.asked.lock().unwrap().clone();
        assert!(!asked.is_empty());
        for id in [
            caller_secret.public().to_string(),
            callee_secret.public().to_string(),
        ] {
            assert!(!asked.contains(&id), "the relay saw a node key");
        }
    }

    /// A caller whose binding names a node that is not a member gets no
    /// tunnel: the answering node refuses the connection.
    #[tokio::test]
    async fn an_anonymous_tunnel_refuses_a_non_member() {
        let admin_key = ed25519_dalek::SigningKey::from_bytes(&[62; 32]);
        let admin = crate::network_authority::AuthorityPrincipal::from_signing_key(
            "principal",
            "peer-principal",
            &admin_key,
        );
        let trust = Arc::new(
            crate::network_authority::NetworkAuthority::bootstrap_primary_in_memory(admin.clone(),
                &admin_key,
            )
            .unwrap(),
        );
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let url = format!("http://127.0.0.1:{port}/");
        let gate = Arc::new(
            crate::network::RelayGate::new(false, false, false).with_anonymous(true, trust.clone()),
        );
        gate.set_url(Some(url.clone()));
        gate.set_reachable(true);
        let _relay = start_relay_server(port, gate.clone()).await.unwrap();
        let relays = || {
            let now = chrono::Utc::now().timestamp();
            vec![crate::network::AnonymousRelay {
                url: url.clone(),
                pass: crate::relay_pass::issue(&admin_key, &admin, &trust.document(), &url, now)
                    .unwrap(),
            }]
        };
        let handler: anon_tunnel::AnonHandler = Arc::new(|_caller, _request| {
            Box::pin(async {
                infer_tunnel::TunnelResponse {
                    status: 200,
                    body: Vec::new(),
                }
            })
        });
        let nobody: anon_tunnel::MemberCheck =
            Arc::new(|_node_id, _pubkey| Box::pin(async { false }));
        let callee = AnonTunnels::new(key(82), "callee".into(), handler.clone(), nobody.clone());
        let caller = AnonTunnels::new(key(81), "caller".into(), handler, nobody);
        caller.sync(&relays()).await;
        callee.sync(&relays()).await;
        let mut target = None;
        for _ in 0..100 {
            target = callee.address().await;
            if target.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let refused = caller
            .call(
                &target.unwrap(),
                infer_tunnel::TunnelRequest::get("/health"),
            )
            .await;
        assert!(matches!(refused, Err(p2p::CallError::BeforeRequest(_))));
    }

    /// The direct announce carries the sealed bytes unchanged, and refuses a
    /// frame over the bound.
    #[tokio::test]
    async fn a_direct_announce_round_trips_and_is_bounded() {
        let sealed = seal_announce(&key(3), b"{\"announce\":1}");
        let mut wire = Vec::new();
        AnnounceCodec
            .write_request(&mut wire, sealed.clone())
            .await
            .unwrap();
        let read = AnnounceCodec
            .read_request(&mut futures::io::Cursor::new(wire))
            .await
            .unwrap();
        assert_eq!(read, sealed);

        let mut oversized = ((ANNOUNCE_MAX_BYTES + 1) as u32)
            .to_be_bytes()
            .to_vec();
        oversized.extend_from_slice(&[0; 8]);
        assert!(AnnounceCodec
            .read_request(&mut futures::io::Cursor::new(oversized))
            .await
            .is_err());
    }

    /// The signature is what binds an announce to the endpoint it names,
    /// whoever delivered it.
    #[test]
    fn an_announce_opens_only_for_its_author() {
        let author = key(1);
        let other = key(2);
        let sealed = seal_announce(&author, b"{\"type\":\"Announce\"}");
        assert_eq!(
            open_announce(&sealed, &author.public()),
            Some(&b"{\"type\":\"Announce\"}"[..])
        );
        assert_eq!(open_announce(&sealed, &other.public()), None);

        let mut tampered = sealed.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert_eq!(open_announce(&tampered, &author.public()), None);
        assert_eq!(open_announce(&sealed[..10], &author.public()), None);
    }

    /// A private direct address is not published: it only wastes a dial from
    /// the internet. A relay URL always is.
    #[test]
    fn the_held_bind_ip_must_be_one_of_this_machines_interfaces() {
        let locals = vec![crate::addrs::LocalAddr {
            ip: "100.71.127.127".into(),
            interface: Some("tailscale0".into()),
            deprecated: false,
            temporary: false,
        }];
        assert!(is_local_interface(
            "100.71.127.127".parse().unwrap(),
            &locals
        ));
        assert!(!is_local_interface("203.0.113.9".parse().unwrap(), &locals));
    }

    /// A held endpoint also binds the LAN, so mDNS has an address to
    /// advertise: the physical interface's private IPv4 with its range's
    /// prefix, never a Docker bridge or an overlay one, never the pin again,
    /// and nothing beside an IPv6 pin (iroh keeps its own IPv4 socket then).
    #[test]
    fn a_held_endpoint_binds_the_lan_beside_its_pin() {
        let on = |ip: &str, interface: &str| crate::addrs::LocalAddr {
            ip: ip.into(),
            interface: Some(interface.into()),
            deprecated: false,
            temporary: false,
        };
        let locals = vec![
            on("100.85.81.27", "tailscale0"),
            on("192.168.0.37", "enp7s0"),
            on("172.18.0.1", "br-3f2a"),
            on("172.17.0.1", "docker0"),
            on("10.8.0.2", "wg0"),
            on("2804:f30::1", "enp7s0"),
        ];
        let pin: std::net::IpAddr = "100.85.81.27".parse().unwrap();
        assert_eq!(
            lan_bind_addrs(pin, &locals),
            vec![("192.168.0.37".parse().unwrap(), 16)]
        );
        let lan_pin: std::net::IpAddr = "192.168.0.37".parse().unwrap();
        assert!(
            lan_bind_addrs(lan_pin, &locals).is_empty(),
            "the pin is not bound twice"
        );
        let v6_pin: std::net::IpAddr = "2804:f30::1".parse().unwrap();
        assert!(lan_bind_addrs(v6_pin, &locals).is_empty());
        // iroh takes the pin and the LAN sockets together; bound the other
        // way round it refused the LAN one and the endpoint never came up.
        let builder = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal);
        assert!(held_bind(builder, pin, 0, &lan_bind_addrs(pin, &locals)).is_ok());
    }

    #[test]
    fn only_public_direct_addresses_and_relays_are_published() {
        let id = key(3).public();
        let addr = p2p::endpoint_addr(
            id,
            &[
                "192.168.1.10:52777".to_string(),
                "203.0.113.7:52777".to_string(),
                "https://relay.example.org/".to_string(),
            ],
        );
        let published = publishable_addrs(&addr);
        assert_eq!(
            published,
            vec![
                "203.0.113.7:52777".to_string(),
                "https://relay.example.org/".to_string()
            ]
        );
    }

    /// A node's own relay is plain HTTP and serves no QUIC address discovery.
    #[test]
    fn quic_discovery_is_asked_only_of_https_relays() {
        let https = p2p::relay_url("https://relay.example.org").unwrap();
        let http = p2p::relay_url("http://203.0.113.7:52777").unwrap();
        assert!(relay_config(&https).quic.is_some());
        assert!(relay_config(&http).quic.is_none());
    }
}

/// Why an admission request is refused for its build: a candidate on
/// another network protocol could be approved and never work here.
fn protocol_refusal(card: &crate::network_lobby::LobbyCard) -> Option<&'static str> {
    (crate::network::protocol_of(card.protocol) != crate::network::NETWORK_PROTOCOL)
        .then_some("incompatible_protocol")
}

#[cfg(test)]
mod protocol_refusal_tests {
    #[test]
    fn a_candidate_on_another_protocol_is_refused_before_any_decision() {
        let mut card = crate::network_lobby::LobbyCard::default();
        assert_eq!(
            super::protocol_refusal(&card),
            Some("incompatible_protocol")
        );
        card.protocol = crate::network::NETWORK_PROTOCOL;
        assert_eq!(super::protocol_refusal(&card), None);
    }
}
