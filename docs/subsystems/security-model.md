# Security model

The nodes themselves enforce every role, between nodes as well as on the
screen. The trust chain names the admins only. Every other machine proves its
role through the roster: the admission list the admins hold, and the roster
entries those admins sign as **vouches** - each one an admin's signature of a
member's admitted role, carried to every node by the vouch keepers and kept
fresh beside the chain (`AdminTrust::vouched_role`). The short-lived membership
token that used to carry the role was retired 2026-11-15, phase C3 of the
admin-hub routing, with no compatibility bridge. This guide is
the overview; `http-api.md` has the full route reference and `p2p-network.md`
the transport.

## Roles

A network has one principal, any number of secondary admins, and members that
are either workers or visitors.

| Role | Proven by | May do |
| --- | --- | --- |
| Principal | The trust chain (anchor and transfers) | Everything: settings, keys, grants and demotions, admissions, removals, deploys |
| Secondary admin | A grant signed by the principal in the trust chain | Deploy and undeploy models, view logs and telemetry, approve and reject admissions, remove workers and visitors |
| Worker | Roster approval signed as a vouch of role `worker` | Serve models; reach other nodes' serving routes (catalog, planning, transfers) |
| Visitor | Roster approval signed as a vouch of role `visitor` | Run inference through its own node; never holds or serves a model; no administrative call to any node |

- Every profile installs plugins on its own machine.
- A machine's own operator routes (API keys, plugins, its name, relay,
  networks, its logs) are reached by no other node, whoever signed the request.
- The role is set at admission. A machine admitted as a visitor stays one
  whatever it announces, and the principal refuses to promote it
  (`visitor_target`).
- Visitors never know each other, and so have no network Chat by default: it
  names every member who talks. An admin opens it to them with
  `NetworkSettings::chat_visitors` (off by default; on, visitors see each
  other there). It is a network setting, not part of the trust document: the
  trust document names admins only, and this rule is enforced by the
  principal, the hub every Chat message crosses, so a member's copy of the
  setting decides nothing for others. Off, the principal refuses a visitor's
  message and relays to no visitor (`relay_chat`), and a visitor node refuses
  to send or show it (`visitor_has_no_chat`, a 403 on `/api/ui/network-chat`
  and its action and file routes). The lobby of another network is not the
  Chat and stays open.
- The lobby is the admins' only: each candidate talks in a thread of its own
  that only the admins the chain proves receive, erased once an admin approves or
  declines it, or after a day without messages (`p2p-network.md`, 6.1).
- A visitor delegates its requests to an admin entry node, so it has no reason
  to know a worker: its `Network::admit_peer` refuses another visitor and every
  member the visitor view withholds (`Network::hides`), and `alive_peers`
  leaves them out: it never probes, measures, gossips with or lists one. In the
  default view the withheld ones are all members that are not admin entry nodes
  (`payments.md`, "The member gateway"). Every node answers a `PeerRequest`
  with visitors only to a requester it knows as an admin or a worker
  (`Network::peer_list_for`). The role is the peer's roster vouch, else its
  announced profile. A visitor's own announce goes straight to
  its admins, and no announce goes on the LAN
  (`p2p-network.md`, "Admission before the `peers` table").
- Since phase B of the admin-hub routing a **worker** delegates its generation
  requests to an admin entry node too, always (no escape hatch). The entry
  node accepts the call only from a caller the roster or its vouches attest as
  visitor or worker (`gateway::peer_role_is_attested`); an announced profile
  alone never opens it, and an admin caller is refused `409 plan_locally` - an
  admin is itself an entry node (`payments.md`, "The member gateway").
- **Serving and consuming are separate rights**
  (`docs/superpowers/specs/2026-12-01-need-to-know-workers-design.md`). A
  worker membership grants serving only; the entry node refuses its requests
  with `403 inference_needs_visitor` unless the network lets workers use the
  models (`NetworkSettings.workers_consume`, an admin setting, off by
  default). The admins sign that grant into every worker's roster vouch
  (`Vouch.also_visitor`); changing the setting re-signs every worker at once
  (`webui::network::apply_network_settings_with_key` calls
  `membership::publish_vouches`) and the newer vouch supersedes the older one.
  The setting is not in the trust document: a member learns only what the
  admins send it, so claiming another value gains it nothing. Admins consume
  without limit.
