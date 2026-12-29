# Visitors verify their own answers

Date: 2026-12-28 - Status: draft for iteration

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
runs POM, so it has the engine, the re-execution job
(`backend/metering_verify.rs`) and the TOPLOC code (`metering-core`). What it
lacks is the material: the exact token sequence the pipeline ran, the
pipeline's boundaries and wire formats, and a proof of the model's output that
the network stands behind.

## Decisions taken

- A visitor verifies **its own requests only**, on its own machine, with its
  own copy of the model. No prompt goes anywhere it did not already go.
- What it checks is the **last stage's TOPLOC proof** of the model's output
  (post-norm rows, llama.cpp's embeddings output, `inference.md` 10.1). That
  output depends on every layer before it, so one proof covers the whole
  model end to end whatever the split across workers, which is the setting
  the TOPLOC paper was written for.
- The network's **admin entry node signs an attestation** of each answer.
  The admin is the visitor's counterparty, so its signature is what makes a
  failed check evidence; the workers stay unnamed (need to know).
- Verification must be **undetectable**: a network cannot learn which
  answers a visitor checks, nor whether a visitor is able to check at all.
- A failed check becomes a **dispute** anyone holding the model can
  re-run. The principal answers it with a refund or with its own readings.
- llama.cpp only, as long as plugin engines are not re-executed
  (`metering.verify_plugin_engines` off).

## Goals

- A network that substitutes the model, its quantization or its layers is
  caught on any request a verifying visitor sent, and cannot tell which
  ones to serve honestly.
- An honest network is never reported: the check uses calibrated limits for
  the visitor's own backend.
- A failed check produces evidence a third party can confirm without trusting
  the visitor.
- No cost on the hot path beyond what metering already pays, and nothing at
  all for a network or visitor that does not take part.
- The record of passed and failed checks can later feed a network's public
  reputation (the plan's phase 4), without this spec deciding how.

## Non-goals

- Checking work the visitor did not request.
- Proving the sampling: the check proves the hidden states the model
  computed for the tokens that came out, not that the tokens were drawn from
  them with the requested temperature, top-p or seed.
- Plugin engines (Strata), tensor-parallel deployments and models a visitor
  does not hold whole.
- Prompt privacy from the network's workers (validators phases B and C).
- A public reputation system, and arbitration by a party outside the
  network (later work; the formats here are meant to serve it).

## Threat model

| Threat | Who | Covered by |
|---|---|---|
| Serving another model, a coarser quantization or skipped layers under the advertised name | the network | the visitor's re-execution against the last stage's proof (3, 5) |
| Answering honestly only the requests that will be checked | the network | material sent with every answer, verification never visible (4) |
| Handing the visitor a proof that is not the one the pipeline computed | the network | the proof is bound by the admin's signature; a proof of other work fails the re-execution |
| Claiming a failure to get a refund | a visitor | a dispute carries everything needed to re-run it; the principal re-runs and answers with its readings (7) |
| Replaying an attestation into another network or request | anyone | network, entry node, visitor node, request id and token digest in the signed claims |
| Learning the network's topology from the attestation | a visitor | node ids are left out; only cut points and wire formats are given (2) |

## Design

### 1. Who takes part

- A network offers attestations when its principal turns on
  `NetworkSettings.metering.visitor_attestations` (default off). It needs
  metering on, since the last stage keeps proofs only for metered work, and
  is announced on the network's card (`attestations: true`, optional) so the
  directory and the Networks screen can show it.
- An entry node that can sign attestations announces
  `gateway/attestation-v1`.
- A visitor node that supports the feature asks for an attestation on
  **every** delegated request to a network that offers them, whether or not
  it holds the model and whether or not it will verify that request. This is
  what keeps verification invisible (4).

### 2. The attestation

A compact token signed with the entry node's key (`metering_core::token::sign`,
header `<slug>-answer-attestation/v1`), so it cannot pass for a receipt, a
bundle or a statement. Claims:

| Field | Meaning |
|---|---|
| `net` | network id |
| `entry` | the entry node that signs |
| `visitor` | the visitor node the answer is for (its transport key) |
| `rid` | request id, the one the audit and the payment use |
| `t` | time the generation ended |
| `model` | the model's label and the digest of the whole GGUF the pipeline's slices come from (`pom_id`, `webui::model_hash_cache`) |
| `engine` | `llama.cpp` and the engine build the last stage reported |
| `stages` | the ordered list of `{end_layer, wire_in, wire_out}`: the cut points and the hidden-state format of each boundary, with no node id |
| `cached` | prompt positions reused from the prefix cache, not computed in this request |
| `tokens` | SHA-256 of the full token sequence (prompt then output, `receipt::tokens_digest`) |
| `proofs` | Merkle root over the last stage's chunk proofs for this request, the same tree as the receipt's `summ` |
| `params` | the TOPLOC parameters' version (`toploc::Params` chunk, k) |
| `charged_micro` | what the request was charged, when the network charges |

The **material** travels beside the token and is checked against it: the
token ids (prompt and output) and the chunk proofs with their positions.
About 4 bytes per token plus about 10 bytes per proved token.

### 3. What the last stage proves

Today the last stage proves the post-norm rows of plain decode steps, in full
32-position chunks only (`backend/metering.rs`): a short answer leaves its
receipt unproved, speculative steps are not proved, and the prompt pass keeps
no proof. For visitor verification it must also prove:

- **The prompt's computed positions.** The post-norm rows of the prefill
  (positions after `cached`), in 32-position chunks. A request with a prompt
  of 32 computed positions or more is then always checkable, even with a
  one-token answer.
- **The accepted rows of speculative steps.** An accepted position is part of
  the final sequence and is reproducible by teacher forcing; only the
  rejected rows are not. With MTP or lookup on, most decode positions come
  from such steps, so leaving them out would leave most answers unproved.
- **A trailing partial chunk**, under limits calibrated for short chunks (6).
  The live run of 2026-11-14 saw honest one- and two-row chunks at a mean of
  3.06-3.10, over the full-chunk limit of 3.0.

The same proofs serve the metering ledger, which gains coverage of the last
stage's prompt pass and of speculative work it pays today on receipts alone.

### 4. Getting the material without revealing interest

- The entry node puts the attestation and its material in `x_pom.attestation`
  of the answer's last event (blocking: the body's `x_pom`), beside
  `x_pom.payment`.
