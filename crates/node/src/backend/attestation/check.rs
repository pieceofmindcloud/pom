//! The token test of visitor verification (spec 5): given the logits the
//! visitor's own re-run reads at every output position, could the sampler
//! that ran have emitted each token, and does the whole answer look drawn
//! from that distribution?
//!
//! The sampler chain is the engine's (`llama-engine`'s `sampling.rs`,
//! private there), mirrored in order: the penalties over this turn's output
//! (`recent_tokens` holds the output only, never the prompt), top-k, the
//! softmax at the temperature, top-p, then min-p; greedy takes the best
//! adjusted logit. `the_mirror_holds_every_token_the_engine_samples` keeps
//! the two in step.
//!
//! Tolerance is one logit margin added to the emitted token before the
//! membership test (near ties flip across hardware and lossy wires), and for
//! sampled answers a bound on the z-score of the emitted tokens'
//! log-likelihood. Neither is invented: `calibrated` answers `None` for a
//! backend and mode no run measured, and the check is then `cannot`.

use serde_json::Value;

/// Where the visitor re-ran the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Backend {
    Cpu,
    Cuda,
    Metal,
    Rocm,
    Vulkan,
}

/// What a check needs from calibration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tolerances {
    /// Added to the emitted token's adjusted logit before the membership
    /// test.
    pub(crate) logit_margin: f32,
    /// The log-likelihood z-score of a sampled answer must lie within
    /// `[-z_max, z_max]`: below, its tokens are less likely than the model
    /// draws (another model); above, more (other sampling than claimed).
    pub(crate) z_max: f64,
    /// Fewer sampled positions than this skip the likelihood bound.
    pub(crate) min_sampled: usize,
}

/// The measured tolerances (phase 3 of the plan, `calibration` test), as
/// `(backend, greedy, lossy, tolerances)`. An entry lands here only from a
/// calibration run; a backend or mode without one is `cannot`.
///
/// CPU, 2026-12-29 (`docs/reports/2026-12-29-visitor-verification-calibration.md`):
/// honest greedy re-runs fell at most 0.10 logits below the best token
/// lossless and 0.54 across an i4 boundary; honest sampled tokens needed no
/// boost lossless and 0.66 across i4, with |z| at most 2.2 lossless and 4.4
/// across i4; answers drawn hotter than claimed missed by 7 logits or more
/// with z below -10. Each margin is several times the honest worst.
///
/// CUDA, 2026-12-29 (same report, an RTX 3060, the same model and prompts):
/// honest greedy re-runs fell at most 0.22 logits below the best token
/// lossless, but one fell 5.95 below it across an i4 boundary, so greedy
/// across a lossy wire has no CUDA entry (a margin that wide would pass a
/// substituted model); honest sampled tokens needed at most 0.10 lossless and
/// 0.35 across i4, with |z| at most 2.8; answers drawn hotter missed by 12
/// logits or more with z below -61.
const CALIBRATED: &[(Backend, bool, bool, Tolerances)] = &[
    (
        Backend::Cpu,
        true,
        false,
        Tolerances {
            logit_margin: 0.5,
            z_max: f64::INFINITY,
            min_sampled: usize::MAX,
        },
    ),
    (
        Backend::Cpu,
        true,
        true,
        Tolerances {
            logit_margin: 1.5,
            z_max: f64::INFINITY,
            min_sampled: usize::MAX,
        },
    ),
    (
        Backend::Cpu,
        false,
        false,
        Tolerances {
            logit_margin: 0.5,
            z_max: 4.0,
            min_sampled: 32,
        },
    ),
    (
        Backend::Cpu,
        false,
        true,
        Tolerances {
            logit_margin: 1.5,
            z_max: 6.0,
            min_sampled: 32,
        },
    ),
    (
        Backend::Cuda,
        true,
        false,
        Tolerances {
            logit_margin: 0.5,
            z_max: f64::INFINITY,
            min_sampled: usize::MAX,
        },
    ),
    (
        Backend::Cuda,
        false,
        false,
        Tolerances {
            logit_margin: 0.5,
            z_max: 4.0,
            min_sampled: 32,
        },
    ),
    (
        Backend::Cuda,
        false,
        true,
        Tolerances {
            logit_margin: 1.5,
            z_max: 6.0,
            min_sampled: 32,
        },
    ),
];

/// The tolerances for re-running on `backend` an answer of `greedy`
/// sampling whose pipeline crossed a lossy wire (`lossy`).
pub(crate) fn calibrated(backend: Backend, greedy: bool, lossy: bool) -> Option<Tolerances> {
    CALIBRATED
        .iter()
        .find(|(b, g, l, _)| *b == backend && *g == greedy && *l == lossy)
        .map(|(_, _, _, tolerances)| *tolerances)
}

