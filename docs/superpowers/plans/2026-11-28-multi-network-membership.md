# Multi-network membership - plan

Spec: `docs/superpowers/specs/2026-11-28-multi-network-membership-design.md`.

One release (spec decision 7), built in phases that each leave `develop`
green. Every task is TDD: failing test -> minimal code -> passing test ->
commit. Files and lines are from 2026-11-28; check before relying on them.
Route tests use `gateway::testkit`, network tests `Network::testkit`, never
real UDP. Rust builds and tests run in the dev container (see the build notes
in `docs/subsystems/build-and-run.md`).

## Phase 1 - memberships data model and migration (no behavior change)

- [x] **1.1 Types.** New `crates/node/src/memberships.rs`:

  ```rust
  #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
  pub struct NetworkId(pub String); // principal's trust-chain anchor key

  #[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
  #[serde(rename_all = "lowercase")]
  pub enum RemoteRole { Visitor, Worker }

  #[derive(Debug, Clone, Serialize, Deserialize)]
  pub struct RemoteMembership {
      pub network_id: NetworkId,
      pub display_name: String,
      pub role: RemoteRole,
      pub connection_key: String,
      #[serde(default)] pub delegated: bool,
      #[serde(default)] pub quotas: MembershipQuotas, // vram_bytes, disk_bytes: Option<u64>
      pub joined_at: u64,
  }

  #[derive(Debug, Clone, Default, Serialize, Deserialize)]
  pub struct Memberships { #[serde(default)] pub remote: Vec<RemoteMembership> }
  ```

  The own network keeps living in today's `Config` fields (`network`,
  `connection_key`, trust document); `Config` gains
  `#[serde(default, skip_serializing_if = "Memberships::is_empty")] memberships`.
  Each remote membership's trust chain and roster cache live under
  `<project_root>/networks/<network_id>/` (`trust.json`, `roster.json`).
  Tests: serde round trip; an old `pom.json` without the field loads.

- [x] **1.2 Join rules** (spec section 3) as pure functions in
  `memberships.rs`: `check_join(own: &NetworkId, m: &Memberships, target:
  &NetworkId) -> Result<(), JoinRefusal>` with `OwnNetwork`,
  `AlreadyMember { role }`. Tests per rule.

- [x] **1.3 Migration on load** in `Config::load`
  (`crates/node/src/utils/config.rs:998`): `profile = visitor|worker` plus a
  standby file (`webui/standby.rs`) -> restore the standby into the own
  fields, move the current network into `memberships.remote[0]` with its
  role, copy its trust document into `networks/<id>/`, delete the standby
  file only after the new config is on disk. `profile = admin` and no standby
  -> unchanged. `profile` is still read; once migrated it is written as
  `admin`. Tests: the three cases on temp dirs, including a crash between
  writes (the standby file survives and the next load finishes the job).

- [x] **1.4 Per-membership slice journal.** `models/lastslice.rs`:
  `path_for_membership(config_path, Option<&NetworkId>)`; `None` is today's
  `<config>.last-slice.json`. The `/health` watcher stays the only writer of
  `serving`. Test: two journals do not overwrite each other.

## Phase 2 - network context registry (replaces the single oracle)

- [x] **2.1 `NetworkRegistry`** in `crates/node/src/network/registry.rs` (module `crate::registry`):
  `own: Arc<Network>`, `remote: RwLock<HashMap<NetworkId, Arc<Network>>>`,
  `get(&NetworkId)`, `for_call(Option<&NetworkId>)` (absent -> own, or the
  single network the caller shares with us). Replace `MEMBER_ORACLE`
  (`backend/auth.rs:558`, four uses) with the registry; `set_member_oracle`
  becomes `set_registry`. Test: a member of B is not a member for a call
  naming A.

- [x] **2.2 Network header.** New optional `x-<slug>-network` header
  (`brand::env_var`-style naming helper) set by `peer_client` on every peer
  call made for a remote membership; `auth.rs` reads it into the request
  extensions. Absent header from an older node = shared network. Tests in
  `gateway::testkit`: header to A from a B member -> 403; no header from a
  single-network peer -> accepted as today.
  Done as unit tests on `auth` and `registry` (the registry is a process
  global, so a route test cannot install two of them); the senders start
  using `headers_for` with the remote contexts (3.1).

