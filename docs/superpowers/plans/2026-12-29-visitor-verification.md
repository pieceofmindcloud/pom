# Visitor verification - implementation plan

Spec: `docs/superpowers/specs/2026-12-28-visitor-verification-design.md`.
Files and lines are from 2026-12-29; check them before relying on them.

## Choices made while reading the code

These refine the spec where the code made the spec's first guess costly or
wrong. Each is recorded in the spec's "Implementation notes".

1. **Material stays on the stamping entry node** (`pom.db`
   `answer_material`), and the visitor asks that node, named by the stamp's
   `entry`. The spec had it in the admins' shared database: that database
   syncs every row to every admin each second, and every answer's tokens
   would ride that sync. An entry node that is away past the deadline makes
   the check `missing`, as the spec says for any unanswered ask.
2. **Sampling is the deployment's.** POM applies the sampler the deployment
   was loaded with (`runtime::NodeConfig`), never the request's knobs. The
   last stage reports its sampler in the lifecycle answer (`attest_sampling`).
3. **The head keeps the token sequence with metering off.** The head's meter
   table (`infer_server/meter.rs`) opens a tokens-only meter when the
   session's network stamps answers: no link digests, no proofs, only the
   sequence and the wire formats.
4. **The stamp stays in the answer** (`x_pom.stamp`), like `x_pom.payment`;
   it is a signed token with no secret in it.
5. **Text binding is a normalized containment**: the visible text the
   visitor received (content, reasoning, tool call arguments), whitespace
   removed, must appear in the detokenized output with whitespace removed.
6. **The card flag has its own signature** (`flags_signature`, over the
   card's signature and the flag), so a node built before it verifies the
   card as before and drops the flag.
7. **No capability.** An entry node or a head built before stamps answers
   without one, and a missing stamp tells the visitor the same.
8. **The stamp's `entry` is derived from its key**, so a visitor checks one
   against the other with nothing else; the visitor keeps a stamp only when
   it names this machine as `visitor`.

## Phase 1 - privacy of the visitor's models (done, `80ed1733`)

- [x] `webui::VISITOR_PRIVATE` and the `visitor_private` refusal in
  `gateway/state.rs`; `cluster_models` asks no visitor; tests.

## Phase 2 - stamps

- [x] 2.1 `metering_core::settings::MeteringSettings.visitor_attestations`
  (serde default false) and the switch in `MeteringPanel.tsx`.
- [x] 2.2 Card: `NetworkCard.attestations` + `flags_signature`,
  `CardFields.attestations`, verify, `refresh_card`; tests for an old card,
  a flagged card and a forged flag.
- [x] 2.3 Dropped: a capability `gateway/attestation-v1` adds nothing. An
  entry node or head built before stamps answers without one, and a missing
  stamp tells the visitor the same.
- [x] 2.4 Head: tokens-only meters (`MeterTable::open` when
  `crate::attestation::stamps_on(network)`), `close` returns the sequence
  without a receipt; lifecycle answers carry `attest_tokens`,
  `attest_wire` and, on the last stage, `attest_sampling` when the body says
  `attest: true`; the head also reports `attest_prompt_len`.
- [x] 2.5 Gateway: `MeterCollect` without a ticket (`attest` only); at the
  end of a turn, `crate::attestation::stamp` signs the stamp, stores the
  material and sets `GenSummary.stamp`; `x_pom.stamp` in the four answer
  shapes (OpenAI and Anthropic, streaming and blocking).
- [x] 2.6 `POST /v1/gateway/attestation {rid}`: the stamping entry node
  answers the material to the visitor the stamp names, signed peer call.
- [x] 2.7 Visitor: `delegation::tap_payment` also keeps the stamp and the
  received text (capped) in `answer_stamps`; material and stamps pruned
  hourly by `attestation::refresh`.
- [ ] 2.8 The card's flag shown to visitors: the Networks screen, the side
  panel, the lobby, the joined network's page and the Credit page.

## Phase 3 - calibration

- [x] 3.1 `crate::attestation::check` - the token test as a pure function
  over logits rows (greedy margin, sampled set membership, log-likelihood
  bound) with the tolerances in `Tolerances`, per backend and mode.
- [x] 3.2 The re-run: whole model teacher-forced, logits per output
  position, the boundaries' lossy codecs applied when the plan crossed f8 or
  i4 (`metering_verify::run_range` reused).
- [x] 3.3 A calibration test (`#[ignore]`, model path from the environment):
  honest re-runs and substituted answers, printing the margins; the measured
  numbers become `Tolerances`. CPU done
  (`docs/reports/2026-12-29-visitor-verification-calibration.md`).
- [x] 3.4 CUDA calibration (an RTX 3060, same report): every mode but greedy
  across a lossy wire, which keeps no entry.
- [ ] 3.5 A substitution by a second model of the same vocabulary, and the
  CUDA run on another architecture (sm_120) and across backends (generated
  on one, checked on another).

## Phase 4 - the visitor's check

- [x] 4.1 `Membership.verify_answers`, `asks_per_day` (default
  `DEFAULT_ASKS_PER_DAY`), saved through `PUT /api/ui/memberships/{id}`.
- [x] 4.2 The asker: uniform pick over the retained stamps, exponential gaps,
  decoys, one hour of retries, outcome `missing`.
- [x] 4.3 The checker job: idle machine, local model by identity, binding,
  re-run, token test; outcomes stored on the `answer_stamps` row (no
  separate `answer_checks` table).
- [x] 4.4 `GET /api/ui/memberships/{id}/verification`, network status, the
  journal kind `verification_failed`, the bell notices.
- [x] 4.5 UI: the lobby's checkbox, the joined network's Verification
  section, the Credit page line, My Machine's card, the Networks screen mark.
  The status shows on each membership row instead of the Credit page, which
  covers the own network's visited network only (development mode).

## Phase 5 - reports (revised 2026-12-29: reports in place of disputes)

- [x] 5.1 The visitor reports a failed, tampered or missing answer to the
  principal (`POST /v1/gateway/answer-report`, signed peer call): the
  stamp, outcome, detail, text received and material; retried while the
  principal is out of sight, a refusal kept (`answer_stamps.reported_at`,
  `report_note`).
- [x] 5.2 The principal keeps a report for an admin's stamp for the caller of
  this network (`attestation::reports::accept`, `answer_reports`), rings the
  bell (`answer_reported`), and keeps which machines ran each answer it
  stamped (`answer_material.route`).
- [x] 5.3 Participants screen: the reports, the machines that ran each, and
  "Run again here" (`GET /api/ui/answer-reports`,
  `POST /api/ui/answer-reports/:rid/rerun`). No dispute token, no refund.

## Phase 6 - more backends

- [x] 6.1 `Tolerances` keyed by backend; Metal and ROCm read `cannot` until
  measured (no machine to measure them on yet).