/// The sampler a stamp's material reports (`infer_server::sampling_report`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sampler {
    pub(crate) temperature: f32,
    pub(crate) top_p: f32,
    pub(crate) top_k: i32,
    pub(crate) min_p: f32,
    pub(crate) repeat_penalty: f32,
    pub(crate) repeat_last_n: usize,
    pub(crate) presence_penalty: f32,
    pub(crate) frequency_penalty: f32,
    /// The reasoning budget in tokens; -1 is none.
    pub(crate) reasoning_budget: i32,
}

/// Why a sampler cannot be checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unsupported {
    /// The material names no sampler, or a field is missing.
    Unreported,
    /// DRY penalizes runs this check does not mirror.
    Dry,
    /// Per-token biases are not reported, only that some were applied.
    LogitBias,
}

impl Sampler {
    pub(crate) fn from_report(report: &Value) -> Result<Self, Unsupported> {
        let f = |key: &str| {
            report
                .get(key)
                .and_then(Value::as_f64)
                .ok_or(Unsupported::Unreported)
        };
        if f("dry_multiplier")? > 0.0 {
            return Err(Unsupported::Dry);
        }
        if report
            .get("logit_bias")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            return Err(Unsupported::LogitBias);
        }
        Ok(Self {
            temperature: f("temperature")? as f32,
            top_p: f("top_p")? as f32,
            top_k: f("top_k")? as i32,
            min_p: f("min_p")? as f32,
            repeat_penalty: f("repeat_penalty")? as f32,
            repeat_last_n: f("repeat_last_n")? as usize,
            presence_penalty: f("presence_penalty")? as f32,
            frequency_penalty: f("frequency_penalty")? as f32,
            reasoning_budget: f("reasoning_budget")? as i32,
        })
    }

    pub(crate) fn greedy(&self) -> bool {
        self.temperature <= 0.0
    }

    fn penalizes(&self) -> bool {
        self.repeat_penalty != 1.0 || self.presence_penalty != 0.0 || self.frequency_penalty != 0.0
    }

    /// The penalized logits, by token id, for the tokens in the window.
    fn adjustments(&self, logits: &[f32], recent: &[i32]) -> Vec<(usize, f32)> {
        if !self.penalizes() || recent.is_empty() {
            return Vec::new();
        }
        let start = recent.len().saturating_sub(self.repeat_last_n);
        let mut counts = std::collections::BTreeMap::<usize, usize>::new();
        for &token in &recent[start..] {
            if let Some(id) = usize::try_from(token).ok().filter(|&id| id < logits.len()) {
                *counts.entry(id).or_insert(0) += 1;
            }
        }
        counts
            .into_iter()
            .map(|(id, count)| {
                let logit = logits[id];
                let scaled = if logit > 0.0 {
                    logit / self.repeat_penalty
                } else {
                    logit * self.repeat_penalty
                };
                (
                    id,
                    scaled - count as f32 * self.frequency_penalty - self.presence_penalty,
                )
            })
            .collect()
    }

    /// The candidates the chain keeps, normalized, over `adjusted` logits.
    fn candidates(&self, adjusted: &[f32]) -> Vec<(usize, f64)> {
        let mut ids: Vec<usize> = (0..adjusted.len())
            .filter(|&id| adjusted[id] != f32::NEG_INFINITY)
            .collect();
        if self.top_k > 0 && (self.top_k as usize) < ids.len() {
            ids.sort_unstable_by(|&a, &b| adjusted[b].total_cmp(&adjusted[a]).then(a.cmp(&b)));
            ids.truncate(self.top_k as usize);
        }
        let max = ids
            .iter()
            .map(|&id| adjusted[id])
            .fold(f32::NEG_INFINITY, f32::max);
        let temperature = self.temperature as f64;
        let mut candidates: Vec<(usize, f64)> = ids
            .into_iter()
            .map(|id| (id, (((adjusted[id] - max) as f64) / temperature).exp()))
            .collect();
        normalize(&mut candidates);
        if self.top_p < 1.0 {
            candidates.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let target = self.top_p.max(0.0) as f64;
            let mut mass = 0.0;
            let mut keep = 0;
            for (_, p) in &candidates {
                mass += p;
                keep += 1;
                if mass >= target {
                    break;
                }
            }
            candidates.truncate(keep);
            normalize(&mut candidates);
        }
        if self.min_p > 0.0 && candidates.len() > 1 {
            let best = candidates.iter().map(|c| c.1).fold(0.0, f64::max);
            let floor = best * self.min_p.min(1.0) as f64;
            candidates.retain(|c| c.1 >= floor);
            normalize(&mut candidates);
        }
        candidates
    }
}