- **Routes split by role** (need-to-know workers spec, 12.4). Between nodes,
  the inference routes (`webui::is_inference_route`: `/v1/chat/completions`,
  `/v1/messages`, `/api/generate` and the rest of the list) answer only an
  admin or a member that may consume (`gateway::caller_may_consume`), else
  `403 inference_needs_visitor`; `/v1/gateway/delegate` gates itself the same
  way. The deployment and coordination routes are `ServingMember`, which
  refuses a visitor caller (`visitor_caller`) and admits an attested worker,
  validators included.
- The principal decides how the network's machines connect
  (`NetworkSettings.connections`: `any_relay`, `own_relays` for only the
  network's own dedicated and member relays, `direct` for direct connections
  only). A relay
  never reads the end-to-end encrypted QUIC it carries, but it sees which
  endpoints talk, when and how much; the policy keeps third parties out of
  that. Each machine enforces it on its own side by keeping a disallowed relay
  out of its relay map, so a machine that ignores the setting still cannot reach
  a compliant one through such a relay (`p2p-network.md`). A new network starts
  on `own_relays`. Inside the network only admins relay for the members unless
  the principal lets workers too (`NetworkSettings.worker_relays`), so a
  worker does not see who talks to whom. The public roles - relaying for
  everyone, hosting the public directory and its pkarr relay - are honoured
  only on an admin of a public network, and their routes refuse them
  elsewhere (403 `public_role_needs_public_admin`).
- A visitor may relay for its network anonymously (`relay.anonymous`, off by
  default): it admits anyone with an admin-signed relay pass for its URL
  (`crate::relay_pass`). An admin signs passes only for a relay URL on a
  public host that is one of that visitor's own addresses
  (`relay_url_is_peers`), so a visitor cannot send members to another host.
  The relay keeps at most 2 connections open per pass and 64 for all pass
  holders together (`PassLedger`, freed as each connection closes), so pass
  holders cannot take over the visitor's relay. The bytes a connection
  carries are not capped: `iroh-relay` only offers one rate limit for the
  whole server, which would also slow the member traffic of that relay.
  The tunnels through it run between ephemeral
  endpoints whose caller proves its node inside the encrypted session
  (`network/anon_tunnel.rs`). The relay learns the IP addresses of both ends
  and that an admin let them in, never which nodes they are. Admins know who
  received which pass.
- A visitor node refuses to hold or serve a model even when an admin asks
  (`visitor_profile`): `apply`, `launch`, `deploy`, `reconfigure`, `slice` and
  every `/api/transfer` route are refused before any other check.

## Identity and trust chain

Each node has a single Ed25519 key (`.pom-node.key`). Its node id, iroh
endpoint id, pkarr key, TLS certificate and authority key all derive from it,
and an IP address is never an identity.

