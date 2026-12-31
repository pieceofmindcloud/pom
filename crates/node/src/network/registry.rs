//! Which network a call belongs to (spec 2026-11-28, section 4).
//!
//! A node runs its own network, always on, and one network context per
//! remote membership. Every membership check asks the registry for the
//! context the call names instead of a single process-wide network: a member
//! of network B is not a member for a call made in network A.
//!
//! The call names its network with a [`CallNetwork`] in the request
//! extensions (set from the network header, plan task 2.2). A call that names
//! none belongs to the own network, which is what every older node means:
//! it belongs to a single network.

use crate::memberships::NetworkId;
use crate::model::LayerAssignment;
use crate::network::Network;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

pub(crate) type RuntimeAssignment = Arc<tokio::sync::RwLock<Option<LayerAssignment>>>;

#[derive(Clone)]
struct RemoteContext {
    network: Arc<Network>,
    assignment: RuntimeAssignment,
}

/// A UDP message's network context and the assignment that context announces.
pub(crate) struct UdpMessageContext {
    pub(crate) network: Arc<Network>,
    /// `None` only when a caller needs routing without handling the message.
    /// Remote contexts always carry their own assignment, which may itself be
    /// empty for a membership that does not serve a slice.
    pub(crate) assignment: Option<RuntimeAssignment>,
}

/// The network a request names. Absent from the extensions means the own
/// network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CallNetwork(pub NetworkId);

/// The live network contexts of this process.
pub(crate) struct NetworkRegistry {
    own: Arc<Network>,
    remote: RwLock<HashMap<NetworkId, RemoteContext>>,
    /// Each membership's runtime: its slice, its inference server (plan 5.0).
    runtimes: RwLock<HashMap<NetworkId, Arc<crate::runtime::NodeRuntime>>>,
}

impl NetworkRegistry {
    pub(crate) fn new(own: Arc<Network>) -> Self {
        Self {
            own,
            remote: RwLock::new(HashMap::new()),
            runtimes: RwLock::new(HashMap::new()),
        }
    }

    pub(crate) fn own(&self) -> &Arc<Network> {
        &self.own
    }

    /// Test helper for a remote context without a serving assignment.
    #[cfg(test)]
    pub(crate) fn insert(&self, id: NetworkId, network: Arc<Network>) {
        self.insert_with_assignment(id, network, Arc::new(tokio::sync::RwLock::new(None)));
    }

    /// Adds (or replaces) a remote context and the assignment it announces.
    /// The same assignment is shared with its runtime when it serves a slice.
    pub(crate) fn insert_with_assignment(
        &self,
        id: NetworkId,
        network: Arc<Network>,
        assignment: RuntimeAssignment,
    ) {
        self.remote.write().expect("registry lock").insert(
            id,
            RemoteContext {
                network,
                assignment,
            },
        );
    }