- [x] **2.3 Inference session context.** Optional `network_id` in the
  session setup of `/v1/prefill` (not in `frame/v1-batch` steps); the infer
  server checks the hop's caller against that network. Test: a B member
  cannot step a session opened for A.
  Done without touching the frames: the network comes from the call's
  network header, and `infer_server/session_networks.rs` binds each session
  to it at prefill.

- [x] **2.4 Many `Network` instances on one endpoint.** `Network::new`
  (`main.rs:1634`) builds the own network; a new
  `Network::attach(endpoint, membership)` builds a remote context sharing the
  UDP socket and iroh endpoint. Announces carry `network_id`; `admit_peer`
  drops announces for another network; LAN broadcast is per network. Tests
  with `Network::testkit`: two networks on loopback, no cross admission.
  Done: `Network::attach` / `start_attached` (shared socket and key, own
  peers and admission), UDP and gossip announces routed by `cluster_id`
  (`registry::context_for_message`), remote contexts announcing on gossip.
  The tunnel forwards the network header to loopback, so it needed no
  change (test `a_tunneled_call_keeps_its_network_header`). Lobby, logs and
  audit stay own-only by design (a node is an admin only in its own
  network); Chat moves to 4.5. Not done: a loopback test with two live
  receive loops, which needs the registry to stop being a process global.

- [x] **2.5 Relay policy per connection** (spec section 6). The endpoint's
  relay map is the union allowed by all memberships
  (`discovery.rs:443`, `apply_relay_policy`); before dialing for network X,
  refuse a path through a relay X disallows. Test: A=`none`, B=`all` -> A's
  dial never uses a relay URL.
  Done on the receiving side: a tunneled call naming network X over a
  relayed path X's policy forbids is refused 403 (`tunnel_destination_for`).
  The dialing side is covered by the other end: members of a `none` or
  `members` network keep those relays out of their own maps, so no relayed
  path to them exists.

## Phase 3 - hot join and leave

- [x] **3.1 Join without restart.** `lobby.rs::join_network` (line 435):
  call `check_join`, then on admission write the membership, build its
  `Network::attach` and insert it into the registry; return
  `{ "joined": true, "restart": false }`. Remove the standby save. Test:
  join from testkit, the own network keeps serving a request during the join.
  Done: `registry::start_membership` (also run at boot for saved
  memberships). Tests on the attach helpers; the route test waits for the
  registry to stop being a process global. The grant's `validator` flag is
  not kept per membership yet (5.x).

- [x] **3.2 Leave without restart.** `lifecycle.rs::leave_network` (281)
  and `leave_network_and_reset` (311): leaving a remote membership removes
  it from the registry, closes its connections, drops its files' ownership
  tag (files stay unless the operator deletes them), keeps the API keys.
  Leaving the own network is no longer offered (it is always on); the reset
  path stays for the own network only. `rejoin_network` (709) works per
  membership. Tests.
  Done in `lifecycle.rs::leave_membership` (body `{network_id}` on
  `/api/ui/network/leave`, and on `/api/ui/rejoin`). The files' ownership tag
  waits for 5.3, which introduces it. A left context forgets its peers and
  stops announcing, but its loop tasks keep ticking idle until the process
  ends: they have no stop signal yet.

