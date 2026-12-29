//! The visitor's re-run (spec 5): the stamped sequence teacher-forced through
//! the visitor's own copy of the whole model, cut at the boundaries the
//! answer's pipeline had, each boundary encoded and decoded with the wire
//! format it ran with (`metering_verify::roundtrip`), and the logits of every
//! output position handed to the token test (`check::Checker`).
//!
//! Synchronous and heavy: the caller runs it on a blocking thread, when the
//! machine is idle.

use super::check::{Checker, Verdict};
use super::stamp::Stage;
use anyhow::{bail, Result};

/// Wire formats that lose more than f16 does: an answer whose pipeline
/// crossed one needs the lossy tolerances.
pub(crate) fn crossed_lossy(stages: &[Stage]) -> bool {
    stages
        .iter()
        .take(stages.len().saturating_sub(1))
        .any(|stage| !matches!(stage.wire_out.as_str(), "" | "f16" | "f32"))
}

/// The ranges `[first, last)` of the pipeline, from its boundaries.
pub(crate) fn ranges(stages: &[Stage], total: u32) -> Result<Vec<[u32; 2]>> {
    if stages.len() <= 1 {
        return Ok(vec![[0, total]]);
    }
    let mut first = 0;
    let mut out = Vec::new();
    for stage in stages {
        if stage.end_layer <= first || stage.end_layer > total {
            bail!("the pipeline's boundaries are not in order");
        }
        out.push([first, stage.end_layer]);
        first = stage.end_layer;
    }
    if first != total {
        bail!("the pipeline does not end at the model's last layer");
    }
    Ok(out)
}