    /// Removes a remote membership's context; returns it so the caller can
    /// stop it.
    pub(crate) fn insert_runtime(&self, id: NetworkId, runtime: Arc<crate::runtime::NodeRuntime>) {
        self.runtimes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, runtime);
    }

    pub(crate) fn runtime(&self, id: &NetworkId) -> Option<Arc<crate::runtime::NodeRuntime>> {
        self.runtimes
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
    }

    pub(crate) fn remove_runtime(
        &self,
        id: &NetworkId,
    ) -> Option<Arc<crate::runtime::NodeRuntime>> {
        self.runtimes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
    }

    pub(crate) fn remove(&self, id: &NetworkId) -> Option<Arc<Network>> {
        self.remote
            .write()
            .expect("registry lock")
            .remove(id)
            .map(|context| context.network)
    }

    pub(crate) fn get(&self, id: &NetworkId) -> Option<Arc<Network>> {
        self.remote
            .read()
            .expect("registry lock")
            .get(id)
            .map(|context| context.network.clone())
    }

    pub(crate) fn remote_ids(&self) -> Vec<NetworkId> {
        let mut ids: Vec<NetworkId> = self
            .remote
            .read()
            .expect("registry lock")
            .keys()
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    /// The context a call belongs to: the network it names, or the own
    /// network when it names none. `None` when it names a network this node
    /// is not (or no longer) a member of; the caller refuses the call.
    pub(crate) fn for_call(&self, named: Option<&CallNetwork>) -> Option<Arc<Network>> {
        match named {
            None => Some(self.own.clone()),
            // A member of this node's own network names it: that is the own
            // context, not "a network this node is not in".
            Some(CallNetwork(id)) if self.own_id().as_ref() == Some(id) => Some(self.own.clone()),
            Some(CallNetwork(id)) => self.get(id),
        }
    }

    /// The own network's id, from its trust chain.
    pub(crate) fn own_id(&self) -> Option<NetworkId> {
        self.own
            .admission_parts()
            .map(|(_, trust)| NetworkId::of_document(&trust.document()))
    }

    /// The network context and assignment a UDP message belongs to. The
    /// receive loop shares one socket across contexts, so dispatching only the
    /// network would let a membership answer with the own network's assignment.
    ///
    /// - an announce goes to the remote membership whose trust anchors the
    ///   `cluster_id` it claims; admission then checks it as always;
    /// - a peer request or a heartbeat goes to the context that knows the
    ///   sender, so no remote network answers a stranger with its peers;
    /// - a peer list goes to the context that knows the address it came from;
    /// - anything else (first-access LAN bootstrap) and every message no
    ///   remote context claims belongs to the own network.
    ///
    /// `own_assignment` is optional for callers that only need the selected
    /// network (for example, gossip routing). The receive loop always supplies
    /// it; attached contexts always return their own assignment, including an
    /// empty assignment for a non-serving membership.
    pub(crate) async fn context_for_message(
        &self,
        message: &crate::network::P2PMessage,
        src: std::net::SocketAddr,
        own_assignment: Option<&RuntimeAssignment>,
    ) -> UdpMessageContext {
        use crate::network::P2PMessage;
        let remote: Vec<RemoteContext> = self
            .remote
            .read()
            .expect("registry lock")
            .values()
            .cloned()
            .collect();
        if remote.is_empty() {
            return UdpMessageContext {
                network: self.own.clone(),
                assignment: own_assignment.cloned(),
            };
        }
        match message {
            P2PMessage::Announce {
                cluster_id: Some(cluster),
                ..
            } => {
                if self.own.cluster_id().as_deref() == Some(cluster.as_str()) {
                    return UdpMessageContext {
                        network: self.own.clone(),
                        assignment: own_assignment.cloned(),
                    };
                }
                for context in &remote {
                    if context.network.cluster_id().as_deref() == Some(cluster.as_str()) {
                        return UdpMessageContext {
                            network: context.network.clone(),
                            assignment: Some(context.assignment.clone()),
                        };
                    }
                }
            }
            P2PMessage::PeerRequest { from: node }
            | P2PMessage::Heartbeat { node_id: node, .. } => {
                if self.own.peers.read().await.contains_key(node) {
                    return UdpMessageContext {
                        network: self.own.clone(),
                        assignment: own_assignment.cloned(),
                    };
                }
                for context in &remote {
                    if context.network.peers.read().await.contains_key(node) {
                        return UdpMessageContext {
                            network: context.network.clone(),
                            assignment: Some(context.assignment.clone()),
                        };
                    }
                }
            }
            P2PMessage::PeerList { .. } => {
                let from = src.to_string();
                for context in &remote {
                    if context
                        .network
                        .peers
                        .read()
                        .await
                        .values()
                        .any(|peer| peer.addr == from)
                    {
                        return UdpMessageContext {
                            network: context.network.clone(),
                            assignment: Some(context.assignment.clone()),
                        };
                    }
                }
            }
            _ => {}
        }
        UdpMessageContext {
            network: self.own.clone(),
            assignment: own_assignment.cloned(),
        }
    }

    /// The network a call with no network header belongs to, by its caller
    /// (plan task 5.0): another network's nodes run builds that send none.
    /// A caller the own network knows stays there; one exactly one remote
    /// membership knows is that membership's; anything else is the own
    /// network's, whose checks decide.
    pub(crate) async fn network_of_caller(&self, node_id: &str) -> Option<NetworkId> {
        if self.own.peers.read().await.contains_key(node_id) {
            return None;
        }
        let remote: Vec<(NetworkId, Arc<Network>)> = self
            .remote
            .read()
            .expect("registry lock")
            .iter()
            .map(|(id, context)| (id.clone(), context.network.clone()))
            .collect();
        let mut found = None;
        for (id, network) in &remote {
            if network.peers.read().await.contains_key(node_id) {
                if found.is_some() {
                    return None;
                }
                found = Some(id.clone());
            }
        }
        if found.is_some() {
            return found;
        }
        // Not in any table yet: an older admin's admission probe comes before
        // its announce is accepted, so the caller is found by the trust chain
        // that names it as that network's principal or secondary admin.
        for (id, network) in &remote {
            let Some((_, trust)) = network.admission_parts() else {
                continue;
            };
            if names_admin(&trust, node_id) {
                if found.is_some() {
                    return None;
                }
                found = Some(id.clone());
            }
        }
        found
    }

    /// The loopback port of the inference server a tunneled call is for. Each
    /// worker membership serves on a port of its own, so the call goes to the
    /// network it names or, without a header, to the one its caller belongs
    /// to. `None` when it names a network this node is not in, or when that
    /// network has no inference server here.
    pub(crate) async fn inference_port_for_call(
        &self,
        named: Option<&str>,
        caller: Option<&str>,
    ) -> Option<u16> {
        let named = match (named, caller) {
            (Some(id), _) => Some(CallNetwork(NetworkId::new(id))),
            (None, Some(caller)) => self.network_of_caller(caller).await.map(CallNetwork),
            (None, None) => None,
        };
        self.for_call(named.as_ref())?.inference_port
    }

    /// The same, read from a request's extensions.
    pub(crate) fn for_extensions(
        &self,
        extensions: &axum::http::Extensions,
    ) -> Option<Arc<Network>> {
        self.for_call(extensions.get::<CallNetwork>())
    }
}