- The visitor's node reads it the way `delegation::tap_payment` reads the
  payment, stores it in `pom.db` (`answer_attestations`, bounded by the
  metering retention in cycles) and **strips it** from what reaches the
  visitor's client.
- When the material is over a size cap (256 KiB), the answer carries the
  attestation alone and the visitor's node fetches the material from the
  entry node (`/v1/gateway/attestation/:rid`). It does so for **every**
  answer over the cap, verified or not, so the fetch reveals nothing.
- The entry node keeps the material for the metering retention, for the
  fetch and for disputes.
- A visitor's announce and its answers to the network carry nothing about
  the models it holds (open question 1).

### 5. The visitor's check

- **When:** the visitor picks a rate per membership (none, a share of
  requests, every request), and can check any stored answer on demand. Checks
  run as a background job when the machine is idle, never in the request's
  path.
- **What it needs:** the whole model with the attestation's digest in its
  catalog. Without it the answer is kept as "cannot check here".
- **How:** the existing re-execution job runs locally: a teacher-forced pass
  of the token sequence through the attestation's stages in order, encoding
  and decoding each boundary with its wire format (`wire::decode(wire::encode
  ..)`), so a lossy pipeline is reproduced as it ran. It reads the post-norm
  rows at the proved positions, checks each chunk's proof against the
  attestation's Merkle root, then runs the TOPLOC check with the limits for
  the visitor's own backend (6).
- **Outcomes:** `pass`, `fail` (a chunk outside the limits, a proof that is
  not under the signed root, material that does not match the token digest),
  `unprovable` (nothing proved: no chunk met the conditions of 3), `cannot`
  (the model is not here, or the backend has no calibrated limits).
- **Where it shows:** the membership's page and the Credit page: checks run,
  passed and failed per network, and each failure with its dispute.

### 6. Limits per backend

The limits in `toploc::Params::for_engine("llama.cpp")` were calibrated on
CUDA and CPU (mean <= 3.0, median <= 2.5, exponent mismatches <= 12). A
visitor's machine may be a Mac (Metal) or an AMD GPU (ROCm). Before such a
backend may fail anyone:

