# Subsystem: payments (charging visitors)

A network may charge the visitors that use its models with prepaid credit.
Code: `crates/node/src/payments/` (the x402 prepaid credit core and
`runtime.rs`), `crates/node/src/backend/delegation.rs` (the member gateway),
`crates/node/src/home_statement.rs`. Spec:
`docs/superpowers/specs/2026-11-09-visitor-charging-design.md`.

## Settings

`NetworkSettings` (saved and fanned out like every network setting):

- Retired knobs (phase C3, 2026-11-15): `inference_access` and `entry_nodes`
  are deleted from `NetworkSettings` - the admin entry node is the only entry
  the product has. A `pom.json` that still carries them loads (serde ignores
  keys the node no longer has) and a new node never writes them; the deletion
  carries no compatibility bridge, by decision 5 of
  `docs/superpowers/specs/2026-11-14-admin-hub-routing-design.md`.
- `payments`: `{enabled, prices: {<model>: {in_micro_per_1k, out_micro_per_1k}}}`.
  A model without a price is free. Amounts are micro-credits (`1 = 1e-6`).

## Prices

A deployment's price is `RuntimeParams.pricing` (`{in_micro_per_1k,
out_micro_per_1k}`), set in the deploy inspector. It lives in each version, so
a price change forks a version and reactivating one brings its price back.
When a record is published (`deploy::lifecycle::publish_record`), the active
version's price is written into `payments.prices` for the model's label: on
the principal directly, from another admin through
`POST /api/internal/payments/price`. Absent leaves the network's price as it
is; zero and zero removes it. The network's price table, which every entry node
reads, can also be edited on the Payments screen.

## The member gateway

Every member that is not an admin hands `/v1/chat/completions`,
`/v1/completions`, `/v1/messages` and `/api/generate` (after its own API key
check, `member_layer`) to an admin entry node with `POST /v1/gateway/delegate`,
a signed peer call: a visitor and a worker alike (the `worker_delegation`
escape hatch is gone: a worker never plans for itself). An admin never
delegates - it is itself an entry node. Entry nodes are the admins the roster names that announce
`gateway/delegate-v1`, nearest by measured RTT; with none in sight the caller
gets `503 no_entry_node`, it does not plan for itself. The entry node accepts
only a signed caller its admission list
(`gateway::peer_role_is_attested`) attests - a visitor or a worker; an admin caller is refused
`409 plan_locally`. **A worker membership only serves**
(`docs/superpowers/specs/2026-12-01-need-to-know-workers-design.md`, 3.3):
a caller that may not consume (`gateway::peer_may_consume`: a visitor, a
worker while the network lets workers use the models
(`NetworkSettings.workers_consume`), or any member of an open network) is
refused `403 inference_needs_visitor`. The rest runs through the entry node's
own router marked `Delegated` and streams back. The caller's identity in the
audit is `visitor:<node>` or `worker-visitor:<node>`; the fee of a charging
network falls on whoever consumes, worker-visitors included.
The inference port refuses a visitor
(`403 visitor_must_use_gateway`), and visitors learn only the admin entry
nodes (`Network::set_visitor_view`, the default shape `payments::runtime::install`
sets once at startup): a `PeerList` to a visitor leaves the others out, a node
that is not an admin entry node neither announces to visitors nor answers their
`PeerRequest`, and a visitor's own table never holds a worker.

## Accounts

The account is the visitor's home network: `net:<home principal key>`, proven
by a home statement (compact token `<slug>-home-network/v1`, signed by the
home principal, naming the visitor's node key, checked against the caller's
transport key; `crate::home_statement`). A node that is its home network's
principal signs its own (a day). A member of a larger home network gets one
from its principal, valid a day: at home through
`POST /api/internal/home-statement`, while visiting through the home
principal's lobby (`LobbyRequest::HomeStatement`, found by its key through
pkarr). `spawn_keeper` checks every minute and asks when the statement is
missing or past half its life, and keeps it in `pom.db` (`home_statement`).
The principal issues one only to an admin of its chain or a worker it admitted
and did not ban since (`may_hold_statement`), so a banned member's last
statement runs out within a day: that is the most of its home network's credit
it can still spend.

The statement also travels with the admission request (`LobbyRequest::Admission.home`,
optional): the host records the account on the admission record
(`AdmissionRecord.account`), and an approval may grant it credit
(`AdmissionDecision.grant_micro`). An account otherwise opens on the first
request. The Payments screen lists each account's visitors from the admission
records.

## The gate

Before generation the entry node holds the worst case (prompt plus the
request's output limit at the model's price) - for every caller that consumes:
a visitor, and a worker while the network lets workers use the models
(`workers_consume`). Any other worker never reaches the gate: it is refused before
(`inference_needs_visitor`). Refusals answer in the vocabulary
of the route the client called (`delegation::speak`: OpenAI `error{message,type,code}`,
Anthropic `{type:"error",error:{type,message}}`, `/api/generate` `{error,code}`),
with the x402 `accepts` envelope (scheme `pom-credit`, `payTo` the principal)
and the account beside it: `402 payment_required` when the account cannot
cover the request, `503 payment_unavailable` when the book cannot be read,
`403 home_statement_required` without a statement. At the generation summary
the executed tokens are settled before the summary reaches the client, so the
answer carries `x_pom.payment {account, charged_micro, balance_micro}` (also
`payment` on `/api/generate`); the rest of the hold is released, and a failed
request releases it all. A settlement may take a balance below zero, which
blocks the next admission. On an entry node other than the principal,
`balance_micro` is what is left of its lease.

The principal holds the authoritative book and ledger (`x402_*` tables). Other
entry nodes admit against a lease the principal grants
(`/api/internal/payments/lease`, reserved on the principal's book) and report
settlements (`/api/internal/payments/settle`), which draw the lease down. A
lease runs ten minutes (`LEASE_SECS`): past it, once no request holds part of
it, the entry node takes what is left off its book and gives it back
(`/api/internal/payments/return`). The principal takes back a lease nobody
returned two minutes after that (`LEASE_GRACE_SECS`): an entry node that went
away or restarted. With the principal away, leases run down and requests are
refused. Leases live in memory on both sides; a restart of the principal drops
its reservations with them.

## The visitor's side

`/v1/models` lists each charged model's `pricing` (OpenRouter's `prompt` and
`completion` per token, in credits, plus the micro-credit figures). A Chat
request refused with 402 says the network's credit ran out and links to the
Credit page.


The visitor reads `x_pom.payment` at the end of each relayed answer
(`delegation::tap_payment`) and records it in `x402_spend` per host network:
the own network's principal for its own requests, the membership's principal
for a request delegated to a remote membership (spec 2026-11-28).
`/config/credit` (`apps/frontend/src/routes/MyCredit.tsx`) shows the balance,
the prices, what this machine spent, and asks for credit
(`POST /api/ui/payments/request` -> an entry node's `/v1/gateway/credit-request`
-> the principal's `x402_credit_requests`). The admin approves (a grant) or
declines it on the Payments screen.

## Answer stamps

A network whose principal turns on `metering.visitor_attestations` (the
metering panel's "Let visitors check their answers", independent of
`enabled`) stamps every answer an admin entry node gives a visitor
(`crate::attestation`, spec `2026-12-28-visitor-verification-design.md`).
The card carries the flag as `attestations`, signed apart
(`flags_signature`) so earlier nodes still verify the card.

- `delegation::delegate_route` scopes a `StampAsk` naming the caller; the
  gateway's `MeterCollect` sends `attest: true` in the release or rewind,
  the head answers its sequence and prompt length, each hop its wire
  formats, the last stage its sampler.
- At the end of the turn `stamp::mint` signs
  `{net, entry, entry_key, visitor, rid, t, model{label, identity}, engine,
  tokens, sampling, stages}` (digests of the material) with the node key and
  keeps the material in `answer_material`; the answer carries it as
  `x_pom.stamp` (OpenAI and Anthropic, streaming and blocking). A turn whose
  head reported no sequence carries no stamp.
- `POST /v1/gateway/attestation {rid}` (signed peer call, through the tunnel
  too) answers `{material}` only to the visitor the stamp names; anything
  else is `404 unknown_answer`. Material is kept for the metering retention
  (7-day periods while metering is off).
- The visitor keeps each stamp naming it, with up to 512 KiB of the text it
  relayed, in `answer_stamps` for 30 days.

## Checking answers

A visitor opts in per network (`RemoteMembership.verify_answers`, the
lobby's "Check this network's answers with my own models", on by default
when the card has `attestations`; changed live on the network's page through
`PUT /api/ui/memberships/{id}`). Nothing about it is sent to the network.
`attestation::visitor_job` (started in `main.rs`) runs every 30 s:

- **Asking.** Per network, the next ask is an exponential gap of mean
  `86400 / asks_per_day` (`DEFAULT_ASKS_PER_DAY` 12, `0` asks nothing), a
  stamp picked uniformly among those not yet asked. A machine that does not
  check still asks (decoys, outcome `asked`), so the entry node cannot tell
  who checks. The ask is `POST /v1/gateway/attestation {rid}` to the stamping
  entry node (the own network through `control_post_json`, a membership
  through its admin entry nodes); a `404` is `missing` at once, no answer is
  retried every 300 s and is `missing` after `ASK_DEADLINE_SECS` (one hour).
- **The material.** It must match the stamp's digests, else `tampered`; a
  match is queued in `answer_stamps.material`.
- **The check.** One at a time, only while this machine serves no turn
  (`loads` of its own id is 0). The model is found in the local catalog by
  the stamp's identity (a `pom:` id, else the sha256 of the file named like
  the label); without it, an unsupported sampler (DRY, logit bias), a backend
  with no `CALIBRATED` entry (today CPU has every mode, CUDA all but a
  greedy answer whose pipeline crossed an f8 or i4 wire) or a plugin engine
  the outcome is `cannot`. The
  re-run is `attestation::rerun` (teacher forced, the stages' wire formats),
  then the received visible text must be contained in the detokenized output
  (whitespace removed; up to 16 characters may be missing only at the end,
  the final token the head never fed back); tool-call arguments and the
  prompt are not bound. The verdict is `pass` or `fail` (`certain` greedy,
  `likely` sampled).
- **Status** (`visitor_job::status`, last 7 days of outcomes): `failing` on a
  `missing`, a `tampered`, a greedy fail or 3 sampled fails; `suspicious` on
  fewer sampled fails; otherwise `verified`, `cannot_check_here`,
  `not_checked_yet`, or `not_checked_here` while off. A `missing` or a fail
  writes the timeline kinds `verification_missing` / `verification_failed`
  (bell notices) and a lone sampled fail `verification_suspicious`.
- `GET /api/ui/memberships/{id}/verification` (LocalOnly): `{network_id,
  attestations, verify_answers, asks_per_day, status, last_check_at, counts,
  checks}` (the last 50 asked, each with its outcome and detail: misses,
  positions, z, re-run time, model identity). `GET
  /api/ui/memberships/verification-work`: `{queued, running,
  checks_last_day, rerun_ms_last_day}`, the card on My Machine.

## Reporting a failed check

There is no dispute and no refund: a failed check is reported to the
network's principal, which runs it again by hand before blocking a machine
(spec 6, `attestation::reports`).

- **The visitor** (`visitor_job::report_failures`, on the same 30 s tick):
  every `fail`, `tampered` or `missing` outcome, a sampled fail included, not
  yet reported. `visitor::set_outcome` keeps the material of a fail or a
  tampered answer for it. The report is `POST /v1/gateway/answer-report
  {stamp, outcome, detail, received, material?}`, signed, to the principal
  only (the own network's, or the membership's roster principal among its
  live peers), every 300 s while it is out of sight, within the stamps' 30
  days. A `2xx` sets `answer_stamps.reported_at`; a `4xx` sets it with the
  refusal's `reason` in `report_note` and the report is not sent again;
  either way the material goes. The check rows of
  `/api/ui/memberships/{id}/verification` carry `reported_at` and
  `report_note`.
- **The principal** (`reports::report_route`, `403 not_the_principal`
  elsewhere) keeps a report (`answer_reports` in `pom.db`) only when the stamp
  opens (`400 bad_stamp`), names the caller (`403 not_your_answer`), is of
  this network (`404 other_network`), was signed by a key the roster names
  as an admin (`403 not_an_admin_stamp`, so a visitor cannot forge one) and
  is a reported outcome (`400 unknown_outcome`). The material is kept only
  when it matches the stamp; the received text is capped at
  `stamp::RECEIVED_CAP`. One report per answer (`{kept: false}` for a repeat);
  a new one writes the timeline kind `answer_reported` (a bell notice).
  Reports are pruned after 30 days.
- **Which machines ran it.** The entry node keeps the plan's steps (node id
  and layers, `stamp::RouteStep`) beside the material it stamps
  (`answer_material.route`), never handed to the visitor.
- `GET /api/ui/answer-reports` (LocalOnly): `{principal, attestations,
  reports}`, newest first, at most 200, each with the visitor and the
  stamping entry node (ids and the names `node_names` knows), the model, the
  visitor's outcome and detail, `can_rerun` (the report or this node holds
  the material), `running`, `route` (null when another admin stamped it) and
  `rerun {outcome, detail, at}`. Off the principal: `principal: false` and
  no reports.
- `POST /api/ui/answer-reports/:rid/rerun` (LocalOnly, principal): `202`,
  the check (`visitor_job::verify`, the visitor's own code) runs in the
  background in this machine's one check slot (`409 check_running` while
  another runs, `409 no_material`, `404 unknown_report`); the outcome is
  `confirmed` (a fail or tampered here too), `not_confirmed` (passes here) or
  `cannot`. The Participants screen lists the reports
  (`components/AnswerReportsPanel.tsx`); blocking a machine stays its own
  action.

## Routes

- `GET /api/ui/payments` (principal): switch, prices, accounts with their
  visitors, credit requests, income by cycle, visitors that would be cut off
  (`cut_off`), last 200 ledger rows.
- `POST /api/ui/payments/grant` (principal): `{account, amount_micro, note?}`.
- `POST /api/ui/payments/decide` (principal): `{id, decision: approve|decline, amount_micro?}`.
- `GET /api/ui/payments/balance`, `POST /api/ui/payments/request` (local, a visitor's own).
- Between nodes: `/v1/gateway/{delegate,balance,credit-request}` (a member to
  an entry node), `/api/internal/payments/{lease,settle,balance,price,credit-request}`
  (a member to the principal; also `return`), `/api/internal/home-statement` (a member to its
  home principal).

The admin screen is `/config/payments` (`apps/frontend/src/routes/Payments.tsx`).

## Compatibility (for the release notes)

- Visitors announce `gateway/client-v1`. A visitor of an earlier release does
  not delegate, and since phase A of the admin-hub routing nothing lets it
  plan for itself: it is cut off in every access mode; the Payments screen
  lists such visitors in sight and asks twice before turning charging on.
- Everything else is additive: optional fields on network settings, the
  admission request and record, `RuntimeParams.pricing`, `GenSummary` and
  `/v1/models` (`pricing`); new tables and routes. The flip of the visitor
  default to the admin-hub shape is the dated behavior change of this release
  (`docs/superpowers/specs/2026-11-14-admin-hub-routing-design.md`, section 9):
  the old `direct`-mode visitor-to-worker path is gone, so an older visitor
  that cannot delegate no longer gets remote inference on a newer network.
- Phase B of the same design: **workers delegate to an admin entry node**.
  The `worker_delegation` escape hatch (refinement 8.4) was removed with the
  need-to-know workers line, which also made consuming a right of its own: a
  worker uses the models only while the network turns on `workers_consume`,
  and then the
  charging gate holds it like a visitor. No compatibility with earlier builds
  (that line's section 6).

## Income beside payouts

A settlement whose request was metered names the bundle and cycle in the
ledger row's detail (`{"bundle","cycle"}`). On the plugin engine path the
gateway holds the engine's final summary until the stages' receipts are in, so
with metering on the answer's end waits for that round. `GET /api/ui/payments` returns
`cycles`: income per cycle and per account, beside the local metering
plugin's `rpc.overview` for that cycle (statements' payouts once closed,
`null` amounts while open, `null` without the plugin), and the income
charged with metering off. Payouts are in the metering ledger's units, not
credits.

## Limits

- Renewing a member's statement while it visits needs the home principal
  reachable through pkarr; offline, the statement runs out after a day.
- Funding is the admin's (grants, approved credit requests); a payment
  provider (`pom-plugin-x402`) is later work.
