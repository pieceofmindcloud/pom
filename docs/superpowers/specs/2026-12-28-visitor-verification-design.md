# Visitors verify their own answers

Date: 2026-12-28 - Status: draft for iteration (revision 2: the check is of
the tokens, the material is asked for at random, after the operator's
answers on the open questions; the ask budget, hidden reasoning and the
deadline decided since)

## Problem

A visitor pays a network for inference and has no way to know what it got.
GPU work metering (`2026-11-08-gpu-work-metering-design.md`) protects the
network's admin from its workers: receipts, link digests, TOPLOC proofs,
challenges and sampled re-execution. Nothing protects the visitor from the
network. An admin can serve a smaller model, a coarser quantization or a
model with skipped layers under the name it advertises and charge the
advertised price, and the visitor cannot tell.

Validators (`2026-11-10-validators-design.md`) do not close this gap: the
admin admits them, they work for the admin and they check the workers. They
also show visitors' prompts to more strangers.

A visitor that holds the same model can check its own answers. It already
runs POM, so it has the engine and the re-execution code
(`backend/metering_verify.rs`). What it lacks is the exact token sequence the
network ran, the sampling the network applied and the pipeline's lossy
boundaries, with the network bound to them.

### Why a proof of hidden states is not enough

The first revision checked the last stage's TOPLOC proof. A TOPLOC proof shows
that hidden states belong to a model **for a given token sequence**; it does
not show that the tokens came from that model. A network could generate the
answer with a cheap model, then run one teacher-forced pass of the real model
over those tokens and hand a proof that passes. That pass costs a prefill,
far less than generating. The check must therefore be of the **tokens**: each
output token must be what the real model, under the sampling the network
applied, would have produced.

## Decisions taken

- A visitor checks **its own requests only**, on its own machine, with its own
  copy of the model. Nothing it checks leaves its machine; a third party may
  not check for it.
- The check is **token consistency**: the visitor re-runs prompt and answer
  through the model, teacher-forced, and checks every output token against
  the distribution the model gives at that position, under the effective
  sampling parameters. Greedy decoding is checked exactly (with a tolerance
  for near ties); sampled decoding statistically.
- **Every answer carries a small signed stamp** from the admin entry node,
  binding the network at answer time to the model, the token sequence and the
  sampling. The full material is **asked for at random, later**: the network
  learns which answers are checked only after the tokens are fixed, too late
  to change anything, and must answer for any answer within the retention.
- A failed check is **reported** to the network's principal, which can run
  the same check on its own machine before acting. **Nothing is refunded and
  nobody is removed by itself**: banning a worker stays the principal's act,
  and a visitor that does not trust the network leaves it.
- **The admin opts in, and visitors see it before and after joining.** It is
  off until the principal turns it on. Once on, the network's signed card
  says so, so a visitor sees it on the Networks screen, in the network's side
  panel and in its lobby before joining, and on the joined network's page
  after. **No report** goes on the card or to the directory.
- llama.cpp only, as long as plugin engines are not re-executed
  (`metering.verify_plugin_engines` off).

## Goals

- A network that substitutes the model, its quantization or its layers is
  caught on any answer a visitor checks, and cannot tell in time which answers
  those are.
- An honest network is never reported: tolerances are calibrated per backend
  and per sampling mode.
- A failed check is evidence a re-run can confirm without trusting the
  visitor.
- Nothing on the hot path beyond a hash and a signature per answer, and
  nothing at all for a network or visitor that does not take part.

## Non-goals

- Checking work the visitor did not request, or letting another party check
  for it.
- A public reputation of networks, and arbitration outside the network.
- Plugin engines (Strata), tensor-parallel deployments and models the visitor
  does not hold whole.
- Prompt privacy from the network's workers (validators phases B and C).

## Threat model

