# Spec: Workers serve one network; validators may serve several

Date: 2026-11-29. Status: **proposed** - the decisions in section 9 were
taken with the operator on 2026-11-29; ready for an implementation plan.

- Problem: the multi-network membership line
  (`2026-11-28-multi-network-membership-design.md`, shipped as network
  protocol 2) lets one machine be a **worker** in any number of networks. That
  forced a runtime and an inference server per membership, VRAM and disk
  quotas per network, a no-preemption rule between networks, files owned by
  the network that brought them and a delegation limit - and the live runs
  (`docs/reports/2026-11-29-multi-network-live-run.md`) showed one machine
  announcing as a worker in two networks under one `node_id` is where most of
  the defects lived.
- Decision proposed: a machine **serves layers for at most one network**. It
  may still be a **visitor** in any number of networks and a **validator** in
  any number of networks. The own network stays always on.
- Invariants kept: the own network is always on; joining and leaving need no
  restart; `node_id` is the node's only key; no weight travels between nodes;
  access is not transitive; mutual TLS between nodes; network protocol
  numbers (`p2p-network.md`, "Network protocol").

---

## 1. Today's baseline (after the multi-network line)

- `memberships.remote` holds any number of `RemoteMembership { role:
  visitor | worker, ... }`; `Config.validator` marks a whole machine as a
  validator of its one network (validators spec, 1).
- Each worker membership has a `NodeRuntime` and an inference server on its
  own port (`RemoteMembership.inference_port`, `registry::start_membership`),
  a router built on its state (`gateway::membership_dispatch`) and a slice
  journal of its own.
- `memberships::vram_quota_refusal`, `blocked_by_remote`
  (`409 remote_slices_in_the_way`), `OwnedFiles`/`disk_quota_refusal` and
  `delegation_limited` exist only because a machine can serve several
  networks.
- A validator holds models and re-runs sampled work; it serves no slice and
  the planner never places inference on it (validators spec, 1).

## 2. The rule

A machine has exactly one **serving network**: the network whose layers it
loads into its runtime. It is either the own network or one remote worker
membership.

| Membership | How many | Serves layers | Holds models |
|---|---|---|---|
| Own network | always 1 | only when it is the serving network | yes |
| Remote worker | at most 1 | yes, it is the serving network | yes |
| Remote validator | any | no | yes, for re-execution |
| Remote visitor | any | no | no |

While a remote worker membership exists, the own network is still on (its
Chat, its admins' routes, its visitors of other networks) but serves no
model: its deploys are refused with `serving_elsewhere`, naming the network
the machine works for.

## 3. Joining

`Memberships::check_join` gains the rule:

- **worker** when a remote worker membership exists: refused
  (`already_a_worker`, naming it). Leaving it first is the way.
- **worker** while the own network serves a slice: the operator confirms that
  the own slice is unloaded and the own network stops serving; without the
  confirmation, refused (`own_network_serving`). Decision 9.2.
- **worker** when the own network has other members (this machine is their
  admin): refused (`own_network_has_members`). An admin keeps serving the
  network it runs. Decision 9.4.
- **validator** and **visitor**: unlimited, as visitors are today.

The lobby already carries the requested role and `validator`; the principal
side changes nothing. A candidate's screen shows the rule before it asks.

## 4. Validators in several networks

A validator membership is a remote membership with `role: worker` and
`validator: true` (the role value stays, as validators spec 1 decided),
moving `Config.validator` from the machine onto the membership.

- It announces `metering/validator-v1` in that network's context only.
- It receives sampled work from that network's ledger and re-runs it with a
  model it holds. Re-execution is bursty and short; it does not hold a slice.
- **Compute is shared with the serving network.** A re-execution needs the
  model in memory for the time it runs. It loads beside the serving slice
  when the free memory allows; when it does not, that sample is refused and
  goes to another validator. The serving slice is never unloaded for it.
  Decision 9.3.
- **Disk**: models a validator membership downloads are tagged with that
  network (the `OwnedFiles` of plan task 5.3 stay, for validators), and its
  disk quota stays.
- **Pay** per network, as validators spec 6 describes; the earnings per
  network that My Machine still shows as "not recorded" become real here.

## 5. What goes away or shrinks

| Today | After |
|---|---|
| A runtime and inference server per worker membership | one runtime, serving the serving network; validator re-execution is not a served slice |
| `RemoteMembership.inference_port`, `next_inference_port` | gone (one inference port) |
| `vram_quota_refusal`, `blocked_by_remote`, `409 remote_slices_in_the_way`, the unload route | gone; replaced by `serving_elsewhere` on the own network |
| VRAM quota per membership | gone; disk quota stays for validators |
| `delegation_limited` (two or more delegated networks) | gone: delegation only matters for the one worker network |
| `OwnedFiles` per network | kept for validator downloads |
| Router per membership (`membership_dispatch`) | kept: visitors and validators still answer their networks' calls |

Simplifying first and keeping the network header, the per-network contexts,
the per-network Chat and the protocol number is the intent: the multi-network
transport stays; only "serve several" goes.

## 6. Announces and identity

One machine still announces in several networks under one `node_id`, but in
at most one of them as a serving worker. Every other context announces as a
visitor (hidden from that network's other members by `Network::hides`) or as
a validator (capability, no slice). The ambiguity the 7.1 run hit - two
networks each seeing the machine as their worker - no longer exists by
construction.

It ships in the same release as multi-network membership, under network
protocol 2: no released build ever let a machine work for several networks,
so there is nothing to bridge. Decision 9.5.

## 7. Migration

None. Working for several networks never shipped (decision 9.5); a
development `pom.json` with two remote worker memberships keeps the first
joined as the worker membership and starts the others as visitors, with a
warning in the log.

## 8. Interface

- POM Cloud and the lobby: "Join as worker" is disabled while the machine
  works for another network, with the reason and a link to leave it.
- Networks icon: a "serving" mark on the one network the machine works for.
- My Machine: "Serving network" (own, or the remote one) with a way to stop
  serving it; "Other networks" keeps visitors and validators with their disk
  limit and credit or earnings.
- Deploy screen of the own network, while it is not the serving network: a
  notice instead of the map.

## 9. Decisions taken (2026-11-29, with the operator)

1. **The own network counts as the one network a machine serves.** Serving
   the own network and working for a remote one are exclusive: one runtime.
2. **Joining as a worker while the own network serves** unloads the own
   slice after the operator confirms it on the join screen.
3. **Validator re-execution may run beside the serving slice** within the
   free memory; a sample that does not fit is refused and goes to another
   validator.
4. **A machine whose own network has other members cannot be a worker
   elsewhere**: the admin of a populated network keeps serving it. An own
   network of one machine is free to stop serving.
5. **It ships with multi-network membership, under protocol 2.** No released
   build let a machine work for several networks, so no protocol 3 and no
   migration (section 7).

## 10. Out of scope

Validator mechanics themselves (sampling, proofs, agreement, pay), which the
validators spec covers; per-network identities; transitive access.

## 11. Documentation to update when implemented

Root `AGENTS.md` (the own-network invariant), `security-model.md`,
`p2p-network.md` (network protocol, announces), `deployment.md`
(serving network), `http-api.md` (new refusal codes, the routes that go),
`payments.md` (validator earnings per network), `web-ui.md`, the folder
`AGENTS.md` of `network/`, `backend/`, `inference/` and the routes, and the
guides of My Machine, POM Cloud and the networks icon.
