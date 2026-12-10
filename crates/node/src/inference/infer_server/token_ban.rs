//! A text prefix read and banned on the last peer: the micro-turn route
//! (`backend/turn.rs`) asks how likely the model is to start its answer with
//! `<` (its `<listen>` tag) and, when that is too unlikely to be meant, asks
//! again with every such token banned.
//!
//! `probe_prefix` scores the whole vocabulary, not a top-K list: the mass is
//! the probability of every token whose text starts with the prefix, with or
//! without one leading space. `ban_prefix` gives those same tokens a -100
//! bias for the whole turn (`Session::banned_tokens`), except the tokens that
//! end a generation, so the model can still stop.

use super::*;
use std::borrow::Cow;

/// The longest prefix a request may score or ban.
pub(super) const MAX_PREFIX_BYTES: usize = 16;
/// How many alternatives the prefix probe reports at the first position.
const TOP_ALTERNATIVES: u8 = 20;

/// Whether a vocabulary piece starts with `prefix`, after at most one leading
/// space (BPE vocabularies write a word's leading space into its piece).
pub(super) fn piece_starts_with(piece: &[u8], prefix: &[u8]) -> bool {
    !prefix.is_empty()
        && (piece.starts_with(prefix)
            || piece
                .strip_prefix(b" ")
                .is_some_and(|rest| rest.starts_with(prefix)))
}

/// A prefix as a request sends it: 1 to `MAX_PREFIX_BYTES` bytes, not blank.
pub(super) fn parse_prefix(
    meta: &Value,
    field: &str,
) -> std::result::Result<Option<String>, String> {
    match meta.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(prefix))
            if !prefix.trim().is_empty() && prefix.len() <= MAX_PREFIX_BYTES =>
        {
            Ok(Some(prefix.clone()))
        }
        Some(_) => Err(format!(
            "{field} must be a text of 1 to {MAX_PREFIX_BYTES} bytes"
        )),
    }
}

impl InferState {
    /// Every token whose text starts with `prefix`, computed once per prefix
    /// for this model. `n_vocab` is the length of a logits row.
    pub(super) fn prefix_token_ids(&mut self, prefix: &str, n_vocab: usize) -> Arc<Vec<i32>> {
        if let Some(ids) = self.prefix_tokens.get(prefix) {
            return ids.clone();
        }
        let ids: Vec<i32> = (0..n_vocab as i32)
            .filter(|&id| {
                piece_starts_with(
                    &self.engine.token_to_piece_bytes(id, true),
                    prefix.as_bytes(),
                )
            })
            .collect();
        let ids = Arc::new(ids);
        self.prefix_tokens.insert(prefix.to_owned(), ids.clone());
        ids
    }

    /// The tokens `ban_prefix` bans: those of the prefix, less the ones that
    /// end a generation.
    pub(super) fn banned_ids(&mut self, prefix: &str, n_vocab: usize) -> Arc<Vec<i32>> {
        let ids = self.prefix_token_ids(prefix, n_vocab);
        let kept: Vec<i32> = ids
            .iter()
            .copied()
            .filter(|&id| !self.engine.is_generation_stop(&[], id))
            .collect();
        Arc::new(kept)
    }

    /// The sampling of one session: the deployment's, plus the bans of its turn.
    pub(super) fn sampling_for(&self, sid_key: &str) -> Cow<'_, SamplingConfig> {
        match self
            .sessions
            .get(sid_key)
            .filter(|session| !session.banned_tokens.is_empty())
        {
            None => Cow::Borrowed(&self.sampling),
            Some(session) => Cow::Owned(with_bans(&self.sampling, &session.banned_tokens)),
        }
    }
}

/// What the prefix probe reports from the first position's raw logits: the
/// prefix's whole mass and the likeliest alternatives.
pub(super) fn prefix_probe_reply(
    engine: &LlmEngine,
    logits: &[f32],
    prefix: &str,
    ids: &[i32],
) -> Value {
    let mass = crate::llm::probe_candidates(logits, &[ids.to_vec()]).probabilities[0];
    let top = top_alternatives(logits, |id| engine.token_to_text(id));
    json!({"prefix": prefix, "prefix_mass": mass, "prefix_tokens": ids.len(), "top": top})
}