- **Trust chain (`AdminTrustDocument`, `admin_trust.rs`)**: an anchored
  principal, secondary grants signed by the principal, signed demotions,
  principal transfers (an offer plus the successor's acceptance) and signed
  revocations. Every signature is checked back to the anchor.
- **Admins only**: the chain carries no member roles. Admitting a worker or a
  visitor changes no trust document.
- **Version** `<transfers>.<grants>.<demotions>.<open transfer>-<hash>`: a node
  adopts a copy with higher counters from any member, so a node that was away
  catches up while the principal is offline.
- **Signed control envelope**: node-to-node control calls carry a signature over
  the method, path, a hash of the body, a nonce and the issue time, with a
  5 minute window and replay protection. The receiver authorizes on that
  signature.
- **Connection key**: a shared secret every member holds, visitors included.
  It guards the transport and opens no administrative route on its own.
- **Admission handshake**: the prober sends a random 32-byte challenge, and the
  peer answers with an HMAC-SHA256 of it and both node ids, keyed by the
  connection key and signed with its node key. The key never travels and an
  answer cannot be faked.

## Membership: the roster vouch

A worker or visitor proves its role through the roster and its **vouch**
(`membership::Vouch`): the roster entry signed, carried by the vouch keepers
and kept per member on every node (`AdminTrust::merge_vouches`). A member
carries no credential of its own.

| Field | Meaning |
| --- | --- |
| `net` | The chain's cluster id |
| `sub` | The member's node id - the hash of its key, so it names the key too |
| `role` | `worker` or `visitor` - the role it was admitted with |
| `admitted_at` | The approval's decision time - cut by the member's last ban, exactly as the roster entry is |
| `issued_at` | When this admin last signed it - renewed by the keepers |

1. **Sign**: every admin signs a vouch for every approval it sees - its own
   list, its mirror of the principal's on a secondary - newer than the last
   ban. On a network open to anyone with the anchor the admin signs what a
   live peer announces instead, the way it used to issue those peers tokens,
   and a peer carrying any revocation is never signed again - the ban is as
   final there as the token answer was.
   An approval is published at once (`apply_decision` -> `publish_vouches`),
   and the keeper re-signs every 30 s; the renewal is what lets a dropped
   member age out.
2. **Carry**: `internal_vouches` merges a caller's vouches and answers with
   the admin's own; every node keeps the newest per member, by
   `(admitted_at, issued_at)`, in a ledger persisted beside the chain.
3. **Check**: any node checks each entry against its own trust chain alone:
   - the Ed25519 signature (domain label `pom-roster-vouch/v1`) must match
     `iss_key`, and that key must be an admin in the current chain;
   - `net` must match;
   - `sub` may not be an admin of the chain: an admin's role is the chain's,
     never a vouch;
   - `issued_at` must be within the 4 h vouch window (`VOUCH_FRESH_SECS`) -
     hours, where the retired token gave minutes, because the ban, not the
     calendar, is what takes a role away.

A demoted admin's vouches stop holding once the chain syncs. The membership
token this replaced - a compact JWT the member carried and announced, with
its own claims and a 10-minute expiry - was retired 2026-11-15 (phase C3,
decision 5: no compatibility bridge), together with the request route
`/api/internal/membership/token` and the `membership` field of the announce.
`/api/internal/membership/relays` is its successor for what that answer also
carried: the relay passes (`relay_pass.rs`) a member needs to dial the
network's visitor relays.

**Instances** (`crate::instances`): a node may run more nodes of its own
machine, each with its own key. Its announce carries an
`InstanceCertificate` the host signed with its node key (`pom-instance/v1`,
host id and public key, instance id, time). `sign_vouches` signs such a peer a
vouch when the certificate verifies (`SHA256(host_pubkey) == host_node_id`, the
signature names this instance) and the host is a member: with the host's
roster role, or `worker` when the host is an admin. No admission request is
made; a revocation of the host or of the instance stops the vouch, which then
ages out. An instance never runs instances of its own.

## Revocation

A ban is a revocation entry `{net, sub, sub_key, revoked_at, issuer,
issuer_key, signature}` (`membership::Revocation`), so it holds while the
principal is away.

- Any admin signs entries for workers and visitors. An admin cannot be revoked
  this way; only the principal removes an admin, through the trust chain.
- Each entry is signed on its own, so lists from different admins merge as a
  plain union.
- The banning admin pushes the entry to every live peer at once, and every node
  trades its list with an admin each 30 s tick
  (`/api/internal/membership/revocations`), so a missed push still arrives.
  A member with a live membership feed (`http-api.md`, "Membership feed")
  gets the list pushed the moment it changes and trades it only every
  10 min; nothing on the feed is trusted for coming from it, each entry is
  checked as when it arrives by the exchange.
- A vouch for a revoked member is refused when its `admitted_at` is at or
  before `revoked_at`, and admins stop signing one unless the member was
  approved again after the ban. Live requests are checked against the list
  too, so a ban takes effect on the next request, not when a vouch ages out.
- The principal, on seeing a revocation of a member it approved, forgets the
  admission and rotates the connection key, as with a departure.

## Transport

- **Mutual TLS between nodes, always.** Each node presents its certificate,
  derived from its node key and verified by `SHA256(pubkey) == node_id`, as
  server and as client. There is no switch to turn it off.
- **The connection key alone opens nothing.** A call authenticated by the key is
  accepted only when the transport proves the caller is a current member: an
  admin of the chain, or a member the roster vouches (`AdminTrust::vouched_role`,
  phase C of the admin-hub routing). The membership token that used to stand
  as a third form was retired 2026-11-15 with no compatibility bridge
  (`docs/superpowers/specs/2026-11-14-admin-hub-routing-design.md`, decision 5).
- **The iroh endpoint** authenticates the endpoint id, which is the node key,
  on every connection; the receiving side hands that identity to the request
  the same way. Announces over gossip are signed by the node key and dropped
  when the signature does not verify.
- **Plain HTTP** is served only to loopback by default, so the operator opens
  `http://localhost` without a certificate warning. `--no-tls` / `POM_NO_TLS=1`
  allows remote HTTP for the browser/client surface behind an HTTPS reverse
  proxy; it never changes the peer mTLS policy. The published Docker image sets
  it by default and requires a private network between the proxy and port 8080.
  `POM_INSECURE_ADMIN_UI=1` is the older development-only switch.

## Request authorization

Every route has a scope in one table (`webui/routes/mod.rs`). A path missing
from the table is treated as administrative. The browser goes through the
session gate; another node goes through `caller_may_ask` (`gateway/state.rs`).

| Scope | Browser on this node | Another node | Refusal reason |
| --- | --- | --- | --- |
| PrincipalOnly | Principal | Signed by the principal | `signature_required`, `principal_required` |
| AnyAdmin | Any admin | Signed by any admin in the chain | `admin_required` |
| ServingMember | Admin or worker | Signed by an admin, or by a peer the roster names a worker or a vouch says one | `visitor_caller`, `role_unattested`, `unknown_caller` |
| AnyMember | Every profile | Every member (inference, leaving) | - |
| LocalOnly | Every profile | Never | `local_operator_only` |
| HandlerAuth | The handler checks | The handler checks (sync protocols) | - |

- `/api/transfer/*` (model files) needs a signed request; the connection key
  alone pulls nothing.
- From another node, starting, cancelling, retrying or dismissing a model
  download (`POST /api/ui/model-provider/downloads...`) and
  `/api/ui/models/rescan` take an admin's signature, not a worker's
  (`node_to_node_scope`): a worker downloads for itself, only an admin makes
  another machine download - and on a worker only when it delegated its
  management (below). Reading the downloads stays `ServingMember`.
- **Admin delegation.** A worker is delegated or not
  (`Config.admin_delegated`): its operator picks it when asking to join (the
  admission request carries it, so the admins see it before deciding) and may
  give or withdraw it on My Machine at any time
  (`POST /api/ui/network/admin-delegation`, `LocalOnly`). The worker enforces
  it in its own gate (`node_to_node_scope` with `RemoteManagement`): a worker
  that did not delegate takes a remote download start/cancel/retry/dismiss as
  `LocalOnly` (refused to every node, an admin included, `local_operator_only`);
  a delegated one opens its whole plugin surface (`/api/ui/plugins*`,
  `/api/ui/plugin-catalog*` - installing, activating licenses, configuring,
  updating, removing) to any admin of the chain (`AnyAdmin`), and accepts a
  file transfer offer an admin signed without its operator's click
  (`transfer.rs::accepts_for_admin`). Nothing else of
  the operator's opens. An admin node and a visitor ignore the flag: an admin's
  downloads stay `AnyAdmin` and its plugins `LocalOnly`. The flag is announced
  as `admin/delegated-v1` and shown in `/api/ui/node`, for the screens only;
  the admission record keeps what the worker said when it asked. A file saved
  before the flag existed reads as not delegated, so such a worker stops
  taking remote downloads until its operator delegates (release note).
- A forwarded `POST /api/ui/leave` (removing another machine) needs an admin's
  signature, and the principal's when the machine leaving is an admin.
- **The administrative UI** uses an in-memory session with an `HttpOnly`,
  `SameSite=Strict` cookie, `Secure` on TLS, issued for `/api/ui`,
  `/api/transfer`, `/admin` and `/admin-ui`. The human password lives only in
  the tab's memory; the node keeps its Argon2id hash.
- **Plugins** are reached through the node: the plugin proxy and the public
  catalog relay (`/api/ui/plugin-catalog`) are same-origin, so the browser never
  calls a plugin or the store directly.

## API keys and inference

An API key never leaves the node that minted it.

- `POST /api/generate` and every `/v1/` route accept an active key minted by
  this node (`ApiKeyAuth`, local `pom.db`) or a live session chat token minted
  for a logged-in panel user. Keys minted elsewhere are forgotten at startup
  (`forget_foreign_api_keys`).
- Keys survive joining or leaving a network, so a client keeps its credential
  whichever cluster serves the inference.
- The cluster authenticates the inference by the gateway node's membership,
  never by the client's key: each hop's inference port requires the transport
  identity of a current member.
- The audit records the key's non-secret identity and the `trace_id`, and
  replicates them to the admins; the secret never leaves the node.
- The network Chat checks the browser's key on the sender's own node and clears
  it before the request leaves; the principal admits the message by the
  sender's transport identity and membership.

## Plugin engine routes

A plugin engine's routes (`/v1/engines/:code/*path`) reach code the core does
not know, on the gateway's origin, so they are opened deliberately: normally only a
key whose `engine_scopes` names the engine or the route gets in (a key minted
for the models opens none). A logged-in panel user's short-lived chat token
carries exact `<code>/<path>` scopes for installed plugin manifests, not a
blanket bypass. The requested model's resolved plan must use that plugin engine;
the serving machine still requires the plugin to be installed and both its
release manifest (shown at install) and running service to declare the route. The serving machine
checks the body against the route's limits and proves the caller's role
itself, and the answer can carry neither active content nor the engine's
headers. Every call is audited with its input and answer (`inference.md`,
7.1).

## Plugin tools at `/mcp`

A plugin tool runs on this machine with this machine's data, so `/mcp` does
not open to every inference key: a key handed out to use the models runs no
plugin tool. `auth::PluginToolsAuth` admits only an active same-node key with
`plugin_tools` (off by default for operator-minted keys; keys from before the
column stay off) and the operator's panel session
(a live session cookie naming the operator, or a loopback request in local
mode, then `plugins::operator_panel_request`, shared with the notice answer
route); the password header alone opens nothing there and mints no session. It
refuses the connection key, inference-only keys and any request that came from
another node (`local_only`), whatever credential it carries. The same panel
check guards answering a plugin's confirmation from the bell
(`POST /api/ui/notifications/:id/answer`). Local mode with no panel password
trusts the processes of the machine: a local process can forge the browser
headers the panel check falls back to, so it can open `/mcp` and answer a
confirmation; with a password, only the session cookie works. Separately, POM
provisions a dedicated `plugin_tools` key for the first-party Harness and
OpenMausBot agent integrations, not the model/chat key. Each key is retained in
the node's local secret vault and only supplied to its matching plugin host in
`host.configure`; no plugin RPC returns it. An admin can disable or re-enable
an integration by toggling that managed key's `plugin_tools` permission; revoking
the key rotates its secret before redelivery.

## Logs, audit and plugins

Admins see every member's logs and request audit; any other node sees only its
own.

- **Fan-out**: cluster logs and audit events go over the iroh endpoint only to
  the admins the chain proves, never to a node that merely announces `admin`.
- **Ingestion is bound to the sender**: a log batch is accepted only when its
  source and every entry's `node_id` equal the sending node. An audit event's
  entry node must be the sender, and only that sender completes it.
- **Reading**: on a non-admin, the request-log query is forced to the node's own
  `node_id`.
- **Plugins**: a peer call carries a `caller` object with its `role`
  (`principal`, `admin`, `member`, `visitor`) and `head: false` for visitors.
  Each plugin must check `caller.role` itself.
- **The plugin sandbox**: a plugin whose release declares a `sandbox` runs
  confined by `pom-plugin-host` on Linux (Landlock and seccomp), macOS
  (Seatbelt) and Windows (an AppContainer of its own): its own folder, the workspace and the model folders, never the
  node's data folder (`pom.json`, the node key, `pom.db`) nor another plugin's,
  and no signal, trace or memory access to processes outside its tree. The
  network is not filtered yet. A plugin that declares nothing runs unconfined,
  as before. → `plugins-ui.md`

## GPU work metering

- **Three token kinds, three headers.** Work receipts (signed by the hop),
  bundles (countersigned by the gateway) and cycle statements (signed by the
  ledger admin's node) are compact Ed25519 tokens, each
  with its own `typ` (`<slug>-work-receipt/v1`, `-work-bundle/v1`,
  `-cycle-statement/v1`), so none can pass for another. Each names its signer's
  key and the signer's node id must be that key's hash.
- **A receipt never names the gateway** (only an opaque nonce); only the bundle,
  delivered to the ledger alone, does. A node reads only its own statements.
- **The node signs a statement only for its own plugin**
  (`node.sign_statement` requires the local marker the host API adds and the
  peer route strips). The other `node.*` metering operations answer admins only.
- **Visitors.** A visitor gateway's bundle pays the hops (it is the consumer)
  but never earns the gateway fee.
- **Validators** re-run sampled work from the request's tokens (phase A), so
  they read the prompts and answers of the requests they check; the admission
  form says so. They never receive the worker's proofs, only the positions to
  read, and a validator that answers without computing cannot match the
  others or the admin's reference. A validator serves no model: it refuses
  the routes that would make it hold or serve one, as a visitor does.

## Charging visitors

A charging network (`docs/subsystems/payments.md`) charges on the member
gateway - every visitor enters through an admin entry node, the only shape
the product has (the `inference_access` knob that once named alternatives was
deleted 2026-11-15, C3): a visitor never reaches a worker's inference port
(`visitor_must_use_gateway`) and learns only the entry nodes
the policy allows, so it cannot skip the entry node that charges it. The gate
holds every caller that consumes: a visitor, and a worker through its visitor
half; a worker without one is refused before it. The
account is named by a home statement signed by the visitor's home principal
and checked against the key the transport proved (`crate::home_statement`); no
address or name enters it. Only the principal writes the authoritative book;
other entry nodes spend leases it grants, so with the principal away charging
fails closed. A member's home statement lasts a day and its home principal renews it only
for a member it has not banned, so a banned machine stops drawing on its home
network's credit within a day.

## People signed in through a plugin

A node can serve people, not only its operator. The node knows no identity
provider: a plugin (the logs plugin) answers `auth.providers` with the login
screen's buttons and owns every route under `/auth/<code>/` (forwarded as the
query `auth.http`). When a sign-in completes, the plugin answers a `session`
and the node opens a session of kind `User` (`crate::user_session`); the
plugin never sees a cookie. Design:
`docs/superpowers/specs/2026-11-07-demo-mode-and-user-sign-in-design.md`.

- **User surface.** A user session reaches only the paths in
  `user_session::user_may_call` (dashboard reads, the Chat, request logs and
  statistics, the RPCs and assets of plugins that offer sign-in, `/api/ui/me`,
  sign-out and its own keys). Anything else answers 404. It never reads the
  connection key or other credentials (`user_session::redact`).
- **Inference.** `POST /api/ui/chat-key` gives a user session an in-memory
  token bound to it (`sk-pom-u-...`, eight hours) instead of the node key.
  `Caller::user_id` carries the person into the audit, the quota check and
  the logs plugin, which scopes every read by it (`profile: "user"`).
- **Pieces on a demonstration.** A demo visitor also reads `GET
  /api/ui/appearance` (redacted: `unsplash_key` is a secret key, so the random
  Unsplash wallpaper falls back for them) and `GET
  /api/ui/appearance/images/<id>`, so the desktop draws the operator's
  wallpaper. Saving the appearance, uploading or deleting an image, and
  opening, closing or changing a plugin's lifecycle stay refused (404).
  A visitor's wallpaper switch is kept in their browser only. Their
  `GET /api/ui/deployments` is cut to the deployment on screen (serving, else
  last activated) with only its active version
  (`user_session::keep_latest_deployment`); redeploy, activate and undeploy
  stay refused.
- **Own API keys** (`/api/ui/my-keys`) are stored with `api_keys.user_id`;
  refused in demo mode.
- **Operator path.** While any provider is offered the password header opens
  no session; the password is accepted only by `POST <POM_OPERATOR_PATH>/login`,
  with a per-address lock-out after three failures (doubling up to 15 min) and
  a global one past 30 failures a minute. That session ends after 30 minutes
  idle.
- **Demo mode needs the principal** (`user_session::demo_mode`). `DEMO_MODE=1`
  only asks for it (`demo_requested`): the demonstration runs while the
  network's principal allows it, set by `DEMO_MODE_ACTIVE=true` in the
  principal's environment (no screen sets it). The principal puts it in
  `NetworkSettings.demo_mode_active` of the network settings it answers and
  fans out (`/api/cluster/network-settings`), whatever an edit sent; a member
  records what it receives from the principal (`set_demo_authorized`), and the
  principal reads its own variable. Until then, and when the principal stops
  allowing it, a person's session gets 503 `demo_not_authorized` (never the
  ordinary user surface) and the guest sign-in is off. A node asked to be a
  demonstration keeps fetching the principal's settings instead of stopping
  after the first sync, so a withdrawal reaches it. An older principal sends no
  field, which reads as false.
