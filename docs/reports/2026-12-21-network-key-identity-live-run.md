# Network key identity: the live run (2026-12-21)

Phase 7.2 of `docs/superpowers/plans/2026-12-20-network-key-identity.md`:
the network as its principal's key, the admin roster, the card, the shared
admins' database and the machine backup, run on real nodes instead of the
route tests. It found eight defects; all are fixed in the same branch and
the scenarios were re-run on the fixed build.

## Setup

Five release builds of `pom` in one sealed container (no network interface
but loopback, `--network none`), so no running cluster was touched and
nothing left the machine. Each node had its own `POM_HOME`, gateway, UDP and
iroh ports, `--advertise-addr 127.0.0.1 --no-default-relays`, and
`POM_LOBBY_DIAL` naming the others' endpoint addresses (pkarr has no DHT to
reach in a sealed container).

| Node | Role in the run |
|---|---|
| prime | principal of the network under test |
| second | worker, promoted to secondary admin |
| worker | worker with delegated management, serving a model |
| visitor | visitor |
| xeno | a machine with its own network, which imports the card and later joins |

The model was a 27B IQ3_S GGUF deployed whole on the worker, decoding on
CPU at about 2.2 tokens/s, enough to keep a generation in flight for
minutes.

Limits of the bench: every address is loopback, so direct paths, relays and
NAT were not exercised; the lobby dials come from `POM_LOBBY_DIAL`, not
pkarr.

## Scenarios

| Scenario | Result |
|---|---|
| Rename the network, export its card, import it on xeno | Pass. Naming bumped the card to `seq` 2 everywhere; xeno lists "prime" with the principal's key as publisher. |
| Promote second, seen by the worker and the visitor | Pass. Roster `seq` 1 on every member within 20 s; second's shared database matched the principal's. On the fixed build, a later promotion reached the worker and xeno in the same second. |
| Demote second, seen by the worker | Pass after fixes 1, 2 and 6. |
| Principal offline: second admits xeno and bans the visitor, then bans xeno | Pass. The rows reached the principal about 45 s after it came back; the banned machines were told by the principal's lobby (the visitor at once, xeno 73 s after the principal started). |
| A ban drops the banned worker's pipeline at once | Pass after fixes 3 and 4: the client's stream ended 5 ms after the ban was answered, with "machine ... of the pipeline was removed from the network", and the worker heard of its ban 0.5 s later on its feed. |
| Old memberships show `rejoin_required` and re-join | Pass. A membership written the old way (a `trust.json`, no `authority.json`) is ended at load with `rejoin_required`; joining again needed no new approval. |
| Back up the principal, wipe it, restore it at first run | Pass after fix 8. Same node id, network id, name and connection key; the card went to `seq` 3; second reconnected at once, the worker after claiming the key it had missed (fix 8). The panel password is not in the backup: the restored node starts on the default password. |
| Administrators screenshots | Retaken in both locales (`docs/guides/images/*/administration.webp`). |

## Defects found and fixed

1. **A remote membership never reclaimed a rotated key.** The principal
   rotates the connection key when it bans a member. A worker that missed
   the rotation was refused by every admin's probe, and the reclaimer ran
   only for the own network. `spawn_removal_check` now adopts the grant the
   principal's `ClaimKey` answer carries (roster, card, settings and key,
   `membership::adopt_claimed_grant`). Seen live: "network connection key
   renewed from the principal" one second after start.
2. **A member's feed stayed on a secondary admin, or on a demoted one.** A
   feed opened on the secondary while the principal was away was never
   moved back, so the member got no settings; a demoted secondary kept
   serving feeds. A secondary's feed is now left for the principal as soon
   as the principal is in sight, and an admin that stops being one ends
   the feeds it serves. A refused feed waits 60 s (it waited 10 minutes for
   any refusal, meant for builds without the route), and the refusal's body
   is logged.
3. **A ban did not stop a generation in flight.** The principal refused
   the banned worker's callbacks at once, but the client's stream went on
   until a 30 s round timeout, three minutes later. Running generations are
   now registered with the machines of their plan, and settling a removal
   fails and cancels every one that runs through the removed machine
   (`gateway::stop_generations_through`).
4. **Every member-signed call was refused.** The control envelope check
   had been made to require an admin issuer, which refused the member's
   feed, entries, relay passes and member-status questions with 403
   "invalid control signature" - the reason the worker had no feed at all.
   The envelope proves who signed; each route judges the role. An issuer
   that is not an admin but carries a newer roster is asked for it first
   (`roster_behind`).
5. **Stale route rules.** `/api/ui/network/trust-anchor` and
   `/api/ui/network/trust-share` were still in the route table after their
   handlers were deleted; removed with their tests' paths.
6. **A promoted member ended its own membership.** The feed told a member
   that became an admin `removed`, and the member left the network. The feed
   now ends after the new roster with no `removed`, and a remote
   membership's admin asks no admin for a feed (it holds the shared
   database).
7. **A secondary admin of a remote network lost its role on restart.** The
   membership's context was built with the admitted role, so after a restart
   (or a re-join) the panel showed it as a member. The context's profile now
   reads the roster it holds (`registry::membership_profile`; a visitor is
   never raised).
8. **A key rotated while the member's feed was on a secondary never reached
   it.** Settings come from the principal only; the member, refused by the
   principal over its old key, bounced between the principal and the
   secondary every 30 s. A principal's 403 to the feed now runs the lobby
   claim at once (`membership::claim_from_principal`), and the member stays
   on the secondary's feed while the refusal stands. On the live bench the
   worker was restarted with this build, so its first claim came from the
   removal check at start; the feed-refusal path is covered by the code
   review and the membership tests, not by a live run of its own.

## Limitations kept

- The lobby dials the principal's key only. With the principal away, a
  machine cannot ask to join (`publisher_unreachable`), and a member banned
  by a secondary is refused by every admin at once but learns why only when
  the principal is back.
- Settings travel only from the principal; with it away the members keep
  the last copy (already an open item in `crates/node/src/backend/AGENTS.md`).

## Suites

After the fixes: node 2724 passed of 2725, the one failure
`prefix_reuse_lab::mid_prefill_transport_failure_does_not_corrupt_recurrent_session`,
the timing-dependent test already noted in `crates/node/src/backend/AGENTS.md`,
which passed alone with its module; frontend 1356 tests, tsc and the build.