- a calibration run per backend (honest repeats against skipped layers, as
  `rpc.calibrate` does), whose limits ship in `metering-core` keyed by engine
  and backend;
- a backend without calibrated limits gets `cannot` and never `fail`;
- short-chunk limits (3) are calibrated in the same runs.

### 7. Disputes and refunds

- A `fail` creates a dispute: the attestation, its material and the
  visitor's readings of the failing chunks, signed by the visitor node
  (header `<slug>-answer-dispute/v1`). The visitor sends it to the network's
  principal through an entry node (`/v1/gateway/dispute`) and keeps it.
- The principal re-runs the same check from the dispute, on its own machine
  or its dedicated verifier, which hold the model as metering already
  requires:
  - its run fails too: the dispute is **upheld**, the request's charge is
    credited back to the visitor's account (`payments` ledger, a `refund`
    row naming the dispute), and the failure feeds the metering ledger
    against the stage that produced the last stage's input chain;
  - its run passes: the dispute is **refuted** with the principal's
    readings, signed; the visitor keeps both for whoever judges later.
- Automatic refund on upheld disputes is the default; the principal may turn
  it into a manual decision on the Payments screen.
- A dispute never blocks the visitor: its requests keep running while the
  principal answers.

### 8. Costs

- **Hot path:** the last stage already computes post-norm rows and proofs
  under metering; adding the prompt rows and the accepted speculative rows is
  one TOPLOC chunk proof per 32 positions. The entry node hashes the token
  sequence and signs one token per answer.
- **Bandwidth:** about 14 bytes per token on the answer, inside the size cap.
- **Visitor:** one teacher-forced pass of the conversation per checked answer,
  off the request's path; a CPU is enough for the models the calibration
  covered, slower but sufficient.
- **Storage:** attestations and material for the metering retention, on the
  entry node and on the visitor.

### 9. What a check does not prove

- The sampling (non-goals). A network could draw tokens with another
  temperature than the one asked; the hidden states would still verify.
- The cached prefix of this request: those positions were computed, and
  attested, in an earlier request. The check covers them through that earlier
  answer's attestation and through the later positions, which depend on them.
- Which machines did the work: the visitor learns cut points and formats,
  never node ids.

## Compatibility

Additive only: an optional setting in `NetworkSettings.metering`, an optional
field on the network card, a capability (`gateway/attestation-v1`), an
optional `x_pom.attestation` field, new routes, new tables on both sides and
new proofs on the last stage. An entry node that does not offer attestations
answers as today; a visitor that does not ask ignores the field. The last
stage's new proofs are optional chunks in the same Merkle tree; a ledger that
does not know them reads the receipt as before.

## Phases

1. **Proofs:** the last stage proves the prompt's computed positions and the
   accepted speculative rows; the calibration of short chunks.
2. **Attestations:** the setting, the capability, the signed token and its
   material on every answer, the fetch over the cap, storage on both sides.
3. **The visitor's check:** the local job, the rate per membership, results on
   the membership and Credit pages.
4. **Disputes:** the dispute token and route, the principal's re-run, the
   refund and the refutation.
5. **Backends:** calibration runs for Metal and ROCm, limits keyed by backend.

## Open questions

1. Can a network's admins learn which models a visitor holds today (its
   announce, a catalog read, the deploy survey)? If so, that leak must close
   before phase 2, or a network serves honestly only to visitors able to
   check.
2. Size cap: 256 KiB inline, or always fetch the material?
3. Should a network that offers attestations be marked in the directory as
   such, and should the directory show its upheld disputes? That is the
   reputation question of the plan's phase 4.
4. Refunds: the request's charge only, or a multiple of it to make
   substitution a loss for the network, as the metering penalty factor does
   for workers?
5. A visitor that does not hold the model could hand its stored attestations
   to a party that does (PoM Cloud, an auditor). Is that allowed by default,
   given the material contains the visitor's tokens?

## Out of scope

Proving the sampling, plugin engines, tensor-parallel deployments, prompt
privacy from workers, arbitration by a party outside the network, a public
reputation system, and paying anyone for checks.