- **A demonstration belongs to the network it serves.** On a node with a
  worker membership (`Memberships::worker`, e.g. a demo node that keeps its
  own network and works for another one), that network decides and shows the
  demo: `user_session::demo_authorization` takes the authorization from that
  network's principal (`webui::network::spawn_demo_membership_authorizer`
  asks its `/api/cluster/network-settings` every 30 s and keeps the answer
  in the membership's `network.demo_mode_active`, so a restart starts from
  it); the own network, where the node is the principal, never overrides it.
  `DEMO_MODE_ACTIVE=true` on the node itself still allows it. Leaving the
  worker network hands the decision back to the own network's rule (the
  principal's own variable, false on a plain member), and after
  `DEMO_FAIL_CLOSED_AFTER` (10) consecutive ticks without an answer from that
  principal (5 min) the demonstration stops unless `DEMO_MODE_ACTIVE` is set
  on the node (`webui::network::DemoAuthorizer`). A person's
  browser call (`SessionPrincipal::User`, no transport peer) is routed by
  `gateway::http::membership_dispatch` (`demo_visitor_network_when`) to that
  membership's router, so every screen reads the served network's cluster,
  settings and Chat with the same allowlist and redaction; the operator's
  own session and node-to-node calls keep their routing. Without a worker
  membership nothing changes.