/// The header a peer call made for a remote membership carries: the id of
/// the network it belongs to. Older nodes neither send nor read it, and a
/// call without it belongs to the own network.
pub(crate) fn network_header() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| format!("x-{}-network", crate::brand::slug()))
}

/// The longest network id accepted from a header: an anchor fingerprint is a
/// 64-digit hex string.
const MAX_NETWORK_ID_LEN: usize = 128;

/// Takes the network header off a request (no route sees it) and returns the
/// network it names. A malformed value names no network at all, so the call
/// fails the membership check instead of falling back to the own network.
pub(crate) fn take_call_network(headers: &mut axum::http::HeaderMap) -> Option<CallNetwork> {
    let value = headers.remove(network_header())?;
    let text = value.to_str().unwrap_or_default().trim();
    let valid = !text.is_empty()
        && text.len() <= MAX_NETWORK_ID_LEN
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == ':');
    Some(CallNetwork(NetworkId::new(if valid {
        text
    } else {
        "\u{0}invalid"
    })))
}

/// The headers a peer call for `network` adds: none for the own network.
pub(crate) fn headers_for(network: Option<&NetworkId>) -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(network) = network {
        if let (Ok(name), Ok(value)) = (
            reqwest::header::HeaderName::from_bytes(network_header().as_bytes()),
            reqwest::header::HeaderValue::from_str(network.as_str()),
        ) {
            headers.insert(name, value);
        }
    }
    headers
}

static REGISTRY: OnceLock<Arc<NetworkRegistry>> = OnceLock::new();
static RUNTIME_TLS: OnceLock<Option<crate::serve::TlsServer>> = OnceLock::new();

/// The certificate the memberships' inference servers present: this
/// machine's, the same identity in every network. Set once by the binary
/// before memberships start.
pub(crate) fn install_runtime_tls(tls: Option<crate::serve::TlsServer>) {
    let _ = RUNTIME_TLS.set(tls);
}

fn runtime_tls() -> Option<crate::serve::TlsServer> {
    RUNTIME_TLS.get().cloned().flatten()
}

/// Brings back each membership's recorded slice, after start.
pub(crate) async fn restore_membership_slices() {
    let Some(registry) = get() else { return };
    for id in registry.remote_ids() {
        if let Some(runtime) = registry.runtime(&id) {
            runtime.restore_recorded_slice().await;
        }
    }
}

/// Set once by the binary, with the own network. A test bench that never
/// sets it keeps the connection key alone (`auth::caller_is_member`).
/// Whether a trust chain names `node_id` as its principal or secondary admin.
fn names_admin(trust: &crate::admin_trust::AdminTrust, node_id: &str) -> bool {
    trust.current_primary().node_id == node_id
        || trust
            .latest_secondary()
            .is_some_and(|admin| admin.node_id == node_id)
}

/// The endpoint's cold-dial channel and pkarr client, so each membership
/// context dials its own network's principals by key, as the own network
/// does (`main::spawn_pkarr_bootstrap`). Unset without iroh or pkarr.
static DIALER: OnceLock<(
    Arc<crate::pkarr_node::PkarrNode>,
    tokio::sync::mpsc::Sender<crate::p2p::EndpointAddr>,
)> = OnceLock::new();

pub(crate) fn install_dialer(
    node: Arc<crate::pkarr_node::PkarrNode>,
    dial: tokio::sync::mpsc::Sender<crate::p2p::EndpointAddr>,
) {
    let _ = DIALER.set((node, dial));
}

pub(crate) fn install(registry: Arc<NetworkRegistry>) {
    let _ = REGISTRY.set(registry);
}

pub(crate) fn get() -> Option<&'static Arc<NetworkRegistry>> {
    REGISTRY.get()
}

/// The config a remote membership's context admits peers with: this
/// machine's own config with that network's key, settings, relays and role.
pub(crate) fn membership_config(
    own: &crate::config::Config,
    membership: &crate::memberships::RemoteMembership,
) -> crate::config::Config {
    let mut config = own.clone();
    config.connection_key = membership.connection_key.clone();
    config.network = membership.network.clone();
    config.relay_peers = membership.relay_peers.clone();
    config.profile = membership.role.profile();
    config.admin_delegated = membership.delegated;
    config.validator = membership.validator;
    config.memberships = Default::default();
    config.serving_network = Some(membership.network_id.clone());
    config.serving_quotas = membership.quotas;
    // Its inference server is its own (plan task 5.0).
    if membership.inference_port.is_some() {
        config.inference_port = membership.inference_port;
    }
    config
}

