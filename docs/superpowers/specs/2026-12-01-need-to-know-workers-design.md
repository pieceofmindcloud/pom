# Spec: Workers serve, visitors consume - need-to-know membership

Status: decided (2026-12-01), revised 2026-12-02 (section 12 supersedes the
parts it names). Builds on
`2026-11-14-admin-hub-routing-design.md` (the admin plans every request),
`2026-11-28-multi-network-membership-design.md` and
`2026-11-29-single-network-workers-design.md` (a machine serves one network,
visits many).

## 0. Summary

A worker membership becomes a **serving contract only**: the machine lends its
hardware to one network and learns only what it needs to serve the parts
placed on it. It gets no model catalog, no dashboard of the network, no
inference and no map of the other workers. A worker that also wants to use the
network's models joins it as a **visitor too**, and its requests then pass the
same gate, budget and charging as any visitor's. Admins are the only members
with full view and unlimited inference.

In pipeline mode the admin hands each hop **only its successor** (and, for the
tail, the gateway's reply address), never the route.

**Revision 2 (section 12):** need-to-know becomes the default of a network
**privacy mode** the admin can turn off for visibility; consuming is granted
to workers by a **network setting**, not asked per worker; nodes other than
admins never publish on the gossip; API routes are split by role.

## 1. Today's baseline (verified in the code, 2026-12-01)

- **Roles.** One admission per member and network (`AdmissionRecord.role`:
  `worker` | `visitor`, plus `validator`), mirrored as one roster vouch per
  member (`membership::Vouch`, read by `AdminTrust::vouched_role`). A machine
  has at most one remote worker membership (single-network workers spec).
- **Inference by workers.** A worker's `/v1/*` request is delegated to an admin
  entry node (`backend/delegation.rs`, `member_layer`), which plans and runs it.
  **The payment gate and visitor budgets skip workers**: "a worker delegates as
  a member and is not charged" (`payments.md`, "The gate"). So any worker gets
  free inference on every model of the network.
- **What a worker sees.**
  - `Network::peer_list_for` withholds visitors from a worker but gives it
    every other member, with ranges, ports and addresses.
  - `/api/ui/cluster`, `/v1/models` and `/admin/nodes` on a worker are built
    from that table: the full dashboard, every deployment, every model.
  - The admin-hub spec planned "a worker sees admins and the workers it serves
    with" (its 3.4); it was never built.
- **Announces.**
  - **Where they go:** a worker's `Announce` is published on the iroh-gossip
    topic `SHA256("pom/announce/1.0.0")`, which **every POM network shares**
    (`discovery.rs` `GOSSIP_TOPIC`, `p2p-network.md`).
  - **Who can read them:** they are signed, not encrypted. Any POM node on the
    topic can read a worker's ranges, ports, capabilities and addresses; the
    receiving network merely refuses to admit it.
  - **The exception:** visitors already avoid the topic and send a direct
    announce to their admins (`pom/announce-direct/1`,
    `discovery::direct_announce_targets`).
- **The data plane.**
  - **Route:** the frame carries `next_hops: Vec<PipelineStep>`, the whole
    downstream route (`node_id`, `inference_url`, `inference_candidates`,
    `quic_addr_candidates`, loaded and executed layer ranges;
    `routing/pipeline.rs`, `inference/relay.rs`). Each hop pops itself and
    forwards the rest, so the head learns every downstream hop.
  - **Trace:** per-hop telemetry accumulates along the chain to the tail,
    which delivers result and trace to the gateway (`relay/v2-direct`,
    `inference.md` 4). So downstream hops read the upstream hops' entries.
- **Admins and serving.**
  - **Own network:** an admin serves layers in its own network.
  - **Remote work:** a solo admin may instead work for a remote network, and
    then its own network refuses deploys (`serving_elsewhere`).
  - **Limit:** an admin with members of its own cannot become a worker
    elsewhere (`own_network_has_members`).

## 2. Goals

1. **Separate serving from consuming.** The worker role grants serving only;
   inference needs a visitor role in the same network.
2. **Need to know.** A worker learns:
   - the parts deployed on it (model, file, layer ranges, runtime settings);
   - its admins;
   - for each live route through it, its immediate successor (or the
     gateway, for a tail);
   - and nothing else: no catalog, no other deployments, no member list, no
     route, no other worker's address, load or hardware.
3. **Admins are the only unlimited consumers.** Every other request is
   budgeted (visitor credit, quotas).
4. **Keep the admin-hub data plane.** Frames still flow worker to worker, and
   the admin is never a per-token proxy.
5. **Keep the single-network rule:** one serving network per machine, any
   number of visitor memberships.

### Non-goals

- Hiding a hop from its direct neighbours. Hop *i* necessarily learns hop
  *i-1* (the connection's source) and hop *i+1* (where it sends). Hiding
  those would need a mix network; out of scope.
- Hiding the admins. Every member must reach them.
- Tensor parallelism privacy inside a TP group. Its ranks run all-to-all
  collectives and must know each other; the group is the unit of
  need-to-know.
- Changing the wire format of the hidden state or the layer-coverage rules.

## 3. The role model

### 3.1 Roles per (machine, network)

| Membership in network N | Serves layers | Sees | Inference in N | Budget |
|---|---|---|---|---|
| Admin (principal or secondary) | yes, unless the machine serves elsewhere | everything | yes | **unlimited** |
| Worker | yes (its serving network) | own parts, admins, successors | **no** | n/a |
| Worker + visitor | yes | worker view + visitor view | yes, as a visitor | visitor's |
| Visitor | no | admins and the model list | yes | visitor's |
| Validator (a worker flag) | no, re-runs samples | the samples it is given | no | n/a |

- **An admin is always a worker in its own network:** its own deploys land on
  it, unless the machine serves a remote network (single-network rule,
  `serving_elsewhere`). That case only exists for an admin with no members
  (`own_network_has_members`), so it is the operator's own choice.
- **Secondary admins** keep full view and unlimited inference. Promotion is
  already the principal's act of trust.

### 3.2 One admission, a role set

Two separate admissions of one machine would fight over the newest-vouch-wins
rule (`vouched_role` keeps the newest vouch per member). So the role becomes a
set:

> Superseded in part by 12.3: the per-worker checkbox goes; a network setting
> grants the visitor half to every worker.

- **Admission record:** `AdmissionRecord` gains `also_visitor: bool` (serde
  default `false`). The lobby request carries it, as a checkbox on the worker
  join ("Also use this network's models"), and the admin approves both at
  once or the worker alone.
- **Vouch:** `Vouch` gains `also_visitor: bool`, signed only when `true`, like
  `Revocation.reason`, so a worker-only vouch signs and serializes as today.
- **Gates:** `vouched_role` returns the serving role, and a new
  `may_consume(node_id)` answers "visitor, or worker with `also_visitor`".
- **Changing it later:** a worker asks to add or drop the visitor part from My
  Machine. An admin decides, a new vouch is signed and the old one is
  superseded.
- **Bans and expiry:**
  - A ban revokes the membership whole.
  - Visitor expiry (24 h unseen) cannot hit a live worker. A worker that went
    away keeps the current worker exemption.

### 3.3 The inference gate

- **Entry node** (`delegate_route`): a caller whose roster gives no consume
  right is refused with `403 inference_needs_visitor`, naming the network and
  saying how to ask.
- **Payment gate and budgets:** they apply on `may_consume`, not on
  `role == visitor`. A worker-visitor pays like any visitor (credit, quotas,
  `x_pom.payment`).
- **Admins:** never gated. The admin is its own entry node, and requests it
  plans locally skip the budget.
- **The `worker_delegation = false` escape hatch** (a worker plans itself)
  goes away: a worker no longer holds the map needed to plan.

## 4. Visibility

### 4.1 Announces

- **Workers stop publishing on the shared topic.** They announce exactly as
  visitors do today: a direct announce to their admins
  (`direct_announce_targets`), no LAN broadcast.
  - **Effect:** no other worker, and no node of another network, receives a
    worker's ranges, addresses or hardware.
- **Admins keep announcing on the topic.** Their own announce carries no worker
  data.
- **The admin's `PeerList` reply to a worker** is reduced to the admins.

### 4.2 What the admin pushes to a worker

A worker's peers table holds its admins plus the **assignment** an admin
sends it (a new signed control message, `POST /api/internal/assignment`):

```
Assignment {
  network, issued_at, issuer, sig,
  parts: [ { deploy_id, model, file, start_layer, end_layer, settings } ],
  successors: [ { route_id, exec_start, exec_end,
                  next: PipelineStep | Tail { reply_to } } ],
  rtt_probe: [ node_id + endpoint id/relay of candidates to measure ],
  tp_group: [ ranks of its tensor-parallel group, when it is in one ],
}
```

- **Parts:** deploy commands already carry this. The assignment makes it the
  worker's only source of truth about its deployments.
- **Successors:** at most one per route through the worker (see 5).
- **`rtt_probe`:** the planner needs worker-to-worker RTT, and the
  directional RTT table is "never transitive". The admin names the candidate
  successors it may pick for this worker, typically the hops serving the next
  layer range, and the worker probes only those. This leaks candidates, not
  the map: the admin limits the list to layer-adjacent workers and may cap
  it.

### 4.3 Routes and screens on a worker

All of the following are answered from the assignment, not from the table:

| Surface | Worker-only (no `also_visitor`) | Worker + visitor |
|---|---|---|
| `/api/ui/cluster` | own node, own parts, own load; no other peer | same |
| Dashboard | "My parts": per part the model, its layer range, in-flight, tokens served, earnings when metered | same + the visitor's model list |
| `/v1/models` | empty (the node cannot use them) | the visitor's list (the network's catalog, no topology) |
| Participants (`/admin/nodes`) | admins only | admins only |
| Deploy screen | not drawn (as today for non-admins) | not drawn |
| Network Chat | see 7.6 | see 7.6 |

The frontend reads the role set from `/api/ui/node` (`also_visitor`) and draws
the two halves apart, the way visitors are already kept apart (`lib/visitors.ts`).

## 5. The data plane: successor-only routing

### 5.1 Route installation (recommended)

- **When:** at the admin's session pin (admin-hub 3.3), the admin installs a
  route on each hop: `route_id -> { exec_start, exec_end, next }`, inside the
  assignment's `successors`.
- **What a frame carries:** `route_id` and the hidden state, in place of
  `next_hops`. Each hop looks up its successor locally.
- **Tail:** its entry is `Tail { reply_to }`, the admin's own addresses, which
  every member knows anyway.
- **When the route dies:**
  - A hop that cannot reach its successor reports to the gateway naming that
    successor (the current `deliver_failure`), and the admin re-plans and
    re-installs.
  - A pin released by the admin removes the route.
  - Hops expire routes not used for the session TTL.
- **Cost:** one control message per hop per new pin, none per token. The
  prefix cache and pinning already make routes long-lived.

### 5.2 Onion-sealed `next_hops` (alternative)

- **How:** the admin seals each hop's entry to that hop's key (X25519 derived
  from its Ed25519 node key), nested so that hop *i* opens its layer and finds
  `next` plus an opaque blob for hop *i+1*.
- **Pros:** stateless on hops, no install round.
- **Cons:** per-session crypto setup on every hop (cacheable by blob hash),
  a larger first frame, and a new primitive to maintain.
- **Verdict:** keep it as the fallback if route state on hops proves fragile.

### 5.3 Telemetry

- **The problem:** the per-hop trace that now accumulates along the chain
  would leak upstream hops' identities and timings.
- **Recommended fix:** each hop **seals its trace entry to the gateway's key**
  before appending it. Downstream hops carry opaque entries; only the admin
  opens them. There is no extra crossing.
- **Alternative:** each hop reports its trace directly to the gateway beside
  the ack. That adds a crossing, but off the critical path.
- **Visitors:** the client-facing `x_pom` trace is already stripped for
  visitors. It now shows a visitor its own entry only, and an admin
  everything.

### 5.4 What still leaks, by design

- **Neighbours:** predecessor and successor identities and addresses (the
  non-goal above). Using iroh endpoint ids and relay URLs in
  `inference_candidates` instead of IPs where possible reduces this, but hole
  punching still exposes the peer's IP to its direct neighbour.
- **Persistent links:** `transport/link-v1` links persist across sessions, so
  a worker that is often the predecessor of another keeps learning it. This is
  accepted.

## 6. Protocol and compatibility

Operator ruling (2026-12-01): **no backward compatibility** for this line, and
**`NETWORK_PROTOCOL` is not bumped during the work**; it is raised once, at
release.

- **What breaks:** a contract change between machines (the frame without
  `next_hops`, the assignment, announces leaving the topic, the inference
  gate), shipped with no bridge. `next_hops` is replaced, not kept beside the
  route id, and no code reads the old forms.
- **During development:** the branch keeps `NETWORK_PROTOCOL` at 2. Machines
  testing it all run the branch: an unmigrated node beside them simply fails
  to serve, which is accepted for the duration of the work.
- **At release:** `NETWORK_PROTOCOL` goes to 3 in the release commit, so
  released protocol-2 nodes refuse the new ones cleanly instead of failing
  halfway, as the 1 -> 2 break did. The release notes record the break as a
  dated decision (compatibility policy, root `AGENTS.md`).
- **Migration on upgrade:**
  - Existing worker admissions get `also_visitor: false`, so they lose
    inference: a visible change, said in the release notes and on the
    worker's screen with the one-click request.
  - **Grandfathering (12.3):** an admin who turns on "workers may use the
    models" re-signs every current worker with the visitor half, so the
    setting itself is the opt-in.
  - Persisted files (the admission list, vouches) are migrated on load as
    usual; only what travels between machines breaks.

## 7. Issues to evaluate

1. **The admin becomes the only full-view node.**
   - Workers can no longer form or repair chains among themselves.
   - With every admin away, no new route can be installed. Existing routes
     keep serving until their pin's peers die, because routes live on hops.
     (Today the network also needs an admin to plan, since workers delegate,
     so this is not a regression.)
2. **Admin load.**
   - Direct announces from every worker plus route installs per pin: O(workers)
     messages per announce round on each admin, against today's gossip fan-out.
   - Fine at today's network sizes. A network with hundreds of workers wants
     several secondary admins sharing the load (announce to "my admin" by RTT).
3. **RTT probing reveals candidates.** Limited by layer adjacency (4.2), but
   a worker whose range is popular learns several peers over time.
4. **Debugging gets harder for worker operators.** They lose the cluster view
   they used to diagnose "why is my slice idle". The worker dashboard needs a
   plain "why": the admin's verdict per part (serving, idle, not in any route,
   a successor unreachable named by `node_id`).