| Threat | Who | Covered by |
|---|---|---|
| Serving another model, a coarser quantization or skipped layers under the advertised name | the network | the token check against the visitor's own re-run (5) |
| Generating with a cheap model and proving the real one on the same tokens | the network | the check is of the tokens, not of a proof (Problem) |
| Answering honestly only the requests that will be checked | the network | the stamp fixes the claim at answer time; the material is asked for later and at random (3) |
| Knowing in advance which visitors can check | the network | a visitor's model inventory reaches no other node (prerequisite, 7) |
| Handing material that does not match what was answered | the network | the material must match the stamp's digests and decode to the text received (5) |
| Refusing or losing the material | the network | a stamp without material within the retention is a failed check (3) |
| Reporting a failure that did not happen, to get a worker banned | a visitor | a report needs a stamp an admin of the network signed for that visitor, and the principal runs the check itself before acting (6) |
| Replaying a stamp into another network or request | anyone | network, entry node, visitor node and request id in the signed claims |

## Design

### 1. Who takes part

- **Opt-in by the admin.** A network offers it only once its principal turns
  on `NetworkSettings.metering.visitor_attestations` (default off; it does
  not need metering itself, it sits in that block because it shares its
  retention). The switch is in Network settings, in the metering panel, with
  what it commits the network to: a stamp on every answer, the material kept
  for the retention, one hour to produce it when asked, and visitors'
  reports of failed checks. Turning it off stops new stamps; answers already stamped stay
  answerable until they leave the retention.
- **Visible to visitors.** The network's signed card carries
  `attestations: true` (an optional field, re-signed by `refresh_card` when
  the setting changes like any other card field), so whoever reads the card
  sees it:
  - before joining: the Networks screen marks the network (in its row and in
    its side panel, beside the listing and admission marks), and its lobby
    says it in the request panel;
  - after joining: the joined network's page
    (`GET /api/ui/memberships/{id}/network`) and the Credit page say it,
    beside this machine's own checks of that network.
  The card carries the flag only: no count of checks or reports.
- An entry node that can stamp answers announces `gateway/attestation-v1`.
- A visitor node that supports the feature asks for a stamp on **every**
  delegated request to a network that offers them, whether or not it holds
  the model.

### 2. The stamp

A compact token signed with the entry node's key
(`metering_core::token::sign`, header `<slug>-answer-stamp/v1`), so it cannot
pass for a receipt, a bundle or a statement. It rides on `x_pom.stamp` of the
answer's last event (blocking: the body's `x_pom`), a few hundred bytes.
Claims:

| Field | Meaning |
|---|---|
| `net` | network id |
| `entry` | the entry node that signs |
| `visitor` | the visitor node the answer is for (its transport key) |
| `rid` | request id, the one the audit and the payment use |
| `t` | time the generation ended |
| `model` | the model's label and the digest of the whole GGUF the pipeline's slices come from (`pom_id`) |
| `engine` | `llama.cpp` and the build the head reported |
| `tokens` | SHA-256 of the token ids, prompt then output (`receipt::tokens_digest`) |
| `sampling` | SHA-256 of the effective sampling parameters (4) |
| `stages` | SHA-256 of the pipeline description (4) |
| `charged_micro` | what the request was charged, when the network charges |

The visitor's node reads the stamp the way `delegation::tap_payment` reads the
payment, keeps it in `pom.db` (`answer_stamps`, for the retention) with the
text it received, and strips it from what reaches the client.

### 3. The material, asked for at random

- When the visitor decides to check an answer, its node asks an entry node of
  that network for the material: `POST /v1/gateway/attestation {rid}`, a
  signed peer call. It may ask at any time within the retention, so the
  network cannot tie the question to the answer's moment.
- The entry node keeps, for every stamped answer, the material for the
  metering retention (`retain_cycles` closed cycles beside the current one;
  with metering off, the same count of 7-day periods). A secondary entry node
  that did not stamp the answer asks the admins' shared database, where every
  entry node writes it.
- The material: the token ids (prompt and output), the effective sampling
  parameters, the pipeline description, the cached prefix length.
- **An entry node that does not answer within one hour, or answers that the
  request is unknown, while the stamp is inside the retention, fails the
  check** (`missing`): the stamp proves the answer existed and what it
  claimed. The visitor's node retries through any entry node of the network
  during that hour; a network whose entry nodes are all away for longer gets
  failed checks, which reach its principal as reports (6).