/// Builds a remote membership's context on the own network's socket
/// (plan task 3.1): its admission reads the membership's config and the
/// trust chain kept in `networks/<id>/trust.json`. Not started.
pub(crate) fn attach_membership(
    own: &Network,
    own_config: &crate::config::Config,
    membership: &crate::memberships::RemoteMembership,
) -> anyhow::Result<Arc<Network>> {
    let trust_path = crate::memberships::membership_trust_path(&membership.network_id);
    let trust = crate::admin_trust::AdminTrust::load(&trust_path)?;
    attach_with_trust(own, own_config, membership, Arc::new(trust))
}

fn attach_with_trust(
    own: &Network,
    own_config: &crate::config::Config,
    membership: &crate::memberships::RemoteMembership,
    trust: Arc<crate::admin_trust::AdminTrust>,
) -> anyhow::Result<Arc<Network>> {
    let found = NetworkId::of_document(&trust.document());
    if found != membership.network_id {
        anyhow::bail!(
            "the trust chain kept for network {} belongs to network {}",
            membership.network_id.short(),
            found.short()
        );
    }
    let config = membership_config(own_config, membership);
    let auth: crate::auth::AuthState = Arc::new(tokio::sync::RwLock::new(config));
    let port = membership.inference_port.or(own.inference_port);
    let attached = own
        .attach_with_inference_port(port)
        .with_admission(auth, trust.clone());
    attached.set_profile(membership.role.profile());
    attached.set_validator(membership.validator);
    attached.set_policy_principal_pubkey(trust.current_primary().pubkey);
    attached.set_trust_version(trust.chain_version());
    Ok(Arc::new(attached))
}