fn normalize(candidates: &mut [(usize, f64)]) {
    let sum: f64 = candidates.iter().map(|c| c.1).sum();
    if sum > 0.0 {
        for c in candidates.iter_mut() {
            c.1 /= sum;
        }
    }
}

/// A position whose emitted token the sampler could not have drawn.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub(crate) struct Miss {
    /// Index among the output tokens.
    pub(crate) position: usize,
    pub(crate) emitted: i32,
    /// The token the visitor's run ranks first.
    pub(crate) best: i32,
    /// Greedy: how far the emitted token's logit is below the best one.
    /// Sampled: the boost its logit needed to be in the sampler's set.
    pub(crate) gap: f32,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub(crate) enum Verdict {
    Pass {
        /// `certain` for greedy, `likely` for sampled.
        strength: &'static str,
        positions: usize,
        /// The largest logit gap a token needed (greedy: below the best;
        /// sampled: the boost into the sampler's set), for calibration.
        worst_gap: f32,
        /// The likelihood z-score, when the bound applied.
        #[serde(skip_serializing_if = "Option::is_none")]
        z: Option<f64>,
    },
    Fail {
        strength: &'static str,
        positions: usize,
        worst_gap: f32,
        miss_count: usize,
        misses: Vec<Miss>,
        #[serde(skip_serializing_if = "Option::is_none")]
        z: Option<f64>,
    },
}

/// Misses kept for the dispute's readings.
const MISSES_KEPT: usize = 16;

/// The test over one answer, fed one output position at a time.
pub(crate) struct Checker {
    sampler: Sampler,
    tolerances: Tolerances,
    output: Vec<i32>,
    misses: Vec<Miss>,
    miss_count: usize,
    worst_gap: f32,
    /// Over sampled positions: the emitted tokens' log-probability under
    /// the tempered distribution, and its mean and variance under the
    /// chain's candidates.
    ll: f64,
    mean: f64,
    var: f64,
    sampled: usize,
}

impl Checker {
    pub(crate) fn new(sampler: Sampler, tolerances: Tolerances) -> Self {
        Self {
            sampler,
            tolerances,
            output: Vec::new(),
            misses: Vec::new(),
            miss_count: 0,
            worst_gap: 0.0,
            ll: 0.0,
            mean: 0.0,
            var: 0.0,
            sampled: 0,
        }
    }

    /// Checks the token emitted at the next output position against the
    /// logits that predict it. `forced` is the token the reasoning budget
    /// would force there (`llm::forced_reasoning_token`), which needs no
    /// sampling.
    pub(crate) fn position(&mut self, logits: &[f32], emitted: i32, forced: Option<i32>) {
        let position = self.output.len();
        let index = usize::try_from(emitted)
            .ok()
            .filter(|&id| id < logits.len());
        if forced == Some(emitted) {
            self.output.push(emitted);
            return;
        }
        let mut adjusted = logits.to_vec();
        for (id, value) in self.sampler.adjustments(logits, &self.output) {
            adjusted[id] = value;
        }
        let (best, best_logit) =
            adjusted
                .iter()
                .enumerate()
                .fold((0usize, f32::NEG_INFINITY), |acc, (id, &l)| {
                    if l > acc.1 {
                        (id, l)
                    } else {
                        acc
                    }
                });
        let Some(index) = index else {
            self.miss(position, emitted, best, f32::INFINITY);
            self.output.push(emitted);
            return;
        };
        let gap = best_logit - adjusted[index];
        let margin = self.tolerances.logit_margin;
        let held = if self.sampler.greedy() {
            self.worst_gap = self.worst_gap.max(gap);
            gap <= margin
        } else {
            let honest = self.sampler.candidates(&adjusted);
            self.likelihood(&adjusted, &honest, index);
            if honest.iter().any(|c| c.0 == index) {
                true
            } else {
                // For a sampled token, what matters is the boost that puts it
                // back in the set, not its distance to the best token.
                let needed = self.needed_boost(&adjusted, index);
                self.worst_gap = self.worst_gap.max(needed);
                if needed > margin {
                    self.miss(position, emitted, best, needed);
                }
                self.output.push(emitted);
                return;
            }
        };
        if !held {
            self.miss(position, emitted, best, gap);
        }
        self.output.push(emitted);
    }

