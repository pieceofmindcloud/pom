use super::*;
use axum::http::Method;

mod admin;
mod common;
mod visitor;
mod worker;

/// Profile scope attached to a gateway route. `HandlerAuth` is also
/// the explicit band for protocols whose caller is another node and proves the
/// shared internal credential. Setup and the separate inference listener
/// are represented on purpose so they do not vanish from the inventory by
/// omission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteScope {
    /// The network's principal only. A secondary admin does not reach these:
    /// everything that governs the network (members, admissions, settings,
    /// keys, the trust chain) comes from the principal.
    PrincipalOnly,
    /// Any admin of the trust chain, principal or secondary: putting models
    /// in and out of service. It is the one thing a secondary admin may do
    /// that a worker may not.
    AnyAdmin,
    /// A machine that serves models: an admin, or a worker the principal
    /// admitted as one. Never a visitor (catalog, planning, transfers).
    ServingMember,
    /// Every member, visitors included: inference, and leaving the network.
    AnyMember,
    /// Every profile, but only from this machine's own interface: the
    /// operator acting on their own node (API keys, plugins, the machine's
    /// name, relay and address, its networks, its logs). Another node never
    /// reaches these, whoever signed the request - every member holds the
    /// connection key, visitors included.
    LocalOnly,
    /// The handler authenticates the caller itself: public routes, policy
    /// probes and the sync protocols between nodes.
    HandlerAuth,
    /// Served by another router: the setup wizard, or the inference listener
    /// on its own port.
    OtherRouter,
}

struct RouteRule {
    prefix: &'static str,
    /// `None` holds for every method. An explicit method only matches it, and
    /// exists because an administrative route may have a profile read that is
    /// wider than its write: `GET /admin/nodes` is the snapshot of the network
    /// that the Network screen needs, while blocking, removing and promoting a
    /// machine remain an administrator's act under the same prefix.
    method: Option<Method>,
    scope: RouteScope,
}