/// Attaches, starts and registers one membership's context. A context
/// already registered for that network is left as it is.
pub(crate) async fn start_membership(
    registry: &NetworkRegistry,
    own_config: &crate::config::Config,
    membership: &crate::memberships::RemoteMembership,
) -> anyhow::Result<Arc<Network>> {
    if let Some(existing) = registry.get(&membership.network_id) {
        return Ok(existing);
    }
    let context = attach_membership(registry.own(), own_config, membership)?;
    // The assignment this context announces is its runtime's (plan task 5.0).
    let assignment = Arc::new(tokio::sync::RwLock::new(None));
    context.clone().start_attached(assignment.clone()).await?;
    registry.insert_with_assignment(
        membership.network_id.clone(),
        context.clone(),
        assignment.clone(),
    );
    // Only the network this machine works for gets a runtime (single-network
    // workers spec, section 2): visitors and validators serve no slice.
    let serves = membership.role == crate::memberships::RemoteRole::Worker && !membership.validator;
    if let Some((auth, _)) = context.admission_parts().filter(|_| serves) {
        let journal = crate::lastslice::path_for_membership(
            &crate::config::Config::config_path(),
            Some(&membership.network_id),
        );
        let runtime = crate::runtime::NodeRuntime::for_membership(
            context.clone(),
            assignment,
            runtime_tls(),
            auth,
            journal,
        );
        registry.insert_runtime(membership.network_id.clone(), runtime);
    }
    // Without this the context knows no address of its network: the
    // membership's own `bootstrap_nodes` is empty, the grant carries none.
    if let (Some((node, dial)), Some((_, trust))) = (DIALER.get(), context.admission_parts()) {
        crate::spawn_pkarr_bootstrap(
            node.clone(),
            dial.clone(),
            context.clone(),
            trust,
            Vec::new(),
        );
    }
    if let Some((auth, _)) = context.admission_parts() {
        if let Err(error) = crate::network_chat::start_membership_chat(&membership.network_id, auth)
        {
            tracing::warn!(target: crate::cluster_logs::MEMBERSHIP_TARGET, network = %membership.display_name, "membership Chat not opened: {error:#}");
        }
    }
    Ok(context)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn network(node: &str) -> Arc<Network> {
        Arc::new(
            Network::testkit(node.into(), format!("{node}-pk"), vec![], None, None)
                .await
                .unwrap(),
        )
    }

    #[test]
    fn the_network_header_names_the_call_and_leaves_the_request() {
        let mut headers = axum::http::HeaderMap::new();
        assert!(take_call_network(&mut headers).is_none());
        for (name, value) in headers_for(Some(&NetworkId::new("ab12"))).iter() {
            headers.insert(name.clone(), value.clone());
        }
        assert_eq!(
            take_call_network(&mut headers),
            Some(CallNetwork(NetworkId::new("ab12")))
        );
        assert!(headers.get(network_header()).is_none());
        assert!(headers_for(None).is_empty());
    }

    #[test]
    fn a_malformed_network_header_names_no_network_of_ours() {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(network_header(), "../own".parse().unwrap());
        let named = take_call_network(&mut headers).unwrap();
        assert_ne!(named.0.as_str(), "../own");
        assert!(!named.0.as_str().is_empty());
    }

    #[tokio::test]
    async fn a_call_naming_no_network_belongs_to_the_own_network() {
        let own = network("own").await;
        let registry = NetworkRegistry::new(own.clone());
        assert!(Arc::ptr_eq(&registry.for_call(None).unwrap(), &own));
    }

    #[tokio::test]
    async fn a_call_names_its_remote_network_and_nothing_else() {
        let own = network("own").await;
        let b = network("in-b").await;
        let registry = NetworkRegistry::new(own.clone());
        let b_id = NetworkId::new("b");
        registry.insert(b_id.clone(), b.clone());
        let named = CallNetwork(b_id.clone());
        assert!(Arc::ptr_eq(&registry.for_call(Some(&named)).unwrap(), &b));
        // A network this node is not a member of names no context.
        assert!(registry
            .for_call(Some(&CallNetwork(NetworkId::new("c"))))
            .is_none());
        // After leaving, the network names nothing any more.
        assert!(registry.remove(&b_id).is_some());
        assert!(registry.for_call(Some(&named)).is_none());
        assert!(registry.remote_ids().is_empty());
    }

    fn trust(cluster: &str, seed: u8) -> Arc<crate::admin_trust::AdminTrust> {
        let key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let principal = crate::admin_trust::AuthorityPrincipal::from_signing_key(
            format!("p{seed}"),
            format!("e{seed}"),
            &key,
        );
        Arc::new(
            crate::admin_trust::AdminTrust::bootstrap_primary_in_memory(cluster, principal, &key)
                .unwrap(),
        )
    }

    fn auth() -> crate::auth::AuthState {
        Arc::new(tokio::sync::RwLock::new(
            serde_json::from_value(serde_json::json!({"profile": "admin"})).unwrap(),
        ))
    }

    async fn announce(cluster: Option<&str>) -> crate::network::P2PMessage {
        let sender = Network::testkit("n".into(), "n-pk".into(), vec![], None, None)
            .await
            .unwrap();
        let mut message = sender.self_announce(None);
        if let crate::network::P2PMessage::Announce { cluster_id, .. } = &mut message {
            *cluster_id = cluster.map(str::to_string);
        }
        message
    }

    fn assignment(model: &str) -> LayerAssignment {
        LayerAssignment {
            model: model.into(),
            deploy_id: format!("deploy-{model}"),
            deployment_name: model.into(),
            total_layers: 48,
            start_layer: 0,
            end_layer: 47,
            layers_count: 48,
            memory_used_mb: 1.0,
            memory_allocated_mb: 1.0,
        }
    }

    #[tokio::test]
    async fn udp_messages_keep_the_selected_networks_assignment() {
        let own = Arc::new(
            Network::testkit("me".into(), "me-pk".into(), vec![], None, None)
                .await
                .unwrap()
                .with_admission(auth(), trust("own-net", 1)),
        );
        let b = Arc::new(own.attach().with_admission(auth(), trust("b-net", 2)));
        let c = Arc::new(own.attach().with_admission(auth(), trust("c-net", 3)));
        let own_assignment = Arc::new(tokio::sync::RwLock::new(Some(assignment("own-model"))));
        let b_assignment = Arc::new(tokio::sync::RwLock::new(Some(assignment("b-model"))));
        let registry = NetworkRegistry::new(own.clone());
        let src: std::net::SocketAddr = "127.0.0.1:9".parse().unwrap();
        // With no remote membership everything is the own network's.
        let context = registry
            .context_for_message(&announce(Some("b-net")).await, src, Some(&own_assignment))
            .await;
        assert!(Arc::ptr_eq(&context.network, &own));
        assert_eq!(
            context
                .assignment
                .as_ref()
                .unwrap()
                .read()
                .await
                .as_ref()
                .unwrap()
                .model,
            "own-model"
        );
        registry.insert_with_assignment(NetworkId::new("b"), b.clone(), b_assignment);
        // This remote membership has no runtime and therefore no assignment.
        registry.insert(NetworkId::new("c"), c.clone());

        let context = registry
            .context_for_message(&announce(Some("b-net")).await, src, Some(&own_assignment))
            .await;
        assert!(Arc::ptr_eq(&context.network, &b));
        assert_eq!(
            context
                .assignment
                .as_ref()
                .unwrap()
                .read()
                .await
                .as_ref()
                .unwrap()
                .model,
            "b-model"
        );
        let context = registry
            .context_for_message(&announce(Some("own-net")).await, src, Some(&own_assignment))
            .await;
        assert!(Arc::ptr_eq(&context.network, &own));
        assert_eq!(
            context
                .assignment
                .as_ref()
                .unwrap()
                .read()
                .await
                .as_ref()
                .unwrap()
                .model,
            "own-model"
        );
        let context = registry
            .context_for_message(&announce(Some("other")).await, src, Some(&own_assignment))
            .await;
        assert!(Arc::ptr_eq(&context.network, &own));
        assert_eq!(
            context
                .assignment
                .as_ref()
                .unwrap()
                .read()
                .await
                .as_ref()
                .unwrap()
                .model,
            "own-model"
        );
        let context = registry
            .context_for_message(&announce(None).await, src, Some(&own_assignment))
            .await;
        assert!(Arc::ptr_eq(&context.network, &own));
        assert_eq!(
            context
                .assignment
                .as_ref()
                .unwrap()
                .read()
                .await
                .as_ref()
                .unwrap()
                .model,
            "own-model"
        );

        // A known remote member's PeerRequest carries that membership's
        // assignment; a non-serving context must not borrow the own one.
        let b_member = crate::gateway::testkit::peer("member-in-b", "member-in-b", 1);
        b.peers
            .write()
            .await
            .insert(b_member.node_id.clone(), b_member);
        let b_request = crate::network::P2PMessage::PeerRequest {
            from: "member-in-b".into(),
        };
        let context = registry
            .context_for_message(&b_request, src, Some(&own_assignment))
            .await;
        assert!(Arc::ptr_eq(&context.network, &b));
        let assignment = context.assignment.as_ref().unwrap().read().await;
        match context.network.self_announce(assignment.as_ref()) {
            crate::network::P2PMessage::Announce {
                cluster_id,
                model,
                start_layer,
                end_layer,
                ..
            } => {
                assert_eq!(cluster_id.as_deref(), Some("b-net"));
                assert_eq!(model, "b-model");
                assert_eq!((start_layer, end_layer), (0, 47));
            }
            other => panic!("expected the membership announce, got {other:?}"),
        }

        let c_member = crate::gateway::testkit::peer("member-in-c", "member-in-c", 1);
        c.peers
            .write()
            .await
            .insert(c_member.node_id.clone(), c_member);
        let c_request = crate::network::P2PMessage::PeerRequest {
            from: "member-in-c".into(),
        };
        let context = registry
            .context_for_message(&c_request, src, Some(&own_assignment))
            .await;
        assert!(Arc::ptr_eq(&context.network, &c));
        assert!(context.assignment.as_ref().unwrap().read().await.is_none());

        // A stranger's peer request is the own network's to answer (or not).
        let request = crate::network::P2PMessage::PeerRequest {
            from: "stranger".into(),
        };
        let context = registry
            .context_for_message(&request, src, Some(&own_assignment))
            .await;
        assert!(Arc::ptr_eq(&context.network, &own));
        assert_eq!(
            context
                .assignment
                .as_ref()
                .unwrap()
                .read()
                .await
                .as_ref()
                .unwrap()
                .model,
            "own-model"
        );
    }

    #[tokio::test]
    async fn a_membership_announce_goes_to_its_principal_before_any_member_admitted_it() {
        let own = Arc::new(
            Network::testkit("me".into(), "me-pk".into(), vec![], None, None)
                .await
                .unwrap()
                .with_admission(auth(), trust("own-net", 1)),
        );
        let b_trust = trust("b-net", 2);
        let b = own.attach().with_admission(auth(), b_trust.clone());
        let principal = crate::pkarr_node::PkarrNode::public_key_uri_from_hex(
            &b_trust.current_primary().pubkey,
        )
        .and_then(|uri| crate::pkarr_node::endpoint_id_from_uri(&uri))
        .unwrap();
        let me = crate::p2p::SecretKey::from_bytes(&[9; 32]).public();
        let targets =
            crate::discovery::membership_announce_targets(&b, me, &Default::default()).await;
        assert_eq!(
            targets.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![principal]
        );
        // Never this node itself, even when it is that network's principal.
        let targets =
            crate::discovery::membership_announce_targets(&b, principal, &Default::default()).await;
        assert!(targets.is_empty());
    }

    #[tokio::test]
    async fn an_attached_context_shares_the_machine_but_not_the_peers() {
        let own = Arc::new(
            Network::testkit("me".into(), "me-pk".into(), vec![], None, None)
                .await
                .unwrap(),
        );
        let b = own.attach();
        assert_eq!(b.node_id, own.node_id);
        assert_eq!(b.bind_addr, own.bind_addr);
        assert!(!Arc::ptr_eq(&b.peers, &own.peers));
        // It signs its announces with the same node key.
        let key = Arc::new(ed25519_dalek::SigningKey::from_bytes(&[3; 32]));
        own.set_announce_key(key);
        let signed = own.attach();
        if let crate::network::P2PMessage::Announce { signature, .. } = signed.self_announce(None) {
            assert!(signature.is_some());
        } else {
            panic!("not an announce");
        }
    }

    /// A joined network announces the tunnel as soon as the machine's endpoint
    /// is up, whichever came first: it is how that network's admins reach a
    /// member behind NAT to admit it.
    #[tokio::test]
    async fn a_membership_announces_the_machines_tunnel() {
        let own = Network::testkit("me".into(), "me-pk".into(), vec![], None, None)
            .await
            .unwrap();
        let announces = |network: &Network| match network.self_announce(None) {
            crate::network::P2PMessage::Announce {
                inference_frame_capabilities,
                ..
            } => inference_frame_capabilities
                .iter()
                .any(|cap| cap == crate::p2p::TUNNEL_CAPABILITY),
            _ => panic!("not an announce"),
        };
        let before = own.attach();
        assert!(!announces(&before));
        own.set_p2p_tunnel_ready(true);
        assert!(announces(&before));
        assert!(announces(&own.attach()));
    }

    #[test]
    fn the_endpoint_keeps_the_most_permissive_relay_policy() {
        use crate::config::RelayPolicy::{All, Members, None};
        assert_eq!(None.most_permissive(All), All);
        assert_eq!(Members.most_permissive(None), Members);
        assert_eq!(None.most_permissive(None), None);
    }

    #[tokio::test]
    async fn each_connection_is_held_to_its_own_networks_relay_policy() {
        use crate::config::RelayPolicy;
        use crate::p2p::LinkPath;
        let own = Network::testkit("me".into(), "me-pk".into(), vec![], None, None)
            .await
            .unwrap();
        let a = own.attach();
        let relay = LinkPath::Relay("https://relay.example.org./".into());
        let direct = LinkPath::Direct("192.0.2.1:1".parse().unwrap());

        a.relay_gate().set_policy(RelayPolicy::None);
        assert!(!a.path_allowed_by_relay_policy(Some(&relay)).await);
        assert!(a.path_allowed_by_relay_policy(Some(&direct)).await);

        a.relay_gate().set_policy(RelayPolicy::Members);
        assert!(!a.path_allowed_by_relay_policy(Some(&relay)).await);
        a.set_dedicated_relays(["https://relay.example.org./".to_string()]);
        assert!(a.path_allowed_by_relay_policy(Some(&relay)).await);

        a.relay_gate().set_policy(RelayPolicy::All);
        assert!(
            a.path_allowed_by_relay_policy(Some(&LinkPath::Relay("https://other./".into())))
                .await
        );
    }

    #[tokio::test]
    async fn the_extensions_carry_the_named_network() {
        let own = network("own").await;
        let b = network("in-b").await;
        let registry = NetworkRegistry::new(own.clone());
        registry.insert(NetworkId::new("b"), b.clone());
        let mut extensions = axum::http::Extensions::new();
        assert!(Arc::ptr_eq(
            &registry.for_extensions(&extensions).unwrap(),
            &own
        ));
        extensions.insert(CallNetwork(NetworkId::new("b")));
        assert!(Arc::ptr_eq(
            &registry.for_extensions(&extensions).unwrap(),
            &b
        ));
    }

    fn membership_of(
        trust: &crate::admin_trust::AdminTrust,
    ) -> crate::memberships::RemoteMembership {
        crate::memberships::RemoteMembership {
            network_id: NetworkId::of_document(&trust.document()),
            display_name: "B".into(),
            role: crate::memberships::RemoteRole::Worker,
            connection_key: "b-key".into(),
            network: Default::default(),
            bootstrap_nodes: vec![],
            relay_peers: vec!["https://relay.b.example".into()],
            delegated: true,
            quotas: Default::default(),
            joined_at: 1,
            inference_port: None,
            validator: false,
        }
    }

    #[test]
    fn a_membership_context_admits_with_that_networks_key_and_role() {
        let own: crate::config::Config = serde_json::from_value(
            serde_json::json!({"profile": "admin", "connection_key": "own-key"}),
        )
        .unwrap();
        let config = membership_config(&own, &membership_of(&trust("b-net", 2)));
        assert_eq!(config.connection_key, "b-key");
        assert_eq!(config.profile, crate::profile::NodeProfile::Worker);
        assert_eq!(
            config.relay_peers,
            vec!["https://relay.b.example".to_string()]
        );
        assert!(config.admin_delegated);
        assert!(config.memberships.is_empty());
        // The own config is untouched.
        assert_eq!(own.connection_key, "own-key");
    }

    #[tokio::test]
    async fn a_membership_attaches_beside_the_own_network() {
        let own = network("own").await;
        let b_trust = trust("b-net", 2);
        let membership = membership_of(&b_trust);
        let own_config: crate::config::Config =
            serde_json::from_value(serde_json::json!({"profile": "admin"})).unwrap();
        let b = attach_with_trust(&own, &own_config, &membership, b_trust).unwrap();
        assert_eq!(b.profile(), crate::profile::NodeProfile::Worker);
        assert_eq!(b.node_id, own.node_id);
        assert_eq!(b.cluster_id(), Some("b-net".to_string()));
        // A chain kept for another network is refused.
        let wrong = attach_with_trust(&own, &own_config, &membership, trust("c-net", 3));
        assert!(wrong.is_err());
    }

    #[tokio::test]
    async fn a_stopped_context_is_detached_and_its_loops_end() {
        let own = network("own").await;
        let b = Arc::new(own.attach());
        b.clone()
            .start_attached(Arc::new(tokio::sync::RwLock::new(None)))
            .await
            .unwrap();
        b.stop().await;
        assert!(b.is_stopped());
        assert!(b.is_detached());
        assert!(!own.is_stopped());
    }

    #[tokio::test]
    async fn a_headerless_call_belongs_to_the_one_network_that_knows_its_caller() {
        let own = network("own").await;
        let registry = NetworkRegistry::new(own.clone());
        let b = Arc::new(own.attach());
        let c = Arc::new(own.attach());
        registry.insert(NetworkId::new("b"), b.clone());
        registry.insert(NetworkId::new("c"), c.clone());
        let seed = |net: &Arc<Network>, node: &str| {
            let net = net.clone();
            let peer = crate::gateway::testkit::peer(node, node, 1);
            async move {
                net.peers.write().await.insert(peer.node_id.clone(), peer);
            }
        };
        seed(&b, "only-in-b").await;
        seed(&own, "in-own-and-b").await;
        seed(&b, "in-own-and-b").await;
        seed(&b, "in-b-and-c").await;
        seed(&c, "in-b-and-c").await;
        assert_eq!(
            registry.network_of_caller("only-in-b").await,
            Some(NetworkId::new("b"))
        );
        assert_eq!(registry.network_of_caller("in-own-and-b").await, None);
        assert_eq!(registry.network_of_caller("in-b-and-c").await, None);
        assert_eq!(registry.network_of_caller("stranger").await, None);
    }

    /// An older admin probes before its announce is accepted: the trust
    /// chain naming it as principal says which membership answers.
    #[tokio::test]
    async fn a_headerless_call_from_a_memberships_principal_is_that_memberships() {
        let own = network("own").await;
        let registry = NetworkRegistry::new(own.clone());
        let chain = trust("b-net", 3);
        let membership = membership_of(&chain);
        let config: crate::config::Config =
            serde_json::from_value(serde_json::json!({"profile": "admin"})).unwrap();
        let b = attach_with_trust(&own, &config, &membership, chain.clone()).unwrap();
        registry.insert(membership.network_id.clone(), b);
        let principal = chain.current_primary().node_id;
        assert_eq!(
            registry.network_of_caller(&principal).await,
            Some(membership.network_id.clone())
        );
        assert_eq!(registry.network_of_caller("stranger").await, None);
    }

    /// A worker of another network serves it on a port of its own. A tunneled
    /// inference call used to go to the own network's port whatever network
    /// it was for, so a worker behind NAT looked dead to that network's admin
    /// while its model was loaded.
    #[tokio::test]
    async fn a_tunneled_inference_call_reaches_its_own_networks_server() {
        let own = Arc::new(network("own").await.attach_with_inference_port(Some(8181)));
        let registry = NetworkRegistry::new(own.clone());
        let chain = trust("b-net", 3);
        let mut membership = membership_of(&chain);
        membership.inference_port = Some(8182);
        let config: crate::config::Config =
            serde_json::from_value(serde_json::json!({"profile": "admin"})).unwrap();
        let b = attach_with_trust(&own, &config, &membership, chain.clone()).unwrap();
        registry.insert(membership.network_id.clone(), b);
        let principal = chain.current_primary().node_id;
        let id = membership.network_id.to_string();
        // That network's admin, with no header and naming the network.
        let port = registry.inference_port_for_call(None, Some(&principal));
        assert_eq!(port.await, Some(8182));
        let port = registry.inference_port_for_call(Some(&id), Some(&principal));
        assert_eq!(port.await, Some(8182));
        // Anyone else is the own network's, and an unknown network is nobody's.
        let port = registry.inference_port_for_call(None, Some("stranger"));
        assert_eq!(port.await, Some(8181));
        let port = registry.inference_port_for_call(Some("elsewhere"), Some(&principal));
        assert_eq!(port.await, None);
    }

    /// A member of this node's own network names it in the header: the
    /// call is the own network's, never refused as a stranger's.
    #[tokio::test]
    async fn a_call_naming_the_own_network_is_the_own_networks() {
        let chain = trust("own-net", 4);
        let config: crate::config::Config =
            serde_json::from_value(serde_json::json!({"profile": "admin"})).unwrap();
        let own = Arc::new(
            Network::testkit("own".into(), "own-pk".into(), vec![], None, None)
                .await
                .unwrap()
                .with_admission(Arc::new(tokio::sync::RwLock::new(config)), chain.clone()),
        );
        let registry = NetworkRegistry::new(own.clone());
        let id = NetworkId::of_document(&chain.document());
        assert!(Arc::ptr_eq(
            &registry.for_call(Some(&CallNetwork(id))).unwrap(),
            &own
        ));
        assert!(registry
            .for_call(Some(&CallNetwork(NetworkId::new("elsewhere"))))
            .is_none());
    }

    #[test]
    fn a_membership_runtime_serves_on_its_own_port_for_its_network() {
        let own: crate::config::Config =
            serde_json::from_value(serde_json::json!({"profile": "admin", "inference_port": 8181}))
                .unwrap();
        let mut membership = membership_of(&trust("b-net", 2));
        membership.inference_port = Some(8182);
        let config = membership_config(&own, &membership);
        assert_eq!(config.inference_port, Some(8182));
        assert_eq!(config.serving_network, Some(membership.network_id.clone()));
        assert_eq!(own.inference_port, Some(8181));
        assert!(own.serving_network.is_none());
    }
}