/// The deployment's sampling with a -100 bias on each banned token.
pub(super) fn with_bans(base: &SamplingConfig, banned: &[i32]) -> SamplingConfig {
    let mut sampling = base.clone();
    for id in banned {
        sampling.logit_bias.insert(*id, -100.0);
    }
    sampling
}

/// The likeliest tokens of a logits row as `{token, logprob}`, likeliest first.
fn top_alternatives(logits: &[f32], token_text: impl FnMut(i32) -> String) -> Vec<Value> {
    let Some(best) = logits
        .iter()
        .enumerate()
        .filter(|(_, value)| value.is_finite())
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map(|(id, _)| id as i32)
    else {
        return Vec::new();
    };
    match crate::llm::token_logprobs_from_logits(logits, best, TOP_ALTERNATIVES, token_text) {
        Ok(details) => details
            .top_logprobs
            .into_iter()
            .map(|entry| json!({"token": entry.text, "logprob": entry.logprob}))
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piece_matches_its_prefix_with_or_without_one_leading_space() {
        assert!(piece_starts_with(b"<", b"<"));
        assert!(piece_starts_with(b"<listen", b"<"));
        assert!(piece_starts_with(b" <", b"<"));
        assert!(!piece_starts_with(b"  <", b"<"));
        assert!(!piece_starts_with(b"listen", b"<"));
        assert!(!piece_starts_with(b"<", b""));
    }

    #[test]
    fn a_prefix_is_short_text_or_absent() {
        assert_eq!(parse_prefix(&json!({}), "ban_prefix"), Ok(None));
        assert_eq!(
            parse_prefix(&json!({"ban_prefix": null}), "ban_prefix"),
            Ok(None)
        );
        assert_eq!(
            parse_prefix(&json!({"ban_prefix": "<"}), "ban_prefix"),
            Ok(Some("<".to_owned()))
        );
        assert!(parse_prefix(&json!({"ban_prefix": " "}), "ban_prefix").is_err());
        assert!(parse_prefix(&json!({"ban_prefix": 3}), "ban_prefix").is_err());
        assert!(parse_prefix(&json!({"ban_prefix": "x".repeat(17)}), "ban_prefix").is_err());
    }

    #[test]
    fn bans_are_a_hard_bias_on_a_copy_of_the_deployment_sampling() {
        let base = SamplingConfig {
            temperature: 0.0,
            top_p: 1.0,
            top_k: 0,
            repeat_penalty: 1.0,
            repeat_last_n: 0,
            presence_penalty: 0.0,
            frequency_penalty: 0.0,
            min_p: 0.0,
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
        };
        let banned = with_bans(&base, &[3, 7]);
        assert_eq!(banned.logit_bias.get(&3), Some(&-100.0));
        assert_eq!(banned.logit_bias.get(&7), Some(&-100.0));
        assert!(base.logit_bias.is_empty());
        // Greedy over logits whose best token is banned picks the next one.
        let logits = [0.0, 1.0, 2.0, 9.0, 3.0, 0.0, 0.0, 8.0];
        assert_eq!(
            crate::llm::sample_token_within_budget(&logits, &[], &base, false).0,
            3
        );
        assert_eq!(
            crate::llm::sample_token_within_budget(&logits, &[], &banned, false).0,
            4
        );
    }

    #[test]
    fn the_top_alternatives_are_ordered_raw_logprobs() {
        let logits = [0.0_f32, 2.0, 1.0];
        let top = top_alternatives(&logits, |id| format!("t{id}"));
        assert_eq!(top.len(), 3);
        assert_eq!(top[0]["token"], "t1");
        assert_eq!(top[1]["token"], "t2");
        let total: f64 = top
            .iter()
            .map(|entry| entry["logprob"].as_f64().unwrap().exp())
            .sum();
        assert!((total - 1.0).abs() < 1e-4, "{total}");
    }
}
