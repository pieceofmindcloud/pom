# Visitor verification - first calibration (CPU)

Phase 3.3 of `docs/superpowers/plans/2026-12-29-visitor-verification.md`:
the token test (`crates/node/src/backend/attestation/check.rs`) run over
answers re-run by `attestation::rerun`, with no margin and no likelihood
bound, to measure what honest answers need and what substituted answers
show. The numbers became the CPU entries of `check::CALIBRATED`.

## The run

- Machine: the development container, CPU only.
- Model: Qwen2.5 0.5B Instruct, Q2_K (24 layers).
- Three chat prompts (an explanation, a code function, a list), 96 output
  tokens at most each.
- Generation: the whole model, token by token, with the engine's sampler
  (`sample_token_within_budget`), as one serving stage would.
- Re-run: batched teacher-forced, whole, and cut at layer 12 with an f16,
  f8 or i4g64 boundary.
- Modes: greedy, and sampled at temperature 0.7, top-k 40, top-p 0.95,
  min-p 0.05.
- Substitution available on this machine: the same model drawn at
  temperature 1.3 and claimed as the mode above. No second model with the
  same vocabulary was at hand.

Command (in the container, model path inside it):

```bash
POM_ATTEST_MODEL=<model.gguf> POM_ATTEST_LAYERS=24 \
  cargo test -p node --bin pom -- attestation::rerun::tests::calibration \
  --include-ignored --nocapture
```

## What it measured

Greedy, the largest gap below the best token an honest token needed:

| Pipeline re-run | worst gap (logits) | positions missed at margin 0 |
|---|---|---|
| whole | 0.08 | 0 to 1 per answer |
| f16 boundary | 0.10 | 0 to 2 |
| i4g64 boundary | 0.54 | 3 to 6 |
| hotter draw, claimed greedy | 14.8 to 17.2 | 57 to 86 of 96 |

The whole-model re-run is not exact: generating token by token and
re-running in batches differ at near ties. A greedy check needs a margin
even on the same machine.

Sampled, the boost an honest token needed to enter the sampler's set, and
the log-likelihood z-score:

| Pipeline re-run | worst boost | z |
|---|---|---|
| whole | 0 | -2.2 to 0.6 |
| f16 boundary | 0 | -2.0 to 0.4 |
| i4g64 boundary | 0.66 | -4.4 to -0.4 |
| hotter draw, claimed sampled | 7.8 to 18.3 | -10.7 to -112 |

The first run measured the gap to the best token for sampled answers too.
That misread honest tokens at the edge of the sampler's set as misses with
gaps near 2. The test now measures the boost a token needs to enter the set.

## Tolerances chosen

| Mode | margin | z bound |
|---|---|---|
| greedy, lossless | 0.5 | - |
| greedy, lossy (f8, i4) | 1.5 | - |
| sampled, lossless | 0.5 | 4 (from 32 sampled tokens) |
| sampled, lossy | 1.5 | 6 |

f8 E4M3FN refused this model's residual (a value near 1719, past the
format's range), as the converter is meant to, so the lossy entries come from
i4g64, the lossier format.

## A check of the chosen tolerances

`attestation::rerun::tests::calibrated_tolerances_hold` (`#[ignore]`, same
environment) runs a fourth prompt with the entries above: honest answers
pass whole and across i4, answers drawn hotter fail. On that prompt the
honest worst moved up: greedy 0.15 lossless and 0.94 across i4, sampled
0.96 across i4 (z 0.5 to 1.8). The i4 margin keeps about a third of
headroom; more prompts and models may need a wider one.

## Limits

- One small model, three prompts, about 300 positions per mode: the margins
  are several times the honest worst, but other models and longer answers
  may need more.
- Substitution by another model or a coarser quantization, the case the
  check exists for, was not measured: it needs a second model of the same
  vocabulary.
- A lossy wire passed off as f16 sits near the lossless margin (gaps up to
  0.54 against 0.5): a check does not tell those two apart.
- CUDA, Metal and ROCm have no entry and their checks are `cannot`.
