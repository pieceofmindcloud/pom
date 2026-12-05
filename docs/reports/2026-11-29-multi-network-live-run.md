# Multi-network membership: live three-network run

Date: 2026-11-29. Plan task 7.2 of
`docs/superpowers/plans/2026-11-28-multi-network-membership.md`.

## Setup

Three nodes of this build (release, CPU only) in one container with no
network (`--network none`), so nothing reached the LAN or the internet:

- **m** - its own network X (admin), a **visitor** in network B and a
  **worker** in network C.
- **b** - principal of network B.
- **c** - principal of network C.

The model was Qwen3.8-27B (IQ3_S, 65 layers, about 12 GB), one whole copy per
deployment: B on b, C on m (C's admin deployed it onto m's C runtime), X on m.
Two test-only aids, both needed because the container is sealed:

- `POM_LOBBY_DIAL` (development mode only) maps the B and C publisher keys to
  their loopback endpoint ports instead of resolving them through pkarr.
- `advertise_addr: 127.0.0.1` on every node: the container has no `ip`
  binary, so no node announced any address of its own.

m joined B and C through the real lobby: admission request, approval by each
principal, `POST /api/ui/network/join` (`restart: false` both times).

## Result

| Check | Result |
|---|---|
| m generates in its own network (`qwen-x`) | "Hello there friend", `stop` |
| m generates in B as a visitor (`qwen-b@Bnet`) | "Hello there friend", `stop` |
| C's admin generates on m's C runtime (`qwen-c`) | "Hello there friend", `stop` |
| m leaves B while a 150-token request runs on C | request finished (`stop`, 150 tokens), B's model left `/v1/models`, m's pid unchanged |
| m's `pom.json` after deploys and leave | own network kept, C still listed |

## Defects found and fixed during the run

Each was a real defect, not a test artifact; each has a unit test.

1. **Own cluster ids collided.** A new own network took the hostname as its
   cluster id, so machines sharing a hostname (here, three nodes in one
   container; in the field, `ubuntu` and the like) got the same id, and a
   membership's announces read as the own network's. Now the name plus a
   random suffix (`webui::setup::unique_cluster_id`).
2. **A membership context never dialed its network.** It had no bootstrap
   address and no pkarr dial loop; now `registry::start_membership` runs the
   same dial loop as the own network over the membership's trust chain.
3. **A deploy on a worker membership overwrote the machine's `pom.json`** with
   that network's key, role and name, dropping the own network and the
   memberships. `Config::save` now does nothing on a membership context's
   config (`serving_network` set).
4. **A call naming the receiver's own network was refused.** `for_call` and
   `internal_token_for_call` looked for it only among the memberships, so a
   member's header-carrying calls (revocation exchange, delegation) got 403.
5. **A membership runtime refused its own network's calls** ("invalid peer
   credential"): its config keeps no `memberships` list, so the key check now
   also accepts the network named in `serving_network`.
6. **Visitor delegation was signed with the own chain** ("invalid control
   signature"); `admin::post_internal_json_in` now signs with the
   membership's chain.
7. **Membership gossip announced no slice** (`gossip_announce_bytes(None)` in
   `main.rs`): a worker membership flipped between serving and empty on the
   other nodes. It now announces its runtime's assignment.

The mixed-version case (plan task 7.1) was dropped: the operator decided
this release does not keep compatibility with earlier builds, and the
network protocol number (`p2p-network.md`, "Network protocol") now makes the
two sides refuse each other cleanly.

## Not covered

- Real machines over the internet (pkarr, relays, NAT): the dial loop of fix
  2 was exercised only through `POM_LOBBY_DIAL`.
- GPUs and VRAM quotas under pressure; remote slices in the way of an own
  deploy.
- Inkling-2-Mini on this engine build: its inference server reported ready
  and then never answered `/health`, at full CPU, in debug and release alike.
  Unrelated to memberships (it happened on the single-network principal) and
  not investigated.

## Second run: one serving network (2026-11-29)

Spec `docs/superpowers/specs/2026-11-29-single-network-workers-design.md`,
plan task 6.1. Same sealed container, four release nodes: m (own network X)
and the principals of B, C and D.

| Step | Result |
|---|---|
| m deploys on itself (own network serving) | serving |
| m joins B as a visitor | joined, no restart |
| m joins C as a worker without confirming | `409 own_network_serving` |
| the same with `unload_own: true` | joined; own runtime `disabled` |
| m joins D as a worker | `409 already_a_worker` (names Cnet) |
| m joins D as a validator | joined: no runtime, no inference port, not serving |
| own deploy while working for C | refused (see defect 3 below) |
| C's admin generates on m (`qwen-c`) | "Hello there friend" |
| m generates in B (`qwen-b@Bnet`) | "Hello there friend" |
| m restarts | own slice not restored; B, C, D reconnect; C still serving |

Defects found and fixed during this run, each with a test:

1. **A visitor or validator membership lost its router.**
   `GatewayState::for_membership` required a runtime, which only the worker
   membership has now; B's admission probe was answered with the own
   network's key and B dropped m. The router now builds without one.
2. **The own runtime loaded around the rule.** Local deploy steps call the
   runtime directly, not `/api/ui/apply`; the refusal now lives in
   `NodeRuntime::apply_locked`, where every load path ends.
3. **A refused apply read as a successful deploy** (older than this work).
   `launch` answers 200 with one result per target and the deploy job never
   read them; it now fails with the targets that refused
   (`deploy::lifecycle::undispatched_targets`).