- The visitor's node works from a **daily budget of asks per network**, set
  by its operator on the membership's page, plus any stamp the operator picks
  by hand. The load on both sides stays bounded whatever the request volume.
  Three rules keep the asks from telling a network anything it could act on:
  - **Which answer: uniform over the retention.** Each ask picks a stamp
    uniformly among every stamp of that network still inside the retention,
    not mostly recent ones; otherwise a network could serve honestly at
    first and cheat once an answer has aged out of the likely picks.
  - **When: independent of the answer.** Asks are spread at random
    intervals over the day (exponentially distributed gaps around the
    budget's rate), with no link to when an answer arrived; a stamp picked
    by hand waits a random delay before its ask goes out.
  - **Who: every visitor asks.** The budget defaults to a non-zero value
    (`DEFAULT_ASKS_PER_DAY`, to be set by the calibration of the load) on
    every visitor node of a network that offers attestations, whether or
    not it holds the model or will ever check. Asks for answers it does not
    check are made like the others and their material is dropped. Were the
    default zero, only operators who hold the model and care would ask,
    which marks exactly the visitors able to check. The operator may lower
    the budget, raise it or turn it off; the membership's page says that
    turning it off leaves this machine's answers unchecked and its asks
    missing from the cover the other visitors give each other.

### 4. What the material describes

- **Sampling:** everything the sampler applied, as the head ran it:
  temperature, top-k, top-p, min-p, repetition, presence and frequency
  penalties, DRY, the seed, the grammar or tool-call constraint, the logit
  bias. The deployment's defaults merged with the request's values, so the
  visitor checks what ran, not what it asked; a value it did not ask for that
  changes the distribution is shown to the operator.
- **Pipeline:** the ordered `{end_layer, wire_in, wire_out}` of each
  boundary, with no node id, so a lossy pipeline (f8, i4) can be reproduced
  as it ran.
- **Speculation:** whether draft tokens were verified (MTP, lookup). Accepted
  draft tokens are the target model's own choices (exactly, under greedy), so
  the check applies to them unchanged.

### 5. The visitor's check

- **Whether:** only once the operator turned checking on for that
  membership (11, "Opting in"). Asking for material (3) does not depend on
  it.
- **When:** as a background job while the machine is idle, never in the
  request's path.
- **What it needs:** the whole model with the stamp's digest in its catalog,
  and calibrated tolerances for its backend and the answer's sampling mode.
  Without them the answer is kept as `cannot`.
- **Binding:** the material must match the stamp's three digests, the output
  token ids must decode to exactly the text it received (content, reasoning
  and tool calls as rendered), and the prompt token ids must equal its own
  rendering of its request with the model's template (the same POM code). A
  mismatch fails the check (`tampered`).
- **Hidden reasoning:** an answer whose route did not return the model's
  reasoning to the visitor is stamped as usual, but its output tokens cannot
  be matched to the text received, so its check is `cannot`, and the screen
  says why. The network stays checkable on every answer that returns its
  reasoning.
- **Re-run:** one teacher-forced pass of the token sequence through the
  pipeline's ranges in order, encoding and decoding each boundary with its
  wire format (`wire::decode(wire::encode ..)`, as metering's re-execution
  does), reading the logits at every output position.
- **The token test:** at each output position, the sampler chain is rebuilt
  from the effective parameters over the visitor's logits:
  - greedy (temperature 0): the emitted token must be the top one, or within
    a calibrated margin of it (near ties flip across hardware and lossy
    links);
  - sampled: the emitted token must lie in the set the sampler could draw
    from (top-k, top-p, min-p, the grammar), with a calibrated margin; and
    over the whole answer, the emitted tokens' log-likelihood under the
    visitor's distribution must stay within calibrated bounds of what honest
    sampling gives.
- **Outcomes:** `pass`, `fail` (tokens outside the tolerances), `tampered`,
  `missing` (3), `cannot`.
- **Strength:** a greedy result is `certain`; a sampled one is `likely`,
  since one sampled failure can be noise. Each result carries its strength.
- **Where it shows** and how a failure reaches the operator: section 11.

### 6. Reports

Revised on 2026-12-29: the operator chose reports over disputes. There is no
dispute token, no upheld or refuted record and no refund flow; a web of trust
that rates networks is left for later (Out of scope).

- A `fail`, `tampered` or `missing` outcome (a sampled failure included) is
  **reported** to the network's principal: the stamp, the visitor's outcome
  and its detail, the text received and, when it came, the material
  (`POST /v1/gateway/answer-report`, a signed peer call). The visitor's node
  sends it once the principal is in sight, again every few minutes until
  then, within the stamps' 30 days. The principal's refusal is kept and the
  report is not sent again.
- The principal keeps a report only for a stamp that opens, that an admin of
  the network signed (the roster names its key), for the machine that calls
  and of this network; the material is kept only when it matches the stamp.
  So a visitor can report only answers it got, once each. Each new report
  rings the principal's bell (`answer_reported`).
- On the principal's **Participants** screen the reports are listed with the
  visitor, the model, what the visitor's check found and, when the
  principal's own node stamped the answer, **the machines that ran it** and
  their layers (kept beside the material, never handed to the visitor). "Run
  again here" runs the same check on the principal's machine, which holds the
  model as for metering: **confirmed** (it fails here too), **passes here**
  or **not checkable here**. A confirmed report is the operator's reason to
  block a machine from the same screen; nothing does it by itself.
- A report never blocks the visitor's requests, and the visitor is told only
  that its report was taken or refused.
- A `missing` report carries no material: the principal can run it only
  when it stamped the answer and still keeps the material.

### 7. Prerequisite: a visitor's models stay private

A network that knows which visitors hold its models can answer them honestly
and cheat the others. Today an admin's cluster catalog
(`webui/cluster.rs`, `cluster_models`) asks every peer it sees for
`/api/ui/models`, and a visitor does not refuse that route
(`webui::VISITOR_REFUSES` covers loading and receiving models only). Before
phase 2, a visitor answers no catalog, model metadata or download route to any
other node, with a route test (`gateway::testkit`) per route; its announce
already carries no inventory.

### 8. Calibration

The tolerances need their own runs, per engine, per backend (CUDA, CPU,
Metal, ROCm) and per wire format:

- honest answers re-run on other hardware: how often greedy tokens fall
  inside the margin of the top one, and the spread of sampled answers'
  log-likelihood;
- dishonest answers: the same prompts generated by a smaller model of the same
  family, a coarser quantization, skipped layers, and the real model with
  other sampling than claimed.

A backend or sampling mode without calibrated tolerances gets `cannot`, never
`fail`. The run records which substitutions each mode catches: greedy is
expected to catch all of them, sampled decoding only with enough output
tokens.

### 9. Costs

- **Hot path:** the entry node hashes the token ids, the sampling and the
  pipeline and signs one token per answer. No new proof, no change on the
  workers.
- **Storage:** the material of every stamped answer for the retention, on the
  entry nodes (about 4 bytes per token plus a few hundred bytes); the stamps
  and received text on the visitor.
- **Visitor:** one teacher-forced pass per checked answer, off the request's
  path; a CPU is enough for the models the metering calibration covered.

### 10. What a check does not prove

- Which machines did the work, or how it was split: the visitor learns cut
  points and formats, never node ids.
- That a sampled answer used the claimed seed: sampled checks are
  statistical, so a short sampled answer may pass with a substitute model. The
  calibration says how many tokens a mode needs.
- The cached prefix of this request: it was computed in an earlier request,
  checked through that request's own stamp, and the later positions depend on
  it.

### 11. What the visitor sees

The visitor's node keeps every stamp, ask and check in `pom.db`
(`answer_stamps`, `answer_checks`) for the retention, and shows them where
the operator already looks at a network.

**On each joined network's page** (`routes/JoinedNetwork.tsx`), a
Verification section:

- the switch "Check this network's answers on this machine" (Opting in,
  below);
- the network's status, with the date of the last check:
  - `verified`: the recent checks passed;
  - `not checked here`: checking is off on this machine;
  - `not checked yet`: checking is on and no check has run;
  - `cannot check here`: this machine lacks the model or calibrated
    tolerances for its backend;
  - `failing` (rose): a greedy failure, a `tampered` or `missing` result, or
    sampled failures past the calibrated threshold within the window;
  - `suspicious` (amber): sampled failures under that threshold;
- counts: answers stamped, asks made (checked and decoy), checks run, and
  each outcome;
- the daily ask budget, editable, with the warning about turning it off
  (3);
- the checks, newest first: time, model, outcome and strength, and the
  report's state (reported to the principal, waiting for it, refused).
  Opening one shows the
  model digest it ran, the output tokens checked, the time the re-run took
  and, for a failure, each failing position: the token the network sent,
  the token the model gives there and the sent token's probability. Decoy
  asks are listed as "asked, not checked", so the operator sees the budget
  at work; no other node sees any of this.

**On the Credit page**, one line per network: its status, the last check and
the passed and failed counts, linking to that section.

**On My Machine**, a Verification card: the checks queued and running, and
the time spent re-running in the last day, so the operator sees what the work
costs this machine.

**How a misbehaving network is reported.** The node tells the operator and
sends the report to the principal (6); it changes nothing else. Requests to that network keep
running, and leaving it or stopping using it stays the operator's decision.

| Event | What the operator gets |
|---|---|
| A check turns the network `failing` | A bell notice naming the network and the model, with "Open the check"; an entry in the network's timeline (`network_journal`, kind `verification_failed`); the rose status on the network's page, its row on the Networks screen and the top bar's networks menu |
| `missing`: the material did not come within an hour | The same, worded as "the network did not answer", apart from a wrong answer |
| A check turns the network `suspicious` | The amber status and a timeline entry; no bell notice |
| A visitor reports a failed check (on the principal) | A bell notice and a timeline entry (`answer_reported`), and the report on the Participants screen |
| Checks pass | Nothing beyond the counts and the green status: the bell stays quiet |

The notices are network notices (`GET /api/ui/memberships/notices`, new
kinds in `NOTICE_KINDS`), so they reach the bell like a network's other
notices and are dismissed the same way.

**Opting in.** Two settings of a membership, kept apart:

- **Asking for material** (3) is on by default for every visitor of a
  network that offers attestations. It is the cover that hides who checks,
  costs almost nothing, and is not asked at join.
- **Checking answers on this machine** is the visitor's opt-in: it re-runs
  answers, so it takes compute time and needs the model on disk. Off by
  default.

At join, when the network's card carries `attestations: true`, the lobby's
request panel (`components/LobbyChat.tsx`) shows the checkbox "Check this
network's answers on this machine", off, with a note that it needs the
model's file and some compute time while the machine is idle; when this
machine holds none of the network's models, the note says checking starts
once one is downloaded. **The choice is never sent to the network**: unlike
the delegation checkbox (`admin_delegated`), it is not part of the admission
request. It is kept as a local setting of the membership
(`Membership.verify_answers`, in `pom.json` `memberships.remote`, read with
a default of off), applied when the join completes.

During the membership, no rejoin is needed: the switch and the daily ask
budget on the joined network's Verification section save through
`PUT /api/ui/memberships/{id}`, the route that already changes a
membership's quotas and delegation, and apply at once.

- Turning checking off stops new re-runs; checks already recorded and
  reports already sent stay.
- Turning it on starts checking the stamps still inside the retention, so
  recent answers are covered too.
- A network that turns attestations on after the visitor joined brings a bell
  notice saying so, with "Check its answers on this machine", which opens
  that switch. Until then the node only asks, as cover.
- Turning asking off is possible too, with the warning of 3.

## Compatibility

Additive only: an optional setting in `NetworkSettings.metering`, an
optional `attestations` field on the network card (an earlier node reads
the card without it), an optional `x_pom.stamp` field, an optional
`verify_answers` on a saved membership (read as off when absent), new routes
and new tables on both sides. An entry node that does not stamp answers
as today; a visitor that does not ask ignores the field. Closing the catalog
routes to other nodes on a visitor (7) changes what an admin's cluster catalog
shows: visitors' models leave it, which no screen relies on (the deploy survey
already leaves visitors out).