5. **Telemetry and metering carry identities.** Work receipts and TOPLOC
   bundles (`2026-11-08-gpu-work-metering-design.md`) name the hops.
   - **Bundles:** they must go to admins and validators only, never back down
     the chain.
   - **Validators:** they learn the hops of the samples they re-run. That's
     acceptable (they're trusted to check work), but validators gain view.
6. **Network Chat.** Its participant list shows members' names to everyone in
   the room. Either workers stay visible there (social, opt-in, outside the
   data plane) or the room hides non-admin participants from workers. This is
   decision 9.4.
7. **Tensor parallelism.** A TP group learns its ranks. The planner should
   prefer TP groups on machines of one operator, or say so on deploy.
8. **Abuse of the visitor part.** A worker-visitor could use its own slice's
   presence to time or probe other visitors' prompts. That's no worse than
   today: hops already see the hidden states they process.
9. **Worker-only machines with a UI.** Their Chat must say "this machine only
   serves N; ask to use its models" instead of "no model".
10. **Breaking change cost.** Every machine of a network moves together, for
    the third time in a month (admin-hub C3, protocol 2, now 3). Everything
    ships in one release (decision 9.6), so it is one break.

## 8. Benefits

- **Privacy between workers.**
  - A worker learns no other worker beyond its direct neighbours: not their
    hardware, addresses, models or load. Competing GPU providers can serve
    one network without learning each other.
  - The shared gossip topic stops carrying any worker's ranges and addresses
    to every POM node on the internet, closing a leak much wider than the
    network itself.
- **Smaller attack surface.**
  - A compromised or curious worker cannot enumerate the network, target
    other workers' IPs (scans, DoS) or map the deployment.
  - The blast radius of a bad worker shrinks to its own parts and neighbours.
- **No free riding.** Joining as a worker with a tiny slice no longer buys free
  inference on every model. Consumption goes through one gate (visitor
  credit, quotas, audit, `x_pom.payment`) whoever asks, workers included.
- **Clear economics.**
  - Serving and consuming are separate ledgers: workers earn (metering
    payouts) and spend (visitor credit) on their own lines.
  - **Enables:** "earn credit by serving" becomes a simple transfer from a
    worker's payout to its visitor account, which wasn't expressible while
    workers consumed for free.
- **The operator's business stays private.** The catalog, the deployment
  strategy, which models run where, and the network's size and load are the
  admins' to see and publish (`public_stats`), not every contributor's.
- **One authorization rule.**
  - "Serve" and "consume" become two independent rights, each checked in one
    place: the assignment, and the entry gate.
  - **Removed:** the special cases `worker_delegation`, "workers are not
    charged" and the worker-sees-all table.
- **Less traffic and state.** No full-mesh gossip of worker announces:
  - announce traffic is O(workers) toward the admins instead of O(workers²)
    across members;
  - worker peers tables shrink to a handful of entries;
  - worker screens stop polling network-wide views.
- **Fits the single-network rule.** One serving network per machine with any
  number of visitor memberships now reads naturally: a machine works for one
  network and buys from many, its own included.
- **Cleaner UI.** A worker operator sees what they're responsible for: their
  parts, their earnings, their admins. Using models is the visitor half,
  drawn apart.
- **A base for stronger privacy later.** Successor-only routing and sealed
  telemetry are the steps an onion or mixnet design would need anyway.

## 9. Decisions (taken with the operator, 2026-12-01)

1. **Route state: onion-sealed route (5.2).** The admin seals each hop's layer
   to that hop's key; hops keep no route state. Installed routes (5.1) stay
   the documented alternative.
2. **Existing workers on upgrade: they lose inference.** Migrated as
   `also_visitor: false`; the worker's screen offers the request and an
   admin approves it.
3. **Telemetry: sealed entries (5.3).** Each hop seals its trace entry to the
   gateway's key.
4. **Network Chat: everyone stays visible.** The room is social and opt-in;
   it shows names, never addresses, ranges or hardware (7.6).
5. **Earn-to-consume: not now.** Serving and spending stay separate ledgers;
   a transfer is a later feature.
6. **Phasing: one release, no backward compatibility;** the protocol bump to
   3 lands only in the release commit (section 6). Work order on the branch:
   roles and the inference gate first, then worker visibility, then the
   onion route and sealed telemetry.
7. **Secondary admins keep full view and unlimited inference.**
8. **(2026-12-02) The onion route is always on,** whatever the privacy mode.
9. **(2026-12-02) Turning on "workers may use the models" re-signs every
   existing worker** with the visitor half; turning it off re-signs them
   without it.
10. **(2026-12-02) No trust document change.** The privacy mode, the
    per-role visibility and the worker consume setting are admin settings
    (12.5).

## 10. Out of scope

- Hiding a hop from its direct neighbours (a mixnet).
- Encrypting hidden states between hops beyond the current mutual TLS.
- Per-model visitor permissions (which visitors may use which model).
- Changing how validators sample work.

## 11. Documentation to update when implemented

- **Subsystems:**
  - `security-model.md` (roles: serve and consume rights);
  - `p2p-network.md` (worker announces off the topic, the assignment);
  - `inference.md` 4 (route install, sealed trace);
  - `payments.md` (the gate on `may_consume`);
  - `http-api.md` (the assignment route, `inference_needs_visitor`, scoped
    worker routes);
  - `web-ui.md` (worker and worker-visitor views).
- **Folder `AGENTS.md`s:** `network/`, `backend/`, `inference/`,
  `apps/frontend/src/routes/`.
- **Root `AGENTS.md`:** the role invariant ("A node's role is enforced by the
  nodes") and the compatibility policy (the protocol 3 decision).
- **Guides:** the joining guide and the My Machine guide.

## 12. Revision 2 (2026-12-02)

A second requirement set from the operator. What it changes, and what it
leaves as decided above.

### 12.1 Gossip: admins only

- **Rule:** no node publishes on the shared gossip topic except admins, which
  publish their own network as today. Workers, visitors and validators
  announce directly to their admins (4.1 already did this for workers).
- **Learning:** everything a non-admin knows about the network comes from an
  admin.

### 12.2 Privacy mode

- **Setting:** `privacy` per network, **on by default** for new and existing
  networks.
- **On:** workers, visitors and validators see only what is deployed on their
  own node (4.3 as written). A visitor's model list names the models it may
  call, never where they run.
- **Off:** the admin picks which roles (worker, visitor, validator) see the
  full deployed model list on their dashboard, as the admin does. Topology
  (addresses, hardware, routes) is never shown to non-admins in either mode.
- **The data plane does not depend on it:** the onion route (decision 1) is
  on in both modes, so turning privacy off widens what the screens show, not
  what hops learn.

### 12.3 Consuming: a network setting

- **Setting:** `workers_consume`, off by default. Replaces the per-worker
  "Also use this network's models" checkbox and the lobby request flag.
- **On admission:** with the setting on, a worker is admitted as worker and
  visitor, held as **two linked memberships** in the model and the UI.
- **On the wire:** still one signed vouch with `also_visitor` (3.2), so the
  two memberships cannot drift apart or fight over newest-vouch-wins.
- **Leaving or a ban:** ends both memberships together.
- **The worker learns it:** the admission reply and the node's membership
  view carry `also_visitor`, so the worker knows it may list and call the
  models.
- **Changing it (decision 9.9):** turning the setting on or off makes the
  admins re-sign every current worker's vouch. The newer vouch supersedes the
  older one, so the change reaches every node with the roster sync.

### 12.4 API routes split by role

- **Inference routes** (`/v1/*`, `/api/generate`): visitors only, admins
  included as unlimited consumers. A worker without the visitor half gets
  `403 inference_needs_visitor`.
- **Deployment and cluster coordination routes** (deploy, assignment, slice
  lifecycle, telemetry, validation samples): workers and validators only.
- **Implementation:** a role guard per route group in the router, in place of
  the checks spread inside handlers, so the split is read in one place.

### 12.5 Where the settings live, and changing them at runtime

- **Not in the trust document.** With the onion route always on, a member
  learns only what an admin chooses to send, so it gains nothing by claiming
  another mode. The settings are ordinary network settings owned by the
  principal and synced to the secondary admins.
- **Runtime changes, no redeploy and no rejoin:**
  - `privacy` and the per-role visibility are a filter the admins apply when
    answering members. A change applies to the next answer; member screens
    pick it up on their next poll. Turning privacy on cannot make a member
    forget what it already saw.
  - `workers_consume` re-signs vouches (12.3); the inference gate reads the
    newest vouch on each request, so it takes effect when the roster sync
    lands, seconds, with no restart.
  - Routes and deployments are untouched by either.
- **Optional, later:** the public listing may advertise `workers_consume` so
  candidates see it before joining. That is a listing field, not a trust
  change.

### 12.6 Screens

- **Network picker on the dashboard:** a machine that may see deployments in
  more than one network (several visitor memberships, privacy off for its
  role) picks which network the dashboard shows.
- **Top bar network icon:** shows when the machine is a worker in a remote
  network, delegated or not, and names the network on hover.
- **PoM Cloud:** the machine's own network is never offered for joining. This
  already holds (`known_networks.rs` leaves the own fingerprint out of the
  page, and the own row has no Join action); a test pins it.

### 12.7 Effect on the phases

- **Phase 1 rework:** drop the checkbox and the lobby `also_visitor` flag; add
  `workers_consume`, the re-signing and the admission reply field. The
  inference gate, the signed visitor half and `worker-visitor` charging stay.
- **Phase 2 grows:** gossip for admins only, the privacy mode and per-role
  visibility, the route split, the dashboard picker and the top bar icon.
- **Phase 3 unchanged:** onion route and sealed telemetry.