/// Re-runs `tokens` (prompt then output) and checks each output token.
/// `forced` answers the token the reasoning budget would force after the
/// output so far (`llm::forced_reasoning_token`), if any.
pub(crate) fn rerun(
    model_path: &str,
    total: u32,
    stages: &[Stage],
    tokens: &[i32],
    prompt_len: usize,
    mut checker: Checker,
    mut forced: impl FnMut(&[i32]) -> Option<i32>,
) -> Result<Verdict> {
    if prompt_len == 0 || prompt_len > tokens.len() {
        bail!("the material's prompt length is out of its sequence");
    }
    let ranges = ranges(stages, total)?;
    let mut input: Option<(Vec<f32>, usize)> = None;
    let last_index = ranges.len() - 1;
    for (index, [first, last]) in ranges.iter().copied().enumerate() {
        let is_last = index == last_index;
        if !is_last {
            let out = crate::metering_verify::run_range(
                model_path,
                first,
                last,
                total,
                first == 0,
                false,
                tokens,
                input.take(),
                None,
            )?;
            let dtype = match stages[index].wire_out.as_str() {
                "" => "f16",
                other => other,
            };
            input = Some((
                crate::metering_verify::roundtrip(&out.0, out.1, dtype)?,
                out.1,
            ));
            continue;
        }
        // Position p's logits predict token p + 1: the output starts at
        // the prompt's last position.
        let mut sink = |position: usize, logits: &[f32]| {
            let next = position + 1;
            if next < prompt_len || next >= tokens.len() {
                return;
            }
            let forced_here = forced(&tokens[prompt_len..next]);
            checker.position(logits, tokens[next], forced_here);
        };
        crate::metering_verify::run_range(
            model_path,
            first,
            last,
            total,
            first == 0,
            true,
            tokens,
            input.take(),
            Some(&mut sink),
        )?;
    }
    Ok(checker.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attestation::check::{Sampler, Tolerances};

    fn stage(end_layer: u32, wire_out: &str) -> Stage {
        Stage {
            end_layer,
            wire_in: String::new(),
            wire_out: wire_out.into(),
        }
    }

    #[test]
    fn the_ranges_are_the_pipelines_boundaries() {
        assert_eq!(ranges(&[], 24).unwrap(), vec![[0, 24]]);
        assert_eq!(ranges(&[stage(24, "")], 24).unwrap(), vec![[0, 24]]);
        assert_eq!(
            ranges(&[stage(10, "f8"), stage(24, "")], 24).unwrap(),
            vec![[0, 10], [10, 24]]
        );
        assert!(ranges(&[stage(10, "f8"), stage(20, "")], 24).is_err());
        assert!(ranges(&[stage(10, "f8"), stage(10, "")], 24).is_err());
    }

    #[test]
    fn only_a_lossy_boundary_needs_the_lossy_tolerances() {
        assert!(!crossed_lossy(&[stage(24, "")]));
        assert!(!crossed_lossy(&[stage(10, "f16"), stage(24, "")]));
        assert!(crossed_lossy(&[stage(10, "f8"), stage(24, "")]));
        assert!(crossed_lossy(&[
            stage(8, "f16"),
            stage(16, "i4g64"),
            stage(24, "")
        ]));
    }

    /// Raw numbers: no margin, no likelihood bound.
    const RAW: Tolerances = Tolerances {
        logit_margin: 0.0,
        z_max: f64::INFINITY,
        min_sampled: 1,
    };

    fn sampler(temperature: f32, top_k: i32, top_p: f32, min_p: f32) -> Sampler {
        Sampler {
            temperature,
            top_p,
            top_k,
            min_p,
            repeat_penalty: 1.0,
            repeat_last_n: 64,
            presence_penalty: 0.0,
            frequency_penalty: 0.0,
            reasoning_budget: -1,
        }
    }

    fn engine_sampling(s: &Sampler) -> crate::llm::SamplingConfig {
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

    /// Generates `n` tokens after `prompt` with the whole model, as a
    /// single serving stage would (the sampler over this turn's output).
    fn generate(model: &str, total: u32, prompt: &str, s: &Sampler, n: usize) -> (Vec<i32>, usize) {
        let mut node =
            crate::runtime::NodeConfig::from_params(&crate::webui::RuntimeParams::default(), true);
        node.model_path = model.into();
        node.start_layer = 0;
        node.end_layer = total - 1;
        node.total_layers = total;
        node.max_sessions = 1;
        node.n_ctx = 2048;
        node.mtp_enabled = false;
        node.speculative_decoding_enabled = false;
        node.peer_count = 2;
        let cfg = crate::runtime::engine_config_from_node(&node, false).unwrap();
        let cache = crate::llm::ModelCache::new();
        let mut engine =
            crate::llm::LlmEngine::load_with_cache(model, &cfg, &cache, false).unwrap();
        let mut tokens = engine.tokenize(prompt, true, true);
        let prompt_len = tokens.len();
        engine.decode_tokens(&tokens, 0, 0, false).unwrap();
        let sampling = engine_sampling(s);
        let mut output = Vec::new();
        // The logits of the last decoded batch's last row.
        let mut last_row = prompt_len as i32 - 1;
        for _ in 0..n {
            let logits = engine.logits_ith(last_row);
            let next = crate::llm::sample_token_within_budget(logits, &output, &sampling, false).0;
            if engine.is_generation_stop(&output, next) {
                break;
            }
            engine
                .decode_tokens(&[next], tokens.len() as u32, 0, false)
                .unwrap();
            output.push(next);
            tokens.push(next);
            last_row = 0;
        }
        engine.unload();
        (tokens, prompt_len)
    }

    fn report(label: &str, verdict: &Verdict) {
        println!(
            "CALIBRATION {label}: {}",
            serde_json::to_string(verdict).unwrap()
        );
    }

    /// Phase 3.3 of the plan: honest and substituted answers re-run on this
    /// machine, with the raw gaps and z-scores printed for `CALIBRATED`.
    /// `POM_ATTEST_MODEL` names a whole GGUF (`POM_ATTEST_LAYERS` its
    /// layers, 24 by default), `POM_ATTEST_SUBSTITUTE` optionally a cheaper
    /// model with the same vocabulary.
    #[test]
    #[ignore]
    fn calibration() {
        let Ok(model) = std::env::var("POM_ATTEST_MODEL") else {
            return;
        };
        let total: u32 = std::env::var("POM_ATTEST_LAYERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(24);
        let substitute = std::env::var("POM_ATTEST_SUBSTITUTE").ok();
        let n = 96;
        let prompts = [
            "<|im_start|>user\nExplain in a few sentences why the sky is blue.<|im_end|>\n<|im_start|>assistant\n",
            "<|im_start|>user\nWrite a short Python function that reverses a linked list.<|im_end|>\n<|im_start|>assistant\n",
            "<|im_start|>user\nList five rivers of South America with one fact each.<|im_end|>\n<|im_start|>assistant\n",
        ];
        let whole = [Stage {
            end_layer: total,
            wire_in: String::new(),
            wire_out: String::new(),
        }];
        let mid = total / 2;
        let split = |wire: &str| {
            vec![
                Stage {
                    end_layer: mid,
                    wire_in: String::new(),
                    wire_out: wire.into(),
                },
                Stage {
                    end_layer: total,
                    wire_in: wire.into(),
                    wire_out: String::new(),
                },
            ]
        };
        let modes = [
            ("greedy", sampler(0.0, 0, 1.0, 0.0)),
            ("sampled", sampler(0.7, 40, 0.95, 0.05)),
        ];
        crate::llm::set_sampler_seed(1);
        for (p, prompt) in prompts.iter().enumerate() {
            for (mode, s) in &modes {
                let (tokens, prompt_len) = generate(&model, total, prompt, s, n);
                for (pipeline, stages) in [
                    ("whole", whole.to_vec()),
                    ("f16", split("f16")),
                    ("f8", split("f8")),
                    ("i4g64", split("i4g64")),
                ] {
                    match rerun(
                        &model,
                        total,
                        &stages,
                        &tokens,
                        prompt_len,
                        Checker::new(s.clone(), RAW),
                        |_| None,
                    ) {
                        Ok(verdict) => report(&format!("honest p{p} {mode} {pipeline}"), &verdict),
                        Err(error) => println!(
                            "CALIBRATION honest p{p} {mode} {pipeline}: unusable: {error:#}"
                        ),
                    }
                }
                // Other sampling than claimed: drawn hotter, claimed as `s`.
                let hot = sampler(1.3, 0, 1.0, 0.0);
                let (tokens, prompt_len) = generate(&model, total, prompt, &hot, n);
                let verdict = rerun(
                    &model,
                    total,
                    &whole,
                    &tokens,
                    prompt_len,
                    Checker::new(s.clone(), RAW),
                    |_| None,
                )
                .unwrap();
                report(&format!("hotter p{p} {mode}"), &verdict);
                if let Some(cheap) = &substitute {
                    let (tokens, prompt_len) = generate(cheap, total, prompt, s, n);
                    let verdict = rerun(
                        &model,
                        total,
                        &whole,
                        &tokens,
                        prompt_len,
                        Checker::new(s.clone(), RAW),
                        |_| None,
                    )
                    .unwrap();
                    report(&format!("substitute p{p} {mode}"), &verdict);
                }
            }
        }
    }
}