- **Demo mode** (`DEMO_MODE=1`) removes own API keys and redacts from what a
  user session reads every address-shaped field and value and every node id
  (replaced by a stable per-process alias), on the dashboard reads, the
  request log and plugin RPC answers. A machine's name (`hostname`) stays, so
  a person can tell the machines apart, unless the value is itself an address;
  an alias the page sends back as the Chat's `inference_head` is resolved to
  the real node among this node and its live peers (`unalias_node`). It also shows a person, read-only, the
  installed plugins and the catalog (`GET /api/ui/plugins`,
  `/api/ui/plugins/github-repositories`, `/api/ui/plugin-catalog`), the local
  catalog (`GET /api/ui/models`), a slicing preview (`POST /api/ui/slice/plan`;
  starting a job stays refused), the current network (`/api/ui/network/info`,
  redacted) and their own budget (`GET /api/ui/quota`, answered from the
  sign-in plugin's `rpc.me`), the Networks screen (`GET /api/ui/networks/known`,
  `/api/ui/networks/pinned`, `/api/ui/network/relay`, redacted; adding,
  sharing, joining, leaving and saving the quick setup stay refused), the
  network Chat (`GET /api/ui/network-chat`, the members' room only: a `room`
  other than it answers 404 and the snapshot never carries the lobby) and
  the Deploy screen's survey (`POST /api/ui/deploy/plan`, `GET
  /api/ui/cache-types`, `/api/ui/model-sidecar-links`; `/api/ui/deploy` and
  the history stay refused). A demonstration node is a worker, which refuses
  the deploy routes, so the gateway lets that one survey through on a worker
  in demo mode (`demo_previews_deploy`). A person's message to the network
  Chat (`POST /api/ui/network-chat`) never reaches `network_chat_action`: the
  session gate takes only the text of a text message to the members' room,
  up to 2000 characters, prefixes it with `[demo] ` and posts it as this node
  (`demo_network_chat_post`); files, typing, notices and direct messages are
  refused. Plugins listed in `DEMO_PLUGINS` (every active
  one when unset) open their assets, RPCs and web proxy to a person; the
  sign-in plugin's `auth` screen and its `rpc.auth.*` never do, and neither does the
  web proxy of a plugin that serves an ACP agent (`user_session::agent_plugins`,
  filled from every `acp_agent` service the node sees, live or saved): the
  agent runs commands on the machine as its operator. The proxy is denied by default:
  it opens only for a plugin the node has already polled for its services
  (`user_session::seen_plugins`), so a plugin that just started cannot be
  reached before its agent is recorded.
- **Demo without sign-in** (`DEMO_NO_AUTH=1`, only with `DEMO_MODE`). A
  plugin whose `auth.providers` answer carries `"guest": true` opens guest
  sessions: `/api/access` names its `guest_url` and the login screen goes
  there at once, showing only the brand animation. The node passes
  `demo_no_auth` and `guest_key` (a hash of the visitor's address,
  `User-Agent` and `Accept-Language`) to the plugin's `auth.http`; the plugin
  refuses `/guest/start` unless `demo_no_auth` is true. A guest is a user
  session like any other (provider `guest`), so it gets the same seats,
  redaction and quota. When a guest's seat runs out the session is revoked
  and, for `DEMO_GUEST_COOLDOWN` minutes, every session of that guest ends
  and a new one is refused (`/admin-ui/?demo_cooldown=<secs>`; the `/` redirect keeps a query string, and a tab sent to the guest start that comes back without a session within 15 s stops at the gate instead of reloading). Anyone can change
  their fingerprint (another browser or address): the cool-down and the
  per-guest budget slow casual reuse, they are not identity.
- **Demo seats** (`backend/demo_slots.rs`). In demo mode a signed-in person
  takes one of `DEMO_MAX_SESSIONS` seats (default 10) for
  `DEMO_SESSION_TIME` minutes (default 20). Past the seats they wait in a FIFO
  queue and reach only `/api/ui/me`, `/api/ui/demo/session` and sign-out (423
  `demo_queue` elsewhere); `GET /api/ui/demo/session` answers the seat
  (`state`, `remaining_secs`, `expires_at`) or the place (`position`,
  `waiting`, `eta_secs`, estimated from the seats' remaining times), plus
  `active_sessions`, the seats held now, which the top bar shows beside the
  clock. The queue screen (and a guest start that came back without a
  session) reloads itself every 5 minutes to try again; a visit whose time
  ran out does not, so a tab left open never signs back in. After signing out,
  a guest tab stays at the gate ("You left the demonstration") until the
  visitor asks for a new visit. A queued
  place nobody polls for 45 s is dropped. Sign-out frees the seat at once; an
  expired seat revokes the session and its chat tokens (401
  `demo_session_expired`). One person holds one seat across browsers. The
  state is in memory: a restart empties it. The Chat's image generation
  (`POST /api/ui/chat/image`, `GET /api/ui/chat/image/:hash`) is on the
  user surface, and a demonstration visitor also reads
  `GET /api/ui/image-deployments` (the Dashboard's image models).
- **A person's folder.** `<workspace_root>/users/<hash>` (`user_folder`: 16 hex
  of SHA-256 over plugin and user id), created on first use. The plugin proxy
  sends it to the plugin as `x-pom-user` (the hash) and
  `x-pom-user-workspace` (the path), removing any such header the browser sent;
  RPCs carry it as `user_workspace`. Keeping each person inside it is the
  plugin's job.

## Known limits

- **A session chat token can be copied** from the browser and used for the
  life of the session; it carries the person's id and quota, no more.
- **Redaction is by shape**: a new field naming an address under an unexpected
  key passes through until `user_session::redact` learns it.

- **Rogue secondary admin**: while the principal is offline, a secondary admin
  can still issue tokens and ban members until the principal removes it;
  expiring admin grants is not implemented.
- **Principal offline**: secondaries issue tokens from their copy of the
  admission list but cannot decide admissions. A secondary that restarts while
  the principal is down has an empty copy until it returns.
- **Open-admission networks** trust the announced role.
- **Unsigned peer snapshots**: a `PeerList` never moves the addresses of a peer
  heard first hand in the last 30 s, but can seed a forged address for a peer
  not yet known; TLS pinning then refuses it, so that is a denial of service at
  most.
- **Clock skew** beyond 30 s breaks token checks between the affected nodes.
- **Plugins** enforce roles themselves through `caller.role`.
- **Local mode without a password**: the gate admits every loopback request as
  the operator, and the panel check falls back to `Sec-Fetch-Site:
  same-origin` with a matching `Origin`, headers a local process can forge. On
  such a machine any local process can open `/mcp` and answer plugin notices as
  the operator; setting a panel password closes it (a session cookie is then
  required).

Code: `crates/node/src/membership.rs`, `admin_trust.rs`,
`backend/webui/membership.rs`, `backend/gateway/state.rs` (`caller_may_ask`),
`backend/auth.rs`, `backend/webui/routes/mod.rs`,
`inference/infer_server/prefix.rs` (`require_inference_auth`).