- [x] **3.3 Ban per membership.** A revocation from B removes only B.
  Test.

  Done: `membership::spawn_remote_revocation_keeper` trades revocations
  with one admin of each membership per tick (`admin::post_internal_json_in`:
  that network's key, addresses and header), merges them into that
  network's chain only, and a ban naming this node ends that membership
  (`lifecycle::end_membership`, no departure notice). The "banned" state for
  the interface comes with 6.1.

- [x] **3.4 Retire standby.** Delete `webui/standby.rs` once 1.3 reads it;
  keep the reader in the migration. Update the root `AGENTS.md` invariant
  about the own network and standby.
  Done: `standby.rs` keeps only the migration reader (`save_primary_at` is a
  test fixture); the migration also finishes an admin's interrupted leave.
  The leave route is membership-only, `standby_network` is always `null`,
  `home_statement` always signs for the own network (its lobby renewal is
  gone). Contexts ended by leave or ban stop their loops (`Network::stop`).

## Phase 4 - routing, model selection, isolation

- [x] **4.1 `model@network` resolution.** `openai.rs::resolve_model`
  (1064) and `resolve_model_and_head` (1072): parse `id@network` and
  `x_pom.network`; bare id -> own network, then a unique remote match, else
  `400 ambiguous_model` with the choices. Network matched by display name,
  or short id when names collide. Tests for each branch, including ids with
  `/`.
  Done: `openai::pick_network` (pure) and `resolve_target`; chat,
  completions and messages pass `x_pom.network`. A remote target is refused
  `503 network_not_routed` until 4.3.

- [x] **4.2 Combined `/v1/models`.** `list_models` (656): own models bare,
  plus `id@network` for each reachable membership, each with that network's
  capabilities and pricing from its entry nodes; unreachable or
  out-of-credit entries carry `x_pom.status`. Test.
  Done for availability and the context window (`remote_listings`,
  `remote_model_objects`). Not done: a remote network's prices, vision and
  the out-of-credit status, which need that network's payment settings and
  capabilities over the wire (with 4.3 / 4.5).

- [x] **4.3 Routing to a remote membership.** `delegation.rs::delegate_route`
  (381) and `entry_nodes` (131) take the target membership; visitor and
  worker memberships delegate to that network's entry nodes. Test.
  Done in `member_layer` (`delegate_to_membership`, `membership_entry_nodes`,
  `admin::post_internal_json_in`). Spend recording per network (`tap_payment`)
  is left for 4.5.

- [x] **4.4 No transitive access** (decision 6). A request that arrived by
  delegation (a peer caller, not a local API key or the local UI) may only
  resolve to the own network; otherwise `403 not_transitive`. Tests: an own
  visitor asking `m@B` is refused; the same request with a local key passes.
  Done at `resolve_model_and_head` (the only place a remote target can reach
  a handler from), tests in `delegation.rs`.

- [x] **4.5 Data separation.** Logs/audit replication, metering receipts,
  x402 ledger and Chat go to the serving network only. Tests per channel
  with two memberships.
  Part 1 done: metering receipts per session network (`metering::context_for`,
  the infer server's `MeterTable`), spend recorded against the network that
  charged (`delegation::Spend`). Logs/audit need nothing here: a request
  delegated to a membership is not audited on this node, and process logs
  of remote slices are 5.5. Part 2 done: a Chat per membership
  (`network_chat::start_membership_chat`, its own `chat.db`, the endpoint's
  remote outbound and `accept_membership_relay`, `?network_id=` on the UI
  routes). Still open: the plugin
  engine's metering path (`plugin_metering.rs`) still reads the own context;
  a membership's metering settings are those saved at join, not yet synced
  from that network.

## Phase 5 - worker in several networks

- [x] **5.0 A runtime per membership** (decided 2026-11-29: the runtime held
  one slice, so phase 5 needed a multi-slice runtime). Each membership has
  its own `NodeRuntime` (`NodeRuntime::for_membership`, in the registry):
  its own inference server on `RemoteMembership.inference_port` (allocated
  at join, assigned at start to older entries), announced by that network's
  context (`Network::attach_with_inference_port`, its runtime's assignment),
  its own journal (`lastslice::path_for_membership`, restored at start by
  `restore_membership_slices`), checked with that network's config
  (`registry::membership_config`, `Config.serving_network` so a header-less
  inference call on that server is that network's). The gateway serves a
  call that names a membership - or comes, without a header, from a caller
  only that membership knows (`registry::network_of_caller`) - through a
  router built over `GatewayState::for_membership` (`gateway::build_app`,
  `membership_dispatch`), so every deploy, unload and status route acts on
  that network's runtime with that network's role checks. Leave and ban
  stop the runtime and drop the router. Not done: a test through the
  dispatch with a live registry (the registry is a process global); the
  memberships share `pom.db` (deployment records) and the model cache.

- [x] **5.1 Quotas.** `MembershipQuotas` enforced on deploy and download for
  remote worker memberships: `membership_quota_exceeded`. `gpu_arbiter`,
  idle unload and KV budget account per membership. Tests.
  Done for VRAM at apply (`memberships::vram_quota_refusal`, the
  membership runtime's `Config.serving_quotas`). The disk quota needs the
  file ownership of 5.3 and lands there; `gpu_arbiter` and the KV budget
  still account per machine.

- [x] **5.2 No preemption** (decision 8). An own-network deploy that does
  not fit because of remote slices is refused with
  `remote_slices_in_the_way { slices: [...] }` and a notification to the
  local operator; nothing unloads by itself. Manual unload route
  `POST /api/ui/memberships/{id}/unload` (local operator only). Tests.
  Done in `jobs_apply::apply` (`memberships::blocked_by_remote`, free VRAM
  from `sysmon::sample`) and `lifecycle::unload_membership`. The refusal is
  the deploy's answer on the own admin's screen; a bell notification comes
  with phase 6.

- [x] **5.3 File ownership.** Downloads tagged with their membership;
  eviction and delete respect the owner. Test.
  Done: `memberships::{tag_file_in, owner_of_in, owned_bytes_in,
  disk_quota_refusal}`, wired into `model_provider::start_one` and
  `setup::delete_model`; leave removes the tags. A download is tagged when
  it starts (a cancelled one leaves a tag that counts nothing once the file
  is gone). There is no automatic eviction to respect.

- [x] **5.4 Delegation limits** (decision 5). `delegated` per membership;
  with two or more delegated memberships, remote admins get model downloads
  only, plugin routes refused `delegation_limited`. Tests.
  Done in `webui::node_to_node_scope` (`RemoteManagement.delegation_limited`,
  from the membership runtime's `Config.serving_delegation_limited`): the
  plugin surface stays `LocalOnly`, so the refusal is the scope's usual one,
  not a `delegation_limited` code. The 6.1 `PUT` copies a change into the
  running contexts, so no restart is needed.

- [x] **5.5 Privacy** (decision 10). Remote memberships appear in no
  announce, gossip, roster, `/health` or admin-visible route; only the local
  operator's routes list them. Test that the own admin's peer view of this
  node has no membership data.
  Done: nothing about memberships is in announces, gossip, the roster,
  `/health` or `/api/ui/node` (no field was ever added there; the list comes
  with the LocalOnly 6.1 route). The process logs replicated to the own
  admins skip the `pom::membership` target and everything logged inside the
  per-membership router's `membership` span (`cluster_logs::CaptureLayer`).
  Still captured: lines a membership runtime's own background tasks log
  (supervisor, its inference server), which run outside that span.

## Phase 6 - interface

- [x] **6.1 Routes.** `GET /api/ui/memberships` (list with role, state,
  credit, earnings), `DELETE /api/ui/memberships/{id}` (leave), quotas
  `PUT`. Local operator only. `http-api.md`.
  Done in `webui/memberships_ui.rs`; the `PUT` also takes `delegated` and
  applies to running contexts. States known to the backend: connected,
  connecting, unreachable (pending and banned never list; out of credit is
  not known for remote networks). Earnings are `null`: not tracked locally.

- [x] **6.2 Top bar network icon** beside `NotificationCenter`
  (`apps/frontend/src/components/pieces/`): a wifi-style icon with a
  popover listing the own network and each membership - state (connecting,
  connected, pending, unreachable, banned, out of credit), role, leave, Chat,
  Credit. Component tests.
  Done in `components/pieces/NetworksMenu.tsx`, before the Notification
  Center, drawn only with a membership: role, state, peers and Leave. Not
  yet: Chat and Credit per membership (the network Chat screen does not take
  `network_id` yet), and the pending, banned and out-of-credit states the
  backend does not report.

- [x] **6.3 Model picker** (`routes/Chat.tsx`): entries from the combined
  `/v1/models`, label `<network> - <model>`, greyed when unavailable, sends
  `model@network`. Tests.
  Done (`lib/chatModels.ts`, `routes/Chat.tsx`); a remote model sharing a
  name with an own one is no longer dropped as a head alias. Also the
  network Chat's network choice (`routes/NetworkChat.tsx`, `?network_id=`).

- [x] **6.4 "<brand> Cloud".** The dock's network entry
  (`systemApps.tsx`, `nav.network`) gets a new key `nav.cloud` whose text
  interpolates the brand name; `messages.csv`, both locales, the equivalence
  test. Join/leave screens move under it.
  Done: the entry is the Networks screen's (`nav.publicNetworks` ->
  `nav.cloud`, `/public-networks`), where joining already lived; My Network
  (`nav.network`) stays this machine's own network. `formatMessage` now gives
  every message `{brand}`.

- [x] **6.5 My Machine.** Quotas per membership, the delegation checkbox per
  membership, earnings per membership and a total per credit unit
  (decision 11).
  Done in `components/MembershipsPanel.tsx`. Credit comes from
  `x402_spend` (one unit, not per credit unit yet); earnings as a worker are
  not recorded on the node and show "not recorded here".

- [x] **6.6 Guides.** `docs/guides/screens/` for the top bar icon, the
  Cloud screen and the picker, in both languages, with screenshots.
  Done: `screens/networks-menu.md` (new), and sections in `networks.md`
  (POM Cloud, several networks), `chat.md` (picker) and `my-machine.md`
  (other networks), both languages. The screenshots were taken from one real
  node in a sealed container with a proxy adding fixture memberships and
  remote models: no two-network run yet (phase 7). Taking them found that
  the Chat checked this network's heads and coverage for another network's
  model and warned "no node announces the head"; fixed (`routes/Chat.tsx`).

## Phase 7 - compatibility and live verification

- [x] **7.1 Mixed versions.** Dropped on 2026-11-29: the operator decided
  this release keeps no compatibility with earlier builds; the network
  protocol number (`NETWORK_PROTOCOL`, 2) makes both sides refuse each other. Test a node of this build as a visitor and as
  a worker in a network whose admin runs the previous release (sealed
  container, two nodes). It must look like an ordinary single-network member.
  First run, 2026-11-29: old admin on develop `f9d3c143` (v1.0.3 predates
  the admin-hub break and cannot join at all), this build as a worker, one
  sealed container, `POM_LOBBY_DIAL` for the pkarr lookup and
  `advertise_addr` because the container has no `ip`. Works: the lobby
  request, the approval, the hot join (`restart: false`), the restored
  membership after a restart. Fixed on the way: a membership context never
  dialed its network (no bootstrap; now its own pkarr dial loop), and the old
  admin's header-less `/handshake` got the own network's answer (now matched
  by the trust chain). Still failing: the old admin lists the new node with
  its own-network announce (profile admin, no inference port) and drops the
  membership announce "without proof of membership"; its admission verdict
  flips between admitted and refused; the membership context never lists the
  old admin. Cause in common: one `node_id` announcing in two networks, which
  an older build keys as one peer.
- [x] **7.2 Live three-network run.** Passed 2026-11-29, report in
  `docs/reports/2026-11-29-multi-network-live-run.md` (seven defects found
  and fixed on the way). One machine: own network + visitor in
  B + worker in C; generate through each, leave B with a request in flight on
  C, check no restart (`pid` unchanged). Report in `docs/reports/`.
- [x] **7.3 Release notes** draft: migration of profile/standby, the new
  `model@network` syntax, the network header, quotas.
  Done: `docs/reports/2026-11-29-multi-network-release-notes.md`, including
  the protocol 2 break.

## Documentation (same commits as the code)

`security-model.md`, `p2p-network.md`, `deployment.md`, `http-api.md`,
`payments.md`, `web-ui.md`, root `AGENTS.md` (own network always on, standby
retired), and the folder `AGENTS.md` of `crates/node/src/`,
`backend/webui/`, `network/`, `models/` and `apps/frontend/src/components/`.

## Out of scope

Per-network identities (decision 1), a validator role distinct from worker,
transitive access, automatic preemption of remote slices.