## Phases

1. **Privacy of the visitor's models** (7), with route tests.
2. **Stamps:** the setting and its switch in the metering panel, the card's
   `attestations` flag and its marks on the Networks screen, the side panel,
   the lobby, the joined network's page and the Credit page, the capability,
   the signed stamp on every answer,
   the material kept by the entry node that stamped, the
   attestation route, storage on the visitor.
3. **Calibration** of the token test (8), CUDA and CPU first.
4. **The visitor's check:** the local job, the random asks per membership,
   the opt-in (the lobby's checkbox, `Membership.verify_answers`, the switch
   saved live), the Verification section of the joined network's page, the Credit page's
   lines, the My Machine card, the statuses on the Networks screen and the
   networks menu (11).
5. **Reports:** the report route, the principal's list on the Participants
   screen with the machines that ran each answer, its re-run, the bell
   notice (6, 11).
6. **More backends:** Metal and ROCm calibration.

## Decided after revision 2

- The asks follow a daily budget per network, spread at random (3).
- An answer with hidden reasoning is stamped and checked as `cannot` (5).
- An entry node has one hour to produce the material before the check is
  `missing` (3).
- Asks pick a stamp uniformly over the retention, go out at random times
  independent of the answers, and every visitor node asks by default,
  whether or not it can check (3).