    /// The smallest boost of `index`'s logit that lets the chain keep it,
    /// to a hundredth of a logit (the set only grows with the boost).
    fn needed_boost(&self, adjusted: &[f32], index: usize) -> f32 {
        let keeps = |boost: f32| {
            let mut boosted = adjusted.to_vec();
            boosted[index] += boost;
            self.sampler
                .candidates(&boosted)
                .iter()
                .any(|c| c.0 == index)
        };
        let (mut low, mut high) = (0.0f32, 1.0f32);
        while !keeps(high) {
            low = high;
            high *= 2.0;
            if high > 1024.0 {
                return f32::INFINITY;
            }
        }
        while high - low > 0.01 {
            let mid = (low + high) / 2.0;
            if keeps(mid) {
                high = mid;
            } else {
                low = mid;
            }
        }
        high
    }

    fn miss(&mut self, position: usize, emitted: i32, best: usize, gap: f32) {
        self.miss_count += 1;
        if self.misses.len() < MISSES_KEPT {
            self.misses.push(Miss {
                position,
                emitted,
                best: best as i32,
                gap,
            });
        }
    }

    /// Adds a sampled position to the likelihood statistic: `log p(x)` under
    /// the full tempered distribution, whose expectation and variance are
    /// taken under the candidates an honest draw comes from.
    fn likelihood(&mut self, adjusted: &[f32], honest: &[(usize, f64)], emitted: usize) {
        let t = self.sampler.temperature as f64;
        let max = adjusted.iter().copied().fold(f32::NEG_INFINITY, f32::max) as f64;
        let log_z = adjusted
            .iter()
            .filter(|l| **l != f32::NEG_INFINITY)
            .map(|&l| ((l as f64 - max) / t).exp())
            .sum::<f64>()
            .ln();
        let log_p = |id: usize| (adjusted[id] as f64 - max) / t - log_z;
        let mean: f64 = honest.iter().map(|&(id, q)| q * log_p(id)).sum();
        let second: f64 = honest.iter().map(|&(id, q)| q * log_p(id).powi(2)).sum();
        self.ll += log_p(emitted);
        self.mean += mean;
        self.var += (second - mean * mean).max(0.0);
        self.sampled += 1;
    }