/// A readable table for the backend's profile boundary. The route files
/// above organize the UI router for human reading; this table is what
/// the gateway middleware applies, including routes registered by neighbouring
/// backend modules.
const ROUTE_RULES: &[RouteRule] = &[
    // Out of this task on purpose. Setup has its own router before a
    // profile exists, and the inference listener has its own port and middleware.
    // On port 8181, the routes outside this map are:
    // /v1/prefill, /v1/step, /v1/step-stream, /v1/link, /v1/session/*,
    // /v1/tp/reduce e /health.
    RouteRule {
        prefix: "/api/setup/",
        method: None,
        scope: RouteScope::OtherRouter,
    },
    // Public/common gateway routes and policy probes between nodes.
    RouteRule {
        prefix: "/api/access",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    // A plugin's sign-in flow (`crate::user_session::auth_http`): public by
    // design, it is how a person without a session gets one.
    RouteRule {
        prefix: "/auth/",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/public/",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/peers",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/health",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/handshake",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/cluster/quic",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/cluster/logs",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/cluster/network-chat",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/cluster/member-left",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/cluster/network-settings",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/internal/",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    // A plugin calling back into its own node, with the secret its host got
    // in `host.configure` (`crate::plugin_host_api`).
    RouteRule {
        prefix: "/api/plugin-host/",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/v1/relay-result",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/v1/remote-stream-result",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    // Inference-compatible APIs. The callbacks above win by
    // specificity.
    RouteRule {
        prefix: "/api/generate",
        method: None,
        scope: RouteScope::AnyMember,
    },
    RouteRule {
        prefix: "/generate",
        method: None,
        scope: RouteScope::AnyMember,
    },
    RouteRule {
        prefix: "/v1/",
        method: None,
        scope: RouteScope::AnyMember,
    },
    // Common UI routes. The handlers still reduce the cluster data for
    // infer.
    RouteRule {
        prefix: "/api/ui/node",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    // Plugins are local to each node (see `crate::plugins`): activating a
    // license, registering a GitHub repository, installing, updating and using a
    // plugin's interface is an act of any profile on its own machine.
    // The rule matches by segment prefix and holds for every method, including
    // under `/api/ui/plugins/:code/...` and in the interface proxy.
    RouteRule {
        prefix: "/api/ui/plugins",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // This machine's event trace (`crate::trace`): what its plugins, its Chat
    // and its voice assistant did, read and added by its own operator.
    RouteRule {
        prefix: "/api/ui/trace",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // A machine's engine and plugin logs, for the Logs screen. Its own
    // operator (admin or worker) reads them; another node only as an admin
    // (`node_to_node_scope`).
    RouteRule {
        prefix: "/api/ui/logs/read",
        method: Some(Method::GET),
        scope: RouteScope::ServingMember,
    },
    // How this machine is found and finds others (pkarr, relays, directory
    // hosts), for My Machine's Discovery card: the same readers as its logs.
    RouteRule {
        prefix: "/api/ui/discovery",
        method: Some(Method::GET),
        scope: RouteScope::ServingMember,
    },
    // The public plugin store, read by the node so the browser never leaves
    // its own origin (`crate::plugins::plugin_catalog`).
    RouteRule {
        prefix: "/api/ui/plugin-catalog",
        method: Some(Method::GET),
        scope: RouteScope::LocalOnly,
    },
    // Update of the `pom` binary itself - a boundary separate from plugins on
    // purpose, see `crate::pom_core_update`.
    RouteRule {
        prefix: "/api/ui/pom-update",
        method: Some(Method::GET),
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/ui/pom-update",
        method: Some(Method::POST),
        scope: RouteScope::PrincipalOnly,
    },
    RouteRule {
        prefix: "/api/ui/cluster",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    // What this machine may see of a network's deployments, asked of that
    // network's admin (`crate::network_view`): its own operator's read.
    RouteRule {
        prefix: "/api/ui/network-deployments",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/peer/",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/ui/network/rtt",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/ui/network/info",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/firewall",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The local CA of this machine (`webui/https.rs`): every profile reads it
    // and downloads its certificate; installing it also demands loopback.
    RouteRule {
        prefix: "/api/ui/tls",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/geo/",
        method: Some(Method::GET),
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network-chat",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    // The lobby is this machine knocking on another network's door: asking
    // to be admitted, chatting there, forgetting a request. Its operator's
    // act, never another member's.
    RouteRule {
        prefix: "/api/ui/network-chat/lobby",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/chat/",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/ui/chat/history",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The session's own identity, sign-out and a signed-in person's own API
    // keys: answered by `crate::user_session` inside the gate, local to this
    // node like every session.
    RouteRule {
        prefix: "/api/ui/me",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // A person's seat on a demonstration node (`crate::demo_slots`).
    RouteRule {
        prefix: "/api/ui/demo/session",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/logout",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/my-keys",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // Provider API keys (`crate::provider_settings`): this node's own, never
    // another node's to read or set.
    RouteRule {
        prefix: "/api/ui/providers",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/providers-fallback",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The Chat's file viewer (`crate::workspace_view`): the operator asks
    // for a link, and the link alone opens one folder of the workspace.
    RouteRule {
        prefix: "/api/ui/workspace/view",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: crate::workspace_view::VIEW_PREFIX,
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    // Remote MCP servers (`crate::mcp_server_settings`): this node's own.
    RouteRule {
        prefix: "/api/ui/mcp-servers",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/chat-key",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // This machine's own way into its network: its operator's, nobody else's.
    RouteRule {
        prefix: "/api/ui/connection",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The names this machine has seen: what its own screens show.
    RouteRule {
        prefix: "/api/ui/node-names",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // Charging visitors: the accounts and grants are the principal's; a
    // machine's own balance on the network it visits is its operator's.
    RouteRule {
        prefix: "/api/ui/payments",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    RouteRule {
        prefix: "/api/ui/payments/balance",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/payments/request",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // A node's own token budget: reading it, spending a session reset,
    // asking the admins for more. A machine's own operator route.
    RouteRule {
        prefix: "/api/ui/quota",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/admin-authority",
        method: None,
        scope: RouteScope::HandlerAuth,
    },
    RouteRule {
        prefix: "/api/ui/infer/heads",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // Local operations of the node and the model. The announced address is the description
    // of this very machine, so it is also allowed to the `infer` profile.
    RouteRule {
        prefix: "/api/ui/models",
        method: None,
        scope: RouteScope::ServingMember,
    },
    // Which projector and which MTP belong to each model: read by whoever sees the
    // catalog, written only by an administrator (and only on the principal).
    RouteRule {
        prefix: "/api/ui/model-sidecar-links",
        method: Some(Method::GET),
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/model-sidecar-links",
        method: Some(Method::POST),
        scope: RouteScope::PrincipalOnly,
    },
    RouteRule {
        prefix: "/api/ui/paths",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/thermal",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/cache-types",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/network/advertise-addr",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The operator's own list of networks: this one and the imported ones.
    RouteRule {
        prefix: "/api/ui/networks",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The Pieces wallpaper is this machine's desktop, its operator's whatever
    // the role (`webui/appearance.rs`).
    RouteRule {
        prefix: "/api/ui/appearance",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The panel's branding (Business Pack) is this machine's own screens,
    // its operator's whatever the role (`webui/branding.rs`).
    RouteRule {
        prefix: "/api/ui/branding",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // A machine backup and its restore belong to whoever sits at this
    // machine: the backup is its identity, and the restore replaces it.
    RouteRule {
        prefix: "/api/ui/machine/",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The first run guide belongs to whoever sits at this machine.
    RouteRule {
        prefix: "/api/ui/guide",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The machine's own name: its operator's to choose, whatever its role.
    RouteRule {
        prefix: "/api/ui/network/node-name",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // Delegating this machine's management to the admins is its operator's
    // consent, given and withdrawn only here (`Config.admin_delegated`).
    RouteRule {
        prefix: "/api/ui/network/admin-delegation",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // A relay option is a decision about this machine's own bandwidth: it
    // belongs to whoever runs the machine, whatever its role in the network.
    RouteRule {
        prefix: "/api/ui/network/relay",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // Hosting the public directory spends this machine's bandwidth: its
    // operator's choice (spec 2026-12-13, section 6).
    RouteRule {
        prefix: "/api/ui/network/directory-host",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The machine's transport mode is its operator's choice too: no other
    // node turns iroh on or off here (spec 2026-11-15).
    RouteRule {
        prefix: "/api/ui/network/transport",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/settings",
        method: Some(Method::POST),
        scope: RouteScope::PrincipalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/leave",
        method: Some(Method::POST),
        scope: RouteScope::LocalOnly,
    },
    // The memberships (plan tasks 5.2, 6.1): listing, quotas, delegation,
    // leaving and unloading are this machine's operator's call alone; no
    // node of any network reaches them, whatever the method.
    RouteRule {
        prefix: "/api/ui/memberships",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The visitors' reports of failed checks are kept by the principal and
    // read and re-run by its own operator only (visitor verification spec, 6).
    RouteRule {
        prefix: "/api/ui/answer-reports",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // Joining replaces the network this machine is in; like leaving, it is
    // the operator's own machine and no profile needs a licence for it.
    RouteRule {
        prefix: "/api/ui/network/join",
        method: Some(Method::POST),
        scope: RouteScope::LocalOnly,
    },
    // Who gets into the network is any admin's decision: a secondary's goes
    // to the principal, which keeps the list.
    RouteRule {
        prefix: "/api/ui/network/admissions",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/plan",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/model-identity",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/model-metadata",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/model-layer-options",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/slice-ranges",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/slice",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/tp/check",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/jobs",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/model-provider/",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/transfer/",
        method: None,
        scope: RouteScope::ServingMember,
    },
    // Administrative and lifecycle operations.
    RouteRule {
        prefix: "/admin/",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    // API keys are the credential of whoever serves inference, and every profile
    // serves: `/v1` is `AnyMember`. An `infer` swaps its own key through the
    // API KEYS screen, which is the destination of its footer. Denying here left the
    // two profiles with no way to issue the token the node itself demands.
    RouteRule {
        prefix: "/admin/api-keys",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // Reading who is on the network is what the Network screen shows; blocking, unblocking,
    // removing and promoting a machine are POST/DELETE and remain under
    // `/admin/`, that is, `PrincipalOnly`.
    RouteRule {
        prefix: "/admin/nodes",
        method: Some(Method::GET),
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/access",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    // The panel password is this machine's own credential, on any profile,
    // and no other node changes it.
    RouteRule {
        prefix: "/api/ui/access/password",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/tls",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/quic",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/lan-window",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    // What this machine does on the LAN, per network: every profile reads
    // its own (LAN discovery spec, 3.7).
    RouteRule {
        prefix: "/api/ui/lan-discovery",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // The networks listed on this LAN, browsed while the Networks screen is
    // open (network settings remodel spec, 3.5).
    RouteRule {
        prefix: "/api/ui/lan-networks",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/network/logs",
        method: None,
        // Every admin decides it; a secondary's request is passed on to the
        // principal, which owns the policy the nodes adopt.
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/cluster-logs",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/cluster-console",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/deploy",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/deployments",
        method: Some(Method::GET),
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/deployments",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/apply",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/components",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/image-deploy",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/image-undeploy",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    // Reading what image models the network serves is the Dashboard's, on a
    // worker too (it asks each peer, so no local image plugin is needed);
    // changing them stays an admin's.
    RouteRule {
        prefix: "/api/ui/image-deployments",
        method: Some(Method::GET),
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/image-deployments",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    // Audio models (`crate::audio`): serving one is an admin's act like an
    // image component; reading a machine's whisper files and the network's
    // audio deployments is a serving member's.
    RouteRule {
        prefix: "/api/ui/audio",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/audio/files",
        method: Some(Method::GET),
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/audio-deploy",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/audio-undeploy",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/audio-machines",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/audio-deployments",
        method: Some(Method::GET),
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/audio-deployments",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/launch",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/undeploy",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/stop-inference",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/unload",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    // Emptying a machine's KV cache deletes what its conversations saved.
    RouteRule {
        prefix: "/api/ui/kv-cache",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    RouteRule {
        prefix: "/api/ui/reconfigure",
        method: None,
        scope: RouteScope::AnyAdmin,
    },
    RouteRule {
        prefix: "/api/ui/release",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    // Leaving the network is abdicating one's own post, not a privilege: any
    // profile shuts down its own machine at any time, and coming back is the other
    // half of the same switch. Telling **another** machine to leave remains
    // an administrator's act, and that lock belongs to the request's target, not to the
    // path: it lives in `webui::lifecycle::leave_network`.
    RouteRule {
        prefix: "/api/ui/leave",
        method: None,
        scope: RouteScope::AnyMember,
    },
    RouteRule {
        prefix: "/api/ui/rejoin",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    RouteRule {
        prefix: "/api/ui/requests",
        method: None,
        scope: RouteScope::LocalOnly,
    },
    // This machine's instances (`crate::instances`): the machine's operator
    // runs them; another node may only ask as an admin
    // (`node_to_node_scope`).
    RouteRule {
        prefix: "/api/ui/instances",
        method: None,
        scope: RouteScope::ServingMember,
    },
    RouteRule {
        prefix: "/api/ui/dev/",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
    RouteRule {
        prefix: "/admin/authority",
        method: None,
        scope: RouteScope::PrincipalOnly,
    },
];

fn is_under(path: &str, prefix: &str) -> bool {
    let base = prefix.strip_suffix('/').unwrap_or(prefix);
    path == base
        || path
            .strip_prefix(base)
            .is_some_and(|remainder| remainder.starts_with('/'))
}

/// The scope of this request. The most specific rule wins: first the
/// longest prefix, and on a tie the one that names the method - so a read
/// can be wider than the write on the same path without the rest of the
/// prefix ceasing to be administrative.
pub(crate) fn route_scope(method: &Method, path: &str) -> RouteScope {
    ROUTE_RULES
        .iter()
        .filter(|rule| is_under(path, rule.prefix))
        .filter(|rule| rule.method.as_ref().is_none_or(|allowed| allowed == method))
        .max_by_key(|rule| (rule.prefix.len(), rule.method.is_some()))
        .map(|rule| rule.scope)
        .unwrap_or_else(|| {
            if path.starts_with("/api/setup/") {
                RouteScope::OtherRouter
            } else if path.starts_with("/api/") || path.starts_with("/admin/") {
                // New control routes fail closed until they receive a
                // profile in this table.
                RouteScope::PrincipalOnly
            } else if path.starts_with("/v1/") {
                RouteScope::AnyMember
            } else {
                RouteScope::HandlerAuth
            }
        })
}

/// What a node lets the network's admins do on its behalf: on a worker,
/// whether its operator delegated its management (`Config.admin_delegated`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RemoteManagement {
    pub(crate) profile: crate::profile::NodeProfile,
    pub(crate) admin_delegated: bool,
}

impl RemoteManagement {
    /// A worker that did not delegate its management.
    fn withheld(self) -> bool {
        self.profile == crate::profile::NodeProfile::Worker && !self.admin_delegated
    }

    /// A worker whose operator delegated its management to the admins.
    fn delegated(self) -> bool {
        self.profile == crate::profile::NodeProfile::Worker && self.admin_delegated
    }
}

/// The plugin surface a delegated worker opens to an admin: the whole of
/// it, installing, activating, configuring, updating, removing and using a
/// plugin's screens, plus the store listing the Plugins screen reads.
fn is_plugin_surface(path: &str) -> bool {
    is_under(path, "/api/ui/plugins") || is_under(path, "/api/ui/plugin-catalog")
}

/// The scope a route takes when another node asks, where it differs from
/// the one this machine's own operator gets. A worker downloads models and
/// walks its folders for itself (`ServingMember`), but making another machine
/// download or rescan is an admin's act: a worker signing that request for a
/// neighbour is refused. Reading a machine's downloads stays open to the same
/// callers as before.
///
/// On a worker, admin delegation decides the rest: a worker that did not
/// delegate its management refuses every node a download (`LocalOnly`); a
/// delegated one opens its plugin surface to any admin of the trust chain
/// (`AnyAdmin`), which stays `LocalOnly` everywhere else.
pub(crate) fn node_to_node_scope(
    method: &Method,
    path: &str,
    scope: RouteScope,
    management: RemoteManagement,
) -> RouteScope {
    let download = method == Method::POST && is_under(path, "/api/ui/model-provider/downloads");
    if download && management.withheld() {
        return RouteScope::LocalOnly;
    }
    if is_plugin_surface(path) && scope == RouteScope::LocalOnly && management.delegated() {
        return RouteScope::AnyAdmin;
    }
    let admin_only = download
        || is_under(path, "/api/ui/models/rescan")
        || (method == Method::POST && is_under(path, "/api/ui/instances"))
        || is_under(path, "/api/ui/logs/read")
        || is_under(path, "/api/ui/discovery");
    if admin_only && scope == RouteScope::ServingMember {
        RouteScope::AnyAdmin
    } else {
        scope
    }
}

/// Routes an inference node refuses whoever asks, an admin included: they
/// are how a machine comes to hold and serve a model - receiving files,
/// slicing, loading a slice, being a deployment target. The role is what the
/// network admitted the machine as, and no request changes that.
const VISITOR_REFUSES: &[&str] = &[
    "/api/ui/apply",
    "/api/ui/components",
    "/api/ui/audio/apply",
    "/api/ui/launch",
    "/api/ui/deploy",
    "/api/ui/instances",
    "/api/ui/reconfigure",
    "/api/ui/slice",
    "/api/ui/slice-ranges",
    "/api/transfer",
];

/// Routes an inference node answers to no other node, whoever signs: what
/// models it holds, their files and what it downloads. A network that knew
/// which visitors hold its models could answer those honestly and cheat the
/// rest (visitor verification spec, 7). Its own panel still reads them.
const VISITOR_PRIVATE: &[&str] = &[
    "/api/ui/models",
    "/api/ui/model-metadata",
    "/api/ui/model-identity",
    "/api/ui/model-chat-template",
    "/api/ui/model-layer-options",
    "/api/ui/model-sidecar-links",
    "/api/ui/model-provider",
    "/api/ui/cluster/models",
    "/api/ui/jobs",
    "/api/ui/paths",
    "/api/ui/audio/files",
];

/// Whether an inference node keeps `path` from other nodes (`VISITOR_PRIVATE`).
pub(crate) fn visitor_keeps_private(path: &str) -> bool {
    VISITOR_PRIVATE.iter().any(|prefix| is_under(path, prefix))
}

/// The routes that run inference on the answering node's network: only a
/// member that may consume calls them from another node (need-to-know workers
/// spec, 12.4). `/v1/gateway/delegate` gates itself, with a typed refusal.
const INFERENCE_ROUTES: &[&str] = &[
    "/api/generate",
    "/generate",
    "/v1/chat/completions",
    "/v1/completions",
    "/v1/messages",
    "/v1/responses",
    "/v1/embeddings",
    "/v1/systemone",
    "/v1/decisions",
    "/v1/images",
    "/v1/pom/tools",
];

/// Whether `path` runs inference (`INFERENCE_ROUTES`).
pub(crate) fn is_inference_route(path: &str) -> bool {
    INFERENCE_ROUTES.iter().any(|prefix| is_under(path, prefix))
}

pub(crate) fn visitor_refuses(path: &str) -> bool {
    VISITOR_REFUSES.iter().any(|prefix| is_under(path, prefix))
}

pub(crate) const fn profile_can_access(
    profile: crate::profile::NodeProfile,
    scope: RouteScope,
) -> bool {
    match scope {
        RouteScope::PrincipalOnly | RouteScope::AnyAdmin => {
            matches!(profile, crate::profile::NodeProfile::Admin)
        }
        RouteScope::ServingMember => matches!(
            profile,
            crate::profile::NodeProfile::Worker | crate::profile::NodeProfile::Admin
        ),
        RouteScope::AnyMember | RouteScope::LocalOnly | RouteScope::HandlerAuth => true,
        RouteScope::OtherRouter => false,
    }
}

/// Builds the control surface without making the file organization the
/// only security barrier. The profile policy stays in this module and the
/// gateway middleware applies it afterwards, on the shared HTTP path.
pub fn routes() -> Router<GatewayState> {
    Router::new()
        .merge(common::routes())
        .merge(visitor::routes())
        .merge(worker::routes())
        .merge(admin::routes())
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    /// Read shortcut: almost every rule in the table is indifferent to the method.
    fn scope_of(path: &str) -> RouteScope {
        route_scope(&Method::GET, path)
    }

    const DELEGATED_WORKER: RemoteManagement = RemoteManagement {
        profile: crate::profile::NodeProfile::Worker,
        admin_delegated: true,
    };
    const WITHHELD_WORKER: RemoteManagement = RemoteManagement {
        profile: crate::profile::NodeProfile::Worker,
        admin_delegated: false,
    };
    const ADMIN_NODE: RemoteManagement = RemoteManagement {
        profile: crate::profile::NodeProfile::Admin,
        admin_delegated: false,
    };
    #[test]
    fn another_node_needs_an_admin_to_download_or_rescan_here() {
        let post = |path: &str| {
            node_to_node_scope(
                &Method::POST,
                path,
                route_scope(&Method::POST, path),
                DELEGATED_WORKER,
            )
        };
        assert_eq!(
            post("/api/ui/model-provider/downloads"),
            RouteScope::AnyAdmin
        );
        assert_eq!(
            post("/api/ui/model-provider/downloads/ab/cancel"),
            RouteScope::AnyAdmin
        );
        assert_eq!(post("/api/ui/models/rescan"), RouteScope::AnyAdmin);
        assert_eq!(
            node_to_node_scope(
                &Method::GET,
                "/api/ui/model-provider/downloads",
                scope_of("/api/ui/model-provider/downloads"),
                DELEGATED_WORKER,
            ),
            RouteScope::ServingMember
        );
        assert_eq!(post("/api/ui/models/delete"), RouteScope::ServingMember);
        // The local operator's scope is unchanged.
        assert_eq!(
            route_scope(&Method::POST, "/api/ui/models/rescan"),
            RouteScope::ServingMember
        );
    }

    /// A worker that did not delegate its management refuses every other
    /// node a download, an admin included; it still lets them read what it
    /// is downloading. An admin node keeps taking downloads from an admin.
    #[test]
    fn a_worker_that_did_not_delegate_refuses_remote_downloads() {
        let scope = |method: Method, path: &str, management| {
            node_to_node_scope(&method, path, route_scope(&method, path), management)
        };
        for path in [
            "/api/ui/model-provider/downloads",
            "/api/ui/model-provider/downloads/ab/cancel",
            "/api/ui/model-provider/downloads/ab/retry",
        ] {
            assert_eq!(
                scope(Method::POST, path, WITHHELD_WORKER),
                RouteScope::LocalOnly
            );
            assert_eq!(scope(Method::POST, path, ADMIN_NODE), RouteScope::AnyAdmin);
        }
        assert_eq!(
            scope(
                Method::GET,
                "/api/ui/model-provider/downloads",
                WITHHELD_WORKER
            ),
            RouteScope::ServingMember
        );
    }

    /// Only a delegated worker opens its plugins to the admins; a worker that
    /// did not delegate and an admin node keep them to their own operator.
    #[test]
    fn only_a_delegated_worker_opens_its_plugins_to_admins() {
        let scope = |method: Method, path: &str, management| {
            node_to_node_scope(&method, path, route_scope(&method, path), management)
        };
        for (method, path) in [
            (Method::GET, "/api/ui/plugins"),
            (Method::POST, "/api/ui/plugins/activate"),
            (
                Method::POST,
                "/api/ui/plugins/github-repositories/repository-id/install",
            ),
            (Method::POST, "/api/ui/plugins/logs/preferences"),
            (Method::GET, "/api/ui/plugin-catalog"),
        ] {
            assert_eq!(
                scope(method.clone(), path, DELEGATED_WORKER),
                RouteScope::AnyAdmin,
                "{path}"
            );
            assert_eq!(
                scope(method.clone(), path, WITHHELD_WORKER),
                RouteScope::LocalOnly,
                "{path}"
            );
            assert_eq!(
                scope(method, path, ADMIN_NODE),
                RouteScope::LocalOnly,
                "{path}"
            );
        }
        // Delegation opens the plugins, not the rest of the operator's routes.
        assert_eq!(
            scope(Method::POST, "/api/ui/rejoin", DELEGATED_WORKER),
            RouteScope::LocalOnly
        );
    }

    #[test]
    fn route_policy_exposes_the_four_declared_scopes() {
        assert_eq!(
            route_scope(&Method::DELETE, "/admin/nodes/abc"),
            RouteScope::PrincipalOnly
        );
        assert_eq!(scope_of("/api/ui/requests/stats"), RouteScope::LocalOnly);
        // The panel password is the machine's own; the exposure stays the principal's.
        assert_eq!(scope_of("/api/ui/access/password"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/access"), RouteScope::PrincipalOnly);
        assert_eq!(scope_of("/api/ui/plugins"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/plugin-catalog"), RouteScope::LocalOnly);
        assert_eq!(
            scope_of("/api/ui/plugin-catalog/logs"),
            RouteScope::LocalOnly
        );
        assert_eq!(
            scope_of("/api/ui/plugins/github-repositories"),
            RouteScope::LocalOnly
        );
        assert_eq!(
            scope_of("/api/ui/plugins/dev-sources"),
            RouteScope::LocalOnly
        );
        assert_eq!(
            scope_of("/api/ui/pom-update/status"),
            RouteScope::HandlerAuth
        );
        // Plugins are local to each node: activating, registering a repository,
        // installing and updating is allowed to every profile.
        for path in [
            "/api/ui/plugins/activate",
            "/api/ui/plugins/checkout",
            "/api/ui/plugins/logs/refresh",
            "/api/ui/plugins/logs/deactivate",
            "/api/ui/plugins/logs/update/check",
            "/api/ui/plugins/logs/update/apply",
            "/api/ui/plugins/github-repositories",
            "/api/ui/plugins/github-repositories/repository-id/refresh",
            "/api/ui/plugins/github-repositories/repository-id/install",
            "/api/ui/plugins/logs/preferences",
        ] {
            let scope = route_scope(&Method::POST, path);
            assert_eq!(scope, RouteScope::LocalOnly, "rota={path}");
            assert!(profile_can_access(
                crate::profile::NodeProfile::Worker,
                scope
            ));
            assert!(profile_can_access(
                crate::profile::NodeProfile::Visitor,
                scope
            ));
        }
        for path in ["/api/ui/pom-update/check", "/api/ui/pom-update/apply"] {
            assert_eq!(
                route_scope(&Method::POST, path),
                RouteScope::PrincipalOnly,
                "rota={path}"
            );
        }
        assert_eq!(
            route_scope(
                &Method::DELETE,
                "/api/ui/plugins/github-repositories/repository-id"
            ),
            RouteScope::LocalOnly
        );
        // The plugin interface proxy serves any method and inherits the
        // prefix rule: open to every profile on every method.
        for method in [
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ] {
            assert_eq!(
                route_scope(
                    &method,
                    "/api/ui/plugins/deepseek_harness/proxy/api/remote.mux"
                ),
                RouteScope::LocalOnly,
                "method={method}"
            );
        }
        assert_eq!(scope_of("/api/ui/models"), RouteScope::ServingMember);
        assert_eq!(
            scope_of("/api/ui/model-provider/status"),
            RouteScope::ServingMember
        );
        assert_eq!(
            scope_of("/api/ui/network/advertise-addr"),
            RouteScope::LocalOnly
        );
        assert_eq!(scope_of("/api/ui/network/relay"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/discovery"), RouteScope::ServingMember);
        assert_eq!(scope_of("/api/ui/network/directory-host"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/network/transport"), RouteScope::LocalOnly);
        assert_eq!(
            scope_of("/api/ui/network/admin-authority"),
            RouteScope::HandlerAuth
        );
        assert_eq!(
            scope_of("/api/ui/network/geo/nearest"),
            RouteScope::LocalOnly
        );
        assert_eq!(scope_of("/api/ui/network/firewall"), RouteScope::LocalOnly);
        assert_eq!(
            scope_of("/api/ui/network/lan-window"),
            RouteScope::PrincipalOnly
        );
        assert_eq!(scope_of("/api/ui/lan-networks"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/deployments"), RouteScope::ServingMember);
        assert_eq!(
            scope_of("/api/ui/image-deployments"),
            RouteScope::ServingMember
        );
        assert_eq!(
            route_scope(&Method::POST, "/api/ui/deployments"),
            RouteScope::AnyAdmin
        );
        // Deploying is the one admin scope a secondary admin shares; what
        // governs the network stays with the principal.
        for path in [
            "/api/ui/deploy",
            "/api/ui/undeploy",
            "/api/ui/apply",
            "/api/ui/unload",
            "/api/ui/network/admissions",
        ] {
            assert_eq!(scope_of(path), RouteScope::AnyAdmin, "{path}");
        }
        for path in ["/admin/authority/secondaries/x/demote", "/api/ui/release"] {
            assert_eq!(scope_of(path), RouteScope::PrincipalOnly, "{path}");
        }
        assert!(profile_can_access(
            crate::profile::NodeProfile::Admin,
            RouteScope::AnyAdmin
        ));
        assert!(!profile_can_access(
            crate::profile::NodeProfile::Worker,
            RouteScope::AnyAdmin
        ));
        // Changing a role in place is not a route any more: with no rule,
        // the old paths fall to the closed default.
        assert_eq!(
            scope_of("/api/ui/network/request-node"),
            RouteScope::PrincipalOnly
        );
        assert_eq!(
            scope_of("/api/ui/network/relinquish-node"),
            RouteScope::PrincipalOnly
        );
        assert_eq!(scope_of("/api/ui/infer/heads"), RouteScope::LocalOnly);
        assert!(profile_can_access(
            crate::profile::NodeProfile::Admin,
            scope_of("/api/ui/infer/heads")
        ));
        assert_eq!(scope_of("/v1/chat/completions"), RouteScope::AnyMember);
        assert_eq!(scope_of("/api/ui/node"), RouteScope::HandlerAuth);
        assert_eq!(
            scope_of("/api/ui/chat/capabilities"),
            RouteScope::HandlerAuth
        );
        assert_eq!(scope_of("/api/ui/chat/history/abc"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/chat-key"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/connection"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/node-names"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/networks/directory-reach"), RouteScope::LocalOnly);
        assert_eq!(scope_of("/api/ui/quota/reset"), RouteScope::LocalOnly);
        assert_eq!(
            scope_of("/api/internal/api-keys/validate"),
            RouteScope::HandlerAuth
        );
    }

    #[test]
    fn development_plugin_routes_are_open_to_every_profile() {
        use crate::profile::NodeProfile::{Admin, Visitor, Worker};

        // A local build installs on this machine only, like any plugin;
        // `POM_DEV_MODE` is what turns it on (checked by the handlers).

        for (method, path) in [
            (Method::GET, "/api/ui/plugins/dev-sources"),
            (
                Method::POST,
                "/api/ui/plugins/dev-sources/pom-plugin-base/rebuild-install",
            ),
        ] {
            let scope = route_scope(&method, path);
            assert_eq!(scope, RouteScope::LocalOnly, "{method} {path}");
            assert!(profile_can_access(Admin, scope));
            assert!(profile_can_access(Worker, scope));
            assert!(profile_can_access(Visitor, scope));
        }
    }

    #[test]
    fn route_policy_matches_segments_not_similar_prefixes() {
        assert_eq!(scope_of("/api/ui/models-old"), RouteScope::PrincipalOnly);
        assert_eq!(scope_of("/admin"), RouteScope::PrincipalOnly);
        assert_eq!(scope_of("/api/ui"), RouteScope::PrincipalOnly);
        assert_eq!(
            scope_of("/api/ui/requests/stats/today"),
            RouteScope::LocalOnly
        );
        assert_eq!(scope_of("/api/new-control"), RouteScope::PrincipalOnly);
        assert_eq!(scope_of("/api/ui/chat/telemetry"), RouteScope::HandlerAuth);
        assert_eq!(scope_of("/api/plugin-host/sign"), RouteScope::HandlerAuth);
        assert_eq!(scope_of("/api/plugin-hosts"), RouteScope::PrincipalOnly);
    }

    /// The Network screen of the `node` profile reads the network snapshot; changing what it
    /// shows remains an administrator's act, and the two things live under
    /// the same prefix.
    #[test]
    fn reading_the_roster_is_wider_than_administering_it() {
        assert_eq!(
            route_scope(&Method::GET, "/admin/nodes"),
            RouteScope::ServingMember
        );
        assert_eq!(
            route_scope(&Method::POST, "/admin/nodes/abc/block"),
            RouteScope::PrincipalOnly
        );
        assert_eq!(
            route_scope(&Method::POST, "/admin/nodes/abc/unblock"),
            RouteScope::PrincipalOnly
        );
        assert_eq!(
            route_scope(&Method::POST, "/admin/nodes/abc/promote-admin"),
            RouteScope::PrincipalOnly
        );
        assert_eq!(
            route_scope(&Method::DELETE, "/admin/nodes/abc"),
            RouteScope::PrincipalOnly
        );
        assert_eq!(
            route_scope(&Method::POST, "/admin/regenerate-key"),
            RouteScope::PrincipalOnly
        );
    }

    /// The API key is the credential of whoever serves `/v1`, and every profile serves.
    #[test]
    fn every_profile_can_mint_the_key_its_own_inference_demands() {
        for method in [Method::GET, Method::POST, Method::DELETE] {
            assert_eq!(
                route_scope(&method, "/admin/api-keys"),
                RouteScope::LocalOnly,
                "method={method}"
            );
        }
        assert_eq!(
            route_scope(&Method::DELETE, "/admin/api-keys/abc"),
            RouteScope::LocalOnly
        );
    }

    /// Leaving the network is abdicating: no profile needs a license for it.
    #[test]
    fn leaving_and_rejoining_belong_to_every_profile() {
        use crate::profile::NodeProfile::{Admin, Visitor, Worker};

        // Leaving stays reachable by the principal's forwarded, signed leave;
        // rejoining is only ever this machine's own act.
        for (path, expected) in [
            ("/api/ui/leave", RouteScope::AnyMember),
            ("/api/ui/rejoin", RouteScope::LocalOnly),
        ] {
            let scope = route_scope(&Method::POST, path);
            assert_eq!(scope, expected, "rota={path}");
            for profile in [Visitor, Worker, Admin] {
                assert!(profile_can_access(profile, scope), "{profile} on {path}");
            }
        }
    }

    #[test]
    fn an_inference_node_refuses_everything_that_would_make_it_serve_a_model() {
        for path in [
            "/api/ui/apply",
            "/api/ui/launch",
            "/api/ui/deploy",
            "/api/ui/deploy/node",
            "/api/ui/slice",
            "/api/transfer/offer",
            "/api/transfer/download",
        ] {
            assert!(visitor_refuses(path), "{path} should be refused");
        }
        // Running inference, reading its own state and leaving stay open.
        for path in [
            "/v1/chat/completions",
            "/api/generate",
            "/api/ui/node",
            "/api/ui/unload",
            "/api/ui/leave",
            "/api/ui/applying",
            "/api/transferred",
        ] {
            assert!(!visitor_refuses(path), "{path} should stay open");
        }
    }

    #[test]
    fn an_inference_node_keeps_its_models_from_other_nodes() {
        for path in [
            "/api/ui/models",
            "/api/ui/models/rescan",
            "/api/ui/model-metadata",
            "/api/ui/model-identity",
            "/api/ui/model-provider/downloads",
            "/api/ui/cluster/models",
            "/api/ui/jobs",
            "/api/ui/audio/files",
        ] {
            assert!(visitor_keeps_private(path), "{path} should stay private");
        }
        for path in [
            "/api/ui/node",
            "/api/ui/unload",
            "/api/ui/leave",
            "/v1/chat/completions",
        ] {
            assert!(!visitor_keeps_private(path), "{path} should stay open");
        }
    }

    #[test]
    fn setup_is_explicitly_out_of_scope() {
        assert_eq!(scope_of("/api/setup/save"), RouteScope::OtherRouter);
    }

    #[test]
    fn every_profile_has_a_permitted_and_a_refused_scope() {
        use crate::profile::NodeProfile::{Admin, Visitor, Worker};

        assert!(profile_can_access(Admin, scope_of("/admin/api-keys")));
        assert!(!profile_can_access(Admin, scope_of("/api/setup/save")));

        assert!(profile_can_access(Worker, scope_of("/api/ui/models")));
        assert!(!profile_can_access(
            Worker,
            route_scope(&Method::POST, "/admin/regenerate-key")
        ));

        assert!(profile_can_access(Visitor, scope_of("/api/ui/infer/heads")));
        assert!(!profile_can_access(Visitor, scope_of("/api/ui/models")));
    }
}