- The admin opts in, and visitors see it before and after joining through
  the network's signed card; no report is shown (1).
- Checking is the visitor's opt-in, offered at join in the lobby, never sent
  to the network and changed at any time on the joined network's page
  without rejoining; asking for material stays on by default as cover (11).
- Results live on each joined network's page, with a line per network on the
  Credit page and a card on My Machine; a misbehaving network is reported by
  notice, timeline and status only, and requests keep running (11).
- A failed check is a report to the principal, not a dispute: the principal
  runs it again by hand before banning a worker, nothing is refunded, and a
  visitor that does not trust the network leaves (6). Decided 2026-12-29.

## Implementation notes

Decided while building it (plan `2026-12-29-visitor-verification.md`):

- The material stays on the entry node that stamped (`pom.db`
  `answer_material`) and the visitor asks the node the stamp names: the
  admins' shared database would carry every answer's tokens to every admin
  each second.
- The sampler is the deployment's, reported by the last stage; POM applies
  no request sampling knobs.
- With metering off, the head keeps only the token sequence of a stamped
  session, and signs no receipt.
- The card's flag is signed apart from the card (`flags_signature`), so an
  earlier node verifies the card and drops the flag.
- There is no capability: a missing stamp says the entry node does not stamp.
- The stamp's `entry` is the node id of its key; the visitor keeps only
  stamps naming it.
- Text binding is a containment of the received visible text, whitespace
  removed, in the detokenized output. Up to 16 characters may be missing,
  only at the end: the final generated token is never fed back to the head,
  so it is not in the sequence. Tool-call arguments and the rendered prompt
  are not bound.
- The check runs only while this machine serves no turn, one at a time; the
  model is found in the local catalog by the stamp's identity (a `pom:` id,
  else the sha256 of a file named like the label).
- Outcomes live on the visitor's `answer_stamps` row; the queued material is
  cleared once an outcome is set.
- Reports go to the principal only, which owns the network and its bans; the
  visitor waits for the principal to be in sight rather than leave a report
  with a secondary admin. The machines that ran an answer are kept on the
  entry node that stamped it (`answer_material.route`), so the principal
  names them only for the answers it stamped itself.

## Open questions

None at the moment.

## Out of scope

Disputes (a signed claim the principal upholds or refutes), refunds of any
kind, removing a machine on a report by itself, a public record of reports
and a reputation of networks (a web of trust is planned apart), arbitration
outside the network, checks by a third party, plugin engines, tensor-parallel deployments,
prompt privacy from workers and paying anyone for checks.