    pub(crate) fn finish(self) -> Verdict {
        let strength = if self.sampler.greedy() {
            "certain"
        } else {
            "likely"
        };
        let positions = self.output.len();
        let z =
            (!self.sampler.greedy() && self.sampled >= self.tolerances.min_sampled).then(|| {
                if self.var > 0.0 {
                    (self.ll - self.mean) / self.var.sqrt()
                } else {
                    0.0
                }
            });
        let z_out = z.is_some_and(|z| z.abs() > self.tolerances.z_max);
        if self.miss_count == 0 && !z_out {
            Verdict::Pass {
                strength,
                positions,
                worst_gap: self.worst_gap,
                z,
            }
        } else {
            Verdict::Fail {
                strength,
                positions,
                worst_gap: self.worst_gap,
                miss_count: self.miss_count,
                misses: self.misses,
                z,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn report(temperature: f32, top_k: i32, top_p: f32, min_p: f32, repeat: f32) -> Value {
        json!({
            "temperature": temperature, "top_p": top_p, "top_k": top_k, "min_p": min_p,
            "repeat_penalty": repeat, "repeat_last_n": 64, "presence_penalty": 0.1,
            "frequency_penalty": 0.05, "dry_multiplier": 0.0, "dry_base": 1.75,
            "dry_allowed_length": 2, "dry_penalty_last_n": 0, "reasoning_budget": -1,
            "logit_bias": false,
        })
    }

    fn engine_config(s: &Sampler) -> crate::llm::SamplingConfig {
        crate::llm::SamplingConfig {
            temperature: s.temperature,
            top_p: s.top_p,
            top_k: s.top_k,
            repeat_penalty: s.repeat_penalty,
            repeat_last_n: s.repeat_last_n,
            presence_penalty: s.presence_penalty,
            frequency_penalty: s.frequency_penalty,
            min_p: s.min_p,
            dry: crate::llm::DrySampling {
                multiplier: 0.0,
                base: 1.75,
                allowed_length: 2,
                penalty_last_n: 0,
                breakers: Vec::new(),
            },
            reasoning: crate::llm::ReasoningBudget {
                tokens: -1,
                start: Vec::new(),
                end: Vec::new(),
            },
            logprobs: None,
            logit_bias: Default::default(),
        }
    }

    /// A deterministic logits row (an LCG), peaked like a model's.
    fn row(seed: &mut u64, vocab: usize) -> Vec<f32> {
        (0..vocab)
            .map(|_| {
                *seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let u = ((*seed >> 40) as f32) / (1u64 << 24) as f32;
                (u * u * u) * 12.0 - 2.0
            })
            .collect()
    }

    const EXACT: Tolerances = Tolerances {
        logit_margin: 1e-3,
        z_max: 4.0,
        min_sampled: 32,
    };

    #[test]
    fn the_mirror_holds_every_token_the_engine_samples() {
        crate::llm::set_sampler_seed(7);
        for (temperature, top_k, top_p, min_p, repeat) in [
            (0.0, 0, 1.0, 0.0, 1.0),
            (0.0, 40, 0.9, 0.05, 1.1),
            (0.8, 0, 1.0, 0.0, 1.0),
            (0.7, 40, 0.95, 0.05, 1.1),
            (1.2, 8, 0.5, 0.2, 1.3),
        ] {
            let sampler =
                Sampler::from_report(&report(temperature, top_k, top_p, min_p, repeat)).unwrap();
            let cfg = engine_config(&sampler);
            let mut checker = Checker::new(sampler, EXACT);
            let mut seed = 11u64;
            let mut output = Vec::new();
            for _ in 0..200 {
                let logits = row(&mut seed, 300);
                let token = crate::llm::sample_token_within_budget(&logits, &output, &cfg, false).0;
                checker.position(&logits, token, None);
                output.push(token);
            }
            match checker.finish() {
                Verdict::Pass { .. } => {}
                other => panic!("t={temperature} k={top_k} p={top_p}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_greedy_answer_from_other_logits_fails_with_certainty() {
        let sampler = Sampler::from_report(&report(0.0, 0, 1.0, 0.0, 1.0)).unwrap();
        let mut checker = Checker::new(sampler, EXACT);
        let mut seed = 3u64;
        let mut other = 99u64;
        for _ in 0..20 {
            let logits = row(&mut seed, 300);
            // Another model's choice: the best of different logits.
            let theirs = row(&mut other, 300);
            let token = theirs
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap()
                .0 as i32;
            checker.position(&logits, token, None);
        }
        match checker.finish() {
            Verdict::Fail {
                strength, misses, ..
            } => {
                assert_eq!(strength, "certain");
                assert!(!misses.is_empty());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_sampled_answer_drawn_elsewhere_fails_the_likelihood_bound() {
        // No truncation: every token is in the set, only the likelihood
        // tells the substitution.
        let sampler = Sampler::from_report(&report(1.0, 0, 1.0, 0.0, 1.0)).unwrap();
        let cfg = engine_config(&sampler);
        crate::llm::set_sampler_seed(5);
        let mut checker = Checker::new(sampler, EXACT);
        let mut seed = 21u64;
        let mut other = 77u64;
        let mut output = Vec::new();
        for _ in 0..200 {
            let logits = row(&mut seed, 300);
            let theirs = row(&mut other, 300);
            let token = crate::llm::sample_token_within_budget(&theirs, &output, &cfg, false).0;
            checker.position(&logits, token, None);
            output.push(token);
        }
        match checker.finish() {
            Verdict::Fail {
                strength,
                misses,
                z,
                ..
            } => {
                assert_eq!(strength, "likely");
                assert!(misses.is_empty(), "every token was possible");
                assert!(z.unwrap() < -4.0, "{z:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_forced_reasoning_tag_needs_no_sampling() {
        let sampler = Sampler::from_report(&report(0.0, 0, 1.0, 0.0, 1.0)).unwrap();
        let mut checker = Checker::new(sampler, EXACT);
        let logits = vec![5.0, 0.0, 1.0];
        checker.position(&logits, 2, Some(2));
        assert!(matches!(checker.finish(), Verdict::Pass { .. }));
    }

    #[test]
    fn samplers_the_check_does_not_mirror_are_named() {
        let mut dry = report(0.5, 0, 1.0, 0.0, 1.0);
        dry["dry_multiplier"] = json!(0.8);
        assert_eq!(Sampler::from_report(&dry), Err(Unsupported::Dry));
        let mut biased = report(0.5, 0, 1.0, 0.0, 1.0);
        biased["logit_bias"] = json!(true);
        assert_eq!(Sampler::from_report(&biased), Err(Unsupported::LogitBias));
        assert_eq!(
            Sampler::from_report(&json!({})),
            Err(Unsupported::Unreported)
        );
        // Nothing is calibrated until a run measures it.
        assert_eq!(calibrated(Backend::Cuda, true, true), None);
        assert!(calibrated(Backend::Cuda, true, false).is_some());
        assert_eq!(calibrated(Backend::Metal, false, true), None);
        assert_eq!(calibrated(Backend::Rocm, true, false), None);
        assert!(calibrated(Backend::Cpu, false, true).is_some());
    }
}
